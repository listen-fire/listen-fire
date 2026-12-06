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

use module_component::ComponentModule;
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
}

/// A server on 127.0.0.1 answering each request `answer(asked)`, but only once
/// `together` requests have arrived, so calls that cannot overlap never finish.
/// The count is of connections it accepted.
async fn serve(answer: fn(&Asked) -> String, together: usize) -> (SocketAddr, Rc<Cell<usize>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let gate = Rc::new(tokio::sync::Barrier::new(together));
    let accepted = Rc::new(Cell::new(0));
    let counted = accepted.clone();
    tokio::task::spawn_local(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            counted.set(counted.get() + 1);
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
                    request.extend_from_slice(&buffer[..read]);
                }
                let asked = Asked {
                    method: head.split(' ').next().unwrap_or_default().to_owned(),
                    content_type: header("content-type"),
                    body: String::from_utf8(request[head_end..head_end + length].to_vec()).unwrap(),
                };
                gate.wait().await;
                let body = answer(&asked);
                let response = format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
                socket.write_all(response.as_bytes()).await.unwrap();
            });
        }
    });
    (address, accepted)
}

fn hi(_: &Asked) -> String {
    "hi".to_owned()
}

fn fetch(address: SocketAddr) -> String {
    format!(r#"{{"url":"http://{address}/hello"}}"#)
}

#[test]
fn hello_fetches_through_the_host() {
    let wasm = hello_wasm();
    on_listen_fires_runtime(async {
        let (address, _) = serve(hi, 1).await;
        let module = Rc::new(ComponentModule::load(&wasm, vec!["127.0.0.1".to_owned()]).unwrap());
        let answer = tokio::task::spawn_local({
            let module = module.clone();
            async move {
                let mut instance = module.instantiate().await.unwrap();
                let answer = instance.handle("tenant-a", &fetch(address)).await;
                (answer, instance.take_logs())
            }
        })
        .await
        .unwrap();
        let (answer, logs) = answer;
        assert_eq!(answer.unwrap(), "hi");
        assert_eq!(logs.len(), 1, "{logs:?}");
        assert!(logs[0].message.contains("tenant-a"), "{logs:?}");
    });
}

#[test]
fn hello_posts_a_body_through_the_host() {
    let wasm = hello_wasm();
    on_listen_fires_runtime(async {
        let (address, _) = serve(|asked| format!("{} {} {} ✓", asked.method, asked.content_type, asked.body), 1).await;
        let module = ComponentModule::load(&wasm, vec!["127.0.0.1".to_owned()]).unwrap();
        let mut instance = module.instantiate().await.unwrap();
        let body = r#"{"name":"Zoë 🌍"}"#;
        let envelope = format!(r#"{{"url":"http://{address}/hello","body":{}}}"#, json_string(body));
        let answer = instance.handle("tenant-a", &envelope).await.unwrap();
        assert_eq!(answer, format!("POST application/json {body} ✓"));
    });
}

/// `text` as a JSON string (it holds no control characters).
fn json_string(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

#[test]
fn hello_is_refused_an_unlisted_host_once_even_through_retrying_fetch() {
    let wasm = hello_wasm();
    on_listen_fires_runtime(async {
        let (address, accepted) = serve(hi, 1).await;
        let module = ComponentModule::load(&wasm, vec!["api.airtable.com".to_owned()]).unwrap();
        let mut instance = module.instantiate().await.unwrap();
        let envelope = format!(r#"{{"url":"http://{address}/hello","retrying":true}}"#);
        let answer = instance.handle("tenant-a", &envelope).await.unwrap();
        assert_eq!(
            answer,
            r#"{"error":"this module may not reach 127.0.0.1: the host refused the request","code":"LF_POLICY_REFUSAL","attempts":1}"#
        );
        assert_eq!(accepted.get(), 0);
    });
}

#[test]
fn user_info_does_not_pass_for_an_allowed_host() {
    let wasm = hello_wasm();
    on_listen_fires_runtime(async {
        let (address, accepted) = serve(hi, 1).await;
        let module = ComponentModule::load(&wasm, vec!["api.airtable.com".to_owned()]).unwrap();
        let mut instance = module.instantiate().await.unwrap();
        let envelope = format!(r#"{{"url":"http://api.airtable.com:1@{address}/hello"}}"#);
        let answer = instance.handle("tenant-a", &envelope).await.unwrap();
        // wasmtime refuses an authority with user info when the request is
        // built (`set-authority` fails), before any policy check: never sent.
        assert!(answer.starts_with(r#"{"error":"#), "{answer}");
        assert_eq!(accepted.get(), 0);
    });
}

#[test]
fn one_instance_takes_two_calls_at_once() {
    let wasm = hello_wasm();
    on_listen_fires_runtime(async {
        let (address, _) = serve(hi, 2).await;
        let module = ComponentModule::load(&wasm, vec!["127.0.0.1".to_owned()]).unwrap();
        let mut instance = module.instantiate().await.unwrap();
        let calls = vec![("tenant-a".to_owned(), fetch(address)), ("tenant-b".to_owned(), fetch(address))];
        let answers = tokio::time::timeout(Duration::from_secs(20), instance.handle_all(calls))
            .await
            .expect("the second call never started while the first waited")
            .unwrap();
        let answers: Vec<String> = answers.into_iter().map(Result::unwrap).collect();
        assert_eq!(answers, ["hi", "hi"]);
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
        let module = ComponentModule::load(&wasm, vec!["127.0.0.1".to_owned()]).unwrap();
        let compiled = started.elapsed();
        let mut instance = module.instantiate().await.unwrap();
        let instantiated = started.elapsed() - compiled;
        let first = Instant::now();
        instance.handle("t", r#"{"echo":"x"}"#).await.unwrap();
        let first = first.elapsed();
        const CALLS: u32 = 200;
        let echoes = Instant::now();
        for _ in 0..CALLS {
            instance.handle("t", r#"{"echo":"x"}"#).await.unwrap();
        }
        let echo = echoes.elapsed() / CALLS;
        let fetches = Instant::now();
        for _ in 0..20 {
            instance.handle("t", &fetch(address)).await.unwrap();
        }
        let fetch_call = fetches.elapsed() / 20;
        let second = Instant::now();
        module.instantiate().await.unwrap();
        let second = second.elapsed();
        println!(
            "size {} bytes; compile {compiled:?}; first instantiate {instantiated:?}; another instantiate {second:?}; first call {first:?}; echo call {echo:?}; fetch + 50 ms wait call {fetch_call:?}",
            std::fs::metadata(&wasm).unwrap().len()
        );
    });
}
