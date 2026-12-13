// The role probe (tests/fixture/role-probe), a Rust component that fills the
// limiter role: it exports lf:module/limiter@0.1.0 and imports
// lf:module/net@0.1.0. Run on the runtime listen-fire itself uses: one
// thread, a `LocalSet`.
//
// The probe is built before the tests, never by them:
//   node crates/module-component/tests/fixture/role-probe/build.mjs

use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use module_component::{Capabilities, ComponentError, ComponentModule, Connecting, Contract, Loading, Reaches, capabilities_of, exports_of};

const LIMITER: &str = "lf:module/limiter@0.1.0";

fn probe() -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixture/role-probe/role-probe.wasm");
    std::fs::read(&path)
        .unwrap_or_else(|e| panic!("reading {} ({e}): build it first with `node crates/module-component/tests/fixture/role-probe/build.mjs`", path.display()))
}

/// The hello fixture, an adapter, built once per test binary with module-kit's tools.
fn hello() -> Vec<u8> {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    let path = BUILT.get_or_init(|| {
        let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixture/hello/build.mjs");
        let output = Command::new("node")
            .arg(&script)
            .output()
            .unwrap_or_else(|e| panic!("running `node {}` (needs Node and `pnpm install`): {e}", script.display()));
        assert!(output.status.success(), "`node {}` failed:\n{}", script.display(), String::from_utf8_lossy(&output.stderr));
        PathBuf::from(String::from_utf8(output.stdout).unwrap().trim())
    });
    std::fs::read(path).unwrap()
}

fn on_listen_fires_runtime<F: Future>(future: F) -> F::Output {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    tokio::task::LocalSet::new().block_on(&runtime, future)
}

fn as_limiter(loading: Loading) -> Loading {
    Loading { contract: Contract::Role { export: LIMITER.to_owned() }, ..loading }
}

fn limiter(loading: Loading) -> ComponentModule {
    ComponentModule::load_bytes(&probe(), as_limiter(loading)).unwrap()
}

async fn ask(module: &ComponentModule, method: &str, params: &str) -> Result<String, ComponentError> {
    let envelope = format!(r#"{{"protocolVersion":2,"method":"{method}","params":{params},"settings":{{}}}}"#);
    module.call_role(envelope.as_bytes()).await.map(|answer| String::from_utf8(answer).unwrap())
}

#[test]
fn a_role_module_is_told_apart_by_what_it_exports_and_imports() {
    assert!(exports_of(&probe(), None).unwrap().contains(&LIMITER.to_string()));
    assert!(!exports_of(&hello(), None).unwrap().iter().any(|e| e.starts_with("lf:module/limiter")));
    assert_eq!(capabilities_of(&probe(), None).unwrap(), Capabilities { state: false, connect: true });
    assert_eq!(capabilities_of(&hello(), None).unwrap(), Capabilities { state: false, connect: false });
}

#[test]
fn one_instance_answers_calls_one_after_another() {
    on_listen_fires_runtime(async {
        let module = limiter(Loading::new(Reaches::default()));
        assert_eq!(ask(&module, "limiter.open", "{}").await.unwrap(), r#"{"ok":true,"result":null}"#);
        assert_eq!(ask(&module, "limiter.acquire", "{}").await.unwrap(), r#"{"ok":true,"result":{"granted":true,"permit":"p-1"}}"#);
        assert_eq!(ask(&module, "limiter.acquire", "{}").await.unwrap(), r#"{"ok":true,"result":{"granted":true,"permit":"p-2"}}"#);
        assert_eq!(ask(&module, "probe.state", "{}").await.unwrap(), r#"{"ok":true,"result":{"grants":2,"opened":true}}"#);
    });
}

#[test]
fn a_trap_fails_the_call_and_the_next_call_gets_a_fresh_instance() {
    on_listen_fires_runtime(async {
        let module = limiter(Loading::new(Reaches::default()));
        ask(&module, "limiter.open", "{}").await.unwrap();
        ask(&module, "limiter.acquire", "{}").await.unwrap();
        let trapped = ask(&module, "probe.trap", "{}").await.unwrap_err();
        assert_eq!(trapped, ComponentError::Crashed("wasm trap: wasm `unreachable` instruction executed".to_owned()), "the reason alone, no backtrace");
        assert_eq!(ask(&module, "probe.state", "{}").await.unwrap(), r#"{"ok":true,"result":{"grants":0,"opened":false}}"#);
    });
}

#[test]
fn a_spinning_call_is_stopped_at_its_deadline_and_the_next_call_answers() {
    on_listen_fires_runtime(async {
        let module = limiter(Loading { call_deadline: Duration::from_secs(1), ..Loading::new(Reaches::default()) });
        // Instantiating holds the thread as it compiles; the spin is what is timed.
        ask(&module, "probe.state", "{}").await.unwrap();
        let spun = Instant::now();
        assert_eq!(ask(&module, "probe.spin", "{}").await.unwrap_err(), ComponentError::TimedOut(Duration::from_secs(1)));
        assert!(spun.elapsed() < Duration::from_secs(3), "stopped after {:?}", spun.elapsed());
        assert_eq!(ask(&module, "probe.state", "{}").await.unwrap(), r#"{"ok":true,"result":{"grants":0,"opened":false}}"#);
    });
}

fn refused_with(why: &str) -> String {
    format!(r#"{{"error":{{"code":"NET","message":"{why}"}},"ok":false}}"#)
}

#[test]
fn a_connect_is_answered_with_what_the_loader_lends() {
    on_listen_fires_runtime(async {
        let connect = r#"{"host":"127.0.0.1","port":9}"#;
        let module = limiter(Loading::new(Reaches::default()));
        assert_eq!(ask(&module, "probe.connect", connect).await.unwrap(), refused_with("listen-fire lends connections only to a module that fills a role"));
        let module = limiter(Loading { connecting: Connecting::Refused("this command lends no connections".to_owned()), ..Loading::new(Reaches::default()) });
        assert_eq!(ask(&module, "probe.connect", connect).await.unwrap(), refused_with("this command lends no connections"));
    });
}

#[test]
fn a_component_without_the_contract_it_is_loaded_for_fails_to_load() {
    on_listen_fires_runtime(async {
        let as_adapter = ComponentModule::load_bytes(&probe(), Loading::new(Reaches::default())).unwrap();
        assert_eq!(
            as_adapter.call("t", br#"{"method":"manifest"}"#).await.unwrap_err(),
            ComponentError::Load("the component exports no lf:module/adapter@0.1.0#handle".to_owned())
        );
        let hello_as_limiter = ComponentModule::load_bytes(&hello(), as_limiter(Loading::new(Reaches::default()))).unwrap();
        assert_eq!(
            hello_as_limiter.call_role(br#"{"method":"manifest"}"#).await.unwrap_err(),
            ComponentError::Load("the component exports no lf:module/limiter@0.1.0#handle".to_owned())
        );
    });
}

#[test]
fn a_module_answers_only_the_calls_of_the_contract_it_was_loaded_for() {
    on_listen_fires_runtime(async {
        let as_adapter = ComponentModule::load_bytes(&probe(), Loading::new(Reaches::default())).unwrap();
        assert_eq!(as_adapter.call_role(b"{}").await.unwrap_err(), ComponentError::Load("this module was loaded for the adapter contract".to_owned()));
        let as_limiter = limiter(Loading::new(Reaches::default()));
        assert_eq!(as_limiter.call("t", b"{}").await.unwrap_err(), ComponentError::Load(format!("this module was loaded for the {LIMITER} contract")));
    });
}
