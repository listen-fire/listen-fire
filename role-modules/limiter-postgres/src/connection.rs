//! The one connection a loaded copy of the module keeps to the database. listen-fire sends a kept
//! module one call at a time (each through its client's one calling thread), so one connection
//! serves every call; a call that arrives while another is in flight is answered in lib.rs and
//! never reaches here. A connection's driver is polled only while a call uses it, not between
//! calls.
//!
//! A call that fails as `transport` (Refused::lost_connection) lets the connection go, and so does a
//! call dropped part way (perhaps inside a transaction holding locks): letting it go closes it, so
//! the server ends its session and rolls back what it had open. The next call connects again. A
//! call past its time limit has every connection of the instance closed by the host, so the next
//! call on that instance, if it is kept, meets a closed connection and fails, and the call after
//! connects again.
//!
//! `One` is the keeping, apart from Postgres so that it is tested on the host; `Kept` is a client
//! with its connection's driver, over any stream, so that it is tested on the host too; `Database`
//! is the one connection over a lent one.

use std::cell::RefCell;
use std::pin::Pin;

use futures::future::{Either, select};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_postgres::{Client, Connection};

use crate::Refused;

/// A client kept between calls.
pub trait Closable {
    /// Its connection has ended.
    fn is_closed(&self) -> bool;
}

/// The client kept between calls, if any.
pub struct One<C> {
    kept: RefCell<Option<C>>,
}

impl<C> Default for One<C> {
    fn default() -> Self {
        One { kept: RefCell::new(None) }
    }
}

/// The client a call has taken. It is kept again only when the call finished cleanly (`finished`);
/// dropped otherwise, it is let go, which closes its connection.
struct Taken<'a, C: Closable> {
    one: &'a One<C>,
    client: Option<C>,
    finished: bool,
}

impl<C: Closable> Drop for Taken<'_, C> {
    fn drop(&mut self) {
        if let Some(client) = self.client.take()
            && self.finished
            && !client.is_closed()
        {
            *self.one.kept.borrow_mut() = Some(client);
        }
    }
}

impl<C: Closable> One<C> {
    /// Runs `work` on the kept client, or on a new one from `connect`. `work` leaves its client
    /// outside any transaction, or fails as `transport` (Refused::lost_connection).
    pub async fn with<T>(&self, connect: impl AsyncFnOnce() -> Result<C, Refused>, work: impl AsyncFnOnce(&mut C) -> Result<T, Refused>) -> Result<T, Refused> {
        let kept = self.kept.borrow_mut().take().filter(|client| !client.is_closed());
        let mut taken = Taken { one: self, client: kept, finished: false };
        let client = match &mut taken.client {
            Some(client) => client,
            empty => empty.insert(connect().await?),
        };
        let answer = work(client).await;
        taken.finished = !answer.as_ref().is_err_and(Refused::lost_connection);
        answer
    }
}

/// A client and the driver of its connection, kept between calls.
pub struct Kept<S, T> {
    client: Client,
    driving: Pin<Box<Connection<S, T>>>,
}

impl<S, T> Closable for Kept<S, T> {
    fn is_closed(&self) -> bool {
        self.client.is_closed()
    }
}

impl<S, T> Kept<S, T>
where
    S: AsyncRead + AsyncWrite + Unpin,
    T: AsyncRead + AsyncWrite + Unpin,
{
    /// A new connection, its two session settings sent before any call uses it
    /// (limiter::session_settings). A connection whose settings fail is dropped here, never kept.
    pub async fn settled(client: Client, connection: Connection<S, T>) -> Result<Self, Refused> {
        let mut kept = Kept { client, driving: Box::pin(connection) };
        kept.drive(async |db| crate::limiter::session_settings(db).await).await?;
        Ok(kept)
    }

    /// `work` while the connection's driver is polled: the driver sends what the client queues and
    /// reads the answers.
    pub async fn drive<R>(&mut self, work: impl AsyncFnOnce(&Client) -> Result<R, Refused>) -> Result<R, Refused> {
        let work = std::pin::pin!(work(&self.client));
        match select(work, self.driving.as_mut()).await {
            Either::Left((answer, _)) => answer,
            Either::Right((Ok(()), _)) => Err(Refused::transport("the server ended the connection")),
            Either::Right((Err(error), _)) => Err(Refused::of_driver_connecting(&error)),
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub use database::Database;

#[cfg(target_arch = "wasm32")]
mod database {
    use super::{Kept, One};
    use crate::Refused;
    use crate::lent::{Address, HostTls, Lent};
    use crate::lf::module::net;
    use crate::settings::Opening;

    /// The one Postgres connection of an opening.
    pub struct Database {
        opening: Opening,
        connection: One<Kept<Lent, Lent>>,
    }

    impl Database {
        pub fn new(opening: Opening) -> Self {
            Database { opening, connection: One::default() }
        }

        pub fn opening(&self) -> &Opening {
            &self.opening
        }

        /// Runs `work` on the kept connection, or a new one, while its driver is polled.
        pub async fn with<T>(&self, work: impl AsyncFnOnce(&tokio_postgres::Client) -> Result<T, Refused>) -> Result<T, Refused> {
            self.connection.with(async || connect(&self.opening).await, async move |kept| kept.drive(work).await).await
        }
    }

    async fn connect(opening: &Opening) -> Result<Kept<Lent, Lent>, Refused> {
        // Whether TLS is used is the config's sslmode (settings::Tls); when it is, HostTls asks the host.
        let Opening { config, host, port, .. } = opening;
        let address = Address { host: host.clone(), port: *port };
        let conn = net::connect(host.clone(), *port).await.map_err(|text| Refused::transport(address.said(text)))?;
        let (client, connection) = config.connect_raw(Lent::new(conn, address), HostTls).await.map_err(|e| Refused::of_driver_connecting(&e))?;
        Kept::settled(client, connection).await
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::future::Future;
    use std::pin::pin;
    use std::task::Context;

    use futures::executor::block_on;
    use futures::task::noop_waker;

    use super::*;

    #[derive(Debug, PartialEq)]
    struct Client(u32);

    impl Closable for Client {
        fn is_closed(&self) -> bool {
            self.0 == 0
        }
    }

    fn kept(one: &One<Client>) -> Option<u32> {
        one.kept.borrow().as_ref().map(|client| client.0)
    }

    #[test]
    fn the_client_is_kept_across_calls_and_connected_once() {
        let (one, connects) = (One::default(), Cell::new(0));
        for _ in 0..3 {
            let used = block_on(one.with(
                async || {
                    connects.set(connects.get() + 1);
                    Ok(Client(connects.get()))
                },
                async |client| Ok(client.0),
            ));
            assert_eq!(used, Ok(1));
        }
        assert_eq!((connects.get(), kept(&one)), (1, Some(1)));
    }

    #[test]
    fn a_call_dropped_inside_its_transaction_lets_its_client_go_and_the_next_call_connects_again() {
        let one = One::default();
        block_on(one.with(async || Ok(Client(1)), async |_| Ok(()))).unwrap();
        {
            // Took client 1, began, and waits on the server, when it is dropped.
            let mut call = pin!(one.with(async || Ok(Client(2)), async |_| std::future::pending::<Result<(), Refused>>().await));
            assert!(call.as_mut().poll(&mut Context::from_waker(&noop_waker())).is_pending());
            assert_eq!(kept(&one), None);
        }
        assert_eq!(kept(&one), None, "the dropped call's client is not kept");
        assert_eq!(block_on(one.with(async || Ok(Client(3)), async |client| Ok(client.0))), Ok(3));
    }

    #[test]
    fn a_call_that_lost_its_connection_lets_its_client_go() {
        let one = One::default();
        block_on(one.with(async || Ok(Client(1)), async |_| Ok(()))).unwrap();
        let lost = block_on(one.with(async || Ok(Client(2)), async |_| Err::<(), _>(Refused::transport("connection closed"))));
        assert_eq!(lost.unwrap_err().code, "transport");
        assert_eq!(kept(&one), None);
    }

    #[test]
    fn a_call_refused_by_the_server_keeps_its_client() {
        let one = One::default();
        let refused = block_on(one.with(async || Ok(Client(1)), async |_| Err::<(), _>(Refused::module_error("SQLSTATE 57014"))));
        assert_eq!(refused.unwrap_err().code, "module_error");
        assert_eq!(kept(&one), Some(1));
    }

    #[test]
    fn a_kept_client_whose_connection_ended_is_not_used_and_a_failed_connect_keeps_none() {
        let one = One::default();
        *one.kept.borrow_mut() = Some(Client(0));
        assert_eq!(block_on(one.with(async || Ok(Client(4)), async |client| Ok(client.0))), Ok(4));
        *one.kept.borrow_mut() = None;
        let failed = block_on(one.with(async || Err(Refused::transport("connection refused")), async |client: &mut Client| Ok(client.0)));
        assert_eq!(failed.unwrap_err().code, "transport");
        assert_eq!(kept(&one), None);
    }

    /// A connection to a server played over a pipe, settled: what it was sent, and whether the
    /// settlement kept it. The server refuses the setting `refused` names; once the call is over,
    /// it reads on, so a connection that was let go is seen to end.
    fn settled_played(refused: Option<&str>) -> (Vec<String>, Result<(), Refused>, Option<Vec<u8>>) {
        use crate::tests::played::Server;
        let config: tokio_postgres::Config = "postgres://alice@db.example.com/x?sslmode=disable".parse().unwrap();
        let (client_end, server_end) = tokio::io::duplex(1 << 16);
        let mut server = Server(server_end);
        block_on(async {
            let handshake = async {
                server.startup().await;
                server.send(b'R', &0i32.to_be_bytes()).await;
                server.send(b'Z', b"I").await;
            };
            let (connected, ()) = futures::future::join(config.connect_raw(client_end, tokio_postgres::NoTls), handshake).await;
            let (client, connection) = connected.unwrap();
            let serve = async {
                let mut seen = Vec::new();
                // A connection let go after its first setting failed sends no second one.
                while seen.len() < 2 && (seen.is_empty() || seen.last().map(String::as_str) != refused) {
                    let body = server.message().await;
                    let text = String::from_utf8(body.strip_suffix(b"\0").unwrap().to_vec()).unwrap();
                    if refused == Some(text.as_str()) {
                        server.send(b'E', b"SERROR\0C42501\0Mpermission denied to set parameter\0\0").await;
                    } else {
                        server.send(b'C', b"SET\0").await;
                    }
                    server.send(b'Z', b"I").await;
                    seen.push(text);
                }
                seen
            };
            let (kept, seen) = futures::future::join(Kept::settled(client, connection), serve).await;
            let kept_open = kept.as_ref().is_ok_and(|kept| !kept.is_closed());
            let answer = kept.map(drop);
            let after = if kept_open {
                None
            } else {
                let mut rest = Vec::new();
                tokio::io::AsyncReadExt::read_to_end(&mut server.0, &mut rest).await.unwrap();
                Some(rest)
            };
            (seen, answer, after)
        })
    }

    #[test]
    fn a_new_connection_is_sent_both_settings_before_it_is_kept() {
        let (seen, answer, after) = settled_played(None);
        assert_eq!(seen, [crate::limiter::SET_STATEMENT_TIMEOUT, crate::limiter::SET_LOCK_TIMEOUT]);
        assert_eq!(answer, Ok(()));
        assert_eq!(after, None, "the connection is kept open");
    }

    #[test]
    fn a_connection_whose_settings_fail_is_dropped_and_its_connection_ends() {
        for refused in [crate::limiter::SET_STATEMENT_TIMEOUT, crate::limiter::SET_LOCK_TIMEOUT] {
            let (seen, answer, after) = settled_played(Some(refused));
            assert_eq!(answer.unwrap_err().code, "module_error", "{refused}");
            assert_eq!(seen.last().map(String::as_str), Some(refused));
            // Nothing more is sent: the pipe's end is reached, the client gone with its connection.
            assert_eq!(after, Some(Vec::new()), "{refused}");
        }
    }
}
