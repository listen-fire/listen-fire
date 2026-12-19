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
    /// The `Retry-After` header as the vendor wrote it.
    pub retry_after: Option<String>,
}

/// Why a read did not come to an answer.
#[derive(Debug)]
pub enum Failure {
    /// The body is longer than the read was allowed to take: it declared a longer length, or went past it.
    OverTheBound { declared: Option<u64> },
    /// The whole read (connect, headers and body) did not end within the time it was given.
    TimedOut,
    /// No answer came: the connection could not be made, or ended before the answer's head arrived.
    Unreached(String),
    /// The connection ended before the whole body arrived.
    Cut { declared: Option<u64>, arrived: u64 },
    /// What answered was not HTTP.
    Garbled(String),
    /// The answer's status is not a 2xx (the status it ended with, after any sending again).
    Status(u16),
    /// The module's declared limits gave a try no place, so it was not sent: the text names the module
    /// and the credential entry it is counted under.
    NoPlace(String),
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
            Failure::Unreached(message) | Failure::Garbled(message) | Failure::NoPlace(message) | Failure::Other(message) => message,
            Failure::Cut { .. } => "the connection ended before the whole answer arrived".to_string(),
            Failure::Status(status) => format!("the answer's status is {status}"),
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
    /// The most bytes of answer to take: one past it is cut where it passes, frame by frame.
    pub bound: Option<u64>,
}

pub async fn post_noting_sent(Posting { base_url, headers, body, sent, bound }: Posting<'_>) -> Result<Answer, Failure> {
    send(hyper::Method::POST, base_url, headers, body, sent, bound).await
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

/// How a host's read of a vendor's link is sent again after a failure that may pass: the kit's own numbers
/// (`packages/module-kit/retry_fetch.ts`: four tries in all, a first wait of up to 500 ms that doubles up to 8 s
/// with full jitter, at most 20 s of waiting in all, a `Retry-After` of 1 to 120 s taken as asked).
#[derive(Clone, Copy, Debug)]
pub struct Retries {
    pub attempts: u32,
    pub first_wait: std::time::Duration,
    pub longest_wait: std::time::Duration,
    pub most_waiting: std::time::Duration,
}

impl Default for Retries {
    fn default() -> Retries {
        Retries { attempts: 4, first_wait: std::time::Duration::from_millis(500), longest_wait: std::time::Duration::from_secs(8), most_waiting: std::time::Duration::from_secs(20) }
    }
}

/// A status a vendor may stop answering with after a moment: a 429 or a 5xx other than 501.
fn passes(status: u16) -> bool {
    status == 429 || (500..600).contains(&status) && status != 501
}

/// A `Retry-After` of seconds, held to 1 to 120 s as the kit holds it. A date is not read: the wait is then the doubling one.
fn asked_wait(answer: &Answer) -> Option<std::time::Duration> {
    let seconds: f64 = answer.retry_after.as_deref()?.trim().parse().ok().filter(|s: &f64| s.is_finite() && *s >= 0.0)?;
    Some(std::time::Duration::from_secs_f64(seconds.clamp(1.0, 120.0)))
}

fn doubling_wait(retries: &Retries, failed: u32) -> std::time::Duration {
    let ceiling = retries.first_wait.saturating_mul(1 << (failed - 1).min(16)).min(retries.longest_wait);
    let fraction = crate::http_out::random_bytes(8).map_or(1.0, |bytes| u64::from_le_bytes(bytes.try_into().unwrap_or([0; 8])) as f64 / u64::MAX as f64);
    ceiling.mul_f64(fraction)
}

/// `get_bounded`, sent again after a 429, a 5xx (not 501) or a connection that was never made or ended before
/// the whole body arrived, all inside the one `limits.within` and the one `limits.bytes`: a try's bytes are
/// dropped with the try, and the host's own cuts (over the bound, past the time) are never sent again. A wait
/// that would reach the end of the time, or the most waiting, ends the retrying: the last answer or failure is
/// the result.
pub async fn get_retrying(url: &str, headers: &[(String, String)], limits: Limits, retries: Retries) -> Result<Answer, Failure> {
    get_retrying_asking(Retrying { url, headers, limits, retries }, &Unasked).await
}

/// One read `get_retrying` sends, and sends again.
pub struct Retrying<'a> {
    pub url: &'a str,
    pub headers: &'a [(String, String)],
    pub limits: Limits,
    pub retries: Retries,
}

/// What a read asks before each try is sent, and is told of each try's answer: for a read the host makes
/// for a module that counts its requests, a place at the module's limits.
pub trait EachTry {
    type Held;
    /// What the next try is sent under, waited for until `by` at most; a refusal ends the read unsent.
    fn before(&self, by: std::time::Instant) -> impl Future<Output = Result<Self::Held, Failure>>;
    /// The try's answer or failure, with what it was sent under.
    fn after(&self, held: Self::Held, result: &Result<Answer, Failure>);
}

/// A read that asks nothing before its tries.
pub struct Unasked;

impl EachTry for Unasked {
    type Held = ();
    async fn before(&self, _: std::time::Instant) -> Result<(), Failure> {
        Ok(())
    }
    fn after(&self, _: (), _: &Result<Answer, Failure>) {}
}

/// `get_retrying`, each try sent only once `each` lets it, the time it waits for that inside the one `limits.within`.
pub async fn get_retrying_asking(retrying: Retrying<'_>, each: &impl EachTry) -> Result<Answer, Failure> {
    let Retrying { url, headers, limits, retries } = retrying;
    let started = tokio::time::Instant::now();
    let mut waited = std::time::Duration::ZERO;
    let mut attempt = 1;
    loop {
        let held = each.before((started + limits.within).into_std()).await?;
        let remaining = limits.within.saturating_sub(started.elapsed());
        let result = get_bounded(url, headers, Limits { within: remaining, ..limits }).await;
        each.after(held, &result);
        let (wait, last) = match &result {
            Ok(answer) if passes(answer.status) => (asked_wait(answer).unwrap_or_else(|| doubling_wait(&retries, attempt)), result),
            Err(Failure::Unreached(_) | Failure::Cut { .. }) => (doubling_wait(&retries, attempt), result),
            _ => return result,
        };
        let left = limits.within.saturating_sub(started.elapsed());
        if attempt >= retries.attempts || wait >= left || waited + wait > retries.most_waiting {
            return last;
        }
        tokio::time::sleep(wait).await;
        waited += wait;
        attempt += 1;
    }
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
            let stream = tokio::net::TcpStream::connect((host.as_str(), *port)).await.map_err(|e| Failure::Unreached(e.to_string()))?;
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
    let stream = crate::http_out::tls_connector().connect(name, stream).await.map_err(|e| Failure::Unreached(e.to_string()))?;
    exchange(stream, request, sent, bound).await
}

#[cfg(not(feature = "tls"))]
async fn tls_exchange(host: &str, _stream: tokio::net::TcpStream, _request: Request<Full<Bytes>>, _sent: &mut bool, _bound: Option<u64>) -> Result<Answer, Failure> {
    Err(Failure::Other(format!("https://{host}: this listen-fire was built without the `tls` feature, so it reaches no module over HTTPS (install the full listen-fire)")))
}

#[cfg(unix)]
async fn unix_exchange(path: &Path, request: Request<Full<Bytes>>, sent: &mut bool, bound: Option<u64>) -> Result<Answer, Failure> {
    let stream = tokio::net::UnixStream::connect(path).await.map_err(|e| Failure::Unreached(format!("{}: {e}", path.display())))?;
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
    let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream)).await.map_err(|e| Failure::Unreached(e.to_string()))?;
    tokio::spawn(async move {
        let _ = connection.await;
    });
    *sent = true;
    let response = sender.send_request(request).await.map_err(|e| if e.is_parse() { Failure::Garbled(e.to_string()) } else { Failure::Unreached(e.to_string()) })?;
    let status = response.status().as_u16();
    let content_type = response.headers().get("content-type").and_then(|v| v.to_str().ok()).map(str::to_string);
    let retry_after = response.headers().get("retry-after").and_then(|v| v.to_str().ok()).map(str::to_string);
    let declared = response.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse::<u64>().ok());
    let mut incoming = response.into_body();
    let Some(bound) = bound else {
        let body = incoming.collect().await.map_err(|e| e.to_string())?.to_bytes();
        return Ok(Answer { status, body, content_type, retry_after });
    };
    if declared.is_some_and(|declared| declared > bound) {
        return Err(Failure::OverTheBound { declared });
    }
    // Frame by frame: a body that never ends is cut at the bound, and dropping it closes the connection.
    let mut held = Vec::new();
    while let Some(frame) = incoming.frame().await {
        let frame = frame.map_err(|_| Failure::Cut { declared, arrived: held.len() as u64 })?;
        let Ok(data) = frame.into_data() else { continue };
        if (held.len() + data.len()) as u64 > bound {
            return Err(Failure::OverTheBound { declared });
        }
        held.extend_from_slice(&data);
    }
    Ok(Answer { status, body: Bytes::from(held), content_type, retry_after })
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

    /// A module that answers a hundred bytes every twenty milliseconds with no end: the call timeout is long.
    #[test]
    fn a_slow_answer_is_cut_at_the_bound_not_held_whole() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        on_one_thread(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://127.0.0.1:{}/rpc", listener.local_addr().unwrap().port());
            let closed = std::rc::Rc::new(std::cell::Cell::new(false));
            let noted = closed.clone();
            tokio::task::spawn_local(async move {
                let (mut stream, _) = listener.accept().await.unwrap();
                let _ = stream.read(&mut [0u8; 4096]).await;
                if stream.write_all(b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n").await.is_err() {
                    return;
                }
                let hard_stop = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
                while tokio::time::Instant::now() < hard_stop {
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                    let chunk = format!("64\r\n{}\r\n", "x".repeat(100));
                    if stream.write_all(chunk.as_bytes()).await.is_err() {
                        noted.set(true);
                        return;
                    }
                }
            });
            let started = tokio::time::Instant::now();
            let mut sent = false;
            let cut = post_noting_sent(Posting { base_url: &url, headers: &[], body: Vec::new(), sent: &mut sent, bound: Some(1000) }).await;
            assert!(matches!(cut, Err(Failure::OverTheBound { .. })), "{cut:?}");
            assert!(started.elapsed() < std::time::Duration::from_secs(3), "{:?}", started.elapsed());
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            assert!(closed.get(), "the connection was dropped at the bound");
        });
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

    /// A fake vendor on loopback that answers connection after connection from `script`, one entry per
    /// connection (the last again for every later one), and counts the requests it was asked. An entry that
    /// is `None` closes the connection with no answer; `Some((text, then_close))` writes `text`.
    async fn scripted(script: Vec<Option<&'static str>>) -> (String, std::rc::Rc<std::cell::Cell<usize>>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://127.0.0.1:{}/file", listener.local_addr().unwrap().port());
        let asked = std::rc::Rc::new(std::cell::Cell::new(0usize));
        let counted = asked.clone();
        tokio::task::spawn_local(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else { return };
                let at = counted.get().min(script.len() - 1);
                counted.set(counted.get() + 1);
                let _ = stream.read(&mut [0u8; 4096]).await;
                if let Some(text) = script[at] {
                    let _ = stream.write_all(text.as_bytes()).await;
                }
                let _ = stream.shutdown().await;
            }
        });
        (url, asked)
    }

    const OK: &str = "HTTP/1.1 200 OK\r\ncontent-length: 10\r\nconnection: close\r\n\r\n0123456789";
    const STATUS_500: &str = "HTTP/1.1 500 Nope\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
    const STATUS_404: &str = "HTTP/1.1 404 Gone\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";

    fn quickly() -> Retries {
        Retries { attempts: 4, first_wait: std::time::Duration::from_millis(5), longest_wait: std::time::Duration::from_millis(20), most_waiting: std::time::Duration::from_secs(5) }
    }

    fn within(millis: u64) -> Limits {
        Limits { bytes: 1 << 20, within: std::time::Duration::from_millis(millis) }
    }

    async fn requests_for(script: Vec<Option<&'static str>>, limits: Limits) -> (Result<Answer, Failure>, usize) {
        let (url, asked) = scripted(script).await;
        let read = get_retrying(&url, &[], limits, quickly()).await;
        (read, asked.get())
    }

    #[test]
    fn a_read_is_sent_again_after_a_429_a_500_a_503_a_lost_connection_or_a_body_cut_short() {
        on_one_thread(async {
            let cut = "HTTP/1.1 200 OK\r\ncontent-length: 10\r\nconnection: close\r\n\r\n012";
            let too_many = "HTTP/1.1 429 Slow\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
            let unavailable = "HTTP/1.1 503 Wait\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
            for (what, script, asked) in [
                ("a 429", vec![Some(too_many), Some(OK)], 2),
                ("a 500 twice", vec![Some(STATUS_500), Some(STATUS_500), Some(OK)], 3),
                ("a 503", vec![Some(unavailable), Some(OK)], 2),
                ("a connection that answers nothing", vec![None, Some(OK)], 2),
                ("a body cut short", vec![Some(cut), Some(OK)], 2),
            ] {
                let (read, seen) = requests_for(script, within(5000)).await;
                let answer = read.unwrap_or_else(|failure| panic!("{what}: {failure:?}"));
                assert_eq!((answer.status, &answer.body[..], seen), (200, &b"0123456789"[..], asked), "{what}");
            }
        });
    }

    #[test]
    fn a_read_is_not_sent_again_after_a_404_a_403_a_501_a_declared_length_over_the_bound_or_an_answer_that_is_not_http() {
        on_one_thread(async {
            let forbidden = "HTTP/1.1 403 No\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
            let not_implemented = "HTTP/1.1 501 No\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
            for (what, status, script) in [("a 404", 404, STATUS_404), ("a 403", 403, forbidden), ("a 501", 501, not_implemented)] {
                let (read, seen) = requests_for(vec![Some(script), Some(OK)], within(5000)).await;
                assert_eq!((read.unwrap().status, seen), (status, 1), "{what}");
            }
            let big = "HTTP/1.1 200 OK\r\ncontent-length: 5000000\r\nconnection: close\r\n\r\n";
            let (read, seen) = requests_for(vec![Some(big), Some(OK)], within(5000)).await;
            assert!(matches!(read, Err(Failure::OverTheBound { declared: Some(5_000_000) })) && seen == 1, "{read:?} {seen}");
            let garbled = "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx";
            let (read, seen) = requests_for(vec![Some(garbled), Some(OK)], within(5000)).await;
            assert!(matches!(read, Err(Failure::Garbled(_))) && seen == 1, "{read:?} {seen}");
        });
    }

    #[test]
    fn a_vendor_that_answers_500_for_ever_ends_at_the_tries_or_at_the_time_whichever_comes_first() {
        on_one_thread(async {
            let (read, seen) = requests_for(vec![Some(STATUS_500)], within(5000)).await;
            assert_eq!((read.unwrap().status, seen), (500, 4), "four tries in all");
            let started = std::time::Instant::now();
            let (url, asked) = scripted(vec![Some(STATUS_500)]).await;
            let slow = Retries { attempts: 1000, first_wait: std::time::Duration::from_millis(40), longest_wait: std::time::Duration::from_millis(40), most_waiting: std::time::Duration::from_secs(60) };
            let read = get_retrying(&url, &[], within(300), slow).await;
            // On a busy machine the last try itself can be the one the time ends.
            assert!(matches!(read, Ok(Answer { status: 500, .. }) | Err(Failure::TimedOut)), "{read:?}");
            assert!(started.elapsed() < std::time::Duration::from_millis(1500), "the read took {:?}", started.elapsed());
            assert!(asked.get() >= 2, "{} requests", asked.get());
        });
    }

    #[test]
    fn a_retry_after_is_waited_and_one_past_the_time_is_not() {
        on_one_thread(async {
            let asks_a_second = "HTTP/1.1 429 Slow\r\nretry-after: 1\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
            let started = std::time::Instant::now();
            let (read, seen) = requests_for(vec![Some(asks_a_second), Some(OK)], within(5000)).await;
            assert_eq!((read.unwrap().status, seen), (200, 2));
            assert!(started.elapsed() >= std::time::Duration::from_millis(1000), "the read did not wait as asked: {:?}", started.elapsed());
            let asks_a_minute = "HTTP/1.1 429 Slow\r\nretry-after: 60\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
            let started = std::time::Instant::now();
            let (read, seen) = requests_for(vec![Some(asks_a_minute), Some(OK)], within(1000)).await;
            assert_eq!((read.unwrap().status, seen), (429, 1), "the wait would pass the time, so the read ends with the 429");
            assert!(started.elapsed() < std::time::Duration::from_millis(900), "{:?}", started.elapsed());
        });
    }
}
