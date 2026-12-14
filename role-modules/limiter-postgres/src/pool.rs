//! Up to 8 kept clients to the database, as the Node limiter's pool kept them. A client's
//! connection is driven only while a call uses it: its driver is polled alongside that call's
//! work, and not between calls.
//!
//! A client that meets a connection error is dropped, and so are the idle ones (they reached the
//! same server, and an idle client cannot notice that its connection ended); the call fails, and
//! the next call connects again. A call past its time limit has every connection of the instance
//! closed by the host, so the next call on that instance, if it is kept, meets a closed
//! connection, drops it, and the call after connects again.

use std::cell::RefCell;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Poll, Waker};

use futures::future::{Either, select};
use tokio_postgres::{Client, Connection};

use crate::Refused;
use crate::lent::{Address, HostTls, Lent};
use crate::lf::module::net;
use crate::settings::Opening;

/// The most clients one instance keeps, as the Node limiter's pool (`max: 8`).
const CLIENTS: usize = 8;

struct Kept {
    client: Client,
    driving: Pin<Box<Connection<Lent, Lent>>>,
}

#[derive(Default)]
struct State {
    idle: Vec<Kept>,
    /// Clients in use or connecting, and idle ones.
    live: usize,
    waiting: Vec<Waker>,
    closed: bool,
}

pub struct Pool {
    opening: Opening,
    state: RefCell<State>,
}

/// A client a call has taken. Given back when the call is done with it; dropped (the call failed
/// on its connection, or the call was dropped) it frees its place.
struct Taken {
    pool: Rc<Pool>,
    kept: Option<Kept>,
}

impl Drop for Taken {
    fn drop(&mut self) {
        let mut state = self.pool.state.borrow_mut();
        match self.kept.take() {
            Some(kept) if !state.closed && !kept.client.is_closed() => state.idle.push(kept),
            _ => state.live -= 1,
        }
        for waker in state.waiting.drain(..) {
            waker.wake();
        }
    }
}

impl Pool {
    pub fn new(opening: Opening) -> Rc<Self> {
        Rc::new(Pool { opening, state: RefCell::default() })
    }

    pub fn opening(&self) -> &Opening {
        &self.opening
    }

    /// Its idle clients are dropped now; a client in use is dropped when its call gives it back.
    pub fn close(&self) {
        let mut state = self.state.borrow_mut();
        state.closed = true;
        let idle = state.idle.len();
        state.idle.clear();
        state.live -= idle;
    }

    /// Runs `work` on a kept client, or a new one, while its connection's driver is polled.
    pub async fn with<T>(self: &Rc<Self>, work: impl AsyncFnOnce(&Client) -> Result<T, Refused>) -> Result<T, Refused> {
        let mut taken = match self.take().await {
            Some(kept) => Taken { pool: self.clone(), kept: Some(kept) },
            None => {
                // The place is counted before the connection opens, so a failed one gives it back.
                let mut taken = Taken { pool: self.clone(), kept: None };
                taken.kept = Some(self.connect().await?);
                taken
            }
        };
        let kept = taken.kept.as_mut().expect("a taken client is held until it is given back");
        let answer = drive(kept, work).await;
        if answer.as_ref().is_err_and(Refused::lost_connection) {
            taken.kept = None;
            let mut state = self.state.borrow_mut();
            let idle = state.idle.len();
            state.idle.clear();
            state.live -= idle;
        }
        answer
    }

    /// An idle client, or None with a place counted for a new one, once either is free.
    async fn take(&self) -> Option<Kept> {
        std::future::poll_fn(|cx| {
            let mut state = self.state.borrow_mut();
            if let Some(kept) = state.idle.pop() {
                return Poll::Ready(Some(kept));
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

    async fn connect(&self) -> Result<Kept, Refused> {
        // Whether TLS is used is the config's sslmode (settings::Tls); when it is, HostTls asks the host.
        let Opening { config, host, port, .. } = &self.opening;
        let address = Address { host: host.clone(), port: *port };
        let conn = net::connect(host.clone(), *port).await.map_err(|text| Refused::transport(address.said(text)))?;
        let (client, connection) = config.connect_raw(Lent::new(conn, address), HostTls).await.map_err(|e| Refused::of_driver_connecting(&e))?;
        Ok(Kept { client, driving: Box::pin(connection) })
    }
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
