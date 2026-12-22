//! The recording proxy between a module and the fake of its vendor: it records
//! every message and can break the vendor's answers, one way at a time.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::time::{Duration, Instant};

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper::{Request, Response};
use hyper_util::rt::TokioIo;
use tokio::net::TcpListener;
use tokio::task::AbortHandle;

use super::facts::{kind_by_body, BodyMatch, RequestKind, RequestPattern, SlowDownAnswer};
use crate::http_out::{send, send_as_host, Outgoing};

pub struct Upstream {
    pub origin: String,
    /// A path prefix removed before forwarding (live mode).
    pub strip: String,
    /// Forward the `Host` the module asked for. Right for a fake, whose absolute links must lead back through this proxy; wrong for a vendor over TLS, which needs its own.
    pub forward_host: bool,
}

pub struct Classify {
    /// POSTs and the like that only read.
    pub only_reads: Vec<RequestPattern>,
    /// OAuth paths: never troubled.
    pub exempt: Vec<String>,
    /// `lf.kit.kindByBody`: asked first; a request none of them takes is told by its method and path.
    pub by_body: Vec<BodyMatch>,
}

impl Classify {
    pub fn kind(&self, method: &str, path: &str, body: &[u8]) -> RequestKind {
        if let Some(kind) = kind_by_body(&self.by_body, body) {
            return kind;
        }
        if matches!(method, "GET" | "HEAD") || self.only_reads.iter().any(|pattern| pattern.matches(method, path)) { RequestKind::Read } else { RequestKind::Write }
    }
}

#[derive(Clone, Copy)]
pub enum Side {
    Reads,
    Writes,
}

#[derive(Clone)]
pub enum Trouble {
    SlowDown(SlowDownAnswer),
    ServerError(Side),
    LostAnswer(Side),
    FailsEveryTime(Side),
    /// Every request of the side is closed before it is forwarded: the vendor never sees it, and the client gets no answer.
    NeverArrives(Side),
    NotSignedIn,
}

impl Trouble {
    /// What a vendor that declares no slow down answer is taken to send.
    pub fn default_slow_down() -> Trouble {
        Trouble::SlowDown(SlowDownAnswer { status: 429, headers: vec![("Retry-After".into(), SECONDS_SLOT.into())], body: r#"{"error":"slow down"}"#.into(), wait_seconds: None })
    }
}

/// What the proxy passed on in a run, as the message checks read it.
pub struct Traffic<'a> {
    pub exchanges: Vec<&'a Exchange>,
    /// What the fake printed after its address; it is taken off each request's path first.
    pub fake_path: &'a str,
    /// The sign in paths, which go to the vendor's sign in server and are never checked.
    pub sign_in: &'a [String],
}

pub struct Exchange {
    pub method: String,
    pub path: String,
    pub query: String,
    /// What the module sent, the call's label taken off.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub write: bool,
    /// The module call the request was made for, when the process that sent it said so.
    pub call: Option<Call>,
    pub sent_at: Instant,
    pub answer: Answered,
}

/// One module call within a `listen-fire run`, as `KIT_CALL_HEADER` names it: `17 createRecord`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Call {
    pub number: u64,
    pub method: String,
}

impl Call {
    fn parse(label: &str) -> Option<Call> {
        let (number, method) = label.trim().split_once(' ')?;
        Some(Call { number: number.parse().ok()?, method: method.trim().to_string() }).filter(|call| !call.method.is_empty())
    }
}

/// The request's headers without the call's label, and the call it names. The label is the kit's own: no check
/// reads it as the module's header, no recording keeps it, and no vendor is sent it.
fn call_taken_off(headers: Vec<(String, String)>) -> (Vec<(String, String)>, Option<Call>) {
    let (labels, headers): (Vec<_>, Vec<_>) = headers.into_iter().partition(|(name, _)| name.eq_ignore_ascii_case(crate::protocol::KIT_CALL_HEADER));
    (headers, labels.first().and_then(|(_, label)| Call::parse(label)))
}

pub enum Answered {
    Passed { status: u16, headers: Vec<(String, String)>, body: Vec<u8>, at: Instant },
    Troubled { status: u16, asked_wait: Option<Duration>, at: Instant },
    /// Reached the fake; its answer was not passed back.
    Dropped { upstream_status: u16, at: Instant },
    /// Never reached the fake: the proxy closed the connection before forwarding it.
    NeverSent { at: Instant },
    Unreachable { why: String },
    /// Its body was longer than the proxy keeps: the proxy answered 413 itself, and the vendor never saw it.
    TooLong,
}

const SECONDS_SLOT: &str = "{seconds}";

struct State {
    upstream: Upstream,
    classify: Classify,
    trouble: Option<Trouble>,
    /// Method and path of every request already troubled once since `trouble(..)` was last called.
    hit: HashSet<(String, String)>,
    /// Slow down with a `{seconds}` slot: whether the first read, and the first write, were slowed since `trouble(..)` was last called.
    slowed_read: bool,
    slowed_write: bool,
    fixed_wait_sent: bool,
    /// The side of the program running: a slow down with a fixed wait slows its first request of that side.
    program: Side,
    refused_as_not_signed_in: bool,
    /// Live mode: a write is answered by the proxy itself and never passed on.
    reads_only: bool,
    /// `METHOD path` of each write refused under `reads_only`; the query and the headers, which can hold the person's token, are not kept.
    refused: Vec<String>,
    exchanges: Vec<Exchange>,
}

pub struct Proxy {
    pub url: String,
    state: Rc<RefCell<State>>,
    accepting: AbortHandle,
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.accepting.abort();
    }
}

impl Proxy {
    /// Listens on 127.0.0.1 on a free port; must run inside a `LocalSet`.
    pub async fn start(upstream: Upstream, classify: Classify) -> Result<Proxy, String> {
        let listener = TcpListener::bind("127.0.0.1:0").await.map_err(|e| format!("the proxy could not listen: {e}"))?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let state = Rc::new(RefCell::new(State {
            upstream,
            classify,
            trouble: None,
            hit: HashSet::new(),
            slowed_read: false,
            slowed_write: false,
            fixed_wait_sent: false,
            program: Side::Reads,
            refused_as_not_signed_in: false,
            reads_only: false,
            refused: Vec::new(),
            exchanges: Vec::new(),
        }));
        let serving = state.clone();
        let accepting = tokio::task::spawn_local(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    // An error that keeps coming (out of file handles) must not spin a core.
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    continue;
                };
                let state = serving.clone();
                tokio::task::spawn_local(async move {
                    let service = service_fn(move |request| handle(state.clone(), request));
                    let _ = hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(stream), service).await;
                });
            }
        })
        .abort_handle();
        Ok(Proxy { url: format!("http://127.0.0.1:{port}"), state, accepting })
    }

    pub fn retarget(&self, upstream: Upstream) {
        self.state.borrow_mut().upstream = upstream;
    }

    /// Also forgets which requests it has hit, so each program's run starts fresh. The program is taken to read.
    pub fn trouble(&self, trouble: Option<Trouble>) {
        self.trouble_program(trouble, Side::Reads);
    }

    /// `trouble`, for a program that reads (`Side::Reads`) or writes (`Side::Writes`).
    pub fn trouble_program(&self, trouble: Option<Trouble>, program: Side) {
        let mut state = self.state.borrow_mut();
        state.program = program;
        state.trouble = trouble;
        state.hit.clear();
        state.slowed_read = false;
        state.slowed_write = false;
        state.fixed_wait_sent = false;
        state.refused_as_not_signed_in = false;
    }

    /// While on, a write is answered 403 by the proxy and never reaches the upstream.
    pub fn reads_only(&self, on: bool) {
        self.state.borrow_mut().reads_only = on;
    }

    /// The writes refused so far, as `METHOD path`.
    pub fn refused(&self) -> Vec<String> {
        self.state.borrow().refused.clone()
    }

    pub fn take(&self) -> Vec<Exchange> {
        std::mem::take(&mut self.state.borrow_mut().exchanges)
    }
}

enum Verdict {
    Pass,
    Refuse { status: u16, headers: Vec<(String, String)>, body: String, asked_wait: Option<Duration> },
    LoseAnswer,
    Close,
}

fn mentions_seconds(answer: &SlowDownAnswer) -> bool {
    answer.body.contains(SECONDS_SLOT) || answer.headers.iter().any(|(_, value)| value.contains(SECONDS_SLOT))
}

fn server_error() -> Verdict {
    Verdict::Refuse { status: 500, headers: Vec::new(), body: r#"{"error":"server error"}"#.into(), asked_wait: None }
}

fn verdict(state: &mut State, method: &str, path: &str, kind: RequestKind) -> Verdict {
    let Some(trouble) = state.trouble.clone() else { return Verdict::Pass };
    // A request declared neither read nor write, such as a handshake, is passed on as a sign in is: no pass troubles it.
    if super::paths::is_sign_in(path, &state.classify.exempt) || kind == RequestKind::Neither {
        return Verdict::Pass;
    }
    let write = kind == RequestKind::Write;
    let on_side = |side: &Side| match side {
        Side::Reads => !write,
        Side::Writes => write,
    };
    let first_attempt = |state: &mut State| state.hit.insert((method.to_ascii_uppercase(), path.to_string()));
    match trouble {
        Trouble::SlowDown(declared) => {
            // Each slowed request costs the run at least the wait the retry helper keeps, so a program is slowed once a side; a declared wait, which may be long, once in all,
            // on the program's own side: a write program's first request is often the read of the account's types, and its write would never be slowed.
            let fixed_wait = declared.wait_seconds.is_some() && !mentions_seconds(&declared);
            if fixed_wait && !on_side(&state.program) {
                return Verdict::Pass;
            }
            let already = match (fixed_wait, write) {
                (true, _) => &mut state.fixed_wait_sent,
                (false, false) => &mut state.slowed_read,
                (false, true) => &mut state.slowed_write,
            };
            if std::mem::replace(already, true) {
                return Verdict::Pass;
            }
            let seconds = 1;
            let text = seconds.to_string();
            Verdict::Refuse {
                status: declared.status,
                headers: declared.headers.iter().map(|(name, value)| (name.clone(), value.replace(SECONDS_SLOT, &text))).collect(),
                body: declared.body.replace(SECONDS_SLOT, &text),
                // An answer that names no wait asks for none: the vendor's own words are all the module is held to.
                asked_wait: declared.wait_seconds.or_else(|| mentions_seconds(&declared).then(|| f64::from(seconds))).map(Duration::from_secs_f64),
            }
        }
        Trouble::ServerError(side) if on_side(&side) => if first_attempt(state) { server_error() } else { Verdict::Pass },
        Trouble::LostAnswer(side) if on_side(&side) => if first_attempt(state) { Verdict::LoseAnswer } else { Verdict::Pass },
        Trouble::FailsEveryTime(side) if on_side(&side) => server_error(),
        Trouble::NeverArrives(side) if on_side(&side) => Verdict::Close,
        Trouble::NotSignedIn => {
            if std::mem::replace(&mut state.refused_as_not_signed_in, true) {
                Verdict::Pass
            } else {
                Verdict::Refuse { status: 401, headers: Vec::new(), body: r#"{"error":"not signed in"}"#.into(), asked_wait: None }
            }
        }
        Trouble::ServerError(_) | Trouble::LostAnswer(_) | Trouble::FailsEveryTime(_) | Trouble::NeverArrives(_) => Verdict::Pass,
    }
}

/// The status the client really gets comes back with the response: an answer that cannot be built becomes a 500, never a 200.
fn response(status: u16, headers: &[(String, String)], body: Vec<u8>) -> (Response<Full<Bytes>>, u16) {
    let mut built = Response::builder().status(status);
    for (name, value) in headers {
        // Length and framing are the proxy's own: the body was read whole.
        if ["content-length", "transfer-encoding", "connection"].contains(&name.to_ascii_lowercase().as_str()) {
            continue;
        }
        built = built.header(name.as_str(), value.as_str());
    }
    match built.body(Full::new(Bytes::from(body))) {
        Ok(response) => (response, status),
        Err(_) => {
            let mut response = Response::new(Full::new(Bytes::from_static(br#"{"error":"the proxy could not build the answer it was asked to send"}"#)));
            *response.status_mut() = hyper::StatusCode::INTERNAL_SERVER_ERROR;
            (response, 500)
        }
    }
}

/// A request or an answer longer than this is not a vendor's record: the proxy keeps every body in memory.
const MOST_BODY_BYTES: usize = 64 << 20;

/// A vendor that has not answered by now never will; the run waits on the proxy, so the proxy must not wait for ever.
const UPSTREAM_WITHIN: Duration = Duration::from_secs(120);

/// Removes `strip` only when it ends where a path segment ends.
fn without_prefix<'a>(path: &'a str, strip: &str) -> &'a str {
    super::paths::segment_prefix_removed(path, strip).unwrap_or(path)
}

/// An `Err` here makes hyper close the connection without writing a response.
async fn handle(state: Rc<RefCell<State>>, request: Request<Incoming>) -> Result<Response<Full<Bytes>>, std::io::Error> {
    let (parts, incoming) = request.into_parts();
    let method = parts.method.as_str().to_string();
    let path = parts.uri.path().to_string();
    let query = parts.uri.query().unwrap_or_default().to_string();
    let (headers, call) = call_taken_off(parts.headers.iter().map(|(name, value)| (name.as_str().to_string(), String::from_utf8_lossy(value.as_bytes()).into_owned())).collect());
    let sent_at = Instant::now();
    let body = match http_body_util::Limited::new(incoming, MOST_BODY_BYTES).collect().await {
        Ok(collected) => collected.to_bytes().to_vec(),
        // Answered and recorded, so the module's error and the report can say why, where a closed connection says nothing.
        Err(error) if error.is::<http_body_util::LengthLimitError>() => {
            let write = state.borrow().classify.kind(&method, &path, &[]) == RequestKind::Write;
            state.borrow_mut().exchanges.push(Exchange { method, path, query, headers, body: Vec::new(), write, call, sent_at, answer: Answered::TooLong });
            let text = format!("the request body was longer than {} MiB, the most the module test kit takes", MOST_BODY_BYTES >> 20);
            return Ok(response(413, &[("content-type".to_string(), "text/plain".to_string())], text.into_bytes()).0);
        }
        Err(error) => return Err(std::io::Error::other(error)),
    };

    let (write, verdict, target, refused, forward_host) = {
        let mut state = state.borrow_mut();
        let kind = state.classify.kind(&method, &path, &body);
        let write = kind == RequestKind::Write;
        let refused = write && state.reads_only;
        if refused {
            state.refused.push(format!("{method} {path}"));
        }
        let verdict = verdict(&mut state, &method, &path, kind);
        let forwarded = without_prefix(&path, &state.upstream.strip);
        let mut target = format!("{}{}{}", state.upstream.origin.trim_end_matches('/'), if forwarded.starts_with('/') { "" } else { "/" }, forwarded);
        if !query.is_empty() {
            target.push('?');
            target.push_str(&query);
        }
        (write, verdict, target, refused, state.upstream.forward_host)
    };
    let record = |answer: Answered| {
        state.borrow_mut().exchanges.push(Exchange { method: method.clone(), path: path.clone(), query: query.clone(), headers: headers.clone(), body: body.clone(), write, call: call.clone(), sent_at, answer });
    };

    if refused {
        let (built, sent) = response(403, &[], br#"{"error":"the kit's --live run only reads"}"#.to_vec());
        record(Answered::Troubled { status: sent, asked_wait: None, at: Instant::now() });
        return Ok(built);
    }
    if let Verdict::Refuse { status, headers: answer_headers, body: answer_body, asked_wait } = verdict {
        let (built, sent) = response(status, &answer_headers, answer_body.into_bytes());
        record(Answered::Troubled { status: sent, asked_wait, at: Instant::now() });
        return Ok(built);
    }
    if matches!(verdict, Verdict::Close) {
        record(Answered::NeverSent { at: Instant::now() });
        return Err(std::io::Error::new(std::io::ErrorKind::ConnectionAborted, "the proxy closed the request before forwarding it, on purpose"));
    }

    let asked_host = forward_host.then(|| headers.iter().find(|(name, _)| name.eq_ignore_ascii_case("host")).map(|(_, value)| value.clone())).flatten();
    let forwarded_headers: Vec<(String, String)> = headers.iter().filter(|(name, _)| !["host", "connection", "transfer-encoding"].contains(&name.to_ascii_lowercase().as_str())).cloned().collect();
    let sending = send_as_host(Outgoing { method: &method, url: &target, headers: &forwarded_headers, body: body.clone(), most_answer_bytes: MOST_BODY_BYTES }, asked_host.as_deref());
    let answer = tokio::time::timeout(UPSTREAM_WITHIN, sending).await.unwrap_or_else(|_| Err(format!("{target}: no answer within {} s", UPSTREAM_WITHIN.as_secs())));
    match answer {
        Err(why) => {
            record(Answered::Unreachable { why: why.clone() });
            Ok(response(502, &[], why.into_bytes()).0)
        }
        Ok(answer) if matches!(verdict, Verdict::LoseAnswer) => {
            record(Answered::Dropped { upstream_status: answer.status, at: Instant::now() });
            Err(std::io::Error::new(std::io::ErrorKind::ConnectionAborted, "the proxy lost the vendor's answer on purpose"))
        }
        Ok(answer) => {
            let (built, sent) = response(answer.status, &answer.headers, answer.body.clone());
            record(Answered::Passed { status: sent, headers: answer.headers, body: answer.body, at: Instant::now() });
            Ok(built)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tokio::task::LocalSet;

    /// An upstream that answers `200 {"ok":true}` and counts what reaches it.
    async fn upstream() -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let count = Arc::new(AtomicUsize::new(0));
        let counted = count.clone();
        tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else { continue };
                let counted = counted.clone();
                tokio::spawn(async move {
                    let service = service_fn(move |_request: Request<Incoming>| {
                        counted.fetch_add(1, Ordering::SeqCst);
                        async { Ok::<_, std::convert::Infallible>(Response::new(Full::new(Bytes::from_static(br#"{"ok":true}"#)))) }
                    });
                    let _ = hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(stream), service).await;
                });
            }
        });
        (origin, count)
    }

    struct Received {
        method: String,
        target: String,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    }

    /// An upstream that keeps what reached it and answers with the given status, header and body.
    async fn recording_upstream(status: u16) -> (String, Arc<std::sync::Mutex<Vec<Received>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let keeping = seen.clone();
        tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else { continue };
                let keeping = keeping.clone();
                tokio::spawn(async move {
                    let service = service_fn(move |request: Request<Incoming>| {
                        let keeping = keeping.clone();
                        async move {
                            let (parts, incoming) = request.into_parts();
                            let body = incoming.collect().await.unwrap().to_bytes().to_vec();
                            let headers = parts.headers.iter().map(|(n, v)| (n.as_str().to_string(), v.to_str().unwrap().to_string())).collect();
                            keeping.lock().unwrap().push(Received { method: parts.method.to_string(), target: parts.uri.to_string(), headers, body });
                            Ok::<_, std::convert::Infallible>(Response::builder().status(status).header("x-vendor", "kept").body(Full::new(Bytes::from_static(b"vendor body"))).unwrap())
                        }
                    });
                    let _ = hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(stream), service).await;
                });
            }
        });
        (origin, seen)
    }

    fn plain() -> Classify {
        Classify { only_reads: Vec::new(), exempt: Vec::new(), by_body: Vec::new() }
    }

    async fn proxy_to(origin: &str, classify: Classify) -> Proxy {
        Proxy::start(Upstream { origin: origin.into(), strip: String::new(), forward_host: true }, classify).await.unwrap()
    }

    async fn call(proxy: &Proxy, method: &str, path: &str) -> Result<crate::http_out::Answer, String> {
        let url = format!("{}{path}", proxy.url);
        let sending = send(Outgoing { method, url: &url, headers: &[], body: b"{}".to_vec(), most_answer_bytes: MOST_BODY_BYTES });
        tokio::time::timeout(Duration::from_secs(5), sending).await.map_err(|_| "no answer and no close within 5 s".to_string())?
    }

    fn header<'a>(answer: &'a crate::http_out::Answer, name: &str) -> Option<&'a str> {
        answer.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    async fn locally<F: std::future::Future>(test: F) -> F::Output {
        LocalSet::new().run_until(test).await
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_request_passes_through_and_is_recorded() {
        locally(async {
            let (origin, count) = upstream().await;
            let proxy = proxy_to(&origin, plain()).await;
            let answer = call(&proxy, "GET", "/v1/things?limit=2").await.unwrap();
            assert_eq!(answer.status, 200);
            assert_eq!(answer.body, br#"{"ok":true}"#);
            assert_eq!(count.load(Ordering::SeqCst), 1);
            let exchanges = proxy.take();
            assert_eq!(exchanges.len(), 1);
            assert!(!exchanges[0].write);
            assert_eq!(exchanges[0].path, "/v1/things");
            assert_eq!(exchanges[0].query, "limit=2");
            assert!(matches!(exchanges[0].answer, Answered::Passed { status: 200, .. }));
            assert!(proxy.take().is_empty());
        })
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_post_is_a_write_unless_declared_as_reading() {
        locally(async {
            let (origin, _) = upstream().await;
            let only_reads = vec![RequestPattern { method: "POST".into(), path: "/search".into() }];
            let proxy = proxy_to(&origin, Classify { only_reads, exempt: Vec::new(), by_body: Vec::new() }).await;
            call(&proxy, "POST", "/v1/things").await.unwrap();
            call(&proxy, "POST", "/v1/search").await.unwrap();
            let exchanges = proxy.take();
            assert!(exchanges[0].write);
            assert!(!exchanges[1].write);
        })
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn reads_only_answers_a_write_itself_and_never_passes_it_on() {
        locally(async {
            let (origin, count) = upstream().await;
            let proxy = proxy_to(&origin, Classify { only_reads: Vec::new(), exempt: Vec::new(), by_body: Vec::new() }).await;
            proxy.reads_only(true);
            let refused = call(&proxy, "POST", "/v1/things?secret=1").await.unwrap();
            assert_eq!(refused.status, 403);
            assert_eq!(call(&proxy, "DELETE", "/v1/things/1").await.unwrap().status, 403);
            assert_eq!(count.load(Ordering::SeqCst), 0);
            assert_eq!(proxy.refused(), vec!["POST /v1/things".to_string(), "DELETE /v1/things/1".to_string()]);
            assert_eq!(call(&proxy, "GET", "/v1/things").await.unwrap().status, 200);
            assert_eq!(call(&proxy, "POST", "/oauth/token").await.unwrap().status, 403, "the sign in goes straight to the vendor, never through this proxy");
            assert_eq!(count.load(Ordering::SeqCst), 1);
            proxy.reads_only(false);
            assert_eq!(call(&proxy, "POST", "/v1/things").await.unwrap().status, 200);
        })
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn slow_down_hits_only_the_first_read_and_the_first_write_asking_one_second_each() {
        locally(async {
            let (origin, count) = upstream().await;
            let proxy = proxy_to(&origin, plain()).await;
            proxy.trouble(Some(Trouble::default_slow_down()));
            let first = call(&proxy, "GET", "/a").await.unwrap();
            assert_eq!((first.status, header(&first, "retry-after")), (429, Some("1")));
            assert_eq!(call(&proxy, "GET", "/a").await.unwrap().status, 200);
            assert_eq!(call(&proxy, "GET", "/b").await.unwrap().status, 200);
            let write = call(&proxy, "POST", "/a").await.unwrap();
            assert_eq!((write.status, header(&write, "retry-after")), (429, Some("1")));
            assert_eq!(call(&proxy, "POST", "/a").await.unwrap().status, 200);
            assert_eq!(call(&proxy, "POST", "/b").await.unwrap().status, 200);
            assert_eq!(count.load(Ordering::SeqCst), 4);
            let asked: Vec<Option<Duration>> = proxy.take().iter().filter_map(|e| match e.answer { Answered::Troubled { asked_wait, .. } => Some(asked_wait), _ => None }).collect();
            assert_eq!(asked, vec![Some(Duration::from_secs(1)), Some(Duration::from_secs(1))]);
        })
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_declared_slow_down_answer_is_sent_as_declared() {
        locally(async {
            let (origin, _) = upstream().await;
            let proxy = proxy_to(&origin, plain()).await;
            proxy.trouble(Some(Trouble::SlowDown(SlowDownAnswer { status: 403, headers: vec![("x-wait".into(), "{seconds}".into())], body: "slow".into(), wait_seconds: None })));
            let answer = call(&proxy, "GET", "/a").await.unwrap();
            assert_eq!(answer.status, 403);
            assert_eq!(header(&answer, "x-wait"), Some("1"));
            assert_eq!(answer.body, b"slow");
        })
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_declared_slow_down_answer_that_names_no_wait_records_no_asked_wait() {
        locally(async {
            let (origin, _) = upstream().await;
            let proxy = proxy_to(&origin, plain()).await;
            proxy.trouble(Some(Trouble::SlowDown(SlowDownAnswer { status: 503, headers: Vec::new(), body: "slow".into(), wait_seconds: None })));
            assert_eq!(call(&proxy, "GET", "/a").await.unwrap().status, 503);
            assert!(matches!(proxy.take()[0].answer, Answered::Troubled { status: 503, asked_wait: None, .. }));
        })
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_slow_down_with_a_fixed_wait_hits_only_the_first_request() {
        locally(async {
            let (origin, count) = upstream().await;
            let proxy = proxy_to(&origin, plain()).await;
            proxy.trouble(Some(Trouble::SlowDown(SlowDownAnswer { status: 429, headers: Vec::new(), body: String::new(), wait_seconds: Some(30.0) })));
            assert_eq!(call(&proxy, "GET", "/a").await.unwrap().status, 429);
            assert_eq!(call(&proxy, "GET", "/b").await.unwrap().status, 200);
            assert_eq!(count.load(Ordering::SeqCst), 1);
            assert!(matches!(proxy.take()[0].answer, Answered::Troubled { status: 429, asked_wait: Some(wait), .. } if wait == Duration::from_secs(30)));
        })
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_slow_down_with_a_fixed_wait_slows_a_write_program_on_its_first_write() {
        locally(async {
            let (origin, count) = upstream().await;
            let proxy = proxy_to(&origin, plain()).await;
            let fixed = Trouble::SlowDown(SlowDownAnswer { status: 429, headers: Vec::new(), body: String::new(), wait_seconds: Some(30.0) });
            proxy.trouble_program(Some(fixed.clone()), Side::Writes);
            assert_eq!(call(&proxy, "GET", "/types").await.unwrap().status, 200, "the account's types read first is not slowed");
            assert_eq!(call(&proxy, "POST", "/things").await.unwrap().status, 429);
            assert_eq!(call(&proxy, "POST", "/things").await.unwrap().status, 200);
            assert_eq!(call(&proxy, "PATCH", "/things/1").await.unwrap().status, 200, "one wait a program");
            assert_eq!(count.load(Ordering::SeqCst), 3);
            proxy.trouble_program(Some(fixed), Side::Reads);
            assert_eq!(call(&proxy, "POST", "/things").await.unwrap().status, 200, "the read program is slowed on a read");
            assert_eq!(call(&proxy, "GET", "/things").await.unwrap().status, 429);
            assert_eq!(call(&proxy, "GET", "/things").await.unwrap().status, 200);
        })
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn an_answer_longer_than_the_limit_is_an_error_not_a_body() {
        let (origin, _) = upstream().await;
        let url = format!("{origin}/a");
        let error = send(Outgoing { method: "GET", url: &url, headers: &[], body: Vec::new(), most_answer_bytes: 4 }).await.err().expect("an error");
        assert!(error.contains("the answer was longer than"), "{error}");
        assert!(send(Outgoing { method: "GET", url: &url, headers: &[], body: Vec::new(), most_answer_bytes: 64 }).await.is_ok());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_request_body_longer_than_the_limit_is_answered_413_naming_it_and_recorded() {
        locally(async {
            let (origin, count) = upstream().await;
            let proxy = proxy_to(&origin, plain()).await;
            let url = format!("{}/v1/files", proxy.url);
            let sending = send(Outgoing { method: "POST", url: &url, headers: &[], body: vec![b'x'; MOST_BODY_BYTES + 1], most_answer_bytes: MOST_BODY_BYTES });
            let answer = tokio::time::timeout(Duration::from_secs(30), sending).await.expect("an answer within 30 s").unwrap();
            assert_eq!(answer.status, 413);
            assert_eq!(String::from_utf8_lossy(&answer.body), "the request body was longer than 64 MiB, the most the module test kit takes");
            assert_eq!(count.load(Ordering::SeqCst), 0, "nothing reached the vendor");
            let taken = proxy.take();
            assert_eq!(taken.len(), 1);
            assert!(matches!(taken[0].answer, Answered::TooLong) && taken[0].write && taken[0].path == "/v1/files", "{:?}", taken[0].path);
        })
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn trouble_forgets_what_it_has_hit() {
        locally(async {
            let (origin, _) = upstream().await;
            let proxy = proxy_to(&origin, plain()).await;
            proxy.trouble(Some(Trouble::default_slow_down()));
            assert_eq!(call(&proxy, "GET", "/a").await.unwrap().status, 429);
            assert_eq!(call(&proxy, "GET", "/a").await.unwrap().status, 200);
            proxy.trouble(Some(Trouble::default_slow_down()));
            let again = call(&proxy, "GET", "/a").await.unwrap();
            assert_eq!((again.status, header(&again, "retry-after")), (429, Some("1")));
        })
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn server_error_on_writes_leaves_reads_alone() {
        locally(async {
            let (origin, _) = upstream().await;
            let proxy = proxy_to(&origin, plain()).await;
            proxy.trouble(Some(Trouble::ServerError(Side::Writes)));
            assert_eq!(call(&proxy, "GET", "/a").await.unwrap().status, 200);
            assert_eq!(call(&proxy, "POST", "/a").await.unwrap().status, 500);
            assert_eq!(call(&proxy, "POST", "/a").await.unwrap().status, 200);
        })
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_lost_answer_reaches_the_fake_and_the_client_sees_a_network_error() {
        locally(async {
            let (origin, count) = upstream().await;
            let proxy = proxy_to(&origin, plain()).await;
            proxy.trouble(Some(Trouble::LostAnswer(Side::Writes)));
            assert!(call(&proxy, "POST", "/a").await.is_err());
            assert_eq!(count.load(Ordering::SeqCst), 1);
            assert!(matches!(proxy.take()[0].answer, Answered::Dropped { upstream_status: 200, .. }));
        })
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn fails_every_time_answers_every_attempt() {
        locally(async {
            let (origin, count) = upstream().await;
            let proxy = proxy_to(&origin, plain()).await;
            proxy.trouble(Some(Trouble::FailsEveryTime(Side::Reads)));
            for _ in 0..3 {
                assert_eq!(call(&proxy, "GET", "/a").await.unwrap().status, 500);
            }
            assert_eq!(count.load(Ordering::SeqCst), 0);
        })
        .await;
    }

    #[test]
    fn a_body_match_tells_a_post_before_its_method_and_path_do_and_a_body_it_does_not_take_is_told_as_before() {
        let kinds = |json: &str| -> Vec<BodyMatch> {
            let dir = std::env::temp_dir().join(format!("lf-kit-classify-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("package.json"), format!(r#"{{ "name": "@lf/x", "lf": {{ "kit": {{ "fake": ["true"], "credential": {{ "answers": [] }}, "kindByBody": {json} }} }} }}"#)).unwrap();
            let facts = super::super::facts::facts_in("@lf/x", &dir).unwrap();
            std::fs::remove_dir_all(&dir).unwrap();
            facts.kind_by_body
        };
        let classify = Classify { only_reads: vec![RequestPattern { method: "POST".into(), path: "/search".into() }], exempt: Vec::new(), by_body: kinds(r#"[{ "match": { "method": "initialize" }, "kind": "neither" }, { "match": { "method": "tools/call" }, "kind": "read" }]"#) };
        assert_eq!(classify.kind("POST", "/rpc", br#"{"method":"initialize"}"#), RequestKind::Neither);
        assert_eq!(classify.kind("POST", "/rpc", br#"{"method":"tools/call"}"#), RequestKind::Read);
        assert_eq!(classify.kind("POST", "/rpc", br#"{"method":"tools/list"}"#), RequestKind::Write);
        assert_eq!(classify.kind("POST", "/rpc", b"not json"), RequestKind::Write);
        assert_eq!(classify.kind("POST", "/search", b""), RequestKind::Read);
        assert_eq!(classify.kind("GET", "/rpc", b""), RequestKind::Read);
        let declared_none = Classify { only_reads: Vec::new(), exempt: Vec::new(), by_body: Vec::new() };
        assert_eq!(declared_none.kind("POST", "/rpc", br#"{"method":"initialize"}"#), RequestKind::Write, "without the declaration a POST is a write, as before");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_request_declared_neither_is_never_troubled_and_never_a_write() {
        locally(async {
            let (origin, count) = upstream().await;
            let by_body = vec![BodyMatch { fields: vec![("method".into(), serde_json::json!("initialize"))], kind: RequestKind::Neither }];
            let proxy = proxy_to(&origin, Classify { only_reads: Vec::new(), exempt: Vec::new(), by_body }).await;
            let url = format!("{}/rpc", proxy.url);
            let post = |body: &[u8]| send(Outgoing { method: "POST", url: &url, headers: &[], body: body.to_vec(), most_answer_bytes: MOST_BODY_BYTES });
            proxy.trouble(Some(Trouble::NotSignedIn));
            assert_eq!(post(br#"{"method":"initialize"}"#).await.unwrap().status, 200, "a handshake is passed on untroubled");
            assert_eq!(post(br#"{"method":"tools/call"}"#).await.unwrap().status, 401, "the first request that is not neither is the one refused");
            proxy.trouble(Some(Trouble::FailsEveryTime(Side::Writes)));
            assert_eq!(post(br#"{"method":"initialize"}"#).await.unwrap().status, 200);
            assert_eq!(post(br#"{"method":"tools/call"}"#).await.unwrap().status, 500);
            let writes: Vec<bool> = proxy.take().iter().map(|e| e.write).collect();
            assert_eq!(writes, vec![false, true, false, true]);
            assert_eq!(count.load(Ordering::SeqCst), 2);
        })
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn an_exempt_path_is_never_troubled() {
        locally(async {
            let (origin, _) = upstream().await;
            let proxy = proxy_to(&origin, Classify { only_reads: Vec::new(), exempt: vec!["/oauth/token".into()], by_body: Vec::new() }).await;
            proxy.trouble(Some(Trouble::NotSignedIn));
            assert_eq!(call(&proxy, "POST", "/oauth/token").await.unwrap().status, 200);
        })
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn an_exempt_path_matches_whole_segments() {
        locally(async {
            let (origin, _) = upstream().await;
            let proxy = proxy_to(&origin, Classify { only_reads: Vec::new(), exempt: vec!["token".into()], by_body: Vec::new() }).await;
            proxy.trouble(Some(Trouble::NotSignedIn));
            assert_eq!(call(&proxy, "POST", "/oauth/token").await.unwrap().status, 200);
            assert_ne!(call(&proxy, "POST", "/mytoken").await.unwrap().status, 200);
        })
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn not_signed_in_refuses_only_the_first_request() {
        locally(async {
            let (origin, _) = upstream().await;
            let proxy = proxy_to(&origin, plain()).await;
            proxy.trouble(Some(Trouble::NotSignedIn));
            let first = call(&proxy, "GET", "/a").await.unwrap();
            assert_eq!(first.status, 401);
            assert_eq!(first.body, br#"{"error":"not signed in"}"#);
            assert_eq!(call(&proxy, "GET", "/b").await.unwrap().status, 200);
        })
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn retarget_moves_forwarding_to_a_new_fake() {
        locally(async {
            let (first, first_count) = upstream().await;
            let (second, second_count) = upstream().await;
            let proxy = proxy_to(&first, plain()).await;
            call(&proxy, "GET", "/a").await.unwrap();
            proxy.retarget(Upstream { origin: second, strip: String::new(), forward_host: true });
            call(&proxy, "GET", "/a").await.unwrap();
            assert_eq!((first_count.load(Ordering::SeqCst), second_count.load(Ordering::SeqCst)), (1, 1));
        })
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn the_strip_prefix_is_removed_before_forwarding() {
        locally(async {
            let (origin, _) = upstream().await;
            let proxy = Proxy::start(Upstream { origin, strip: "/fake".into(), forward_host: true }, plain()).await.unwrap();
            assert_eq!(call(&proxy, "GET", "/fake/v1/a").await.unwrap().status, 200);
            assert_eq!(proxy.take()[0].path, "/fake/v1/a");
        })
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn the_fake_sees_the_host_the_module_asked_for_once() {
        locally(async {
            let (origin, seen) = recording_upstream(200).await;
            let proxy = proxy_to(&origin, plain()).await;
            call(&proxy, "GET", "/v1/a").await.unwrap();
            let asked = proxy.url.trim_start_matches("http://").to_string();
            let seen = seen.lock().unwrap();
            let hosts: Vec<&str> = seen[0].headers.iter().filter(|(n, _)| n == "host").map(|(_, v)| v.as_str()).collect();
            assert_eq!(hosts, vec![asked.as_str()]);
        })
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_live_upstream_keeps_its_own_host() {
        locally(async {
            let (origin, seen) = recording_upstream(200).await;
            let proxy = Proxy::start(Upstream { origin: origin.clone(), strip: String::new(), forward_host: false }, plain()).await.unwrap();
            call(&proxy, "GET", "/v1/a").await.unwrap();
            let seen = seen.lock().unwrap();
            let hosts: Vec<&str> = seen[0].headers.iter().filter(|(n, _)| n == "host").map(|(_, v)| v.as_str()).collect();
            assert_eq!(hosts, vec![origin.trim_start_matches("http://")]);
        })
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_request_reaches_the_fake_unchanged() {
        locally(async {
            let (origin, seen) = recording_upstream(201).await;
            let proxy = proxy_to(&origin, plain()).await;
            let url = format!("{}/v1/things?limit=2&after=x%20y", proxy.url);
            let headers = vec![("authorization".to_string(), "Bearer abc".to_string()), ("idempotency-key".to_string(), "key-1".to_string()), ("content-type".to_string(), "application/json".to_string())];
            let body = br#"{"name":"a b","n":[1,2]}"#.to_vec();
            let answer = send(Outgoing { method: "POST", url: &url, headers: &headers, body: body.clone(), most_answer_bytes: MOST_BODY_BYTES }).await.unwrap();
            assert_eq!(answer.status, 201);
            assert_eq!(header(&answer, "x-vendor"), Some("kept"));
            assert_eq!(answer.body, b"vendor body");
            let seen = seen.lock().unwrap();
            assert_eq!(seen.len(), 1);
            assert_eq!(seen[0].method, "POST");
            assert!(seen[0].target.ends_with("/v1/things?limit=2&after=x%20y"), "{}", seen[0].target);
            let value = |name: &str| seen[0].headers.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str());
            assert_eq!(value("authorization"), Some("Bearer abc"));
            assert_eq!(value("idempotency-key"), Some("key-1"));
            assert_eq!(seen[0].body, body);
        })
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn the_calls_label_is_read_and_never_passed_on_or_kept() {
        locally(async {
            let (origin, seen) = recording_upstream(201).await;
            let proxy = proxy_to(&origin, plain()).await;
            let url = format!("{}/v1/things", proxy.url);
            for label in ["17 createRecord", "not a label"] {
                let headers = vec![(crate::protocol::KIT_CALL_HEADER.to_string(), label.to_string()), ("authorization".to_string(), "Bearer abc".to_string())];
                send(Outgoing { method: "POST", url: &url, headers: &headers, body: b"{}".to_vec(), most_answer_bytes: MOST_BODY_BYTES }).await.unwrap();
            }
            call(&proxy, "POST", "/v1/things").await.unwrap();
            assert!(seen.lock().unwrap().iter().all(|r| r.headers.iter().all(|(n, _)| n != crate::protocol::KIT_CALL_HEADER)), "the label reached the vendor");
            let taken = proxy.take();
            assert_eq!(taken[0].call, Some(Call { number: 17, method: "createRecord".into() }));
            assert_eq!((taken[1].call.as_ref(), taken[2].call.as_ref()), (None, None));
            assert!(taken.iter().all(|e| e.headers.iter().all(|(n, _)| n != crate::protocol::KIT_CALL_HEADER)), "the label was kept as the module's header");
            assert!(taken[0].headers.iter().any(|(n, v)| n == "authorization" && v == "Bearer abc"));
        })
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn server_error_on_reads_leaves_writes_alone() {
        locally(async {
            let (origin, _) = upstream().await;
            let proxy = proxy_to(&origin, plain()).await;
            proxy.trouble(Some(Trouble::ServerError(Side::Reads)));
            assert_eq!(call(&proxy, "POST", "/a").await.unwrap().status, 200);
            assert_eq!(call(&proxy, "GET", "/a").await.unwrap().status, 500);
            assert_eq!(call(&proxy, "GET", "/a").await.unwrap().status, 200);
        })
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn an_empty_exempt_entry_exempts_nothing() {
        locally(async {
            let (origin, _) = upstream().await;
            let proxy = proxy_to(&origin, Classify { only_reads: Vec::new(), exempt: vec![String::new(), "/".into()], by_body: Vec::new() }).await;
            proxy.trouble(Some(Trouble::NotSignedIn));
            assert_eq!(call(&proxy, "GET", "/a").await.unwrap().status, 401);
        })
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_strip_prefix_matches_whole_segments() {
        locally(async {
            let (origin, seen) = recording_upstream(200).await;
            let proxy = Proxy::start(Upstream { origin, strip: "/fake".into(), forward_host: true }, plain()).await.unwrap();
            call(&proxy, "GET", "/fake/v1/a").await.unwrap();
            call(&proxy, "GET", "/fakeish/x").await.unwrap();
            let targets: Vec<String> = seen.lock().unwrap().iter().map(|r| r.target.clone()).collect();
            assert!(targets[0].ends_with(":/v1/a") || targets[0].ends_with("/v1/a"), "{targets:?}");
            assert!(!targets[0].contains("/fake"), "{targets:?}");
            assert!(targets[1].ends_with("/fakeish/x"), "{targets:?}");
        })
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_declared_answer_the_proxy_cannot_build_is_sent_and_recorded_as_a_server_error() {
        locally(async {
            let (origin, count) = upstream().await;
            for answer in [
                SlowDownAnswer { status: 99, headers: Vec::new(), body: String::new(), wait_seconds: None },
                SlowDownAnswer { status: 429, headers: vec![("bad header".into(), "1".into())], body: String::new(), wait_seconds: None },
            ] {
                let proxy = proxy_to(&origin, plain()).await;
                proxy.trouble(Some(Trouble::SlowDown(answer)));
                let received = call(&proxy, "GET", "/a").await.unwrap();
                assert_eq!(received.status, 500);
                assert!(matches!(proxy.take()[0].answer, Answered::Troubled { status: 500, .. }));
            }
            assert_eq!(count.load(Ordering::SeqCst), 0);
        })
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn the_recorded_status_is_the_status_the_client_received() {
        locally(async {
            let (origin, _) = upstream().await;
            let proxy = proxy_to(&origin, plain()).await;
            proxy.trouble(Some(Trouble::SlowDown(SlowDownAnswer { status: 503, headers: vec![("retry-after".into(), "{seconds}".into())], body: "x".into(), wait_seconds: None })));
            let received = call(&proxy, "GET", "/a").await.unwrap();
            assert_eq!(received.status, 503);
            assert!(matches!(proxy.take()[0].answer, Answered::Troubled { status: 503, .. }));
        })
        .await;
    }
}
