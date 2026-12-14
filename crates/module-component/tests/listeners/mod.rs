// Listeners the lent connection's tests open on loopback, on a port the
// system picks, and what each saw. Shared by tests/role.rs and
// tests/net_process_cap.rs.

#![allow(dead_code)]

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use module_component::{Address, Connects};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_rustls::rustls;
use tokio_rustls::rustls::pki_types::pem::PemObject;
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixture/tls").join(name)
}

fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// A client's TLS settings that trust the fixture's authority alone, or nothing.
pub fn client_tls(trusting_the_fixture: bool) -> Arc<rustls::ClientConfig> {
    let mut roots = rustls::RootCertStore::empty();
    if trusting_the_fixture {
        roots.add(CertificateDer::from_pem_file(fixture("ca.pem")).unwrap()).unwrap();
    }
    Arc::new(rustls::ClientConfig::builder_with_provider(provider()).with_safe_default_protocol_versions().unwrap().with_root_certificates(roots).with_no_client_auth())
}

/// The addresses given, with TLS trusting the fixture's authority.
pub fn connects(addresses: &[(&str, u16)]) -> Connects {
    Connects::new(addresses.iter().map(|(host, port)| Address { host: (*host).to_owned(), port: *port }).collect(), client_tls(true))
}

/// What a listener does with each socket it accepts.
pub enum Serves {
    /// Writes back every byte it reads.
    Echo,
    /// Reads and answers nothing: a TLS handshake against it never ends.
    Silent,
    /// A TLS handshake with the fixture's server certificate, then echo.
    Tls,
}

pub struct Listener {
    pub port: u16,
    accepted: Rc<Cell<usize>>,
    /// Sockets that sent a byte and have not ended, now and ever.
    talking: Rc<Cell<usize>>,
    ever_talked: Rc<Cell<usize>>,
    ended: mpsc::UnboundedReceiver<()>,
}

impl Listener {
    /// Must run inside a `LocalSet`.
    pub async fn open(ip: &str, serves: Serves) -> Self {
        let listener = TcpListener::bind((ip, 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (accepted, talking, ever_talked) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        let (end, ended) = mpsc::unbounded_channel();
        let acceptor = match serves {
            Serves::Tls => {
                let certificate = CertificateDer::from_pem_file(fixture("server.pem")).unwrap();
                let key = PrivateKeyDer::from_pem_file(fixture("server.key")).unwrap();
                let config = rustls::ServerConfig::builder_with_provider(provider())
                    .with_safe_default_protocol_versions()
                    .unwrap()
                    .with_no_client_auth()
                    .with_single_cert(vec![certificate], key)
                    .unwrap();
                Some(tokio_rustls::TlsAcceptor::from(Arc::new(config)))
            }
            Serves::Echo | Serves::Silent => None,
        };
        let echoes = !matches!(serves, Serves::Silent);
        let counts = (accepted.clone(), talking.clone(), ever_talked.clone());
        tokio::task::spawn_local(async move {
            loop {
                let Ok((socket, _)) = listener.accept().await else { return };
                counts.0.set(counts.0.get() + 1);
                let (end, counts, acceptor) = (end.clone(), (counts.1.clone(), counts.2.clone()), acceptor.clone());
                tokio::task::spawn_local(async move {
                    let talked = Talked { talking: counts.0, ever: counts.1, talked: Cell::new(false) };
                    match acceptor {
                        Some(acceptor) => {
                            if let Ok(tls) = acceptor.accept(socket).await {
                                serve(tls, echoes, &talked).await;
                            }
                        }
                        None => serve(socket, echoes, &talked).await,
                    }
                    drop(talked);
                    let _ = end.send(());
                });
            }
        });
        Self { port, accepted, talking, ever_talked, ended }
    }

    pub fn accepted(&self) -> usize {
        self.accepted.get()
    }

    /// Sockets that sent a byte and have not ended yet. An end is seen a
    /// moment after the peer closed, so a count taken while sockets come and go
    /// may include one already gone.
    pub fn talking_now(&self) -> usize {
        self.talking.get()
    }

    pub fn ever_talked(&self) -> usize {
        self.ever_talked.get()
    }

    /// Waits for `count` more accepted sockets to see the end of their stream.
    pub async fn ends(&mut self, count: usize, within: Duration) {
        let waiting = async {
            for _ in 0..count {
                self.ended.recv().await.unwrap();
            }
        };
        tokio::time::timeout(within, waiting).await.unwrap_or_else(|_| panic!("{count} sockets did not end within {within:?}"));
    }

    /// No accepted socket has ended yet.
    pub fn none_ended(&mut self) -> bool {
        self.ended.try_recv().is_err()
    }
}

struct Talked {
    talking: Rc<Cell<usize>>,
    ever: Rc<Cell<usize>>,
    talked: Cell<bool>,
}

impl Talked {
    fn heard(&self) {
        if !self.talked.replace(true) {
            self.talking.set(self.talking.get() + 1);
            self.ever.set(self.ever.get() + 1);
        }
    }
}

impl Drop for Talked {
    fn drop(&mut self) {
        if self.talked.get() {
            self.talking.set(self.talking.get() - 1);
        }
    }
}

async fn serve<S: AsyncRead + AsyncWrite + Unpin>(mut socket: S, echoes: bool, talked: &Talked) {
    let mut buffer = vec![0u8; 65_536];
    loop {
        match socket.read(&mut buffer).await {
            Ok(0) | Err(_) => return,
            Ok(n) => {
                talked.heard();
                if echoes && socket.write_all(&buffer[..n]).await.is_err() {
                    return;
                }
            }
        }
    }
}

/// A test's own time limit: nothing in it waits for ever.
pub fn on_listen_fires_runtime<F: Future>(future: F) -> F::Output {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let limited = async { tokio::time::timeout(Duration::from_secs(60), future).await.expect("the test passed its own time limit of 60 s") };
    tokio::task::LocalSet::new().block_on(&runtime, limited)
}
