//! The one transport every module kind is reached over (adapter protocol 2's
//! HTTP, docs/contracts/adapter-protocol.md#transport): a Unix socket for a
//! module on this box, plain HTTP over TCP where there is none (loopback),
//! and HTTPS for a remote module. A module's address is written as its base
//! URL: `unix:<socket path>`, `http://host:port/path` or `https://…`. A URL
//! below a socket (a file a module serves) is `http+unix://<socket path,
//! percent-encoded>/<path>`.
//!
//! A started module says where it listens on one line of its stdout:
//! `listening unix:<socket path>` or `listening <port>` (loopback TCP).

use std::path::{Path, PathBuf};

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;

/// Where a module is, read off its base URL.
#[derive(Debug, Clone, PartialEq)]
pub enum Address {
    Unix { socket: PathBuf, path: String },
    Tcp { tls: bool, host: String, port: u16, path: String },
}

impl Address {
    pub fn parse(base_url: &str) -> Result<Address, String> {
        if let Some(socket) = base_url.strip_prefix("unix:") {
            if socket.is_empty() {
                return Err(format!("{base_url}: a unix: address names its socket's path"));
            }
            return Ok(Address::Unix { socket: PathBuf::from(socket), path: "/".into() });
        }
        if let Some(rest) = base_url.strip_prefix("http+unix://") {
            let (socket, path) = rest.find('/').map(|at| (&rest[..at], &rest[at..])).unwrap_or((rest, "/"));
            let socket = crate::http::decode_component(socket).filter(|s| !s.is_empty()).ok_or_else(|| format!("{base_url}: no socket path"))?;
            return Ok(Address::Unix { socket: PathBuf::from(socket), path: path.to_string() });
        }
        let (tls, rest) = match (base_url.strip_prefix("http://"), base_url.strip_prefix("https://")) {
            (Some(rest), _) => (false, rest),
            (_, Some(rest)) => (true, rest),
            _ => return Err(format!("{base_url}: a module is reached at unix:<socket>, http:// or https://")),
        };
        let (authority, path) = match rest.find('/') {
            Some(at) => (&rest[..at], &rest[at..]),
            None => (rest, "/"),
        };
        let default_port = if tls { 443 } else { 80 };
        let (host, port) = match authority.strip_prefix('[') {
            Some(bracketed) => {
                let (host, after) = bracketed.split_once(']').ok_or_else(|| format!("{base_url}: an IPv6 host closes its bracket"))?;
                (host, after.strip_prefix(':'))
            }
            None => match authority.rsplit_once(':') {
                Some((host, port)) => (host, Some(port)),
                None => (authority, None),
            },
        };
        let port = match port {
            Some(port) => port.parse::<u16>().map_err(|_| format!("{base_url}: not a port: {port}"))?,
            None => default_port,
        };
        let host = host.to_string();
        if host.is_empty() {
            return Err(format!("{base_url}: no host"));
        }
        Ok(Address::Tcp { tls, host, port, path: path.to_string() })
    }

    /// The `host` header a request to it carries.
    fn authority(&self) -> String {
        match self {
            Address::Unix { .. } => "localhost".into(),
            Address::Tcp { host, port, .. } if host.contains(':') => format!("[{host}]:{port}"),
            Address::Tcp { host, port, .. } => format!("{host}:{port}"),
        }
    }

    fn path(&self) -> &str {
        match self {
            Address::Unix { path, .. } => path,
            Address::Tcp { path, .. } => path,
        }
    }

    /// On this box: a socket, or a loopback address (where a credential may go
    /// in the clear).
    pub fn is_local(&self) -> bool {
        match self {
            Address::Unix { .. } => true,
            Address::Tcp { tls: true, .. } => false,
            Address::Tcp { host, .. } => {
                host == "localhost" || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
            }
        }
    }
}

/// An HTTP answer, whatever its status.
#[derive(Debug)]
pub struct Answer {
    pub status: u16,
    pub body: Bytes,
    pub content_type: Option<String>,
}

/// Why a read did not come to an answer.
#[derive(Debug)]
pub enum Failure {
    /// The body is longer than the read was allowed to take: it declared a longer length, or went past it.
    OverTheBound { declared: Option<u64> },
    /// The whole read (connect, headers and body) did not end within the time it was given.
    TimedOut,
    Other(String),
}

impl From<String> for Failure {
    fn from(message: String) -> Failure {
        Failure::Other(message)
    }
}

impl From<Failure> for String {
    fn from(failure: Failure) -> String {
        match failure {
            Failure::OverTheBound { .. } => "the answer is longer than the read may take".to_string(),
            Failure::TimedOut => "the answer did not end in the time the read may take".to_string(),
            Failure::Other(message) => message,
        }
    }
}

/// POST `body` to the module at `base_url` with `headers`.
pub async fn post(base_url: &str, headers: &[(String, String)], body: Vec<u8>) -> Result<Answer, String> {
    Ok(send(hyper::Method::POST, base_url, headers, body, &mut false, None).await?)
}

/// A POST whose caller learns whether the request was sent: `sent` is set once the connection is made and
/// the request is handed to it, so a caller that gives up waiting knows if the module may have got it.
pub struct Posting<'a> {
    pub base_url: &'a str,
    pub headers: &'a [(String, String)],
    pub body: Vec<u8>,
    pub sent: &'a mut bool,
}

pub async fn post_noting_sent(Posting { base_url, headers, body, sent }: Posting<'_>) -> Result<Answer, String> {
    Ok(send(hyper::Method::POST, base_url, headers, body, sent, None).await?)
}

/// GET `url` with `headers`.
pub async fn get(url: &str, headers: &[(String, String)]) -> Result<Answer, String> {
    Ok(send(hyper::Method::GET, url, headers, Vec::new(), &mut false, None).await?)
}

/// What one bounded read may take: at most `bytes` of body, ended within `within` from the start.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub bytes: u64,
    pub within: std::time::Duration,
}

/// GET `url`, reading at most `limits.bytes` of the body: a declared length over it is refused before the body
/// is read, and a body that goes past it is cut there and the connection dropped. The whole read, connecting
/// included, is dropped (and its connection with it) when it has not ended within `limits.within`.
pub async fn get_bounded(url: &str, headers: &[(String, String)], limits: Limits) -> Result<Answer, Failure> {
    let mut sent = false;
    let read = send(hyper::Method::GET, url, headers, Vec::new(), &mut sent, Some(limits.bytes));
    tokio::time::timeout(limits.within, read).await.unwrap_or(Err(Failure::TimedOut))
}

async fn send(method: hyper::Method, base_url: &str, headers: &[(String, String)], body: Vec<u8>, sent: &mut bool, bound: Option<u64>) -> Result<Answer, Failure> {
    let address = Address::parse(base_url)?;
    let mut request = Request::builder().method(method).uri(address.path()).header("host", address.authority());
    for (name, value) in headers {
        request = request.header(name.as_str(), value.as_str());
    }
    let request = request.body(Full::new(Bytes::from(body))).map_err(|e| e.to_string())?;
    match &address {
        Address::Unix { socket, .. } => unix_exchange(socket, request, sent, bound).await,
        Address::Tcp { tls, host, port, .. } => {
            let stream = tokio::net::TcpStream::connect((host.as_str(), *port)).await.map_err(|e| e.to_string())?;
            if *tls {
                tls_exchange(host, stream, request, sent, bound).await
            } else {
                exchange(stream, request, sent, bound).await
            }
        }
    }
}

#[cfg(feature = "tls")]
async fn tls_exchange(host: &str, stream: tokio::net::TcpStream, request: Request<Full<Bytes>>, sent: &mut bool, bound: Option<u64>) -> Result<Answer, Failure> {
    let name = rustls::pki_types::ServerName::try_from(host.to_string()).map_err(|e| e.to_string())?;
    let stream = crate::http_out::tls_connector().connect(name, stream).await.map_err(|e| e.to_string())?;
    exchange(stream, request, sent, bound).await
}

#[cfg(not(feature = "tls"))]
async fn tls_exchange(host: &str, _stream: tokio::net::TcpStream, _request: Request<Full<Bytes>>, _sent: &mut bool, _bound: Option<u64>) -> Result<Answer, Failure> {
    Err(Failure::Other(format!("https://{host}: this listen-fire was built without the `tls` feature, so it reaches no module over HTTPS (install the full listen-fire)")))
}

#[cfg(unix)]
async fn unix_exchange(path: &Path, request: Request<Full<Bytes>>, sent: &mut bool, bound: Option<u64>) -> Result<Answer, Failure> {
    let stream = tokio::net::UnixStream::connect(path).await.map_err(|e| format!("{}: {e}", path.display()))?;
    exchange(stream, request, sent, bound).await
}

#[cfg(not(unix))]
async fn unix_exchange(path: &Path, _request: Request<Full<Bytes>>, _sent: &mut bool, _bound: Option<u64>) -> Result<Answer, Failure> {
    Err(Failure::Other(format!("unix:{}: this system has no Unix sockets; reach the module over loopback TCP", path.display())))
}

async fn exchange<S>(stream: S, request: Request<Full<Bytes>>, sent: &mut bool, bound: Option<u64>) -> Result<Answer, Failure>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream)).await.map_err(|e| e.to_string())?;
    tokio::spawn(async move {
        let _ = connection.await;
    });
    *sent = true;
    let response = sender.send_request(request).await.map_err(|e| e.to_string())?;
    let status = response.status().as_u16();
    let content_type = response.headers().get("content-type").and_then(|v| v.to_str().ok()).map(str::to_string);
    let declared = response.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse::<u64>().ok());
    let mut incoming = response.into_body();
    let Some(bound) = bound else {
        let body = incoming.collect().await.map_err(|e| e.to_string())?.to_bytes();
        return Ok(Answer { status, body, content_type });
    };
    if declared.is_some_and(|declared| declared > bound) {
        return Err(Failure::OverTheBound { declared });
    }
    // Frame by frame: a body that never ends is cut at the bound, and dropping it closes the connection.
    let mut held = Vec::new();
    while let Some(frame) = incoming.frame().await {
        let Ok(data) = frame.map_err(|e| e.to_string())?.into_data() else { continue };
        if (held.len() + data.len()) as u64 > bound {
            return Err(Failure::OverTheBound { declared });
        }
        held.extend_from_slice(&data);
    }
    Ok(Answer { status, body: Bytes::from(held), content_type })
}

// ── Where a started module listens ──────────────────────────────────────────

/// The base URL a `listening …` line names: `listening unix:<path>` or
/// `listening <port>` (loopback TCP).
pub fn listening_address(line: &str) -> Option<String> {
    let rest = line.strip_prefix("listening ")?;
    if let Some(path) = rest.strip_prefix("unix:") {
        let path = path.trim();
        return (!path.is_empty()).then(|| format!("unix:{path}"));
    }
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    let port: u16 = digits.parse().ok()?;
    Some(format!("http://127.0.0.1:{port}/"))
}

/// A fresh socket path for a module this host starts: short, since a socket
/// path is limited to about 100 bytes, in the system's temporary folder.
/// None where the system has no Unix sockets (the module listens on loopback
/// TCP instead).
pub fn fresh_socket_path() -> Option<PathBuf> {
    if !cfg!(unix) {
        return None;
    }
    let bytes = crate::http_out::random_bytes(6).ok()?;
    let path = std::env::temp_dir().join(format!("lf-{}.sock", crate::http_out::hex(&bytes)));
    (path.as_os_str().len() < 100).then_some(path)
}

/// The environment a started module is told where to listen by: the module
/// kit's `serve-module` (and any module that follows it) binds `MODULE_SOCKET`
/// when it is set, else loopback TCP on `PORT` (0 picks one).
pub fn listen_env(socket: Option<&Path>) -> Vec<(String, String)> {
    let mut env = vec![("PORT".to_string(), "0".to_string())];
    if let Some(socket) = socket {
        env.push(("MODULE_SOCKET".to_string(), socket.display().to_string()));
    }
    env
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_a_socket_a_loopback_port_or_a_remote_url() {
        assert_eq!(Address::parse("unix:/tmp/lf-1.sock"), Ok(Address::Unix { socket: "/tmp/lf-1.sock".into(), path: "/".into() }));
        assert_eq!(Address::parse("http+unix://%2Ftmp%2Flf-1.sock/files/a"), Ok(Address::Unix { socket: "/tmp/lf-1.sock".into(), path: "/files/a".into() }));
        assert_eq!(
            Address::parse("http://127.0.0.1:5557/"),
            Ok(Address::Tcp { tls: false, host: "127.0.0.1".into(), port: 5557, path: "/".into() })
        );
        assert_eq!(
            Address::parse("https://store-abc.a.run.app/rpc"),
            Ok(Address::Tcp { tls: true, host: "store-abc.a.run.app".into(), port: 443, path: "/rpc".into() })
        );
        assert_eq!(Address::parse("http://[::1]:80/"), Ok(Address::Tcp { tls: false, host: "::1".into(), port: 80, path: "/".into() }));
        assert!(Address::parse("ftp://x/").is_err());
        assert!(Address::parse("unix:").is_err());
        assert!(Address::parse("unix:/s").unwrap().is_local());
        assert!(Address::parse("http://localhost:1/").unwrap().is_local());
        assert!(!Address::parse("http://10.0.0.2:1/").unwrap().is_local());
        assert!(!Address::parse("https://localhost/").unwrap().is_local());
    }

    #[test]
    fn a_listening_line_names_a_socket_or_a_port() {
        assert_eq!(listening_address("listening unix:/tmp/lf-a.sock").as_deref(), Some("unix:/tmp/lf-a.sock"));
        assert_eq!(listening_address("listening 5123").as_deref(), Some("http://127.0.0.1:5123/"));
        assert_eq!(listening_address("listening 5123 (acme)").as_deref(), Some("http://127.0.0.1:5123/"));
        assert_eq!(listening_address("ready"), None);
    }

    /// A fake vendor on loopback: it answers every request with `head`, then writes `piece` over and over until
    /// the connection breaks or `hard_limit` bytes are out (the test's own stop, for a host that never stops reading).
    async fn vendor(head: &'static str, piece: Vec<u8>, hard_limit: usize) -> (String, std::rc::Rc<std::cell::Cell<usize>>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://127.0.0.1:{}/file", listener.local_addr().unwrap().port());
        let sent = std::rc::Rc::new(std::cell::Cell::new(0usize));
        let counted = sent.clone();
        tokio::task::spawn_local(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let _ = stream.read(&mut [0u8; 4096]).await;
            if stream.write_all(head.as_bytes()).await.is_err() {
                return;
            }
            while !piece.is_empty() && counted.get() < hard_limit {
                if stream.write_all(&piece).await.is_err() {
                    break;
                }
                counted.set(counted.get() + piece.len());
            }
        });
        (url, sent)
    }

    fn limits(bytes: u64) -> Limits {
        Limits { bytes, within: std::time::Duration::from_secs(30) }
    }

    /// A vendor that sends `head` and then holds the connection: one byte every `drip` (none: silence), until the
    /// host closes it or the test's own hard limit of five seconds passes. The flag says the host closed it.
    async fn holding_vendor(head: &'static str, drip: Option<std::time::Duration>) -> (String, std::rc::Rc<std::cell::Cell<bool>>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://127.0.0.1:{}/file", listener.local_addr().unwrap().port());
        let closed = std::rc::Rc::new(std::cell::Cell::new(false));
        let noted = closed.clone();
        tokio::task::spawn_local(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let _ = stream.read(&mut [0u8; 4096]).await;
            if stream.write_all(head.as_bytes()).await.is_err() {
                return;
            }
            let hard_stop = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
            while tokio::time::Instant::now() < hard_stop {
                if let Some(drip) = drip {
                    tokio::time::sleep(drip).await;
                    if stream.write_all(b"x").await.is_err() {
                        noted.set(true);
                        return;
                    }
                } else {
                    let mut buffer = [0u8; 16];
                    if let Ok(Ok(0) | Err(_)) = tokio::time::timeout(std::time::Duration::from_millis(50), stream.read(&mut buffer)).await {
                        noted.set(true);
                        return;
                    }
                }
            }
        });
        (url, closed)
    }

    fn on_one_thread<F: std::future::Future>(future: F) -> F::Output {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, future)
    }

    #[test]
    fn a_bounded_read_refuses_a_declared_length_over_the_bound_before_reading_any_body() {
        on_one_thread(async {
            let (url, sent) = vendor("HTTP/1.1 200 OK\r\ncontent-length: 5000000000\r\n\r\n", vec![b'x'; 65536], 256 << 20).await;
            let refused = get_bounded(&url, &[], limits(1000)).await;
            assert!(matches!(refused, Err(Failure::OverTheBound { declared: Some(5_000_000_000) })), "{refused:?}");
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            assert!(sent.get() < (128 << 20), "the host went on reading a body it had refused: {} bytes went out", sent.get());
        });
    }

    #[test]
    fn a_bounded_read_of_a_body_that_never_ends_is_cut_at_the_bound_and_the_connection_dropped() {
        on_one_thread(async {
            let hard_limit = 128 << 20;
            // Chunked, so no length is declared: each piece carries its own size line.
            let mut piece = b"10000\r\n".to_vec();
            piece.extend(vec![b'x'; 65536]);
            piece.extend(b"\r\n");
            let (url, sent) = vendor("HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n", piece, hard_limit).await;
            let cut = get_bounded(&url, &[], limits(1 << 20)).await;
            assert!(matches!(cut, Err(Failure::OverTheBound { declared: None })), "{cut:?}");
            // Time for the fake to notice the closed connection: a host that went on reading would have drained it to its hard limit.
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            assert!(sent.get() < hard_limit / 2, "the host went on reading: {} of {hard_limit} bytes went out", sent.get());
        });
    }

    #[test]
    fn a_bounded_read_under_the_bound_returns_the_whole_body() {
        on_one_thread(async {
            let (url, _) = vendor("HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nhi", Vec::new(), 0).await;
            let answer = get_bounded(&url, &[], limits(2)).await.unwrap();
            assert_eq!(&answer.body[..], b"hi");
        });
    }

    #[test]
    fn a_bounded_read_of_a_vendor_that_sends_headers_and_goes_silent_ends_at_its_time_and_drops_the_connection() {
        on_one_thread(async {
            let (url, closed) = holding_vendor("HTTP/1.1 200 OK\r\ncontent-length: 104857600\r\n\r\n", None).await;
            let started = std::time::Instant::now();
            let read = get_bounded(&url, &[], Limits { bytes: 1 << 30, within: std::time::Duration::from_millis(300) }).await;
            assert!(matches!(read, Err(Failure::TimedOut)), "{read:?}");
            assert!(started.elapsed() < std::time::Duration::from_secs(3), "the read took {:?}", started.elapsed());
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            assert!(closed.get(), "the connection stayed open after the read gave up");
        });
    }

    #[test]
    fn a_bounded_read_of_a_vendor_that_drips_a_byte_at_a_time_ends_at_its_time() {
        on_one_thread(async {
            let (url, closed) = holding_vendor("HTTP/1.1 200 OK\r\ncontent-length: 104857600\r\n\r\n", Some(std::time::Duration::from_millis(20))).await;
            let started = std::time::Instant::now();
            let read = get_bounded(&url, &[], Limits { bytes: 1 << 30, within: std::time::Duration::from_millis(300) }).await;
            assert!(matches!(read, Err(Failure::TimedOut)), "{read:?}");
            assert!(started.elapsed() < std::time::Duration::from_secs(3), "the read took {:?}", started.elapsed());
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            assert!(closed.get(), "the connection stayed open after the read gave up");
        });
    }
}
