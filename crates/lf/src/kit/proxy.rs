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

use super::facts::{RequestPattern, SlowDownAnswer};
use crate::http_out::{send, Outgoing};

pub struct Upstream {
    pub origin: String,
    /// A path prefix removed before forwarding (live mode).
    pub strip: String,
}

pub struct Classify {
    /// POSTs and the like that only read.
    pub only_reads: Vec<RequestPattern>,
    /// OAuth paths: never troubled.
    pub exempt: Vec<String>,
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
    NotSignedIn,
}

impl Trouble {
    /// What a vendor that declares no slow down answer is taken to send.
    pub fn default_slow_down() -> Trouble {
        Trouble::SlowDown(SlowDownAnswer { status: 429, headers: vec![("Retry-After".into(), SECONDS_SLOT.into())], body: r#"{"error":"slow down"}"#.into(), wait_seconds: None })
    }
}

pub struct Exchange {
    pub method: String,
    pub path: String,
    pub query: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub write: bool,
    pub sent_at: Instant,
    pub answer: Answered,
}

pub enum Answered {
    Passed { status: u16, headers: Vec<(String, String)>, body: Vec<u8>, at: Instant },
    Troubled { status: u16, asked_wait: Option<Duration>, at: Instant },
    /// Reached the fake; its answer was not passed back.
    Dropped { upstream_status: u16, at: Instant },
    Unreachable { why: String },
}

const SECONDS_SLOT: &str = "{seconds}";

struct State {
    upstream: Upstream,
    classify: Classify,
    trouble: Option<Trouble>,
    /// Method and path of every request already troubled once since `trouble(..)` was last called.
    hit: HashSet<(String, String)>,
    slow_downs_sent: usize,
    fixed_wait_sent: bool,
    refused_as_not_signed_in: bool,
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
            slow_downs_sent: 0,
            fixed_wait_sent: false,
            refused_as_not_signed_in: false,
            exchanges: Vec::new(),
        }));
        let serving = state.clone();
        let accepting = tokio::task::spawn_local(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else { continue };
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

    /// Also forgets which requests it has hit, so each program's run starts fresh.
    pub fn trouble(&self, trouble: Option<Trouble>) {
        let mut state = self.state.borrow_mut();
        state.trouble = trouble;
        state.hit.clear();
        state.slow_downs_sent = 0;
        state.fixed_wait_sent = false;
        state.refused_as_not_signed_in = false;
    }

    pub fn take(&self) -> Vec<Exchange> {
        std::mem::take(&mut self.state.borrow_mut().exchanges)
    }
}

enum Verdict {
    Pass,
    Refuse { status: u16, headers: Vec<(String, String)>, body: String, asked_wait: Option<Duration> },
    LoseAnswer,
}

fn mentions_seconds(answer: &SlowDownAnswer) -> bool {
    answer.body.contains(SECONDS_SLOT) || answer.headers.iter().any(|(_, value)| value.contains(SECONDS_SLOT))
}

fn server_error() -> Verdict {
    Verdict::Refuse { status: 500, headers: Vec::new(), body: r#"{"error":"server error"}"#.into(), asked_wait: None }
}

fn verdict(state: &mut State, method: &str, path: &str, write: bool) -> Verdict {
    let Some(trouble) = state.trouble.clone() else { return Verdict::Pass };
    if state.classify.exempt.iter().any(|exempt| path.trim_end_matches('/').ends_with(exempt.trim_end_matches('/'))) {
        return Verdict::Pass;
    }
    let on_side = |side: &Side| match side {
        Side::Reads => !write,
        Side::Writes => write,
    };
    let first_attempt = |state: &mut State| state.hit.insert((method.to_ascii_uppercase(), path.to_string()));
    match trouble {
        Trouble::SlowDown(declared) => {
            let fixed_wait = declared.wait_seconds.is_some() && !mentions_seconds(&declared);
            let hit = if fixed_wait { !std::mem::replace(&mut state.fixed_wait_sent, true) } else { first_attempt(state) };
            if !hit {
                return Verdict::Pass;
            }
            let seconds = if state.slow_downs_sent == 0 { 1 } else { 0 };
            state.slow_downs_sent += 1;
            let text = seconds.to_string();
            Verdict::Refuse {
                status: declared.status,
                headers: declared.headers.iter().map(|(name, value)| (name.clone(), value.replace(SECONDS_SLOT, &text))).collect(),
                body: declared.body.replace(SECONDS_SLOT, &text),
                asked_wait: Some(Duration::from_secs_f64(declared.wait_seconds.unwrap_or(f64::from(seconds)))),
            }
        }
        Trouble::ServerError(side) if on_side(&side) => if first_attempt(state) { server_error() } else { Verdict::Pass },
        Trouble::LostAnswer(side) if on_side(&side) => if first_attempt(state) { Verdict::LoseAnswer } else { Verdict::Pass },
        Trouble::FailsEveryTime(side) if on_side(&side) => server_error(),
        Trouble::NotSignedIn => {
            if std::mem::replace(&mut state.refused_as_not_signed_in, true) {
                Verdict::Pass
            } else {
                Verdict::Refuse { status: 401, headers: Vec::new(), body: r#"{"error":"not signed in"}"#.into(), asked_wait: None }
            }
        }
        Trouble::ServerError(_) | Trouble::LostAnswer(_) | Trouble::FailsEveryTime(_) => Verdict::Pass,
    }
}

fn response(status: u16, headers: &[(String, String)], body: Vec<u8>) -> Response<Full<Bytes>> {
    let mut built = Response::builder().status(status);
    for (name, value) in headers {
        // Length and framing are the proxy's own: the body was read whole.
        if ["content-length", "transfer-encoding", "connection"].contains(&name.to_ascii_lowercase().as_str()) {
            continue;
        }
        built = built.header(name.as_str(), value.as_str());
    }
    built.body(Full::new(Bytes::from(body))).unwrap_or_else(|_| Response::new(Full::new(Bytes::new())))
}

/// An `Err` here makes hyper close the connection without writing a response.
async fn handle(state: Rc<RefCell<State>>, request: Request<Incoming>) -> Result<Response<Full<Bytes>>, std::io::Error> {
    let (parts, incoming) = request.into_parts();
    let body = incoming.collect().await.map_err(std::io::Error::other)?.to_bytes().to_vec();
    let method = parts.method.as_str().to_string();
    let path = parts.uri.path().to_string();
    let query = parts.uri.query().unwrap_or_default().to_string();
    let headers: Vec<(String, String)> = parts.headers.iter().map(|(name, value)| (name.as_str().to_string(), String::from_utf8_lossy(value.as_bytes()).into_owned())).collect();
    let sent_at = Instant::now();

    let (write, verdict, target) = {
        let mut state = state.borrow_mut();
        let write = !matches!(method.as_str(), "GET" | "HEAD") && !state.classify.only_reads.iter().any(|pattern| pattern.matches(&method, &path));
        let verdict = verdict(&mut state, &method, &path, write);
        let forwarded = path.strip_prefix(state.upstream.strip.as_str()).unwrap_or(&path);
        let mut target = format!("{}{}{}", state.upstream.origin.trim_end_matches('/'), if forwarded.starts_with('/') { "" } else { "/" }, forwarded);
        if !query.is_empty() {
            target.push('?');
            target.push_str(&query);
        }
        (write, verdict, target)
    };
    let record = |answer: Answered| {
        state.borrow_mut().exchanges.push(Exchange { method: method.clone(), path: path.clone(), query: query.clone(), headers: headers.clone(), body: body.clone(), write, sent_at, answer });
    };

    if let Verdict::Refuse { status, headers: answer_headers, body: answer_body, asked_wait } = verdict {
        record(Answered::Troubled { status, asked_wait, at: Instant::now() });
        return Ok(response(status, &answer_headers, answer_body.into_bytes()));
    }

    let forwarded_headers: Vec<(String, String)> = headers.iter().filter(|(name, _)| !["host", "connection", "transfer-encoding"].contains(&name.to_ascii_lowercase().as_str())).cloned().collect();
    match send(Outgoing { method: &method, url: &target, headers: &forwarded_headers, body: body.clone() }).await {
        Err(why) => {
            record(Answered::Unreachable { why: why.clone() });
            Ok(response(502, &[], why.into_bytes()))
        }
        Ok(answer) if matches!(verdict, Verdict::LoseAnswer) => {
            record(Answered::Dropped { upstream_status: answer.status, at: Instant::now() });
            Err(std::io::Error::new(std::io::ErrorKind::ConnectionAborted, "the proxy lost the vendor's answer on purpose"))
        }
        Ok(answer) => {
            record(Answered::Passed { status: answer.status, headers: answer.headers.clone(), body: answer.body.clone(), at: Instant::now() });
            Ok(response(answer.status, &answer.headers, answer.body))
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

    fn plain() -> Classify {
        Classify { only_reads: Vec::new(), exempt: Vec::new() }
    }

    async fn proxy_to(origin: &str, classify: Classify) -> Proxy {
        Proxy::start(Upstream { origin: origin.into(), strip: String::new() }, classify).await.unwrap()
    }

    async fn call(proxy: &Proxy, method: &str, path: &str) -> Result<crate::http_out::Answer, String> {
        let url = format!("{}{path}", proxy.url);
        let sending = send(Outgoing { method, url: &url, headers: &[], body: b"{}".to_vec() });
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
            let proxy = proxy_to(&origin, Classify { only_reads, exempt: Vec::new() }).await;
            call(&proxy, "POST", "/v1/things").await.unwrap();
            call(&proxy, "POST", "/v1/search").await.unwrap();
            let exchanges = proxy.take();
            assert!(exchanges[0].write);
            assert!(!exchanges[1].write);
        })
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn slow_down_hits_each_distinct_request_once_asking_one_second_then_none() {
        locally(async {
            let (origin, count) = upstream().await;
            let proxy = proxy_to(&origin, plain()).await;
            proxy.trouble(Some(Trouble::default_slow_down()));
            let first = call(&proxy, "GET", "/a").await.unwrap();
            assert_eq!((first.status, header(&first, "retry-after")), (429, Some("1")));
            assert_eq!(call(&proxy, "GET", "/a").await.unwrap().status, 200);
            let other = call(&proxy, "GET", "/b").await.unwrap();
            assert_eq!((other.status, header(&other, "retry-after")), (429, Some("0")));
            assert_eq!(count.load(Ordering::SeqCst), 1);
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

    #[tokio::test(flavor = "current_thread")]
    async fn an_exempt_path_is_never_troubled() {
        locally(async {
            let (origin, _) = upstream().await;
            let proxy = proxy_to(&origin, Classify { only_reads: Vec::new(), exempt: vec!["/oauth/token".into()] }).await;
            proxy.trouble(Some(Trouble::NotSignedIn));
            assert_eq!(call(&proxy, "POST", "/oauth/token").await.unwrap().status, 200);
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
            proxy.retarget(Upstream { origin: second, strip: String::new() });
            call(&proxy, "GET", "/a").await.unwrap();
            assert_eq!((first_count.load(Ordering::SeqCst), second_count.load(Ordering::SeqCst)), (1, 1));
        })
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn the_strip_prefix_is_removed_before_forwarding() {
        locally(async {
            let (origin, _) = upstream().await;
            let proxy = Proxy::start(Upstream { origin, strip: "/fake".into() }, plain()).await.unwrap();
            assert_eq!(call(&proxy, "GET", "/fake/v1/a").await.unwrap().status, 200);
            assert_eq!(proxy.take()[0].path, "/fake/v1/a");
        })
        .await;
    }
}
