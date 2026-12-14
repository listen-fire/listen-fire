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
//! `Pool` is the bookkeeping, apart from Postgres so that it is tested on the host;
//! `Database` is the pool of Postgres clients over lent connections.

use std::cell::RefCell;
use std::task::{Poll, Waker};

use crate::Refused;

/// The most clients one instance keeps, as the Node limiter's pool (`max: 8`).
const CLIENTS: usize = 8;

/// A client a pool keeps between calls.
pub trait Pooled {
    /// Its connection has ended.
    fn is_closed(&self) -> bool;
}

struct State<C> {
    idle: Vec<C>,
    /// Clients in use or connecting, and idle ones.
    live: usize,
    waiting: Vec<Waker>,
    closed: bool,
}

pub struct Pool<C> {
    state: RefCell<State<C>>,
}

impl<C> Default for Pool<C> {
    fn default() -> Self {
        Pool { state: RefCell::new(State { idle: Vec::new(), live: 0, waiting: Vec::new(), closed: false }) }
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
        for waker in state.waiting.drain(..) {
            waker.wake();
        }
        drop(state);
        drop(let_go);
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
            taken.client = Some(connect().await?);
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

    /// An idle client, or None with a place counted for a new one, once either is free.
    async fn take(&self) -> Option<C> {
        std::future::poll_fn(|cx| {
            let mut state = self.state.borrow_mut();
            if let Some(client) = state.idle.pop() {
                return Poll::Ready(Some(client));
            }
            if state.live < CLIENTS {
                state.live += 1;
                return Poll::Ready(None);
            }
            state.waiting.push(cx.waker().clone());
            Poll::Pending
        })
        .await
    }
}

#[cfg(target_arch = "wasm32")]
pub use database::Database;

#[cfg(target_arch = "wasm32")]
mod database {
    use std::pin::Pin;

    use futures::future::{Either, select};
    use tokio_postgres::{Client, Connection};

    use super::{Pool, Pooled};
    use crate::Refused;
    use crate::lent::{Address, HostTls, Lent};
    use crate::lf::module::net;
    use crate::settings::Opening;

    pub struct Kept {
        client: Client,
        driving: Pin<Box<Connection<Lent, Lent>>>,
    }

    impl Pooled for Kept {
        fn is_closed(&self) -> bool {
            self.client.is_closed()
        }
    }

    /// The Postgres clients of one opening.
    pub struct Database {
        opening: Opening,
        clients: Pool<Kept>,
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
        pub async fn with<T>(&self, work: impl AsyncFnOnce(&Client) -> Result<T, Refused>) -> Result<T, Refused> {
            self.clients.with(async || connect(&self.opening).await, async move |kept| drive(kept, work).await).await
        }
    }

    async fn connect(opening: &Opening) -> Result<Kept, Refused> {
        // Whether TLS is used is the config's sslmode (settings::Tls); when it is, HostTls asks the host.
        let Opening { config, host, port, .. } = opening;
        let address = Address { host: host.clone(), port: *port };
        let conn = net::connect(host.clone(), *port).await.map_err(|text| Refused::transport(address.said(text)))?;
        let (client, connection) = config.connect_raw(Lent::new(conn, address), HostTls).await.map_err(|e| Refused::of_driver_connecting(&e))?;
        let mut kept = Kept { client, driving: Box::pin(connection) };
        // A connection whose settings failed is dropped here, never kept.
        drive(&mut kept, async |db| crate::limiter::session_settings(db).await).await?;
        Ok(kept)
    }

    /// `work` while the connection's driver is polled: the driver sends what the client queues and
    /// reads the answers.
    async fn drive<T>(kept: &mut Kept, work: impl AsyncFnOnce(&Client) -> Result<T, Refused>) -> Result<T, Refused> {
        let work = std::pin::pin!(work(&kept.client));
        match select(work, kept.driving.as_mut()).await {
            Either::Left((answer, _)) => answer,
            Either::Right((Ok(()), _)) => Err(Refused::transport("the server ended the connection")),
            Either::Right((Err(error), _)) => Err(Refused::of_driver_connecting(&error)),
        }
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

    #[test]
    fn a_closed_pool_keeps_no_client() {
        let pool = Pool::default();
        block_on(pool.with(async || Ok(Client(1)), async |_| Ok(()))).unwrap();
        pool.close();
        assert_eq!((idle(&pool), pool.state.borrow().live), (Vec::new(), 0));
        block_on(pool.with(async || Ok(Client(2)), async |_| Ok(()))).unwrap();
        assert_eq!((idle(&pool), pool.state.borrow().live), (Vec::new(), 0));
    }

    #[test]
    fn a_call_refused_by_the_server_gives_its_client_back() {
        let pool = Pool::default();
        let refused = block_on(pool.with(async || Ok(Client(1)), async |_| Err::<(), _>(Refused::module_error("SQLSTATE 23505"))));
        assert_eq!(refused.unwrap_err().code, "module_error");
        assert_eq!(idle(&pool), [1]);
    }
}
