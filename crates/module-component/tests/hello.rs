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

use module_component::{ComponentError, ComponentModule, Loading, Reaches};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// Builds the fixture once per test binary, with module-kit's tools.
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
    let calling = module_component::Calling { tenant: "t", envelope: envelope.as_bytes(), header: Some(header), lending: module_component::Lending::refusing("none") };
    module.call_with(calling).await.map(|answer| String::from_utf8(answer).unwrap())
}

#[test]
fn each_of_two_calls_at_once_labels_its_own_requests_and_an_unlabelled_call_sends_none() {
    let wasm = hello_wasm();
    on_listen_fires_runtime(async {
        // Neither request is answered until both have arrived, so the two calls overlap.
        let (address, _) = serve(labels, 2).await;
        let module = Rc::new(ComponentModule::load(&wasm, Loading::new(the_users_host())).unwrap());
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
        let loading = Loading { base_url_override: Some("http://127.0.0.1:9/fake".to_owned()), ..Loading::new(the_users_host()) };
        let module = ComponentModule::load(&wasm, loading).unwrap();
        assert_eq!(labelled(&module, r#"{"config":true}"#, "1 describe").await.unwrap(), "http://127.0.0.1:9/fake");
        let without = ComponentModule::load(&wasm, Loading::new(the_users_host())).unwrap();
        assert_eq!(labelled(&without, r#"{"config":true}"#, "1 describe").await.unwrap(), "(none)");
    });
}

fn hi(_: &Asked, _: usize) -> Answer {
    (200, "hi".to_owned())
}

fn fetch(address: SocketAddr) -> String {
    format!(r#"{{"url":"http://{address}/hello"}}"#)
}

/// Reaches the test server as the user's own base URL would let it.
fn the_users_host() -> Reaches {
    Reaches { declared: vec![], user: vec!["127.0.0.1".to_owned()], origins: Vec::new() }
}

fn airtable_only() -> Reaches {
    Reaches { declared: vec!["api.airtable.com".to_owned()], user: vec![], origins: Vec::new() }
}

async fn call(module: &ComponentModule, tenant: &str, envelope: &str) -> Result<String, ComponentError> {
    module.call(tenant, envelope.as_bytes()).await.map(|answer| String::from_utf8(answer).unwrap())
}

#[test]
fn hello_fetches_through_the_host() {
    let wasm = hello_wasm();
    on_listen_fires_runtime(async {
        let (address, _) = serve(hi, 1).await;
        let module = ComponentModule::load(&wasm, Loading::new(the_users_host())).unwrap();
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
        let module = ComponentModule::load(&wasm, Loading::new(the_users_host())).unwrap();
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
        let module = ComponentModule::load(&wasm, Loading::new(airtable_only())).unwrap();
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
    let reaches = Reaches { declared: vec!["api.airtable.com".to_owned()], user: vec!["127.0.0.1".to_owned()], origins: Vec::new() };
    let module = ComponentModule::load(&wasm, Loading::new(reaches)).unwrap();
    let may = |url: &str| module.may_reach(&url.parse().unwrap());
    assert!(may("https://api.airtable.com/v0/file"));
    assert!(may("http://127.0.0.1:5123/file"));
    assert!(!may("http://api.airtable.com/v0/file"));
    assert!(!may("http://localhost:5123/file"));
    // wasi:http carries http and https only: a socket or another scheme is
    // nothing the module could fetch, whatever host it names.
    assert!(!may("http+unix://127.0.0.1/file"));
    assert!(!may("ftp://127.0.0.1/file"));
}

#[test]
fn a_declared_host_is_refused_over_plain_http() {
    let wasm = hello_wasm();
    on_listen_fires_runtime(async {
        let (address, accepted) = serve(hi, 1).await;
        let module = ComponentModule::load(&wasm, Loading::new(Reaches { declared: vec!["127.0.0.1".to_owned()], user: vec![], origins: Vec::new() })).unwrap();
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
        let module = ComponentModule::load(&wasm, Loading::new(airtable_only())).unwrap();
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
        let module = Rc::new(ComponentModule::load(&wasm, Loading::new(the_users_host())).unwrap());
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
        let module = Rc::new(ComponentModule::load(&wasm, Loading::new(the_users_host())).unwrap());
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
        let module = ComponentModule::load(&wasm, Loading::new(the_users_host())).unwrap();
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
        let loading = Loading { call_deadline: Duration::from_millis(500), ..Loading::new(the_users_host()) };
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
        let loading = Loading { call_deadline: Duration::from_millis(500), ..Loading::new(the_users_host()) };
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
        let loading = Loading { call_deadline: Duration::from_millis(500), ..Loading::new(the_users_host()) };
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

#[test]
fn a_compiled_component_is_read_back_from_the_cache() {
    let wasm = hello_wasm();
    let cache = std::env::temp_dir().join(format!("lf-component-cache-{}", std::process::id()));
    let loading = || Loading { cache_dir: Some(cache.clone()), ..Loading::new(the_users_host()) };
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
    let loading = Loading { cache_dir: Some(PathBuf::from("not/absolute")), ..Loading::new(the_users_host()) };
    let module = ComponentModule::load(&wasm, loading).unwrap();
    on_listen_fires_runtime(async { assert_eq!(call(&module, "t", r#"{"echo":"compiled"}"#).await.unwrap(), "compiled") });
}

#[test]
fn the_users_base_url_is_lent_to_the_module() {
    let wasm = hello_wasm();
    on_listen_fires_runtime(async {
        let plain = ComponentModule::load(&wasm, Loading::new(the_users_host())).unwrap();
        assert_eq!(call(&plain, "t", r#"{"config":true}"#).await.unwrap(), "(none)");
        let loading = Loading { base_url_override: Some("http://127.0.0.1:9/airtable".to_owned()), ..Loading::new(the_users_host()) };
        let pointed = ComponentModule::load(&wasm, loading).unwrap();
        assert_eq!(call(&pointed, "t", r#"{"config":true}"#).await.unwrap(), "http://127.0.0.1:9/airtable");
    });
}

#[test]
fn a_missing_component_is_a_load_error() {
    let error = ComponentModule::load(std::path::Path::new("/nowhere/missing.wasm"), Loading::new(the_users_host())).err().unwrap();
    assert!(matches!(&error, ComponentError::Load(message) if message.contains("/nowhere/missing.wasm")), "{error:?}");
}

#[test]
fn bytes_that_are_not_a_component_are_a_load_error_saying_why() {
    let error = ComponentModule::load_bytes(b"not a module", Loading::new(the_users_host())).err().unwrap();
    assert!(matches!(&error, ComponentError::Load(message) if message.starts_with("compiling the component: ") && message.contains("magic header")), "{error:?}");
}

#[test]
fn a_component_in_memory_loads_and_answers() {
    let bytes = std::fs::read(hello_wasm()).unwrap();
    on_listen_fires_runtime(async {
        let (address, _) = serve(hi, 1).await;
        let module = ComponentModule::load_bytes(&bytes, Loading::new(the_users_host())).unwrap();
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
        let module = ComponentModule::load(&wasm, Loading::new(the_users_host())).unwrap();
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
        let loading = || Loading { cache_dir: Some(cache.clone()), ..Loading::new(airtable_only()) };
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
