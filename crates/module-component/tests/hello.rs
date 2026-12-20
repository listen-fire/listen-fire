// The hello fixture (tests/fixture/hello), a TypeScript module using the
// global `fetch` and `setTimeout`, run in process on the runtime listen-fire
// itself uses: one thread, a `LocalSet`, the module held in an `Rc`.

use std::cell::Cell;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::Command;
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use module_component::{ComponentError, ComponentModule, Loading, Origin, Reaches};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// Builds the fixture once per test binary, with module-kit's tools.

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

/// What the test server was sent.
struct Asked {
    method: String,
    content_type: String,
    body: String,
    /// The call a request names (`x-listen-fire-kit-call`), and the id the module named it by (`lf-call`).
    labelled: String,
    lf_call: String,
}

/// What the test server answers: a status (a 429 asks to wait a second) and a body.
type Answer = (u16, String);

/// A server on 127.0.0.1 answering each request `answer(asked, nth)` (`nth`
/// counts connections from 1), but only once `together` requests have
/// arrived, so calls that cannot overlap never finish. The count is of
/// connections it accepted.
async fn serve(answer: fn(&Asked, usize) -> Answer, together: usize) -> (SocketAddr, Rc<Cell<usize>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let gate = Rc::new(tokio::sync::Barrier::new(together));
    let accepted = Rc::new(Cell::new(0));
    let counted = accepted.clone();
    tokio::task::spawn_local(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            counted.set(counted.get() + 1);
            let nth = counted.get();
            let gate = gate.clone();
            tokio::task::spawn_local(async move {
                let mut request = Vec::new();
                let mut buffer = [0u8; 1024];
                let head_end = loop {
                    if let Some(at) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                        break at + 4;
                    }
                    let read = socket.read(&mut buffer).await.unwrap();
                    if read == 0 {
                        return;
                    }
                    request.extend_from_slice(&buffer[..read]);
                };
                let head = String::from_utf8_lossy(&request[..head_end]).into_owned();
                let header = |name: &str| {
                    head.lines()
                        .find_map(|line| line.split_once(':').filter(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_owned()))
                        .unwrap_or_default()
                };
                let length: usize = header("content-length").parse().unwrap_or(0);
                while request.len() < head_end + length {
                    let read = socket.read(&mut buffer).await.unwrap();
                    if read == 0 {
                        return;
                    }
                    request.extend_from_slice(&buffer[..read]);
                }
                let asked = Asked {
                    method: head.split(' ').next().unwrap_or_default().to_owned(),
                    content_type: header("content-type"),
                    body: String::from_utf8(request[head_end..head_end + length].to_vec()).unwrap(),
                    labelled: header(LABEL),
                    lf_call: header("lf-call"),
                };
                gate.wait().await;
                let (status, body) = answer(&asked, nth);
                let wait = if status == 429 { "retry-after: 1\r\n" } else { "" };
                let response = format!("HTTP/1.1 {status} X\r\n{wait}content-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
                socket.write_all(response.as_bytes()).await.unwrap();
            });
        }
    });
    (address, accepted)
}

const LABEL: &str = "x-listen-fire-kit-call";

/// What a request said of its call: `<x-listen-fire-kit-call>|<lf-call>`.
fn labels(asked: &Asked, _: usize) -> Answer {
    (200, format!("{}|{}", asked.labelled, asked.lf_call))
}

async fn labelled(module: &ComponentModule, envelope: &str, label: &'static str) -> Result<String, ComponentError> {
    let header = (module_component::HeaderName::from_static(LABEL), module_component::HeaderValue::from_static(label));
    let calling = module_component::Calling { tenant: "t", envelope: envelope.as_bytes(), header: Some(header), lending: module_component::Lending::refusing("none"), files: module_component::FilesLending::not_lent("records.list"), limits: module_component::RequestLimits::NotCounted, lent: None };
    module.call_with(calling).await.map(|answer| String::from_utf8(answer).unwrap())
}

#[test]
fn each_of_two_calls_at_once_labels_its_own_requests_and_an_unlabelled_call_sends_none() {
    let wasm = hello_wasm();
    on_listen_fires_runtime(async {
        // Neither request is answered until both have arrived, so the two calls overlap.
        let (address, _) = serve(labels, 2).await;
        let module = Rc::new(ComponentModule::load(&wasm, Loading::new(the_users_host(), declares_state_and_files())).unwrap());
        let caller = |label: &'static str| {
            let module = module.clone();
            tokio::task::spawn_local(async move { labelled(&module, &fetch(address), label).await })
        };
        let (a, b) = (caller("1 getRelated"), caller("2 createRecord"));
        let answers = tokio::time::timeout(Duration::from_secs(20), async { (a.await.unwrap(), b.await.unwrap()) }).await.expect("the calls did not overlap");
        assert_eq!((answers.0.unwrap(), answers.1.unwrap()), ("1 getRelated|".to_owned(), "2 createRecord|".to_owned()));
        let (address, _) = serve(labels, 1).await;
        assert_eq!(call(&module, "t", &fetch(address)).await.unwrap(), "|");
        let global_fetch = format!(r#"{{"url":"http://{address}/hello","untagged":true}}"#);
        assert_eq!(labelled(&module, &global_fetch, "3 getRelated").await.unwrap(), "|", "a request made with the global fetch names no call");
    });
}

#[test]
fn a_labelled_call_keeps_the_users_base_url() {
    let wasm = hello_wasm();
    on_listen_fires_runtime(async {
        let loading = Loading { base_url_override: Some("http://127.0.0.1:9/fake".to_owned()), ..Loading::new(the_users_host(), declares_state_and_files()) };
        let module = ComponentModule::load(&wasm, loading).unwrap();
        assert_eq!(labelled(&module, r#"{"config":true}"#, "1 describe").await.unwrap(), "http://127.0.0.1:9/fake");
        let without = ComponentModule::load(&wasm, Loading::new(the_users_host(), declares_state_and_files())).unwrap();
        assert_eq!(labelled(&without, r#"{"config":true}"#, "1 describe").await.unwrap(), "(none)");
    });
}

fn hi(_: &Asked, _: usize) -> Answer {
    (200, "hi".to_owned())
}

fn fetch(address: SocketAddr) -> String {
    format!(r#"{{"url":"http://{address}/hello"}}"#)
}

/// Reaches whichever loopback port the test's server bound.
fn the_users_host() -> Reaches {
    Reaches { declared: vec![], origins: every_port_of_loopback(), address_field: None, any_host: false }
}

fn airtable_only() -> Reaches {
    Reaches { declared: vec!["api.airtable.com".to_owned()], origins: Vec::new(), address_field: None, any_host: false }
}

async fn call(module: &ComponentModule, tenant: &str, envelope: &str) -> Result<String, ComponentError> {
    module.call(tenant, envelope.as_bytes()).await.map(|answer| String::from_utf8(answer).unwrap())
}

#[test]
fn hello_fetches_through_the_host() {
    let wasm = hello_wasm();
    on_listen_fires_runtime(async {
        let (address, _) = serve(hi, 1).await;
        let module = ComponentModule::load(&wasm, Loading::new(the_users_host(), declares_state_and_files())).unwrap();
        assert_eq!(call(&module, "tenant-a", &fetch(address)).await.unwrap(), "hi");
        let logs = module.take_logs();
        assert_eq!(logs.len(), 1, "{logs:?}");
        assert!(logs[0].message.contains("tenant-a"), "{logs:?}");
    });
}

#[test]
fn hello_posts_a_body_through_the_host() {
    let wasm = hello_wasm();
    on_listen_fires_runtime(async {
        let (address, _) = serve(|asked, _| (200, format!("{} {} {} ✓", asked.method, asked.content_type, asked.body)), 1).await;
        let module = ComponentModule::load(&wasm, Loading::new(the_users_host(), declares_state_and_files())).unwrap();
        let body = r#"{"name":"Zoë 🌍"}"#;
        let envelope = format!(r#"{{"url":"http://{address}/hello","body":{}}}"#, json_string(body));
        assert_eq!(call(&module, "tenant-a", &envelope).await.unwrap(), format!("POST application/json {body} ✓"));
    });
}

/// `text` as a JSON string (it holds no control characters).
fn json_string(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

#[test]
fn an_unlisted_host_is_refused_by_name() {
    let wasm = hello_wasm();
    on_listen_fires_runtime(async {
        let (address, accepted) = serve(hi, 1).await;
        let module = ComponentModule::load(&wasm, Loading::new(airtable_only(), declares_state_and_files())).unwrap();
        let envelope = format!(r#"{{"url":"http://{address}/hello","retrying":true}}"#);
        assert_eq!(
            call(&module, "tenant-a", &envelope).await.unwrap(),
            format!(r#"{{"error":"this module may not reach {address}: the host refused the request","code":"LF_POLICY_REFUSAL","attempts":1}}"#)
        );
        assert_eq!(accepted.get(), 0);
    });
}

#[test]
fn a_url_handed_to_the_host_may_reach_only_what_the_module_may() {
    let wasm = hello_wasm();
    let reaches = Reaches { declared: vec!["api.airtable.com".to_owned()], origins: Origin::of("http://127.0.0.1:5123").into_iter().collect(), address_field: None, any_host: false };
    let module = ComponentModule::load(&wasm, Loading::new(reaches, declares_state_and_files())).unwrap();
    let may = |url: &str| module.may_reach(&url.parse().unwrap(), None);
    assert!(may("https://api.airtable.com/v0/file"));
    assert!(may("http://127.0.0.1:5123/file"));
    // The address the answering call's credential lends: its own, and no other call's.
    let call = Origin::of("http://127.0.0.1:6001/api");
    assert!(module.may_reach(&"http://127.0.0.1:6001/file".parse().unwrap(), call.as_ref()));
    assert!(!may("http://127.0.0.1:6001/file"), "a URL no call answered is not lent a credential's address");
    assert!(!module.may_reach(&"http://127.0.0.1:6002/file".parse().unwrap(), call.as_ref()));
    assert!(!may("http://127.0.0.1:5124/file"), "another port of the lent address's host");
    assert!(!may("https://127.0.0.1:5123/file"), "another scheme on the lent address's host and port");
    assert!(!may("http://api.airtable.com/v0/file"));
    assert!(!may("http://localhost:5123/file"));
    // wasi:http carries http and https only: a socket or another scheme is
    // nothing the module could fetch, whatever host it names.
    assert!(!may("http+unix://127.0.0.1/file"));
    assert!(!may("ftp://127.0.0.1/file"));
}

#[test]
fn a_url_handed_to_the_host_may_reach_any_host_when_the_module_may() {
    let wasm = hello_wasm();
    let reaches = Reaches { declared: vec!["api.attio.com".to_owned()], origins: Origin::of("http://127.0.0.1:5123").into_iter().collect(), address_field: None, any_host: true };
    let module = ComponentModule::load(&wasm, Loading::new(reaches, declares_state_and_files())).unwrap();
    let may = |url: &str| module.may_reach(&url.parse().unwrap(), None);
    assert!(may("https://api.attio.com/v2/files/1"));
    assert!(may("https://files.example/signed?token=1"));
    assert!(may("http://127.0.0.1:5123/file"));
    assert!(!may("http://files.example/signed"));
    assert!(!may("https://files.example:8443/signed"));
    assert!(!may("ftp://files.example/file"));
    let named_only = Reaches { declared: vec!["api.attio.com".to_owned()], origins: Origin::of("http://127.0.0.1:5123").into_iter().collect(), address_field: None, any_host: false };
    let module = ComponentModule::load(&wasm, Loading::new(named_only, declares_state_and_files())).unwrap();
    assert!(!module.may_reach(&"https://files.example/signed".parse().unwrap(), None), "a module that names its hosts only is refused every other");
}

#[test]
fn a_module_that_reaches_any_host_is_refused_plain_http_when_it_fetches() {
    let wasm = hello_wasm();
    on_listen_fires_runtime(async {
        let (address, accepted) = serve(hi, 1).await;
        let module = ComponentModule::load(&wasm, Loading::new(Reaches { declared: vec![], origins: Vec::new(), address_field: None, any_host: true }, declares_state_and_files())).unwrap();
        let answer = call(&module, "tenant-a", &fetch(address)).await.unwrap();
        assert!(answer.contains("LF_POLICY_REFUSAL"), "{answer}");
        assert_eq!(accepted.get(), 0);
    });
}

#[test]
fn a_declared_host_is_refused_over_plain_http() {
    let wasm = hello_wasm();
    on_listen_fires_runtime(async {
        let (address, accepted) = serve(hi, 1).await;
        let module = ComponentModule::load(&wasm, Loading::new(Reaches { declared: vec!["127.0.0.1".to_owned()], origins: Vec::new(), address_field: None, any_host: false }, declares_state_and_files())).unwrap();
        let answer = call(&module, "tenant-a", &fetch(address)).await.unwrap();
        assert!(answer.contains("LF_POLICY_REFUSAL"), "{answer}");
        assert_eq!(accepted.get(), 0);
    });
}

#[test]
fn user_info_does_not_pass_for_an_allowed_host() {
    let wasm = hello_wasm();
    on_listen_fires_runtime(async {
        let (address, accepted) = serve(hi, 1).await;
        let module = ComponentModule::load(&wasm, Loading::new(airtable_only(), declares_state_and_files())).unwrap();
        let envelope = format!(r#"{{"url":"http://api.airtable.com:1@{address}/hello"}}"#);
        let answer = call(&module, "tenant-a", &envelope).await.unwrap();
        // wasmtime refuses an authority with user info when the request is
        // built (`set-authority` fails), before any policy check: never sent.
        assert!(answer.starts_with(r#"{"error":"#), "{answer}");
        assert_eq!(accepted.get(), 0);
    });
}

#[test]
fn two_calls_at_once_both_answer() {
    let wasm = hello_wasm();
    on_listen_fires_runtime(async {
        // Neither request is answered until both have arrived: two callers
        // that queued behind each other would never finish.
        let (address, _) = serve(hi, 2).await;
        let module = Rc::new(ComponentModule::load(&wasm, Loading::new(the_users_host(), declares_state_and_files())).unwrap());
        let caller = |tenant: &'static str| {
            let module = module.clone();
            tokio::task::spawn_local(async move { call(&module, tenant, &fetch(address)).await })
        };
        let (a, b) = (caller("tenant-a"), caller("tenant-b"));
        let answers = tokio::time::timeout(Duration::from_secs(20), async { (a.await.unwrap(), b.await.unwrap()) })
            .await
            .expect("the second caller's call never started while the first's waited");
        assert_eq!((answers.0.unwrap(), answers.1.unwrap()), ("hi".to_owned(), "hi".to_owned()));
    });
}

#[test]
fn a_429_waits_and_retries_without_stalling_another_call() {
    let wasm = hello_wasm();
    on_listen_fires_runtime(async {
        let (address, accepted) = serve(|_, nth| if nth == 1 { (429, "slow down".to_owned()) } else { (200, "hi".to_owned()) }, 1).await;
        let module = Rc::new(ComponentModule::load(&wasm, Loading::new(the_users_host(), declares_state_and_files())).unwrap());
        let started = Instant::now();
        let limited = tokio::task::spawn_local({
            let module = module.clone();
            let envelope = format!(r#"{{"url":"http://{address}/limited","retrying":true}}"#);
            async move { (call(&module, "tenant-a", &envelope).await, started.elapsed()) }
        });
        // Once the 429 is in, the module sleeps on Retry-After's second.
        while accepted.get() == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(call(&module, "tenant-b", r#"{"echo":"meanwhile"}"#).await.unwrap(), "meanwhile");
        let echoed = started.elapsed();
        let (answer, retried) = limited.await.unwrap();
        assert_eq!(answer.unwrap(), "hi");
        assert_eq!(accepted.get(), 2);
        assert!(retried >= Duration::from_secs(1), "the retry did not wait for Retry-After: {retried:?}");
        assert!(echoed < Duration::from_millis(900), "the other call waited for the retry: {echoed:?}");
    });
}

#[test]
fn a_trap_is_a_retryable_fault_and_the_next_call_reloads() {
    let wasm = hello_wasm();
    on_listen_fires_runtime(async {
        let module = ComponentModule::load(&wasm, Loading::new(the_users_host(), declares_state_and_files())).unwrap();
        assert_eq!(call(&module, "t", r#"{"echo":"before"}"#).await.unwrap(), "before");
        let crashed = call(&module, "t", r#"{"trap":true}"#).await.unwrap_err();
        assert!(matches!(crashed, ComponentError::Crashed(_)), "{crashed:?}");
        // A trapped instance cannot be entered again: an answer is a fresh one's.
        assert_eq!(call(&module, "t", r#"{"echo":"after"}"#).await.unwrap(), "after");
    });
}

#[test]
fn a_looping_call_times_out_without_holding_the_thread() {
    let wasm = hello_wasm();
    on_listen_fires_runtime(async {
        let loading = Loading { call_deadline: Duration::from_millis(500), ..Loading::new(the_users_host(), declares_state_and_files()) };
        let module = Rc::new(ComponentModule::load(&wasm, loading).unwrap());
        // Instantiating holds the thread as it compiles; the loop is what is timed.
        assert_eq!(call(&module, "t", r#"{"echo":"before"}"#).await.unwrap(), "before");
        let looping = tokio::task::spawn_local({
            let module = module.clone();
            async move { call(&module, "t", r#"{"loop":true}"#).await }
        });
        tokio::task::yield_now().await;
        let slept = Instant::now();
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(slept.elapsed() < Duration::from_millis(400), "the loop held the thread: {:?}", slept.elapsed());
        assert_eq!(looping.await.unwrap().unwrap_err(), ComponentError::TimedOut(Duration::from_millis(500)));
        assert_eq!(call(&module, "t", r#"{"echo":"after"}"#).await.unwrap(), "after");
    });
}

#[test]
fn a_call_that_times_out_waiting_costs_no_call_answered_before_and_its_copy_is_replaced() {
    let wasm = hello_wasm();
    on_listen_fires_runtime(async {
        // Never answered: two requests must arrive before the server answers either.
        let (address, accepted) = serve(hi, 2).await;
        let loading = Loading { call_deadline: Duration::from_millis(500), ..Loading::new(the_users_host(), declares_state_and_files()) };
        let module = Rc::new(ComponentModule::load(&wasm, loading).unwrap());
        assert_eq!(call(&module, "t", r#"{"count":true}"#).await.unwrap(), "1");
        let waiting = tokio::task::spawn_local({
            let module = module.clone();
            async move { call(&module, "tenant-a", &fetch(address)).await }
        });
        while accepted.get() == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let meanwhile = tokio::task::spawn_local({
            let module = module.clone();
            async move { call(&module, "tenant-b", r#"{"echo":"meanwhile"}"#).await }
        });
        assert_eq!(meanwhile.await.unwrap().unwrap(), "meanwhile");
        assert_eq!(waiting.await.unwrap().unwrap_err(), ComponentError::TimedOut(Duration::from_millis(500)));
        // A fresh instance: the one whose call passed its deadline was dropped, its count with it.
        assert_eq!(call(&module, "t", r#"{"count":true}"#).await.unwrap(), "1");
    });
}

/// E17: a call whose code computes and waits by turns runs past its deadline. It is stopped then, not
/// left running on the caller's thread: no round of it is logged after, and its copy is gone.
#[test]
fn a_call_that_computes_past_its_deadline_is_stopped_then() {
    let wasm = hello_wasm();
    on_listen_fires_runtime(async {
        let loading = Loading { call_deadline: Duration::from_millis(500), ..Loading::new(the_users_host(), declares_state_and_files()) };
        let module = Rc::new(ComponentModule::load(&wasm, loading).unwrap());
        assert_eq!(call(&module, "t", r#"{"echo":"before"}"#).await.unwrap(), "before");
        assert_eq!(call(&module, "t", r#"{"spinwait":true}"#).await.unwrap_err(), ComponentError::TimedOut(Duration::from_millis(500)));
        let at_deadline = module.take_logs().len();
        tokio::time::sleep(Duration::from_millis(500)).await;
        let after = module.take_logs();
        eprintln!("{at_deadline} rounds by the deadline; after it: {after:?}");
        assert!(at_deadline > 0, "the call computed before its deadline");
        assert_eq!(after, Vec::new(), "no round ran after the deadline");
        assert_eq!(module.instances(), module_component::InstanceCount { made: 1, alive: 0 });
        assert_eq!(call(&module, "t", r#"{"echo":"after"}"#).await.unwrap(), "after");
    });
}

/// A server on 127.0.0.1 answering `late` to every request, `delay` after it arrived.
async fn serve_after(delay: Duration) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::task::spawn_local(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            tokio::task::spawn_local(async move {
                let mut request = Vec::new();
                let mut buffer = [0u8; 1024];
                while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                    let read = socket.read(&mut buffer).await.unwrap();
                    if read == 0 {
                        return;
                    }
                    request.extend_from_slice(&buffer[..read]);
                }
                tokio::time::sleep(delay).await;
                let _ = socket.write_all(b"HTTP/1.1 200 X\r\ncontent-length: 4\r\nconnection: close\r\n\r\nlate").await;
            });
        }
    });
    address
}

/// A server that takes every request and never answers one.
async fn serve_never() -> (SocketAddr, Rc<Cell<usize>>) {
    serve(hi, usize::MAX).await
}

/// `module`'s instances once at most `alive` of them run, or two seconds have passed.
async fn alive_down_to(module: &ComponentModule, alive: usize) -> module_component::InstanceCount {
    let until = Instant::now() + Duration::from_secs(2);
    loop {
        let count = module.instances();
        if count.alive <= alive || Instant::now() > until {
            return count;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn another_ran_past(seconds: u64) -> ComponentError {
    ComponentError::Crashed(format!("another call on this copy of the module ran past its {seconds}s deadline, so the copy was stopped"))
}

/// E18: a call that waits past its deadline leaves its neighbour alone. The neighbour, answered a moment
/// after that deadline, is answered; a call made meanwhile is served by a fresh copy; the old copy is
/// stopped as the neighbour ends.
#[test]
fn a_call_past_its_deadline_leaves_its_neighbour_to_answer_and_its_copy_ends_with_the_neighbour() {
    let wasm = hello_wasm();
    on_listen_fires_runtime(async {
        let (never, accepted) = serve_never().await;
        // The neighbour starts 1.2 s in and is answered about 2.45 s in: alive 0.45 s past the waiting call's
        // deadline, and 0.75 s within its own.
        let slow = serve_after(Duration::from_millis(1_200)).await;
        let loading = Loading { call_deadline: Duration::from_secs(2), ..Loading::new(the_users_host(), declares_state_and_files()) };
        let module = Rc::new(ComponentModule::load(&wasm, loading).unwrap());
        assert_eq!(call(&module, "t", r#"{"count":true}"#).await.unwrap(), "1");
        let spawn = |envelope: String| {
            let module = module.clone();
            tokio::task::spawn_local(async move { call(&module, "t", &envelope).await })
        };
        let waiting = spawn(fetch(never));
        while accepted.get() == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        tokio::time::sleep(Duration::from_millis(1_200)).await;
        let neighbour = spawn(fetch(slow));
        assert_eq!(waiting.await.unwrap().unwrap_err(), ComponentError::TimedOut(Duration::from_secs(2)));
        assert_eq!(call(&module, "t", r#"{"count":true}"#).await.unwrap(), "1", "a call made after the deadline is served by a fresh copy");
        assert_eq!(module.instances(), module_component::InstanceCount { made: 2, alive: 2 }, "the old copy is still serving its neighbour");
        assert_eq!(neighbour.await.unwrap().unwrap(), "late", "the neighbour was answered");
        assert_eq!(alive_down_to(&module, 1).await, module_component::InstanceCount { made: 2, alive: 1 }, "the old copy was stopped as its last call ended");
        assert_eq!(call(&module, "t", r#"{"count":true}"#).await.unwrap(), "2", "the fresh copy is kept");
    });
}

/// E18: code of a call past its deadline that computes and waits by turns runs on while a neighbour is
/// in flight on its copy, and not after: once the neighbour ends, the copy is stopped and no round of the
/// late call is logged.
#[test]
fn a_late_call_runs_on_during_the_drain_and_never_after_its_copy_is_stopped() {
    let wasm = hello_wasm();
    on_listen_fires_runtime(async {
        let slow = serve_after(Duration::from_millis(600)).await;
        let loading = Loading { call_deadline: Duration::from_secs(1), ..Loading::new(the_users_host(), declares_state_and_files()) };
        let module = Rc::new(ComponentModule::load(&wasm, loading).unwrap());
        assert_eq!(call(&module, "t", r#"{"echo":"before"}"#).await.unwrap(), "before");
        let spinning = tokio::task::spawn_local({
            let module = module.clone();
            async move { call(&module, "t", r#"{"spinwait":true}"#).await }
        });
        tokio::time::sleep(Duration::from_millis(600)).await;
        let neighbour = tokio::task::spawn_local({
            let module = module.clone();
            async move { call(&module, "t", &fetch(slow)).await }
        });
        let rounds = |module: &ComponentModule| module.take_logs().into_iter().filter(|line| line.message.starts_with("spinwait round")).count();
        assert_eq!(spinning.await.unwrap().unwrap_err(), ComponentError::TimedOut(Duration::from_secs(1)));
        let by_deadline = rounds(&module);
        assert_eq!(neighbour.await.unwrap().unwrap(), "late", "the neighbour was answered");
        let during_drain = rounds(&module);
        assert_eq!(alive_down_to(&module, 0).await.alive, 0, "the copy was stopped as its neighbour ended");
        rounds(&module);
        tokio::time::sleep(Duration::from_millis(500)).await;
        let after = rounds(&module);
        eprintln!("rounds by the deadline {by_deadline}, during the drain {during_drain}, after the copy was stopped {after}");
        assert!(by_deadline > 0, "the call computed before its deadline");
        assert!(during_drain > 0, "the late call's code ran on while its neighbour was in flight");
        assert_eq!(after, 0, "no round ran after the copy was stopped");
    });
}

/// A server that takes every request, never answers one, and notes when a connection to it was closed.
async fn serve_noting_close() -> (SocketAddr, Rc<Cell<Option<Instant>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let closed = Rc::new(Cell::new(None));
    let noted = closed.clone();
    tokio::task::spawn_local(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let noted = noted.clone();
            tokio::task::spawn_local(async move {
                let mut buffer = [0u8; 1024];
                while matches!(socket.read(&mut buffer).await, Ok(read) if read > 0) {}
                noted.set(Some(Instant::now()));
            });
        }
    });
    (address, closed)
}

/// E21: a call past its deadline, whose copy a neighbour keeps alive, sends no new request: one its code
/// makes after the deadline is refused. The neighbour's request goes through, and it is answered.
#[test]
fn a_request_a_call_makes_after_its_deadline_is_refused_while_its_neighbour_is_answered() {
    let wasm = hello_wasm();
    on_listen_fires_runtime(async {
        let (late, asked_late) = serve(hi, 1).await;
        let slow = serve_after(Duration::from_millis(2_500)).await;
        let loading = Loading { call_deadline: Duration::from_secs(3), ..Loading::new(the_users_host(), declares_state_and_files()) };
        let module = Rc::new(ComponentModule::load(&wasm, loading).unwrap());
        assert_eq!(call(&module, "t", r#"{"echo":"warm"}"#).await.unwrap(), "warm");
        let spawn = |envelope: String, label: &'static str| {
            let module = module.clone();
            tokio::task::spawn_local(async move { labelled(&module, &envelope, label).await })
        };
        // Its request is made 3.5 s in, half a second past its deadline.
        let late_url = format!("http://{late}/write");
        let writing = spawn(format!(r#"{{"url":"{late_url}","after":3500}}"#), "1 createRecord");
        tokio::time::sleep(Duration::from_millis(1_500)).await;
        // In flight from 1.5 s to about 4 s: alive when the late request is made, answered half a second
        // within its own deadline.
        let neighbour = spawn(fetch(slow), "2 getRelated");
        assert_eq!(writing.await.unwrap().unwrap_err(), ComponentError::TimedOut(Duration::from_secs(3)));
        assert_eq!(neighbour.await.unwrap().unwrap(), "late", "the neighbour was answered");
        let fetched = module.take_logs().iter().any(|line| line.message == format!("t fetches {late_url}"));
        eprintln!("the late call fetched: {fetched}; requests the server took from it: {}", asked_late.get());
        assert!(fetched, "the late call's code made its request after its deadline");
        assert_eq!(asked_late.get(), 0, "the request of a call past its deadline was not sent");
    });
}

/// E21: a request of a call still waiting for its answer when the call passes its deadline is cut then,
/// though a neighbour keeps its copy alive.
#[test]
fn a_request_in_flight_at_its_calls_deadline_is_cut_then() {
    let wasm = hello_wasm();
    on_listen_fires_runtime(async {
        let (never, closed) = serve_noting_close().await;
        let slow = serve_after(Duration::from_millis(2_500)).await;
        let loading = Loading { call_deadline: Duration::from_secs(3), ..Loading::new(the_users_host(), declares_state_and_files()) };
        let module = Rc::new(ComponentModule::load(&wasm, loading).unwrap());
        assert_eq!(call(&module, "t", r#"{"echo":"warm"}"#).await.unwrap(), "warm");
        let spawn = |envelope: String, label: &'static str| {
            let module = module.clone();
            tokio::task::spawn_local(async move { labelled(&module, &envelope, label).await })
        };
        let waiting = spawn(fetch(never), "1 createRecord");
        tokio::time::sleep(Duration::from_millis(1_500)).await;
        // In flight until about 4 s, a second past the waiting call's deadline.
        let neighbour = spawn(fetch(slow), "2 getRelated");
        assert_eq!(waiting.await.unwrap().unwrap_err(), ComponentError::TimedOut(Duration::from_secs(3)));
        tokio::time::sleep(Duration::from_millis(300)).await;
        let cut = closed.get().is_some();
        assert_eq!(neighbour.await.unwrap().unwrap(), "late", "the neighbour was answered");
        eprintln!("the request was cut by its call's deadline: {cut}");
        assert!(cut, "the request was still open 0.3 s after its call's deadline, while the neighbour was in flight");
    });
}

/// E18: at most two old copies of one module (the modules made from one compile) are left to their calls.
/// Three copies each have a call past its deadline while a neighbour is in flight: the oldest is stopped
/// as the third begins to drain, its neighbour failed with the text of a copy that was stopped, and the two
/// others' neighbours are answered.
#[test]
fn a_third_old_copy_stops_the_oldest_at_once() {
    let wasm = hello_wasm();
    on_listen_fires_runtime(async {
        let (never, _) = serve_never().await;
        // The neighbours start about 1.3 s in and are answered about 2.85 s in: 0.6 s past the last waiting
        // call's deadline, and 0.45 s within their own.
        let slow = serve_after(Duration::from_millis(1_500)).await;
        let loading = Loading { call_deadline: Duration::from_secs(2), ..Loading::new(the_users_host(), declares_state_and_files()) };
        let first = ComponentModule::load(&wasm, loading).unwrap();
        let refused = || module_component::Connecting::Refused("none".to_owned());
        let modules: Vec<Rc<ComponentModule>> = vec![Rc::new(first.lending(refused()).unwrap()), Rc::new(first.lending(refused()).unwrap()), Rc::new(first)];
        for module in &modules {
            assert_eq!(call(module, "t", r#"{"echo":"warm"}"#).await.unwrap(), "warm");
        }
        let spawn = |module: &Rc<ComponentModule>, envelope: String| {
            let module = module.clone();
            tokio::task::spawn_local(async move { call(&module, "t", &envelope).await })
        };
        let mut waiting = Vec::new();
        for module in &modules {
            waiting.push(spawn(module, fetch(never)));
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        tokio::time::sleep(Duration::from_millis(1_000)).await;
        let neighbours: Vec<_> = modules.iter().map(|module| spawn(module, fetch(slow))).collect();
        for waited in waiting {
            assert_eq!(waited.await.unwrap().unwrap_err(), ComponentError::TimedOut(Duration::from_secs(2)));
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(modules[0].instances().alive, 2, "two old copies are left to their neighbours");
        let mut answers = Vec::new();
        for neighbour in neighbours {
            answers.push(neighbour.await.unwrap());
        }
        assert_eq!(answers, vec![Err(another_ran_past(2)), Ok("late".to_owned()), Ok("late".to_owned())]);
        assert_eq!(alive_down_to(&modules[0], 0).await.alive, 0);
    });
}

/// Code that computes without once giving its copy's loop a turn for a whole deadline is interrupted, and
/// its copy ends at once with every call on it: a neighbour that was waiting could not have run meanwhile.
#[test]
fn a_spin_with_no_turn_for_a_whole_deadline_ends_its_copy_with_its_neighbour() {
    let wasm = hello_wasm();
    on_listen_fires_runtime(async {
        let slow = serve_after(Duration::from_millis(300)).await;
        let loading = Loading { call_deadline: Duration::from_secs(1), ..Loading::new(the_users_host(), declares_state_and_files()) };
        let module = Rc::new(ComponentModule::load(&wasm, loading).unwrap());
        assert_eq!(call(&module, "t", r#"{"count":true}"#).await.unwrap(), "1");
        let neighbour = tokio::task::spawn_local({
            let module = module.clone();
            async move { call(&module, "t", &fetch(slow)).await }
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        let started = Instant::now();
        let looping = tokio::task::spawn_local({
            let module = module.clone();
            async move { call(&module, "t", r#"{"loop":true}"#).await }
        });
        assert_eq!(looping.await.unwrap().unwrap_err(), ComponentError::TimedOut(Duration::from_secs(1)));
        let ended = started.elapsed();
        let answered = neighbour.await.unwrap();
        eprintln!("the spin ended after {ended:?}; its neighbour: {answered:?}");
        assert!(ended < Duration::from_millis(1_500), "interrupted after one deadline with no turn: {ended:?}");
        assert_eq!(answered, Err(ComponentError::TimedOut(Duration::from_secs(1))), "the neighbour could not run while the guest spun, and passed its own deadline");
        assert_eq!(alive_down_to(&module, 0).await.alive, 0, "the copy ended at once");
        assert_eq!(call(&module, "t", r#"{"count":true}"#).await.unwrap(), "1", "the next call is a fresh copy's");
    });
}

#[test]
fn a_compiled_component_is_read_back_from_the_cache() {
    let wasm = hello_wasm();
    let cache = std::env::temp_dir().join(format!("lf-component-cache-{}", std::process::id()));
    let loading = || Loading { cache_dir: Some(cache.clone()), ..Loading::new(the_users_host(), declares_state_and_files()) };
    let compiled = Instant::now();
    ComponentModule::load(&wasm, loading()).unwrap();
    let compiled = compiled.elapsed();
    let read_back = Instant::now();
    let module = ComponentModule::load(&wasm, loading()).unwrap();
    let read_back = read_back.elapsed();
    let kept = std::fs::read_dir(&cache).map(|entries| entries.count()).unwrap_or(0);
    on_listen_fires_runtime(async { assert_eq!(call(&module, "t", r#"{"echo":"cached"}"#).await.unwrap(), "cached") });
    std::fs::remove_dir_all(&cache).ok();
    assert!(kept > 0, "nothing was kept in {}", cache.display());
    assert!(read_back * 2 < compiled, "read back in {read_back:?}, compiled in {compiled:?}");
}

#[test]
fn an_unusable_cache_compiles_instead() {
    let wasm = hello_wasm();
    let loading = Loading { cache_dir: Some(PathBuf::from("not/absolute")), ..Loading::new(the_users_host(), declares_state_and_files()) };
    let module = ComponentModule::load(&wasm, loading).unwrap();
    on_listen_fires_runtime(async { assert_eq!(call(&module, "t", r#"{"echo":"compiled"}"#).await.unwrap(), "compiled") });
}

#[test]
fn the_users_base_url_is_lent_to_the_module() {
    let wasm = hello_wasm();
    on_listen_fires_runtime(async {
        let plain = ComponentModule::load(&wasm, Loading::new(the_users_host(), declares_state_and_files())).unwrap();
        assert_eq!(call(&plain, "t", r#"{"config":true}"#).await.unwrap(), "(none)");
        let loading = Loading { base_url_override: Some("http://127.0.0.1:9/airtable".to_owned()), ..Loading::new(the_users_host(), declares_state_and_files()) };
        let pointed = ComponentModule::load(&wasm, loading).unwrap();
        assert_eq!(call(&pointed, "t", r#"{"config":true}"#).await.unwrap(), "http://127.0.0.1:9/airtable");
    });
}

#[test]
fn a_missing_component_is_a_load_error() {
    let error = ComponentModule::load(std::path::Path::new("/nowhere/missing.wasm"), Loading::new(the_users_host(), declares_state_and_files())).err().unwrap();
    assert!(matches!(&error, ComponentError::Load(message) if message.contains("/nowhere/missing.wasm")), "{error:?}");
}

#[test]
fn bytes_that_are_not_a_component_are_a_load_error_saying_why() {
    let error = ComponentModule::load_bytes(b"not a module", Loading::new(the_users_host(), declares_state_and_files())).err().unwrap();
    assert!(matches!(&error, ComponentError::Load(message) if message.starts_with("compiling the component: ") && message.contains("magic header")), "{error:?}");
}

#[test]
fn a_component_in_memory_loads_and_answers() {
    let bytes = std::fs::read(hello_wasm()).unwrap();
    on_listen_fires_runtime(async {
        let (address, _) = serve(hi, 1).await;
        let module = ComponentModule::load_bytes(&bytes, Loading::new(the_users_host(), declares_state_and_files())).unwrap();
        assert_eq!(call(&module, "t", &fetch(address)).await.unwrap(), "hi");
    });
}

/// Step 5's numbers: `cargo test -p listen-fire-module-component --release -- --ignored --nocapture`.
#[test]
#[ignore = "prints timings; run by hand"]
fn timings() {
    let wasm = hello_wasm();
    on_listen_fires_runtime(async {
        let (address, _) = serve(hi, 1).await;
        let started = Instant::now();
        let module = ComponentModule::load(&wasm, Loading::new(the_users_host(), declares_state_and_files())).unwrap();
        let compiled = started.elapsed();
        let first = Instant::now();
        call(&module, "t", r#"{"echo":"x"}"#).await.unwrap();
        let first = first.elapsed();
        const CALLS: u32 = 200;
        let echoes = Instant::now();
        for _ in 0..CALLS {
            call(&module, "t", r#"{"echo":"x"}"#).await.unwrap();
        }
        let echo = echoes.elapsed() / CALLS;
        let fetches = Instant::now();
        for _ in 0..20 {
            call(&module, "t", &fetch(address)).await.unwrap();
        }
        let fetch_call = fetches.elapsed() / 20;
        println!(
            "size {} bytes; compile {compiled:?}; first call (instantiates) {first:?}; echo call {echo:?}; fetch + 50 ms wait call {fetch_call:?}",
            std::fs::metadata(&wasm).unwrap().len()
        );
    });
}

/// Airtable's cold load and a call's cost: build it first
/// (`pnpm --filter @listen-fire/airtable build:component`), then
/// `cargo test -p listen-fire-module-component --release -- --ignored --nocapture airtable`.
#[test]
#[ignore = "prints timings; run by hand"]
fn airtable_timings() {
    let wasm = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../modules/airtable/dist/airtable.wasm");
    on_listen_fires_runtime(async {
        let cache = std::env::temp_dir().join(format!("lf-airtable-cache-{}", std::process::id()));
        let loading = || Loading { cache_dir: Some(cache.clone()), ..Loading::new(airtable_only(), declares_state_and_files()) };
        let started = Instant::now();
        ComponentModule::load(&wasm, loading()).unwrap();
        let compiled = started.elapsed();
        let started = Instant::now();
        let module = ComponentModule::load(&wasm, loading()).unwrap();
        let cached = started.elapsed();
        std::fs::remove_dir_all(&cache).ok();
        let manifest = br#"{"protocolVersion":"2","method":"manifest","cacheScopeId":"<none>","params":{}}"#;
        let first = Instant::now();
        let answer = module.call("t", manifest).await.unwrap();
        let first = first.elapsed();
        assert!(answer.starts_with(br#"{"ok":true"#), "{}", String::from_utf8_lossy(&answer));
        const CALLS: u32 = 50;
        let calls = Instant::now();
        for _ in 0..CALLS {
            module.call("t", manifest).await.unwrap();
        }
        let per_call = calls.elapsed() / CALLS;
        println!(
            "airtable: size {} bytes; compile {compiled:?}; load from the cache {cached:?}; first manifest call (instantiates) {first:?}; manifest call {per_call:?}",
            std::fs::metadata(&wasm).unwrap().len()
        );
    });
}

/// The package declares state and files: each call is lent what its lending carries.
fn declares_state_and_files() -> module_component::Declared {
    module_component::Declared { state: module_component::Declaration::Declared, files: module_component::Declaration::Declared }
}
