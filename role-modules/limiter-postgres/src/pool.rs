//! Up to 8 kept clients to the database, as the Node limiter's pool kept them. A client's
//! connection is driven only while a call uses it: its driver is polled alongside that call's
//! work, and not between calls.
//!
//! A client that meets a connection error is dropped, and so are the idle ones (they reached the
//! same server, and an idle client cannot notice that its connection ended); the call fails, and
//! the next call connects again. A call past its time limit has every connection of the instance
//! closed by the host, so the next call on that instance, if it is kept, meets a closed
//! connection, drops it, and the call after connects again.
//!
//! `Pool` is the bookkeeping, apart from Postgres so that it is tested on the host; `Kept` is a
//! client with its connection's driver, over any stream, so that it is tested on the host too;
//! `Database` is the pool of them over lent connections.

use std::cell::RefCell;
use std::pin::Pin;
use std::task::{Poll, Waker};

use futures::future::{Either, select};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_postgres::{Client, Connection};

use crate::Refused;

/// The most clients one instance keeps, as the Node limiter's pool (`max: 8`).
const CLIENTS: usize = 8;

/// The most connections listen-fire lets one module open at once (module-component's net.rs): a
/// fifth is refused there, so a call waits here for one of the four to finish instead.
const OPENING_AT_ONCE: usize = 4;

/// A client a pool keeps between calls.
pub trait Pooled {
    /// Its connection has ended.
    fn is_closed(&self) -> bool;
}

struct State<C> {
    idle: Vec<C>,
    /// Clients in use or connecting, and idle ones.
    live: usize,
    /// Of those, the ones connecting.
    connecting: usize,
    waiting: Vec<Waker>,
    closed: bool,
}

pub struct Pool<C> {
    state: RefCell<State<C>>,
}

impl<C> Default for Pool<C> {
    fn default() -> Self {
        Pool { state: RefCell::new(State { idle: Vec::new(), live: 0, connecting: 0, waiting: Vec::new(), closed: false }) }
    }
}

/// A client a call has taken. It goes back to the idle list only when the call finished cleanly
/// (`finished`). Dropped otherwise (the call lost its connection, or the call itself was dropped
/// part way, perhaps inside a transaction holding locks), the client is let go, which closes its
/// connection, so the server ends its session and rolls back what it had open.
struct Taken<'a, C: Pooled> {
    pool: &'a Pool<C>,
    client: Option<C>,
    finished: bool,
}

impl<C: Pooled> Drop for Taken<'_, C> {
    fn drop(&mut self) {
        let mut state = self.pool.state.borrow_mut();
        let let_go = match self.client.take() {
            Some(client) if self.finished && !state.closed && !client.is_closed() => {
                state.idle.push(client);
                None
            }
            client => {
                state.live -= 1;
                client
            }
        };
        let waiting = std::mem::take(&mut state.waiting);
        drop(state);
        wake(waiting);
        drop(let_go);
    }
}

/// Woken once the state is no longer borrowed: a waker may poll its task at once.
fn wake(waiting: Vec<Waker>) {
    for waker in waiting {
        waker.wake();
    }
}

/// A connection being opened: counted until it is open or failed, or its call is dropped.
struct Connecting<'a, C> {
    pool: &'a Pool<C>,
}

impl<C> Drop for Connecting<'_, C> {
    fn drop(&mut self) {
        let waiting = {
            let mut state = self.pool.state.borrow_mut();
            state.connecting -= 1;
            std::mem::take(&mut state.waiting)
        };
        wake(waiting);
    }
}

impl<C: Pooled> Pool<C> {
    /// Its idle clients are dropped now; a client in use is dropped when its call is done with it.
    pub fn close(&self) {
        let mut state = self.state.borrow_mut();
        state.closed = true;
        self.let_idle_go(&mut state);
    }

    fn let_idle_go(&self, state: &mut State<C>) {
        let idle = state.idle.len();
        state.idle.clear();
        state.live -= idle;
    }

    /// Runs `work` on an idle client, or on a new one from `connect`. `work` leaves its client
    /// outside any transaction, or fails as `transport` (Refused::lost_connection).
    pub async fn with<T>(&self, connect: impl AsyncFnOnce() -> Result<C, Refused>, work: impl AsyncFnOnce(&mut C) -> Result<T, Refused>) -> Result<T, Refused> {
        // The place is counted before a connection opens, so a failed one gives it back.
        let mut taken = Taken { pool: self, client: self.take().await, finished: false };
        if taken.client.is_none() {
            let connecting = Connecting { pool: self };
            let connected = connect().await;
            drop(connecting);
            taken.client = Some(connected?);
        }
        let client = taken.client.as_mut().expect("a taken client is held until the call is done with it");
        let answer = work(client).await;
        if answer.as_ref().is_err_and(Refused::lost_connection) {
            self.let_idle_go(&mut self.state.borrow_mut());
        } else {
            taken.finished = true;
        }
        answer
    }

    /// An idle client, or None with a place counted for a new one and its opening counted, once
    /// either is free.
    async fn take(&self) -> Option<C> {
        std::future::poll_fn(|cx| {
            let mut state = self.state.borrow_mut();
            if let Some(client) = state.idle.pop() {
                return Poll::Ready(Some(client));
            }
            if state.live < CLIENTS && state.connecting < OPENING_AT_ONCE {
                state.live += 1;
                state.connecting += 1;
                return Poll::Ready(None);
            }
            state.waiting.push(cx.waker().clone());
            Poll::Pending
        })
        .await
    }
}

/// A client and the driver of its connection, kept between calls.
pub struct Kept<S, T> {
    client: Client,
    driving: Pin<Box<Connection<S, T>>>,
}

impl<S, T> Pooled for Kept<S, T> {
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
    use super::{Kept, Pool};
    use crate::Refused;
    use crate::lent::{Address, HostTls, Lent};
    use crate::lf::module::net;
    use crate::settings::Opening;

    /// The Postgres clients of one opening.
    pub struct Database {
        opening: Opening,
        clients: Pool<Kept<Lent, Lent>>,
    }

    impl Database {
        pub fn new(opening: Opening) -> Self {
            Database { opening, clients: Pool::default() }
        }

        pub fn opening(&self) -> &Opening {
            &self.opening
        }

        pub fn close(&self) {
            self.clients.close();
        }

        /// Runs `work` on a kept client, or a new one, while its connection's driver is polled.
        pub async fn with<T>(&self, work: impl AsyncFnOnce(&tokio_postgres::Client) -> Result<T, Refused>) -> Result<T, Refused> {
            self.clients.with(async || connect(&self.opening).await, async move |kept| kept.drive(work).await).await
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
    use std::future::Future;
    use std::pin::pin;
    use std::task::Context;

    use futures::executor::block_on;
    use futures::task::noop_waker;

    use super::*;

    #[derive(Debug, PartialEq)]
    struct Client(u32);

    impl Pooled for Client {
        fn is_closed(&self) -> bool {
            false
        }
    }

    fn idle(pool: &Pool<Client>) -> Vec<u32> {
        pool.state.borrow().idle.iter().map(|client| client.0).collect()
    }

    #[test]
    fn a_call_dropped_inside_its_transaction_lets_its_client_go_and_the_next_call_connects_again() {
        let pool = Pool::default();
        block_on(pool.with(async || Ok(Client(1)), async |_| Ok(()))).unwrap();
        assert_eq!(idle(&pool), [1], "a call that finished gives its client back");

        {
            // Took client 1, began, and waits on the server, when it is dropped.
            let mut call = pin!(pool.with(async || Ok(Client(2)), async |_| std::future::pending::<Result<(), Refused>>().await));
            assert!(call.as_mut().poll(&mut Context::from_waker(&noop_waker())).is_pending());
            assert_eq!(idle(&pool), Vec::<u32>::new());
        }
        assert_eq!(idle(&pool), Vec::<u32>::new(), "the dropped call's client is not given back");
        assert_eq!(pool.state.borrow().live, 0, "and its place is free");

        assert_eq!(block_on(pool.with(async || Ok(Client(3)), async |client| Ok(client.0))), Ok(3));
    }

    #[test]
    fn a_call_that_lost_its_connection_lets_its_client_and_the_idle_ones_go() {
        let pool = Pool::default();
        {
            let mut state = pool.state.borrow_mut();
            state.idle.extend([Client(1), Client(2)]);
            state.live = 2;
        }
        let lost = block_on(pool.with(async || Ok(Client(3)), async |_| Err::<(), _>(Refused::transport("connection closed"))));
        assert_eq!(lost.unwrap_err().code, "transport");
        assert_eq!((idle(&pool), pool.state.borrow().live), (Vec::new(), 0));
    }

    /// listen-fire refuses a module's fifth connect while four are under way: eight calls at once on
    /// an empty pool open four, and the rest wait for a client or a place to open one.
    #[test]
    fn eight_calls_at_once_open_at_most_four_connections_at_a_time_and_all_are_served() {
        use std::cell::Cell;
        let pool = Pool::default();
        let (opening, most, opened) = (Cell::new(0), Cell::new(0), Cell::new(0));
        let call = |_: usize| {
            pool.with(
                async || {
                    opening.set(opening.get() + 1);
                    most.set(most.get().max(opening.get()));
                    yield_once().await;
                    opening.set(opening.get() - 1);
                    opened.set(opened.get() + 1);
                    Ok(Client(opened.get()))
                },
                async |_| {
                    yield_once().await;
                    Ok(())
                },
            )
        };
        let answers = block_on(futures::future::join_all((0..8).map(call)));
        assert!(answers.iter().all(Result::is_ok), "{answers:?}");
        assert_eq!(most.get(), OPENING_AT_ONCE);
        assert_eq!(pool.state.borrow().connecting, 0);
    }

    /// Pending once, then ready: a connect or a call that waits on its server.
    async fn yield_once() {
        let mut yielded = false;
        std::future::poll_fn(|cx| {
            if yielded {
                return Poll::Ready(());
            }
            yielded = true;
            cx.waker().wake_by_ref();
            Poll::Pending
        })
        .await
    }

    #[test]
    fn a_closed_pool_keeps_no_client() {
        let pool = Pool::default();
        block_on(pool.with(async || Ok(Client(1)), async |_| Ok(()))).unwrap();
        pool.close();
        assert_eq!((idle(&pool), pool.state.borrow().live), (Vec::new(), 0));
        block_on(pool.with(async || Ok(Client(2)), async |_| Ok(()))).unwrap();
        assert_eq!((idle(&pool), pool.state.borrow().live), (Vec::new(), 0));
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

    #[test]
    fn a_call_refused_by_the_server_gives_its_client_back() {
        let pool = Pool::default();
        let refused = block_on(pool.with(async || Ok(Client(1)), async |_| Err::<(), _>(Refused::module_error("SQLSTATE 23505"))));
        assert_eq!(refused.unwrap_err().code, "module_error");
        assert_eq!(idle(&pool), [1]);
    }
}
