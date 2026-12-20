// models=@lf/openai (role-modules/models-openai), the TypeScript module
// that fills the models role, built by module-kit and loaded by this runtime as
// listen-fire loads a role module: its manifest, a call answered through a
// fake Chat Completions API on loopback (the host's base URL points the module at it),
// and a host it may not reach refused before any connection.
//
// The component is built once per test binary with node (needs `pnpm install`).

#[allow(dead_code)]
mod listeners;

use std::cell::RefCell;
use std::path::PathBuf;
use std::process::Command;
use std::rc::Rc;
use std::sync::OnceLock;

use listeners::on_listen_fires_runtime;
use module_component::{ComponentError, ComponentModule, Contract, Loading, Origin, Reaches, exports_of};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const MODELS: &str = "lf:module/models@0.1.0";
const KEY: &str = "sk-proj-made-up-for-the-runtime-test";

fn models_openai() -> Vec<u8> {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    let path = BUILT.get_or_init(|| {
        // The module kit's own build command, which writes the file `lf.component` names.
        let module = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../role-modules/models-openai");
        let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../packages/module-kit/component/build.mjs");
        let output = Command::new("node")
            .arg(&script)
            .arg(&module)
            .output()
            .unwrap_or_else(|e| panic!("running `node {}` (needs Node and `pnpm install`): {e}", script.display()));
        assert!(output.status.success(), "`node {}` failed:\n{}", script.display(), String::from_utf8_lossy(&output.stderr));
        module.join("dist/models-openai.wasm")
    });
    std::fs::read(path).unwrap()
}

fn load(reaches: Reaches, base_url: Option<String>) -> ComponentModule {
    let loading = Loading { contract: Contract::Role { export: MODELS.to_owned() }, base_url_override: base_url, ..Loading::new(reaches, declares_state_and_files()) };
    ComponentModule::load_bytes(&models_openai(), loading).unwrap()
}

/// What listen-fire reads from the module's manifest: api.openai.com alone.
fn declared() -> Vec<String> {
    vec!["api.openai.com".to_owned()]
}

async fn ask(module: &ComponentModule, method: &str, params: &str) -> Result<String, ComponentError> {
    let envelope = format!(r#"{{"protocolVersion":"2","method":"{method}","params":{params},"settings":{{"api_key":"{KEY}"}}}}"#);
    module.call_role(envelope.as_bytes()).await.map(|answer| String::from_utf8(answer).unwrap())
}

/// A completion as the provider streams it: one text chunk, the finish reason, then the usage chunk.
fn stream_of(text: &str, finish_reason: &str, prompt: u64, completion: u64) -> String {
    [
        format!(r#"{{"id":"c","object":"chat.completion.chunk","created":0,"model":"fake","choices":[{{"index":0,"delta":{{"role":"assistant","content":"{text}"}},"finish_reason":null}}]}}"#),
        format!(r#"{{"id":"c","object":"chat.completion.chunk","created":0,"model":"fake","choices":[{{"index":0,"delta":{{}},"finish_reason":"{finish_reason}"}}]}}"#),
        format!(r#"{{"id":"c","object":"chat.completion.chunk","created":0,"model":"fake","choices":[],"usage":{{"prompt_tokens":{prompt},"completion_tokens":{completion},"total_tokens":{}}}}}"#, prompt + completion),
        "[DONE]".to_owned(),
    ]
    .iter()
    .map(|data| format!("data: {data}\n\n"))
    .collect()
}

/// A fake Chat Completions API answering `script` in order, then its last answer
/// again; keeps each request's head and body as text.
async fn fake_openai(script: Vec<String>) -> (String, Rc<RefCell<Vec<String>>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let seen = Rc::new(RefCell::new(Vec::new()));
    let log = seen.clone();
    tokio::task::spawn_local(async move {
        let mut served = 0;
        loop {
            let Ok((mut socket, _)) = listener.accept().await else { return };
            let mut raw = Vec::new();
            let mut buffer = [0u8; 4096];
            let (head_end, length) = loop {
                let read = socket.read(&mut buffer).await.unwrap_or(0);
                if read == 0 {
                    break (raw.len(), 0);
                }
                raw.extend_from_slice(&buffer[..read]);
                if let Some(at) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&raw[..at]).to_lowercase();
                    let length = head.lines().find_map(|line| line.strip_prefix("content-length:")).and_then(|n| n.trim().parse::<usize>().ok()).unwrap_or(0);
                    break (at + 4, length);
                }
            };
            while raw.len() < head_end + length {
                let read = socket.read(&mut buffer).await.unwrap_or(0);
                if read == 0 {
                    break;
                }
                raw.extend_from_slice(&buffer[..read]);
            }
            log.borrow_mut().push(String::from_utf8_lossy(&raw).into_owned());
            let payload = &script[served.min(script.len() - 1)];
            served += 1;
            let reply = format!("HTTP/1.1 200 X\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{payload}", payload.len());
            let _ = socket.write_all(reply.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });
    (url, seen)
}

#[test]
fn the_module_fills_the_models_role_and_declares_its_key_and_its_limit() {
    assert!(exports_of(&models_openai(), None).unwrap().contains(&MODELS.to_string()));
    on_listen_fires_runtime(async {
        let module = load(Reaches { declared: declared(), origins: Vec::new(), address_field: None, any_host: false }, None);
        let manifest = ask(&module, "manifest", "{}").await.unwrap();
        assert!(manifest.starts_with(r#"{"ok":true,"result":{"#), "{manifest}");
        for part in [r#""slot":"models""#, r#""methods":["models.call","models.prices"]"#, r#""name":"api_key""#, r#""secret":true"#, r#""name":"model_map""#, r#""optional":true"#, r#""limits":[{"scope":"credential","concurrent":8}]"#] {
            assert!(manifest.contains(part), "{part} in {manifest}");
        }
        let prices = ask(&module, "models.prices", "{}").await.unwrap();
        assert!(prices.contains(r#""sonnet":{"input":0.25,"output":2}"#), "{prices}");
    });
}

#[test]
fn a_call_is_answered_through_the_chat_completions_api_at_the_hosts_base_url() {
    on_listen_fires_runtime(async {
        let (url, seen) = fake_openai(vec![stream_of("part one, ", "length", 10, 100), stream_of("part two", "stop", 30, 2)]).await;
        let module = load(Reaches { declared: declared(), origins: Origin::of(&url).into_iter().collect(), address_field: None, any_host: false }, Some(url));
        let call = r#"{"label":"extract","system":"sys","userMessage":"hi","blocks":[{"text":"hi","cacheBreakpoint":true}],"model":"sonnet","maxTokens":100,"maxContinuations":5}"#;
        let answer = ask(&module, "models.call", call).await.unwrap();
        assert_eq!(
            answer,
            r#"{"ok":true,"result":{"text":"part one, part two","cost":[{"label":"model:gpt-5-mini","microdollars":214}],"usage":{"inputTokens":40,"outputTokens":102,"cacheReadTokens":0,"cacheCreationTokens":0},"continuations":1}}"#
        );
        let seen = seen.borrow();
        assert_eq!(seen.len(), 2);
        assert!(seen[0].starts_with("POST /chat/completions HTTP/1.1"), "{}", seen[0]);
        assert!(seen[0].contains(&format!("authorization: Bearer {KEY}")), "{}", seen[0]);
        assert!(seen[0].contains(r#""stream":true"#) && seen[0].contains(r#""max_completion_tokens":100"#) && !seen[0].contains("cache_control"), "{}", seen[0]);
        assert!(seen[1].contains("Continue exactly where you left off."), "{}", seen[1]);
    });
}

#[test]
fn a_host_the_module_may_not_reach_is_refused_before_any_connection() {
    on_listen_fires_runtime(async {
        let (url, seen) = fake_openai(vec![stream_of("ok", "stop", 1, 1)]).await;
        let refused = format!("the host did not let this module reach {} (the OpenAI API)", url.trim_start_matches("http://"));
        let module = load(Reaches { declared: declared(), origins: Vec::new(), address_field: None, any_host: false }, Some(url));
        // Instantiating takes its own time; the call is what is timed.
        ask(&module, "manifest", "{}").await.unwrap();
        let started = std::time::Instant::now();
        let call = r#"{"label":"extract","system":"sys","userMessage":"hi","model":"sonnet","maxTokens":100,"maxContinuations":5}"#;
        let answer = ask(&module, "models.call", call).await.unwrap();
        assert!(answer.starts_with(r#"{"ok":false,"error":{"code":"model_failed""#), "{answer}");
        assert!(answer.contains(&refused), "{answer}");
        assert!(!answer.contains(KEY), "{answer}");
        assert!(seen.borrow().is_empty());
        // Not retried: the retries wait 1 s, 4 s and 16 s in turn, so an answer inside 15 s was not retried to the end, however loaded the machine.
        assert!(started.elapsed() < std::time::Duration::from_secs(15), "answered after {:?}", started.elapsed());
    });
}

/// The package declares state and files: each call is lent what its lending carries.
fn declares_state_and_files() -> module_component::Declared {
    module_component::Declared { state: module_component::Declaration::Declared, files: module_component::Declaration::Declared }
}
