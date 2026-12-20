// A counted call's web requests ask the gate its host lent it before they are sent. Each test lends the
// hello fixture (tests/fixture/hello) a fake gate and a server on 127.0.0.1, run in process on the runtime
// listen-fire itself uses.

use std::cell::Cell;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::pin::Pin;
use std::process::Command;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use module_component::{Admitted, ComponentError, ComponentModule, Declared, Declaration, FilesLending, HeaderName, HeaderValue, Lending, Loading, NotAdmitted, Origin, Reaches, RequestBounds, RequestGate, RequestLimits};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{Semaphore, oneshot};


/// Every port of 127.0.0.1 over http, lent as origins are: what these tests are about is what a reached
/// server answers, and each binds a port of its own after the module is loaded or beside another.
fn every_port_of_loopback() -> Vec<Origin> {
    (1..=u16::MAX).filter_map(|port| Origin::of(&format!("http://127.0.0.1:{port}"))).collect()
}
fn hello_wasm() -> PathBuf {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT
        .get_or_init(|| {
            let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixture/hello/build.mjs");
            let output = Command::new("node")
                .arg(&script)
                .output()
                .unwrap_or_else(|e| panic!("running `node {}` (needs Node and `pnpm install`): {e}", script.display()));
            assert!(output.status.success(), "`node {}` failed:\n{}", script.display(), String::from_utf8_lossy(&output.stderr));
            PathBuf::from(String::from_utf8(output.stdout).unwrap().trim())
        })
        .clone()
}

fn on_listen_fires_runtime<F: Future>(future: F) -> F::Output {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    tokio::task::LocalSet::new().block_on(&runtime, future)
}

/// A server on 127.0.0.1 answering every request "hi" (a 429 with `Retry-After: 1` when `status` says so)
/// after `delay`. The count is of connections it accepted.
async fn serve(status: u16, delay: Duration) -> (SocketAddr, Rc<Cell<usize>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let accepted = Rc::new(Cell::new(0));
    let counted = accepted.clone();
    tokio::task::spawn_local(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            counted.set(counted.get() + 1);
            tokio::task::spawn_local(async move {
                let mut request = Vec::new();
                let mut buffer = [0u8; 1024];
                while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                    let read = socket.read(&mut buffer).await.unwrap_or(0);
                    if read == 0 {
                        return;
                    }
                    request.extend_from_slice(&buffer[..read]);
                }
                tokio::time::sleep(delay).await;
                let wait = if status == 429 { "retry-after: 1\r\n" } else { "" };
                let response = format!("HTTP/1.1 {status} X\r\n{wait}content-length: 2\r\nconnection: close\r\n\r\nhi");
                let _ = socket.write_all(response.as_bytes()).await;
            });
        }
    });
    (address, accepted)
}

/// What a fake gate saw, and how it answers.
struct Fake {
    key: &'static str,
    /// Places are granted once a permit is added here; `None` grants at once.
    hold: Option<Semaphore>,
    /// The refusal text, when the gate refuses every request.
    refusal: Option<&'static str>,
    /// Waits for the place in a task of its own that sends it back, as a gate over a shared limiter may.
    spawning: bool,
    asked: AtomicUsize,
    waiting: AtomicUsize,
    most_waiting: AtomicUsize,
    granted: AtomicUsize,
    held: AtomicUsize,
    abandoned: AtomicUsize,
    by: Mutex<Vec<Instant>>,
    events: Mutex<Vec<String>>,
}

impl Fake {
    fn new(key: &'static str) -> Fake {
        Fake {
            key,
            hold: None,
            refusal: None,
            spawning: false,
            asked: AtomicUsize::new(0),
            waiting: AtomicUsize::new(0),
            most_waiting: AtomicUsize::new(0),
            granted: AtomicUsize::new(0),
            held: AtomicUsize::new(0),
            abandoned: AtomicUsize::new(0),
            by: Mutex::new(Vec::new()),
            events: Mutex::new(Vec::new()),
        }
    }

    fn holding(key: &'static str) -> Fake {
        Fake { hold: Some(Semaphore::new(0)), ..Fake::new(key) }
    }

    fn refusing(text: &'static str) -> Fake {
        Fake { refusal: Some(text), ..Fake::new(key_of_refusal()) }
    }

    fn release(&self) {
        if let Some(hold) = &self.hold {
            hold.add_permits(1_000);
        }
    }

    fn asked(&self) -> usize {
        self.asked.load(Ordering::SeqCst)
    }

    fn waiting(&self) -> usize {
        self.waiting.load(Ordering::SeqCst)
    }

    fn held(&self) -> usize {
        self.held.load(Ordering::SeqCst)
    }

    fn events(&self) -> Vec<String> {
        self.events.lock().unwrap().clone()
    }
}

fn key_of_refusal() -> &'static str {
    "refusing"
}

/// One place of a fake gate.
struct Place(Arc<Fake>);

impl Admitted for Place {
    fn answered(self: Box<Self>, status: u16, retry_after: Option<&str>) {
        self.0.events.lock().unwrap().push(format!("answered {status} {retry_after:?}"));
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        self.0.held.fetch_sub(1, Ordering::SeqCst);
        self.0.events.lock().unwrap().push("released".to_owned());
    }
}

/// A request waiting at a fake gate, counted while its future lives.
struct Waiting(Arc<Fake>);

impl Waiting {
    fn enter(gate: &Arc<Fake>) -> Waiting {
        let now = gate.waiting.fetch_add(1, Ordering::SeqCst) + 1;
        gate.most_waiting.fetch_max(now, Ordering::SeqCst);
        Waiting(gate.clone())
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        self.0.waiting.fetch_sub(1, Ordering::SeqCst);
    }
}

fn grant(gate: &Arc<Fake>) -> Result<Box<dyn Admitted>, NotAdmitted> {
    if let Some(text) = gate.refusal {
        return Err(NotAdmitted::PastCeiling(text.to_owned()));
    }
    gate.granted.fetch_add(1, Ordering::SeqCst);
    gate.held.fetch_add(1, Ordering::SeqCst);
    Ok(Box::new(Place(gate.clone())))
}

/// What a fake gate says to a request, as the host's own gate is lent to a call.
struct Lent(Arc<Fake>);

impl RequestGate for Lent {
    fn key(&self) -> &str {
        self.0.key
    }

    fn admit(&self, by: Instant) -> Pin<Box<dyn Future<Output = Result<Box<dyn Admitted>, NotAdmitted>> + Send>> {
        let gate = self.0.clone();
        gate.asked.fetch_add(1, Ordering::SeqCst);
        gate.by.lock().unwrap().push(by);
        if gate.spawning {
            let (send, receive) = oneshot::channel();
            let waiter = gate.clone();
            tokio::task::spawn_local(async move {
                if let Some(hold) = &waiter.hold {
                    hold.acquire().await.unwrap().forget();
                }
                if let Err(unwanted) = send.send(grant(&waiter)) {
                    // Nobody waits for it any more: the place goes with the answer nobody takes.
                    waiter.abandoned.fetch_add(1, Ordering::SeqCst);
                    drop(unwanted);
                }
            });
            let waiting = Waiting::enter(&gate);
            return Box::pin(async move {
                let _waiting = waiting;
                receive.await.unwrap_or_else(|_| Err(NotAdmitted::LimiterFailed("the gate went away".to_owned())))
            });
        }
        Box::pin(async move {
            let _waiting = Waiting::enter(&gate);
            if let Some(hold) = &gate.hold {
                hold.acquire().await.unwrap().forget();
            }
            grant(&gate)
        })
    }
}

fn counted(gate: &Arc<Fake>) -> RequestLimits {
    RequestLimits::Counted(Arc::new(Lent(gate.clone())))
}

const LABEL: &str = "x-listen-fire-kit-call";

async fn call_limited(module: &ComponentModule, envelope: &str, label: &'static str, limits: RequestLimits) -> Result<String, ComponentError> {
    let header = (HeaderName::from_static(LABEL), HeaderValue::from_static(label));
    let calling = module_component::Calling { tenant: "t", envelope: envelope.as_bytes(), header: Some(header), lending: Lending::refusing("none"), files: FilesLending::not_lent("records.list"), limits, lent: None };
    module.call_with(calling).await.map(|answer| String::from_utf8(answer).unwrap())
}

fn fetch(address: SocketAddr) -> String {
    format!(r#"{{"url":"http://{address}/hello"}}"#)
}

fn the_users_host() -> Reaches {
    Reaches { declared: vec![], origins: every_port_of_loopback(), address_field: None, any_host: false }
}

fn declares_state_and_files() -> Declared {
    Declared { state: Declaration::Declared, files: Declaration::Declared }
}

fn load(loading: Loading) -> Rc<ComponentModule> {
    Rc::new(ComponentModule::load(&hello_wasm(), loading).unwrap())
}

fn load_for_the_users_host() -> Rc<ComponentModule> {
    load(Loading::new(the_users_host(), declares_state_and_files()))
}

async fn until(what: &str, mut done: impl FnMut() -> bool) {
    let waited = Instant::now();
    while !done() {
        assert!(waited.elapsed() < Duration::from_secs(20), "never happened: {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[test]
fn a_request_waits_for_its_gate_before_it_is_sent() {
    on_listen_fires_runtime(async {
        let (address, accepted) = serve(200, Duration::ZERO).await;
        let gate = Arc::new(Fake::holding("k"));
        let module = load_for_the_users_host();
        let calling = tokio::task::spawn_local({
            let (module, limits, envelope) = (module.clone(), counted(&gate), fetch(address));
            async move { call_limited(&module, &envelope, "1 getRelated", limits).await }
        });
        until("the request asks its gate", || gate.waiting() == 1).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(accepted.get(), 0, "the request was sent before its gate gave a place");
        gate.release();
        assert_eq!(calling.await.unwrap().unwrap(), "hi");
        assert_eq!(accepted.get(), 1);
        assert_eq!(gate.asked(), 1);
        assert_eq!(gate.events(), ["answered 200 None", "released"]);
    });
}

#[test]
fn a_request_refused_by_reaches_never_asks_the_gate() {
    on_listen_fires_runtime(async {
        let (address, accepted) = serve(200, Duration::ZERO).await;
        let gate = Arc::new(Fake::new("k"));
        let airtable_only = Reaches { declared: vec!["api.airtable.com".to_owned()], origins: Vec::new(), address_field: None, any_host: false };
        let module = load(Loading::new(airtable_only, declares_state_and_files()));
        let answer = call_limited(&module, &fetch(address), "1 getRelated", counted(&gate)).await.unwrap();
        assert!(answer.contains("LF_POLICY_REFUSAL"), "{answer}");
        assert_eq!((gate.asked(), accepted.get()), (0, 0));
        // The same call to a host it may reach asks, so the zero above is the reaches check's and not a gate that is never asked.
        let reaching = load_for_the_users_host();
        assert_eq!(call_limited(&reaching, &fetch(address), "1 getRelated", counted(&gate)).await.unwrap(), "hi");
        assert_eq!(gate.asked(), 1);
    });
}

#[test]
fn a_request_past_its_ceiling_fails_as_connection_limit_reached_and_is_never_sent() {
    on_listen_fires_runtime(async {
        let (address, accepted) = serve(200, Duration::ZERO).await;
        let gate = Arc::new(Fake::refusing("the limit of 900 a minute is spent for 3600 s"));
        let module = load_for_the_users_host();
        let answer = call_limited(&module, &fetch(address), "1 getRelated", counted(&gate)).await.unwrap();
        let failure: serde_json::Value = serde_json::from_str(&answer).unwrap();
        assert_eq!(failure["code"], CONNECTION_LIMIT_REACHED, "{answer}");
        assert_eq!(accepted.get(), 0, "a refused request was sent");
        assert_eq!(gate.asked(), 1);
        assert_eq!(gate.held(), 0);
        let logs = module.take_logs();
        assert!(logs.iter().any(|line| line.message.contains("the limit of 900 a minute is spent for 3600 s")), "{logs:?}");
        assert_eq!(failure["attempts"], 1);
    });
}

/// The code module-kit's `fetch` gives the WASI case a request refused a place reads
/// (`connection-limit-reached`), as the fixture reports a failure's code.
const CONNECTION_LIMIT_REACHED: &str = "LF_LIMIT_REACHED";

#[test]
fn a_gate_that_never_answers_fails_the_request_at_its_ceiling_not_at_the_calls_end() {
    on_listen_fires_runtime(async {
        let (address, accepted) = serve(200, Duration::ZERO).await;
        let gate = Arc::new(Fake::holding("k"));
        let bounds = RequestBounds { most_wait: Duration::from_secs(1), ..RequestBounds::default() };
        let loading = Loading { call_deadline: Duration::from_secs(20), request_bounds: bounds, ..Loading::new(the_users_host(), declares_state_and_files()) };
        let module = load(loading);
        let began = Instant::now();
        let answer = call_limited(&module, &fetch(address), "1 getRelated", counted(&gate)).await.unwrap();
        let failure: serde_json::Value = serde_json::from_str(&answer).unwrap();
        assert_eq!(failure["code"], CONNECTION_LIMIT_REACHED, "{answer}");
        assert!(began.elapsed() < Duration::from_secs(10), "the request waited past its ceiling: {:?}", began.elapsed());
        assert_eq!((gate.waiting(), gate.held(), accepted.get()), (0, 0, 0), "the gate's wait was not dropped, or the request was sent");
        let logs = module.take_logs();
        assert!(logs.iter().any(|line| line.message.contains("its limits gave it no place in time")), "{logs:?}");
    });
}

#[test]
fn an_unnamed_request_with_a_counted_and_an_uncounted_call_in_flight_is_refused() {
    on_listen_fires_runtime(async {
        let (slow, _) = serve(200, Duration::ZERO).await;
        let (quick, accepted) = serve(200, Duration::ZERO).await;
        let gate = Arc::new(Fake::holding("credential-a"));
        let module = load_for_the_users_host();
        let counted_call = tokio::task::spawn_local({
            let (module, limits, envelope) = (module.clone(), counted(&gate), fetch(slow));
            async move { call_limited(&module, &envelope, "1 getRelated", limits).await }
        });
        until("the counted call's request asks its gate", || gate.waiting() == 1).await;
        let untagged = format!(r#"{{"url":"http://{quick}/hello","untagged":true}}"#);
        let answer = call_limited(&module, &untagged, "2 getRelated", RequestLimits::NotCounted).await.unwrap();
        assert!(answer.contains("names no call, and calls counted under different limits are in flight"), "{answer}");
        assert_eq!((accepted.get(), gate.asked()), (0, 1), "the unnamed request was sent, or asked the counted call's gate");
        gate.release();
        assert_eq!(counted_call.await.unwrap().unwrap(), "hi");
    });
}

#[test]
fn a_429_with_retry_after_is_reported_to_the_gate_before_the_place_is_released() {
    on_listen_fires_runtime(async {
        let (address, _) = serve(429, Duration::ZERO).await;
        let gate = Arc::new(Fake::new("k"));
        let module = load_for_the_users_host();
        assert_eq!(call_limited(&module, &fetch(address), "1 getRelated", counted(&gate)).await.unwrap(), "hi");
        assert_eq!(gate.events(), ["answered 429 Some(\"1\")", "released"]);
    });
}

#[test]
fn an_unnamed_request_with_calls_of_two_keys_in_flight_is_refused() {
    on_listen_fires_runtime(async {
        let (slow, _) = serve(200, Duration::from_millis(2_000)).await;
        let (quick, accepted) = serve(200, Duration::ZERO).await;
        let (a, b) = (Arc::new(Fake::new("credential-a")), Arc::new(Fake::new("credential-b")));
        let module = load_for_the_users_host();
        let first = tokio::task::spawn_local({
            let (module, limits, envelope) = (module.clone(), counted(&a), fetch(slow));
            async move { call_limited(&module, &envelope, "1 getRelated", limits).await }
        });
        until("the first call's request asks its gate", || a.asked() == 1).await;
        let untagged = format!(r#"{{"url":"http://{quick}/hello","untagged":true}}"#);
        let answer = call_limited(&module, &untagged, "2 getRelated", counted(&b)).await.unwrap();
        assert!(answer.contains("names no call, and calls counted under different limits are in flight"), "{answer}");
        assert_eq!((accepted.get(), b.asked(), a.asked()), (0, 0, 1), "a refused request asked a gate or was sent");
        assert_eq!(first.await.unwrap().unwrap(), "hi");
        // Calls that share a key may share an unnamed request: it is counted under that key.
        let same = Arc::new(Fake::new("credential-a"));
        let first = tokio::task::spawn_local({
            let (module, limits, envelope) = (module.clone(), counted(&a), fetch(slow));
            async move { call_limited(&module, &envelope, "3 getRelated", limits).await }
        });
        until("the third call's request asks its gate", || a.asked() == 2).await;
        assert_eq!(call_limited(&module, &untagged, "4 getRelated", counted(&same)).await.unwrap(), "hi");
        assert_eq!(accepted.get(), 1);
        assert_eq!(same.asked() + a.asked(), 3, "the unnamed request asked one of the two gates that share its key");
        assert_eq!(first.await.unwrap().unwrap(), "hi");
    });
}

#[test]
fn a_waiting_request_ends_when_its_call_passes_its_deadline() {
    on_listen_fires_runtime(async {
        let (address, accepted) = serve(200, Duration::ZERO).await;
        let gate = Arc::new(Fake::holding("k"));
        let loading = Loading { call_deadline: Duration::from_secs(1), ..Loading::new(the_users_host(), declares_state_and_files()) };
        let module = load(loading);
        let began = Instant::now();
        let answer = call_limited(&module, &fetch(address), "1 getRelated", counted(&gate)).await;
        assert_eq!(answer.unwrap_err(), ComponentError::TimedOut(Duration::from_secs(1)));
        until("the waiting request is dropped", || gate.waiting() == 0).await;
        assert_eq!(accepted.get(), 0);
        let by = gate.by.lock().unwrap()[0];
        assert!(by <= began + Duration::from_secs(1) + Duration::from_millis(500), "the wait was asked to last past the call's deadline: {:?}", by.duration_since(began));
        assert!(by < began + Duration::from_secs(60), "the wait was not held to the call's end");
    });
}

#[test]
fn no_more_than_8_requests_of_one_call_ask_at_once() {
    on_listen_fires_runtime(async {
        let (address, accepted) = serve(200, Duration::ZERO).await;
        let gate = Arc::new(Fake::holding("k"));
        let module = load_for_the_users_host();
        let envelope = format!(r#"{{"url":"http://{address}/hello","fan":20}}"#);
        let calling = tokio::task::spawn_local({
            let (module, limits) = (module.clone(), counted(&gate));
            async move { call_limited(&module, &envelope, "1 getRelated", limits).await }
        });
        until("8 requests ask", || gate.waiting() == 8).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!((gate.waiting(), gate.asked()), (8, 8), "more than 8 asked at once");
        assert_eq!(accepted.get(), 0);
        gate.release();
        assert_eq!(calling.await.unwrap().unwrap(), vec!["hi"; 20].join(","));
        assert_eq!(gate.asked(), 20);
        assert_eq!(gate.most_waiting.load(Ordering::SeqCst), 8);
    });
}

#[test]
fn a_call_not_counted_never_asks_a_gate() {
    on_listen_fires_runtime(async {
        let (slow, _) = serve(200, Duration::from_millis(500)).await;
        let (quick, accepted) = serve(200, Duration::ZERO).await;
        let gate = Arc::new(Fake::holding("k"));
        let module = load_for_the_users_host();
        // A counted call's request waits at its gate while a call not counted, named in its own requests, is answered.
        let counted_call = tokio::task::spawn_local({
            let (module, limits, envelope) = (module.clone(), counted(&gate), fetch(slow));
            async move { call_limited(&module, &envelope, "1 getRelated", limits).await }
        });
        until("the counted call's request asks its gate", || gate.waiting() == 1).await;
        assert_eq!(call_limited(&module, &fetch(quick), "2 getRelated", RequestLimits::NotCounted).await.unwrap(), "hi");
        assert_eq!((accepted.get(), gate.asked()), (1, 1), "the call not counted asked the gate");
        gate.release();
        assert_eq!(counted_call.await.unwrap().unwrap(), "hi");
        assert_eq!(gate.asked(), 1);
    });
}

#[test]
fn a_request_dropped_while_it_waits_for_its_gate_leaves_no_place_held() {
    on_listen_fires_runtime(async {
        let (address, accepted) = serve(200, Duration::ZERO).await;
        let gate = Arc::new(Fake { spawning: true, ..Fake::holding("k") });
        let loading = Loading { call_deadline: Duration::from_secs(1), ..Loading::new(the_users_host(), declares_state_and_files()) };
        let module = load(loading);
        let answer = call_limited(&module, &fetch(address), "1 getRelated", counted(&gate)).await;
        assert_eq!(answer.unwrap_err(), ComponentError::TimedOut(Duration::from_secs(1)));
        until("the waiting request is dropped", || gate.waiting() == 0).await;
        // The limiter grants it afterwards: nobody is left to take it.
        gate.release();
        until("the late place is granted", || gate.granted.load(Ordering::SeqCst) == 1).await;
        until("the late place is dropped", || gate.held() == 0).await;
        assert_eq!(gate.abandoned.load(Ordering::SeqCst), 1);
        assert_eq!(gate.events(), ["released"]);
        assert_eq!(accepted.get(), 0);
    });
}

/// What the module's log says of a request refused because its call already has as many waiting as it may.
const TOO_MANY_WAITING: &str = "requests of its call were already waiting for a place";

#[test]
fn no_more_than_256_requests_of_one_call_wait_for_a_place_and_the_rest_are_refused_at_once() {
    on_listen_fires_runtime(async {
        let (address, accepted) = serve(200, Duration::ZERO).await;
        let gate = Arc::new(Fake::holding("k"));
        let module = load_for_the_users_host();
        let thousand = format!(r#"{{"url":"http://{address}/hello","fan":1000}}"#);
        let answer = call_limited(&module, &thousand, "1 getRelated", counted(&gate)).await.unwrap();
        let failure: serde_json::Value = serde_json::from_str(&answer).unwrap();
        assert_eq!(failure["code"], CONNECTION_LIMIT_REACHED, "{answer}");
        let logs = module.take_logs();
        let refused = logs.iter().filter(|line| line.message.contains(TOO_MANY_WAITING)).count();
        assert_eq!(refused, 1000 - 256, "the host let more or fewer than 256 wait: {:?}", logs.last());
        until("the call's waiting requests are dropped with it", || gate.waiting() == 0).await;
        assert_eq!((gate.held(), accepted.get()), (0, 0));
        // Every waiting place came back with the call: the next call's 256 all wait, and are sent once the gate opens.
        let calling = tokio::task::spawn_local({
            let (module, limits, envelope) = (module.clone(), counted(&gate), format!(r#"{{"url":"http://{address}/hello","fan":256}}"#));
            async move { call_limited(&module, &envelope, "2 getRelated", limits).await }
        });
        until("8 of them ask", || gate.waiting() == 8).await;
        gate.release();
        assert_eq!(calling.await.unwrap().unwrap(), vec!["hi"; 256].join(","));
        assert!(!module.take_logs().iter().any(|line| line.message.contains(TOO_MANY_WAITING)));
    });
}
