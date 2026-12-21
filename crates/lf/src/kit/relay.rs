//! The kit's database relay: a TCP relay on loopback between a limiter module and the database its person gave, which
//! passes bytes both ways. The kit connects the module to the relay, so it can make the database go away (every connection
//! closed, every new one refused) and come back, or fall silent (nothing passed either way), with no command sent to the
//! database and no rights on it.

use std::sync::Arc;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

/// What the relay does with the bytes and connections it is given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Passes,
    /// Every connection open is closed, and each new one is closed as soon as it is taken.
    Cut,
    /// Connections are taken, and nothing is passed on any of them, either way.
    Silent,
}

/// The mode, and how many times the relay was cut: a connection taken before a cut never passes again.
#[derive(Debug, Clone, Copy)]
struct State {
    mode: Mode,
    cuts: u64,
}

pub struct Relay {
    /// Where the relay listens, `127.0.0.1:<port>`.
    pub host: String,
    pub port: u16,
    state: Arc<watch::Sender<State>>,
    _accepting: Aborting,
}

/// A task ended when this is dropped.
struct Aborting(tokio::task::JoinHandle<()>);

impl Drop for Aborting {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl Relay {
    /// A relay to `upstream` (`host`, `port`), listening on a loopback port of its own, passing.
    pub async fn start(upstream: (String, u16)) -> Result<Relay, String> {
        let listener = TcpListener::bind("127.0.0.1:0").await.map_err(|e| format!("the kit's database relay could not listen on loopback: {e}"))?;
        let port = listener.local_addr().map_err(|e| format!("the kit's database relay has no port: {e}"))?.port();
        let (state, _) = watch::channel(State { mode: Mode::Passes, cuts: 0 });
        let state = Arc::new(state);
        let watching = state.clone();
        let accepting = tokio::spawn(async move {
            while let Ok((taken, _)) = listener.accept().await {
                let seen = watching.subscribe();
                let upstream = upstream.clone();
                tokio::spawn(relayed(taken, upstream, seen));
            }
        });
        Ok(Relay { host: "127.0.0.1".into(), port, state, _accepting: Aborting(accepting) })
    }

    pub fn set(&self, mode: Mode) {
        self.state.send_modify(|state| {
            if mode == Mode::Cut {
                state.cuts += 1;
            }
            state.mode = mode;
        });
    }
}

/// One connection taken: once the relay passes, the database's own, and bytes both ways until either end closes or the relay is cut.
async fn relayed(taken: TcpStream, upstream: (String, u16), mut seen: watch::Receiver<State>) {
    let cuts = seen.borrow().cuts;
    if !passing(&mut seen, cuts).await {
        return;
    }
    let Ok(database) = TcpStream::connect((upstream.0.as_str(), upstream.1)).await else { return };
    let (from_module, to_module) = taken.into_split();
    let (from_database, to_database) = database.into_split();
    let up = pumped(from_module, to_database, seen.clone(), cuts);
    let down = pumped(from_database, to_module, seen, cuts);
    // Either way ending ends both: the halves are dropped, which closes both sockets.
    tokio::select! {
        () = up => {}
        () = down => {}
    }
}

/// Bytes from `from` to `to`, each read and each write made only while the relay passes; returns when either end closes or the relay is cut.
async fn pumped(mut from: tokio::net::tcp::OwnedReadHalf, mut to: tokio::net::tcp::OwnedWriteHalf, mut seen: watch::Receiver<State>, cuts: u64) {
    let mut chunk = vec![0u8; 16 * 1024];
    loop {
        if !passing(&mut seen, cuts).await {
            return;
        }
        let read = tokio::select! {
            read = from.read(&mut chunk) => read,
            () = cut(&mut seen, cuts) => return,
        };
        let read = match read {
            Ok(0) | Err(_) => return,
            Ok(read) => read,
        };
        // A read made as the relay fell silent is held until it passes again.
        if !passing(&mut seen, cuts).await {
            return;
        }
        let written = tokio::select! {
            written = to.write_all(&chunk[..read]) => written,
            () = cut(&mut seen, cuts) => return,
        };
        if written.is_err() {
            return;
        }
    }
}

/// Waits while the relay is silent: true once it passes, false once it was cut since `cuts` (or is gone).
async fn passing(seen: &mut watch::Receiver<State>, cuts: u64) -> bool {
    loop {
        let state = *seen.borrow_and_update();
        if state.cuts != cuts || state.mode == Mode::Cut {
            return false;
        }
        if state.mode == Mode::Passes {
            return true;
        }
        if seen.changed().await.is_err() {
            return false;
        }
    }
}

/// Ends once the relay was cut since `cuts`, or is gone.
async fn cut(seen: &mut watch::Receiver<State>, cuts: u64) {
    loop {
        let state = *seen.borrow_and_update();
        if state.cuts != cuts || state.mode == Mode::Cut {
            return;
        }
        if seen.changed().await.is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// An echo server on loopback: what it is sent, it sends back.
    async fn echo() -> (String, u16) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut chunk = [0u8; 1024];
                    while let Ok(read @ 1..) = socket.read(&mut chunk).await {
                        if socket.write_all(&chunk[..read]).await.is_err() {
                            return;
                        }
                    }
                });
            }
        });
        ("127.0.0.1".into(), port)
    }

    /// What one exchange of `sent` came back as within `within`: the bytes, or None for nothing, or a closed connection.
    async fn exchanged(socket: &mut TcpStream, sent: &[u8], within: Duration) -> Option<Vec<u8>> {
        socket.write_all(sent).await.ok()?;
        let mut back = vec![0u8; sent.len()];
        match tokio::time::timeout(within, socket.read_exact(&mut back)).await {
            Ok(Ok(_)) => Some(back),
            Ok(Err(_)) | Err(_) => None,
        }
    }

    #[tokio::test]
    async fn the_relay_passes_bytes_both_ways() {
        let relay = Relay::start(echo().await).await.unwrap();
        let mut socket = TcpStream::connect((relay.host.as_str(), relay.port)).await.unwrap();
        assert_eq!(exchanged(&mut socket, b"hello", Duration::from_secs(5)).await.as_deref(), Some(&b"hello"[..]));
    }

    #[tokio::test]
    async fn a_cut_closes_every_connection_and_refuses_new_ones_until_the_relay_passes_again() {
        let relay = Relay::start(echo().await).await.unwrap();
        let mut before = TcpStream::connect((relay.host.as_str(), relay.port)).await.unwrap();
        assert!(exchanged(&mut before, b"one", Duration::from_secs(5)).await.is_some());
        relay.set(Mode::Cut);
        let mut closed = [0u8; 1];
        assert!(matches!(tokio::time::timeout(Duration::from_secs(5), before.read(&mut closed)).await, Ok(Ok(0) | Err(_))), "the open connection is closed");
        let mut during = TcpStream::connect((relay.host.as_str(), relay.port)).await.unwrap();
        assert_eq!(exchanged(&mut during, b"two", Duration::from_secs(2)).await, None, "a connection taken while cut passes nothing and is closed");

        relay.set(Mode::Passes);
        let mut after = TcpStream::connect((relay.host.as_str(), relay.port)).await.unwrap();
        assert_eq!(exchanged(&mut after, b"three", Duration::from_secs(5)).await.as_deref(), Some(&b"three"[..]), "a new connection passes again");
        assert_eq!(exchanged(&mut before, b"four", Duration::from_secs(1)).await, None, "a connection taken before the cut never passes again");
    }

    #[tokio::test]
    async fn a_silent_relay_passes_nothing_on_any_connection_until_it_passes_again() {
        let relay = Relay::start(echo().await).await.unwrap();
        let mut open = TcpStream::connect((relay.host.as_str(), relay.port)).await.unwrap();
        assert!(exchanged(&mut open, b"one", Duration::from_secs(5)).await.is_some());
        relay.set(Mode::Silent);
        assert_eq!(exchanged(&mut open, b"two", Duration::from_millis(500)).await, None, "an open connection passes nothing");
        let mut new = TcpStream::connect((relay.host.as_str(), relay.port)).await.unwrap();
        assert_eq!(exchanged(&mut new, b"six", Duration::from_millis(500)).await, None, "a new connection is taken and passes nothing");

        relay.set(Mode::Passes);
        let mut back = vec![0u8; 3];
        tokio::time::timeout(Duration::from_secs(5), open.read_exact(&mut back)).await.unwrap().unwrap();
        assert_eq!(back, b"two", "what was held passes once the relay passes again");
        let mut later = vec![0u8; 3];
        tokio::time::timeout(Duration::from_secs(5), new.read_exact(&mut later)).await.unwrap().unwrap();
        assert_eq!(later, b"six");
    }
}
