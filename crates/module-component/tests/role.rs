// The role probe (tests/fixture/role-probe), a Rust component that fills the
// limiter role: it exports lf:module/limiter@0.1.0 and imports
// lf:module/net@0.1.0. Run on the runtime listen-fire itself uses: one
// thread, a `LocalSet`.
//
// The probe is built before the tests, never by them:
//   node crates/module-component/tests/fixture/role-probe/build.mjs

mod listeners;

use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use futures::FutureExt;
use listeners::{Listener, Serves, client_tls, connects, on_listen_fires_runtime};
use module_component::{
    Address, Capabilities, ComponentError, ComponentModule, Connecting, Connects, Contract, LENDS_ONLY_TO_A_ROLE, Loading, Origin, Reaches, Within, capabilities_of, exports_of, imports_of,
};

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
    assert_eq!(capabilities_of(&probe(), None).unwrap(), Capabilities { call_handle: false, connect: true, models: false, files: false });
    assert_eq!(capabilities_of(&hello(), None).unwrap(), Capabilities { call_handle: false, connect: false, models: false, files: false });
}

#[test]
fn one_instance_answers_calls_one_after_another() {
    on_listen_fires_runtime(async {
        let module = limiter(Loading::new(Reaches::default(), declares_state_and_files()));
        assert_eq!(ask(&module, "limiter.open", "{}").await.unwrap(), r#"{"ok":true,"result":null}"#);
        assert_eq!(ask(&module, "limiter.acquire", "{}").await.unwrap(), r#"{"ok":true,"result":{"granted":true,"permit":"p-1"}}"#);
        assert_eq!(ask(&module, "limiter.acquire", "{}").await.unwrap(), r#"{"ok":true,"result":{"granted":true,"permit":"p-2"}}"#);
        assert_eq!(ask(&module, "probe.state", "{}").await.unwrap(), r#"{"ok":true,"result":{"grants":2,"opened":true}}"#);
    });
}

#[test]
fn a_limiter_is_lent_a_clock_it_can_wait_on() {
    on_listen_fires_runtime(async {
        let module = limiter(Loading::new(Reaches::default(), declares_state_and_files()));
        assert_eq!(ask(&module, "probe.clock", "{}").await.unwrap(), r#"{"ok":true,"result":{"waited":true}}"#);
    });
}

#[test]
fn a_trap_fails_the_call_and_the_next_call_gets_a_fresh_instance() {
    on_listen_fires_runtime(async {
        let module = limiter(Loading::new(Reaches::default(), declares_state_and_files()));
        ask(&module, "limiter.open", "{}").await.unwrap();
        ask(&module, "limiter.acquire", "{}").await.unwrap();
        let trapped = ask(&module, "probe.trap", "{}").await.unwrap_err();
        assert_eq!(trapped, ComponentError::Crashed("wasm trap: wasm `unreachable` instruction executed".to_owned()), "the reason alone, no backtrace");
        assert_eq!(ask(&module, "probe.state", "{}").await.unwrap(), r#"{"ok":true,"result":{"grants":0,"opened":false}}"#);
    });
}

/// Held to a small limit here, so the test allocates megabytes, not the gigabyte a module is held to.
#[test]
fn a_call_that_allocates_past_the_memory_limit_fails_by_the_limit_and_the_next_call_starts_a_fresh_copy() {
    on_listen_fires_runtime(async {
        let most = 32 * 1024 * 1024;
        let module = limiter(Loading { memory_limit: most, ..Loading::new(Reaches::default(), declares_state_and_files()) });
        assert_eq!(ask(&module, "probe.allocate", r#"{"bytes":1048576}"#).await.unwrap(), r#"{"ok":true,"result":{"allocated":1048576}}"#);
        ask(&module, "limiter.open", "{}").await.unwrap();
        let refused = ask(&module, "probe.allocate", r#"{"bytes":67108864}"#).await.unwrap_err();
        assert_eq!(refused, ComponentError::OutOfMemory(most));
        assert_eq!(refused.to_string(), "the module asked for more memory than the 33554432 bytes one copy of it may have; the copy was dropped");
        assert_eq!(ask(&module, "probe.state", "{}").await.unwrap(), r#"{"ok":true,"result":{"grants":0,"opened":false}}"#, "a fresh copy");
        assert_eq!(ask(&module, "probe.allocate", r#"{"bytes":1048576}"#).await.unwrap(), r#"{"ok":true,"result":{"allocated":1048576}}"#);
    });
}

#[test]
fn a_spinning_call_is_stopped_at_its_deadline_and_the_next_call_answers() {
    on_listen_fires_runtime(async {
        let module = limiter(Loading { call_deadline: Duration::from_secs(1), ..Loading::new(Reaches::default(), declares_state_and_files()) });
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
        let module = limiter(Loading::new(Reaches::default(), declares_state_and_files()));
        assert_eq!(ask(&module, "probe.connect", connect).await.unwrap(), refused_with(LENDS_ONLY_TO_A_ROLE));
        let module = limiter(Loading { connecting: Connecting::Refused("this command lends no connections".to_owned()), ..Loading::new(Reaches::default(), declares_state_and_files()) });
        assert_eq!(ask(&module, "probe.connect", connect).await.unwrap(), refused_with("this command lends no connections"));
    });
}

#[test]
fn a_component_without_the_contract_it_is_loaded_for_fails_to_load() {
    on_listen_fires_runtime(async {
        let as_adapter = ComponentModule::load_bytes(&probe(), Loading::new(Reaches::default(), declares_state_and_files())).unwrap();
        assert_eq!(
            as_adapter.call("t", br#"{"method":"manifest"}"#).await.unwrap_err(),
            ComponentError::Load("the component exports no lf:module/adapter@0.1.0#handle".to_owned())
        );
        let hello_as_limiter = ComponentModule::load_bytes(&hello(), as_limiter(Loading::new(Reaches::default(), declares_state_and_files()))).unwrap();
        assert_eq!(
            hello_as_limiter.call_role(br#"{"method":"manifest"}"#).await.unwrap_err(),
            ComponentError::Load("the component exports no lf:module/limiter@0.1.0#handle".to_owned())
        );
    });
}

#[test]
fn a_module_answers_only_the_calls_of_the_contract_it_was_loaded_for() {
    on_listen_fires_runtime(async {
        let as_adapter = ComponentModule::load_bytes(&probe(), Loading::new(Reaches::default(), declares_state_and_files())).unwrap();
        assert_eq!(as_adapter.call_role(b"{}").await.unwrap_err(), ComponentError::Load("this module was loaded for the adapter contract".to_owned()));
        let as_limiter = limiter(Loading::new(Reaches::default(), declares_state_and_files()));
        assert_eq!(as_limiter.call("t", b"{}").await.unwrap_err(), ComponentError::Load(format!("this module was loaded for the {LIMITER} contract")));
    });
}

// The lent connection, against listeners on loopback (tests/listeners).

fn lent(connects: Connects) -> Loading {
    Loading { connecting: Connecting::To(connects), ..Loading::new(Reaches::default(), declares_state_and_files()) }
}

fn lent_within(connects: Connects, deadline: Duration) -> Loading {
    Loading { call_deadline: deadline, ..lent(connects) }
}

fn answered(read: &str) -> String {
    format!(r#"{{"ok":true,"result":{{"read":"{read}"}}}}"#)
}

fn to(host: &str, port: u16, more: &str) -> String {
    format!(r#"{{"host":"{host}","port":{port}{more}}}"#)
}

#[test]
fn an_adapter_is_lent_no_connection_and_fails_to_load_when_offered_one() {
    let refused = ComponentModule::load_bytes(&hello(), Loading { connecting: Connecting::To(connects(&[("127.0.0.1", 9)])), ..Loading::new(Reaches::default(), declares_state_and_files()) }).err().unwrap();
    assert_eq!(refused, ComponentError::Load(LENDS_ONLY_TO_A_ROLE.to_owned()));
}

#[test]
fn a_connection_to_an_address_in_the_settings_carries_bytes_both_ways() {
    on_listen_fires_runtime(async {
        let echo = Listener::open("127.0.0.1", Serves::Echo).await;
        let module = limiter(lent(connects(&[("127.0.0.1", echo.port)])));
        assert_eq!(ask(&module, "probe.connect", &to("127.0.0.1", echo.port, r#","send":"ping""#)).await.unwrap(), answered("ping"));
        assert_eq!(echo.accepted(), 1);
    });
}

#[test]
fn a_module_lent_connections_after_it_was_compiled_connects_and_the_one_it_came_from_still_does_not() {
    on_listen_fires_runtime(async {
        let echo = Listener::open("127.0.0.1", Serves::Echo).await;
        let reading = limiter(Loading { connecting: Connecting::Refused("this command lends no connections".to_owned()), ..Loading::new(Reaches::default(), declares_state_and_files()) });
        assert_eq!(ask(&reading, "limiter.acquire", "{}").await.unwrap(), r#"{"ok":true,"result":{"granted":true,"permit":"p-1"}}"#);
        let lent = reading.lending(Connecting::To(connects(&[("127.0.0.1", echo.port)]))).unwrap();
        assert_eq!(ask(&lent, "probe.connect", &to("127.0.0.1", echo.port, r#","send":"ping""#)).await.unwrap(), answered("ping"));
        assert_eq!(ask(&lent, "probe.state", "{}").await.unwrap(), r#"{"ok":true,"result":{"grants":0,"opened":false}}"#, "an instance of its own");
        assert_eq!(ask(&reading, "probe.connect", &to("127.0.0.1", echo.port, "")).await.unwrap(), refused_with("this command lends no connections"));
        assert_eq!(echo.accepted(), 1);
        let adapter = ComponentModule::load_bytes(&hello(), Loading::new(Reaches::default(), declares_state_and_files())).unwrap();
        assert_eq!(adapter.lending(Connecting::To(connects(&[("127.0.0.1", 9)]))).err().unwrap(), ComponentError::Load(LENDS_ONLY_TO_A_ROLE.to_owned()));
    });
}

#[test]
fn in_the_kit_s_project_a_connection_is_withheld_and_written_down_unless_the_kit_lends_it() {
    on_listen_fires_runtime(async {
        let echo = Listener::open("127.0.0.1", Serves::Echo).await;
        let folder = std::env::temp_dir().join(format!("lf-kit-connect-{}-{}", std::process::id(), line!()));
        let log = folder.join(".lf").join("kit-withheld.jsonl");
        let read_log = || std::fs::read_to_string(&log).unwrap_or_default();
        let withholding = |connections: Vec<Address>| Some(module_component::Withholding { log: log.clone(), connections });
        let send = to("127.0.0.1", echo.port, r#","send":"ping""#);
        let refused = format!("127.0.0.1:{}: listen-fire modules test lends the module it tests no connection but to the address it was given (base_url_override)", echo.port);

        // Lent by its settings (as `connect` lends after the manifest), withheld by the kit.
        let reading = limiter(Loading { withholding: withholding(Vec::new()), connecting: Connecting::Refused("this command lends no connections".to_owned()), ..Loading::new(Reaches::default(), declares_state_and_files()) });
        let by_settings = reading.lending(Connecting::To(connects(&[("127.0.0.1", echo.port)]))).unwrap();
        assert_eq!(ask(&by_settings, "probe.connect", &send).await.unwrap(), refused_with(&refused));
        assert_eq!(read_log(), format!("{{\"declared\":true,\"method\":\"CONNECT\",\"url\":\"127.0.0.1:{}\"}}\n", echo.port));
        // Refused by its loading: written as not lent outside the kit.
        std::fs::remove_file(&log).unwrap();
        assert_eq!(ask(&reading, "probe.connect", &send).await.unwrap(), refused_with("this command lends no connections"));
        assert_eq!(read_log(), format!("{{\"declared\":false,\"method\":\"CONNECT\",\"url\":\"127.0.0.1:{}\"}}\n", echo.port));
        assert_eq!(echo.accepted(), 0);

        // An address the kit lends (the override's origin, or one it names) connects, and nothing is written.
        std::fs::remove_file(&log).unwrap();
        let named = limiter(Loading { withholding: withholding(vec![Address { host: "127.0.0.1".into(), port: echo.port }]), ..lent_within(connects(&[("127.0.0.1", echo.port)]), Duration::from_secs(30)) });
        assert_eq!(ask(&named, "probe.connect", &send).await.unwrap(), answered("ping"));
        let overridden = limiter(Loading { withholding: withholding(Vec::new()), base_url_override: Some(format!("http://127.0.0.1:{}/v1", echo.port)), ..lent(connects(&[("127.0.0.1", echo.port)])) });
        assert_eq!(ask(&overridden, "probe.connect", &send).await.unwrap(), answered("ping"));
        assert_eq!((read_log(), echo.accepted()), (String::new(), 2));
        let _ = std::fs::remove_dir_all(&folder);
    });
}

#[test]
fn a_name_is_compared_as_text_and_never_looked_up() {
    on_listen_fires_runtime(async {
        let echo = Listener::open("127.0.0.1", Serves::Echo).await;
        let module = limiter(lent(connects(&[("127.0.0.1", echo.port)])));
        let port = echo.port;
        assert_eq!(ask(&module, "probe.connect", &to("localhost", port, "")).await.unwrap(), refused_with(&format!("localhost:{port} is not an address in this module's settings")));
        assert_eq!(ask(&module, "probe.connect", &to("127.0.0.1", port + 1, "")).await.unwrap(), refused_with(&format!("127.0.0.1:{} is not an address in this module's settings", port + 1)));
        assert_eq!(echo.accepted(), 0);
        // Case is ignored in a name.
        let named = limiter(lent(connects(&[("localhost", port)])));
        assert_eq!(ask(&named, "probe.connect", &to("LocalHost", port, r#","send":"hi""#)).await.unwrap(), answered("hi"));
    });
}

#[test]
fn an_ipv6_address_is_compared_with_or_without_its_brackets() {
    on_listen_fires_runtime(async {
        let echo = Listener::open("::1", Serves::Echo).await;
        let module = limiter(lent(connects(&[("::1", echo.port)])));
        assert_eq!(ask(&module, "probe.connect", &to("::1", echo.port, r#","send":"a""#)).await.unwrap(), answered("a"));
        assert_eq!(ask(&module, "probe.connect", &to("[::1]", echo.port, r#","send":"b""#)).await.unwrap(), answered("b"));
        assert_eq!(echo.accepted(), 2);
    });
}

#[test]
fn every_size_is_checked_with_its_own_text() {
    on_listen_fires_runtime(async {
        let echo = Listener::open("127.0.0.1", Serves::Echo).await;
        let module = limiter(lent(connects(&[("127.0.0.1", echo.port)])));
        let port = echo.port;
        let long = "a".repeat(254);
        assert_eq!(ask(&module, "probe.raw", &to(&long, port, "")).await.unwrap(), refused_with("a host is 1 to 253 bytes; this one is 254"));
        assert_eq!(ask(&module, "probe.raw", &to("", port, "")).await.unwrap(), refused_with("a host is 1 to 253 bytes; this one is 0"));
        assert_eq!(echo.accepted(), 0, "nothing is opened for a name of the wrong size");
        assert_eq!(ask(&module, "probe.raw", &to("127.0.0.1", port, r#","write":1048577"#)).await.unwrap(), refused_with("a write is 1 to 1048576 bytes; this one is 1048577"));
        assert_eq!(ask(&module, "probe.raw", &to("127.0.0.1", port, r#","write":0"#)).await.unwrap(), refused_with("a write is 1 to 1048576 bytes; this one is 0"));
        assert_eq!(ask(&module, "probe.raw", &to("127.0.0.1", port, r#","readMax":0"#)).await.unwrap(), refused_with("a read asks for 1 to 65536 bytes; this one asks for 0"));
        assert_eq!(ask(&module, "probe.raw", &to("127.0.0.1", port, r#","readMax":65537"#)).await.unwrap(), refused_with("a read asks for 1 to 65536 bytes; this one asks for 65537"));
        assert_eq!(ask(&module, "probe.raw", &to("127.0.0.1", port, r#","write":1048576,"readMax":65536"#)).await.unwrap(), r#"{"ok":true,"result":{"read":65536}}"#);
    });
}

#[test]
fn a_module_holds_16_connections_and_the_address_is_compared_before_they_are_counted() {
    on_listen_fires_runtime(async {
        let echo = Listener::open("127.0.0.1", Serves::Echo).await;
        let module = limiter(lent(connects(&[("127.0.0.1", echo.port)])));
        let port = echo.port;
        for _ in 0..16 {
            assert_eq!(ask(&module, "probe.connect", &to("127.0.0.1", port, r#","send":"k","keep":true"#)).await.unwrap(), answered("k"));
        }
        assert_eq!(ask(&module, "probe.connect", &to("127.0.0.1", port, r#","send":"k","keep":true"#)).await.unwrap(), refused_with("this module holds 16 connections, the most one module may"));
        assert_eq!(ask(&module, "probe.connect", &to("localhost", port, "")).await.unwrap(), refused_with(&format!("localhost:{port} is not an address in this module's settings")));
        assert_eq!(ask(&module, "probe.connect", &to(&"a".repeat(254), port, "")).await.unwrap(), refused_with("a host is 1 to 253 bytes; this one is 254"));
        assert_eq!(echo.accepted(), 16);
    });
}

fn quick_tls(connects: Connects) -> Connects {
    connects.with_limits(Within { connect: Duration::from_secs(10), tls: Duration::from_secs(2) })
}

#[test]
fn a_module_opens_4_connections_at_once() {
    on_listen_fires_runtime(async {
        let silent = Listener::open("127.0.0.1", Serves::Silent).await;
        let module = limiter(lent(quick_tls(connects(&[("127.0.0.1", silent.port)]))));
        let handshake = to("127.0.0.1", silent.port, r#","tls":"localhost""#);
        let answers = futures::future::join_all((0..5).map(|_| ask(&module, "probe.connect", &handshake))).await;
        let answers: Vec<String> = answers.into_iter().map(Result::unwrap).collect();
        let opening = refused_with("this module is opening 4 connections already, the most one module may at once");
        let slow = refused_with("TLS with localhost did not finish within 2 s");
        assert_eq!(answers.iter().filter(|a| **a == opening).count(), 1, "{answers:#?}");
        assert_eq!(answers.iter().filter(|a| **a == slow).count(), 4, "{answers:#?}");
    });
}

#[test]
fn one_read_and_one_write_at_a_time_and_tls_only_while_neither_is_under_way() {
    on_listen_fires_runtime(async {
        let echo = Listener::open("127.0.0.1", Serves::Echo).await;
        let module = limiter(lent(connects(&[("127.0.0.1", echo.port)])));
        let both = |first: &str, then: &str| to("127.0.0.1", echo.port, &format!(r#","first":"{first}","then":"{then}""#));
        assert_eq!(ask(&module, "probe.both", &both("read", "read")).await.unwrap(), refused_with("a read is already waiting on this connection"));
        assert_eq!(ask(&module, "probe.both", &both("write", "write")).await.unwrap(), refused_with("a write is already under way on this connection"));
        assert_eq!(
            ask(&module, "probe.both", &both("read", "tls")).await.unwrap(),
            refused_with("TLS can start only while no read or write is under way on this connection")
        );
    });
}

#[test]
fn a_connect_the_peer_refuses_is_answered_with_the_systems_error() {
    on_listen_fires_runtime(async {
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let module = limiter(lent(connects(&[("127.0.0.1", port)])));
        let refused = ask(&module, "probe.connect", &to("127.0.0.1", port, "")).await.unwrap();
        let prefix = format!(r#"{{"error":{{"code":"NET","message":"127.0.0.1:{port}: Connection refused"#);
        assert!(refused.starts_with(&prefix), "{refused}");
    });
}

#[test]
fn tls_checks_the_servers_certificate_against_the_name_with_the_roots_the_host_chose() {
    on_listen_fires_runtime(async {
        let tls = Listener::open("127.0.0.1", Serves::Tls).await;
        let port = tls.port;
        let module = limiter(lent(connects(&[("127.0.0.1", port)])));
        assert_eq!(ask(&module, "probe.connect", &to("127.0.0.1", port, r#","tls":"localhost","send":"over tls""#)).await.unwrap(), answered("over tls"));
        let wrong_name = ask(&module, "probe.connect", &to("127.0.0.1", port, r#","tls":"example.com","send":"x""#)).await.unwrap();
        assert!(wrong_name.starts_with(r#"{"error":{"code":"NET","message":"TLS with example.com: invalid peer certificate: "#), "{wrong_name}");
        assert!(wrong_name.contains("example.com") && wrong_name.contains("localhost"), "names the certificate's names: {wrong_name}");
        assert_eq!(
            ask(&module, "probe.connect", &to("127.0.0.1", port, r#","tls":"localhost","tlsAgain":true,"send":"x""#)).await.unwrap(),
            refused_with("this connection already uses TLS")
        );
        let untrusting = limiter(lent(Connects::new(vec![Address { host: "127.0.0.1".to_owned(), port }], client_tls(false))));
        let unknown = ask(&untrusting, "probe.connect", &to("127.0.0.1", port, r#","tls":"localhost","send":"x""#)).await.unwrap();
        assert!(unknown.starts_with(r#"{"error":{"code":"NET","message":"TLS with localhost: invalid peer certificate: "#), "{unknown}");
    });
}

fn keep(port: u16) -> String {
    to("127.0.0.1", port, r#","send":"k","keep":true"#)
}

#[test]
fn a_call_past_its_time_limit_closes_every_connection_of_its_instance_and_the_next_call_gets_a_fresh_copy() {
    on_listen_fires_runtime(async {
        let mut echo = Listener::open("127.0.0.1", Serves::Echo).await;
        let module = limiter(lent_within(connects(&[("127.0.0.1", echo.port)]), Duration::from_secs(1)));
        assert_eq!(ask(&module, "probe.connect", &keep(echo.port)).await.unwrap(), answered("k"));
        assert_eq!(ask(&module, "probe.hang", &to("127.0.0.1", echo.port, "")).await.unwrap_err(), ComponentError::TimedOut(Duration::from_secs(1)));
        echo.ends(2, Duration::from_secs(1)).await;
        assert_eq!(module.instances(), module_component::InstanceCount { made: 1, alive: 0 }, "the copy whose call waited past its deadline was dropped then");
        assert_eq!(ask(&module, "probe.kept", "{}").await.unwrap(), r#"{"ok":true,"result":0}"#, "a fresh copy holds none of the old one's connections");
        assert_eq!(ask(&module, "probe.connect", &to("127.0.0.1", echo.port, r#","send":"again""#)).await.unwrap(), answered("again"), "and may connect again");
    });
}

/// One call holds the instance's only place (it waits on a peer that never answers, to its deadline): the call
/// sent after it waits its turn, then is answered. With two places it is answered at once.
#[test]
fn a_call_past_the_calls_an_instance_runs_at_once_waits_its_turn() {
    on_listen_fires_runtime(async {
        let silent = Listener::open("127.0.0.1", Serves::Silent).await;
        for (places, waits) in [(1, true), (2, false)] {
            let module = std::rc::Rc::new(limiter(Loading { calls_at_once: Some(places), ..lent_within(connects(&[("127.0.0.1", silent.port)]), Duration::from_secs(2)) }));
            let holding = tokio::task::spawn_local({
                let module = module.clone();
                let hang = to("127.0.0.1", silent.port, "");
                async move { ask(&module, "probe.hang", &hang).await }
            });
            tokio::time::sleep(Duration::from_millis(200)).await;
            let started = Instant::now();
            assert_eq!(ask(&module, "probe.state", "{}").await.unwrap(), r#"{"ok":true,"result":{"grants":0,"opened":false}}"#, "{places} places");
            assert_eq!(started.elapsed() >= Duration::from_millis(1500), waits, "{places} places: answered after {:?}", started.elapsed());
            assert_eq!(holding.await.unwrap().unwrap_err(), ComponentError::TimedOut(Duration::from_secs(2)));
        }
    });
}

/// A call whose caller gave up while it waited is never run: the call sent after it is answered when the first ends.
#[test]
fn a_call_whose_caller_gave_up_while_it_waited_is_never_run() {
    on_listen_fires_runtime(async {
        let silent = Listener::open("127.0.0.1", Serves::Silent).await;
        let module = std::rc::Rc::new(limiter(Loading { calls_at_once: Some(1), ..lent_within(connects(&[("127.0.0.1", silent.port)]), Duration::from_secs(1)) }));
        ask(&module, "probe.state", "{}").await.unwrap();
        let hang = to("127.0.0.1", silent.port, "");
        let holding = tokio::task::spawn_local({
            let module = module.clone();
            let hang = hang.clone();
            async move { ask(&module, "probe.hang", &hang).await }
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        // A call that would hold the instance for its whole time, if it ran.
        let abandoned = tokio::task::spawn_local({
            let module = module.clone();
            async move { ask(&module, "probe.hang", &hang).await }
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        abandoned.abort();
        let _ = abandoned.await;
        let started = Instant::now();
        assert_eq!(ask(&module, "probe.state", "{}").await.unwrap(), r#"{"ok":true,"result":{"grants":0,"opened":false}}"#);
        assert!(started.elapsed() < Duration::from_millis(1500), "answered {:?} after it was sent: the abandoned call ran", started.elapsed());
        assert_eq!(holding.await.unwrap().unwrap_err(), ComponentError::TimedOut(Duration::from_secs(1)));
    });
}

/// The call that starts an instance is timed from when the instance is made, so a call sent before that ends its
/// time before the holder does. Here the instance is made 300 ms late (the thread is held after both calls are sent),
/// and the queued call is answered "waited its turn" at its own deadline, with the holder still running, and the
/// module is never asked for it.
#[test]
fn a_queued_call_is_answered_at_its_own_deadline_while_the_holder_still_runs() {
    on_listen_fires_runtime(async {
        let silent = Listener::open("127.0.0.1", Serves::Silent).await;
        let module = limiter(Loading { calls_at_once: Some(1), ..lent_within(connects(&[("127.0.0.1", silent.port)]), Duration::from_secs(1)) });
        let hang = to("127.0.0.1", silent.port, "");
        let sent = Instant::now();
        let mut holding = Box::pin(async { (ask(&module, "probe.hang", &hang).await, sent.elapsed()) });
        let mut queued = Box::pin(async { (ask(&module, "probe.hang", &hang).await, sent.elapsed()) });
        assert!(futures::poll!(holding.as_mut()).is_pending());
        assert!(futures::poll!(queued.as_mut()).is_pending());
        std::thread::sleep(Duration::from_millis(300));
        let ((holding_answer, holding_at), (queued_answer, queued_at)) = futures::join!(holding, queued);
        assert_eq!(queued_answer.unwrap_err(), ComponentError::WaitedOut(Duration::from_secs(1)));
        assert_eq!(holding_answer.unwrap_err(), ComponentError::TimedOut(Duration::from_secs(1)));
        assert!(queued_at >= Duration::from_millis(990) && queued_at < Duration::from_millis(1200), "answered {queued_at:?} after it was sent");
        assert!(queued_at + Duration::from_millis(100) < holding_at, "answered at {queued_at:?}, the holder ended at {holding_at:?}: the queued call waited for the holder's end");
        assert_eq!(silent.accepted(), 1, "the module was asked for the holder only");
    });
}

/// A call that waited for a place and ended at its deadline lets the call behind it have the next place that frees:
/// the third call here is sent while the first waits, and runs when the holder ends.
#[test]
fn when_a_queued_call_expires_the_call_behind_it_gets_the_next_free_place() {
    on_listen_fires_runtime(async {
        let silent = Listener::open("127.0.0.1", Serves::Silent).await;
        let module = limiter(Loading { calls_at_once: Some(1), ..lent_within(connects(&[("127.0.0.1", silent.port)]), Duration::from_secs(1)) });
        let hang = to("127.0.0.1", silent.port, "");
        let sent = Instant::now();
        let mut holding = Box::pin(async { (ask(&module, "probe.hang", &hang).await, sent.elapsed()) });
        let mut expiring = Box::pin(async { (ask(&module, "probe.hang", &hang).await, sent.elapsed()) });
        assert!(futures::poll!(holding.as_mut()).is_pending());
        assert!(futures::poll!(expiring.as_mut()).is_pending());
        std::thread::sleep(Duration::from_millis(300));
        let behind = async {
            tokio::time::sleep(Duration::from_millis(600)).await;
            (ask(&module, "probe.state", "{}").await, sent.elapsed())
        };
        let ((holding_answer, holding_at), (expired_answer, expired_at), (behind_answer, behind_at)) = futures::join!(holding, expiring, behind);
        assert_eq!(expired_answer.unwrap_err(), ComponentError::WaitedOut(Duration::from_secs(1)));
        assert!(expired_at >= Duration::from_millis(990) && expired_at < Duration::from_millis(1200), "answered {expired_at:?} after it was sent");
        assert_eq!(holding_answer.unwrap_err(), ComponentError::TimedOut(Duration::from_secs(1)));
        assert_eq!(behind_answer.unwrap(), r#"{"ok":true,"result":{"grants":0,"opened":false}}"#);
        assert!(behind_at >= holding_at, "the call behind ran at {behind_at:?}, before the holder ended at {holding_at:?}");
        assert_eq!(silent.accepted(), 1);
    });
}

/// A call whose caller gave up while it waited leaves the queue when the next call is sent, not when a place frees:
/// with the holder running for a whole second, one call waits after the abandoned one, and the count says so.
#[test]
fn a_caller_that_gave_up_leaves_no_waiting_call_behind_when_the_next_call_is_sent() {
    on_listen_fires_runtime(async {
        let silent = Listener::open("127.0.0.1", Serves::Silent).await;
        let module = std::rc::Rc::new(limiter(Loading { calls_at_once: Some(1), ..lent_within(connects(&[("127.0.0.1", silent.port)]), Duration::from_secs(1)) }));
        ask(&module, "probe.state", "{}").await.unwrap();
        let hang = to("127.0.0.1", silent.port, "");
        let spawn_hang = || {
            tokio::task::spawn_local({
                let (module, hang) = (module.clone(), hang.clone());
                async move { ask(&module, "probe.hang", &hang).await }
            })
        };
        let holding = spawn_hang();
        tokio::time::sleep(Duration::from_millis(100)).await;
        let abandoned = spawn_hang();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(module.calls_waiting(), 1);
        abandoned.abort();
        let _ = abandoned.await;
        let next = spawn_hang();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(module.calls_waiting(), 1, "the abandoned call left the queue and only the call sent after it waits");
        holding.abort();
        next.abort();
    });
}

/// With one place and one waiting call allowed, a third call is refused at once, by name, never sent to the module; the
/// two before it are not disturbed.
#[test]
fn a_call_past_the_calls_that_may_wait_is_refused_at_once() {
    on_listen_fires_runtime(async {
        let silent = Listener::open("127.0.0.1", Serves::Silent).await;
        let module = std::rc::Rc::new(limiter(Loading { calls_at_once: Some(1), calls_waiting: Some(1), ..lent_within(connects(&[("127.0.0.1", silent.port)]), Duration::from_secs(1)) }));
        ask(&module, "probe.state", "{}").await.unwrap();
        let hang = to("127.0.0.1", silent.port, "");
        let spawn_hang = || {
            tokio::task::spawn_local({
                let (module, hang) = (module.clone(), hang.clone());
                async move { ask(&module, "probe.hang", &hang).await }
            })
        };
        let holding = spawn_hang();
        tokio::time::sleep(Duration::from_millis(100)).await;
        let waiting = spawn_hang();
        tokio::time::sleep(Duration::from_millis(100)).await;
        let asked = Instant::now();
        let refused = ask(&module, "probe.state", "{}").await.unwrap_err();
        assert!(asked.elapsed() < Duration::from_millis(300), "refused after {:?}", asked.elapsed());
        assert_eq!(refused, ComponentError::Busy { running: 1, waiting: 1 });
        assert_eq!(refused.to_string(), "the module is busy: 1 calls are running and 1 are waiting, the most that may wait; this call was not sent to it");
        assert_eq!(module.calls_waiting(), 1);
        assert_eq!(holding.await.unwrap().unwrap_err(), ComponentError::TimedOut(Duration::from_secs(1)));
        assert_eq!(waiting.await.unwrap().unwrap_err(), ComponentError::TimedOut(Duration::from_secs(1)));
        assert_eq!(silent.accepted(), 2, "the refused call was never sent to the module");
    });
}

/// A module its host stopped answers the call that held a place with the reason, and the call that waited for a place
/// with the same reason, said as a call that was never sent.
#[test]
fn a_module_stopped_by_its_host_answers_the_calls_still_waiting_as_not_sent_with_the_reason() {
    on_listen_fires_runtime(async {
        let silent = Listener::open("127.0.0.1", Serves::Silent).await;
        let module = std::rc::Rc::new(limiter(Loading { calls_at_once: Some(1), ..lent_within(connects(&[("127.0.0.1", silent.port)]), Duration::from_secs(60)) }));
        ask(&module, "probe.state", "{}").await.unwrap();
        let hang = to("127.0.0.1", silent.port, "");
        let spawn_hang = || {
            tokio::task::spawn_local({
                let (module, hang) = (module.clone(), hang.clone());
                async move { ask(&module, "probe.hang", &hang).await }
            })
        };
        let holding = spawn_hang();
        tokio::time::sleep(Duration::from_millis(100)).await;
        let waiting = spawn_hang();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(module.calls_waiting(), 1);
        module.stop();
        let stopped = ComponentError::Crashed("listen-fire stopped this copy of the module".to_owned());
        assert_eq!(holding.await.unwrap().unwrap_err(), stopped);
        let not_sent = waiting.await.unwrap().unwrap_err();
        assert_eq!(not_sent, ComponentError::NotSent("listen-fire stopped this copy of the module".to_owned()));
        assert_eq!(not_sent.to_string(), "this call was not sent to the module: it was waiting for its turn when its copy stopped (listen-fire stopped this copy of the module)");
        assert_eq!(module.calls_waiting(), 0);
    });
}

/// A call that waited half its deadline for its turn gets the other half, not a fresh deadline.
#[test]
fn a_call_that_waited_for_its_turn_runs_for_the_time_left_of_its_deadline() {
    on_listen_fires_runtime(async {
        let silent = Listener::open("127.0.0.1", Serves::Silent).await;
        let module = std::rc::Rc::new(limiter(Loading { calls_at_once: Some(1), ..lent_within(connects(&[("127.0.0.1", silent.port)]), Duration::from_secs(1)) }));
        ask(&module, "probe.state", "{}").await.unwrap();
        let hang = to("127.0.0.1", silent.port, "");
        let holding = tokio::task::spawn_local({
            let module = module.clone();
            let hang = hang.clone();
            async move { ask(&module, "probe.hang", &hang).await }
        });
        tokio::time::sleep(Duration::from_millis(500)).await;
        let sent = Instant::now();
        assert_eq!(ask(&module, "probe.hang", &hang).await.unwrap_err(), ComponentError::TimedOut(Duration::from_secs(1)));
        assert!(sent.elapsed() >= Duration::from_millis(900) && sent.elapsed() < Duration::from_millis(1300), "ended {:?} after it was sent", sent.elapsed());
        assert_eq!(holding.await.unwrap().unwrap_err(), ComponentError::TimedOut(Duration::from_secs(1)));
    });
}

/// With no bound, calls that each wait on a peer that never answers all run at once and end at the one deadline (a module
/// opens four connections at once, so four): with a bound of two, the third would wait for a place.
#[test]
fn with_no_bound_every_call_runs_at_once() {
    on_listen_fires_runtime(async {
        let silent = Listener::open("127.0.0.1", Serves::Silent).await;
        let module = std::rc::Rc::new(limiter(Loading { calls_at_once: None, ..lent_within(connects(&[("127.0.0.1", silent.port)]), Duration::from_secs(2)) }));
        ask(&module, "probe.state", "{}").await.unwrap();
        let hang = to("127.0.0.1", silent.port, "");
        let started = Instant::now();
        let calls: Vec<_> = (0..4)
            .map(|_| {
                let (module, hang) = (module.clone(), hang.clone());
                tokio::task::spawn_local(async move { ask(&module, "probe.hang", &hang).await })
            })
            .collect();
        for call in calls {
            assert_eq!(call.await.unwrap().unwrap_err(), ComponentError::TimedOut(Duration::from_secs(2)));
        }
        assert!(started.elapsed() < Duration::from_millis(3500), "ended after {:?}", started.elapsed());
    });
}

/// A bound on calls waiting where nothing is bound on calls at once has no effect: every call has a place, so none waits
/// and none is refused (`docs/contracts/run-limits.md`).
#[test]
fn a_bound_on_calls_waiting_does_nothing_where_calls_at_once_are_not_bound() {
    on_listen_fires_runtime(async {
        let silent = Listener::open("127.0.0.1", Serves::Silent).await;
        let module = std::rc::Rc::new(limiter(Loading { calls_at_once: None, calls_waiting: Some(1), ..lent_within(connects(&[("127.0.0.1", silent.port)]), Duration::from_secs(1)) }));
        ask(&module, "probe.state", "{}").await.unwrap();
        let hang = to("127.0.0.1", silent.port, "");
        let calls: Vec<_> = (0..4)
            .map(|_| {
                let (module, hang) = (module.clone(), hang.clone());
                tokio::task::spawn_local(async move { ask(&module, "probe.hang", &hang).await })
            })
            .collect();
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(module.calls_waiting(), 0, "none waits");
        for call in calls {
            assert_eq!(call.await.unwrap().unwrap_err(), ComponentError::TimedOut(Duration::from_secs(1)), "each ran, and none was refused as busy");
        }
        assert_eq!(silent.accepted(), 4);
    });
}

/// A module its host stopped: the call running on it is interrupted at once, long before its deadline,
/// and no copy of it starts after.
#[test]
fn a_module_stopped_by_its_host_is_interrupted_at_once_and_starts_no_copy_after() {
    on_listen_fires_runtime(async {
        let module = std::rc::Rc::new(limiter(Loading { call_deadline: Duration::from_secs(60), ..Loading::new(Reaches::default(), declares_state_and_files()) }));
        ask(&module, "probe.state", "{}").await.unwrap();
        let spinning = tokio::task::spawn_local({
            let module = module.clone();
            async move { ask(&module, "probe.spin", "{}").await }
        });
        tokio::time::sleep(Duration::from_millis(200)).await;
        let stopped = Instant::now();
        module.stop();
        assert_eq!(spinning.await.unwrap().unwrap_err(), ComponentError::Crashed("listen-fire stopped this copy of the module".to_owned()));
        assert!(stopped.elapsed() < Duration::from_millis(500), "stopped after {:?}", stopped.elapsed());
        assert_eq!(module.instances(), module_component::InstanceCount { made: 1, alive: 0 });
        assert_eq!(ask(&module, "probe.state", "{}").await.unwrap_err(), ComponentError::Crashed("the instance stopped".to_owned()));
        assert_eq!(module.instances().made, 1, "no copy started after");
    });
}

#[test]
fn a_trap_closes_the_instances_connections() {
    on_listen_fires_runtime(async {
        let mut echo = Listener::open("127.0.0.1", Serves::Echo).await;
        let module = limiter(lent(connects(&[("127.0.0.1", echo.port)])));
        ask(&module, "probe.connect", &keep(echo.port)).await.unwrap();
        assert!(matches!(ask(&module, "probe.trap", "{}").await.unwrap_err(), ComponentError::Crashed(_)));
        echo.ends(1, Duration::from_secs(1)).await;
        assert_eq!(ask(&module, "probe.kept", "{}").await.unwrap(), r#"{"ok":true,"result":0}"#, "a fresh instance");
    });
}

#[test]
fn a_spin_closes_the_instances_connections() {
    on_listen_fires_runtime(async {
        let mut echo = Listener::open("127.0.0.1", Serves::Echo).await;
        let module = limiter(lent_within(connects(&[("127.0.0.1", echo.port)]), Duration::from_secs(1)));
        ask(&module, "probe.connect", &keep(echo.port)).await.unwrap();
        assert_eq!(ask(&module, "probe.spin", "{}").await.unwrap_err(), ComponentError::TimedOut(Duration::from_secs(1)));
        echo.ends(1, Duration::from_secs(1)).await;
        assert_eq!(ask(&module, "probe.kept", "{}").await.unwrap(), r#"{"ok":true,"result":0}"#, "a fresh instance");
    });
}

#[test]
fn dropping_the_module_closes_its_connections() {
    on_listen_fires_runtime(async {
        let mut echo = Listener::open("127.0.0.1", Serves::Echo).await;
        let module = limiter(lent(connects(&[("127.0.0.1", echo.port)])));
        ask(&module, "probe.connect", &keep(echo.port)).await.unwrap();
        ask(&module, "probe.connect", &keep(echo.port)).await.unwrap();
        assert!(echo.none_ended());
        drop(module);
        echo.ends(2, Duration::from_secs(1)).await;
    });
}

/// The probe, rewritten to connect to 127.0.0.1 on `port` and wait for a
/// byte as its instance is made.
fn probe_waiting_as_it_starts(port: u16) -> Vec<u8> {
    let mut bytes = probe();
    let marker = b"lf-role-probe-start-port:-----";
    let at: Vec<usize> = bytes.windows(marker.len()).enumerate().filter(|(_, w)| *w == marker).map(|(i, _)| i).collect();
    assert_eq!(at.len(), 1, "the probe carries its start marker once");
    bytes[at[0] + 25..at[0] + 30].copy_from_slice(format!("{port:>5}").as_bytes());
    bytes
}

#[test]
fn making_an_instance_that_waits_on_a_connection_is_held_to_the_call_deadline() {
    on_listen_fires_runtime(async {
        let mut echo = Listener::open("127.0.0.1", Serves::Echo).await;
        let loading = as_limiter(lent_within(connects(&[("127.0.0.1", echo.port)]), Duration::from_secs(1)));
        let module = ComponentModule::load_bytes(&probe_waiting_as_it_starts(echo.port), loading).unwrap();
        let started = Instant::now();
        let (first, queued) = futures::join!(ask(&module, "probe.state", "{}"), ask(&module, "probe.state", "{}"));
        assert_eq!(first.unwrap_err(), ComponentError::TimedOut(Duration::from_secs(1)));
        assert_eq!(queued.unwrap_err(), ComponentError::TimedOut(Duration::from_secs(1)), "a call queued behind the start is told the same");
        assert!(started.elapsed() < Duration::from_secs(3), "answered after {:?}", started.elapsed());
        assert_eq!(echo.accepted(), 1, "the start connected");
        echo.ends(1, Duration::from_secs(1)).await;
    });
}

#[test]
fn a_module_dropped_with_a_call_queued_starts_no_instance() {
    on_listen_fires_runtime(async {
        let echo = Listener::open("127.0.0.1", Serves::Echo).await;
        let loading = as_limiter(lent_within(connects(&[("127.0.0.1", echo.port)]), Duration::from_secs(5)));
        let module = ComponentModule::load_bytes(&probe_waiting_as_it_starts(echo.port), loading).unwrap();
        // A call borrows its module, so a module is dropped only after its
        // caller let the call go: here, as soon as the call was queued.
        let state = r#"{"protocolVersion":2,"method":"probe.state","params":{},"settings":{}}"#;
        assert!(module.call_role(state.as_bytes()).now_or_never().is_none(), "the call waits for an instance");
        drop(module);
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert_eq!(echo.accepted(), 0, "an instance started after its module was dropped");
    });
}

// A role filled by a TypeScript module built with module-kit
// (packages/module-kit/__test__/fixtures/models-echo): the models role's
// interface, lent `fetch` and `log` as an adapter is, and nothing else.

const MODELS: &str = "lf:module/models@0.1.0";

/// A fixture of module-kit, built once per test binary with its tools (`judge` builds it for the judge role).
fn kit_fixture(role: &'static str, built: &'static OnceLock<PathBuf>) -> Vec<u8> {
    let path = built.get_or_init(|| {
        let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../packages/module-kit/__test__/fixtures/models-echo/build.mjs");
        let output = Command::new("node")
            .arg(&script)
            .arg(role)
            .output()
            .unwrap_or_else(|e| panic!("running `node {}` (needs Node and `pnpm install`): {e}", script.display()));
        assert!(output.status.success(), "`node {}` failed:\n{}", script.display(), String::from_utf8_lossy(&output.stderr));
        PathBuf::from(String::from_utf8(output.stdout).unwrap().trim())
    });
    std::fs::read(path).unwrap()
}

fn models_echo() -> Vec<u8> {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    kit_fixture("models", &BUILT)
}

fn judge_echo() -> Vec<u8> {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    kit_fixture("judge", &BUILT)
}

/// The slot protocol's envelope, whose version is the text "2" (the probe's
/// limiter protocol ignores the version).
async fn ask_slot(module: &ComponentModule, method: &str, params: &str) -> Result<String, ComponentError> {
    let envelope = format!(r#"{{"protocolVersion":"2","method":"{method}","params":{params},"settings":{{}}}}"#);
    module.call_role(envelope.as_bytes()).await.map(|answer| String::from_utf8(answer).unwrap())
}

fn models(reaches: Reaches) -> ComponentModule {
    ComponentModule::load_bytes(&models_echo(), Loading { contract: Contract::Role { export: MODELS.to_owned() }, ..Loading::new(reaches, declares_state_and_files()) }).unwrap()
}

#[test]
fn a_typescript_module_fills_the_models_role() {
    assert!(exports_of(&models_echo(), None).unwrap().contains(&MODELS.to_string()));
    assert_eq!(capabilities_of(&models_echo(), None).unwrap(), Capabilities { call_handle: false, connect: false, models: false, files: false });
    on_listen_fires_runtime(async {
        let module = models(Reaches::default());
        let manifest = ask_slot(&module, "manifest", "{}").await.unwrap();
        assert!(manifest.starts_with(r#"{"ok":true,"result":{"#), "{manifest}");
        assert!(manifest.contains(r#""slot":"models""#) && manifest.contains(r#""methods":["models.call"]"#), "{manifest}");
        assert_eq!(ask_slot(&module, "models.call", r#"{"prompt":"hi"}"#).await.unwrap(), r#"{"ok":true,"result":{"text":"echo: hi"}}"#);
        let unknown = ask_slot(&module, "models.nothing", "{}").await.unwrap();
        assert!(unknown.contains(r#""ok":false"#) && unknown.contains("method_not_implemented"), "{unknown}");
    });
}

/// Answers every request with `hi`, and counts the connections it took.
async fn answering_hi() -> (u16, std::rc::Rc<std::cell::Cell<usize>>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let accepted = std::rc::Rc::new(std::cell::Cell::new(0));
    let counted = accepted.clone();
    tokio::task::spawn_local(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            counted.set(counted.get() + 1);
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
                socket.write_all(b"HTTP/1.1 200 X\r\ncontent-length: 2\r\nconnection: close\r\n\r\nhi").await.unwrap();
            });
        }
    });
    (port, accepted)
}

#[test]
fn a_role_module_is_lent_fetch_to_the_hosts_it_may_reach_and_refused_the_rest() {
    on_listen_fires_runtime(async {
        let (port, accepted) = answering_hi().await;
        let call = format!(r#"{{"fetch":"http://127.0.0.1:{port}/x"}}"#);
        let unlisted = models(Reaches { declared: vec!["api.airtable.com".to_owned()], origins: Vec::new(), address_field: None, any_host: false });
        let refused = ask_slot(&unlisted, "models.call", &call).await.unwrap();
        assert!(refused.contains(&format!("this module may not reach 127.0.0.1:{port}: the host refused the request")), "{refused}");
        assert_eq!(accepted.get(), 0);
        let listed = models(Reaches { declared: vec![], origins: Origin::of(&format!("http://127.0.0.1:{port}")).into_iter().collect(), address_field: None, any_host: false });
        assert_eq!(ask_slot(&listed, "models.call", &call).await.unwrap(), r#"{"ok":true,"result":{"fetched":"hi"}}"#);
        assert_eq!(accepted.get(), 1);
        // An override's origin: its port, on any path; another port of its host is refused by host and port.
        let (other, reached) = answering_hi().await;
        let origin = models(Reaches { declared: vec![], origins: Origin::of(&format!("http://127.0.0.1:{port}/v1")).into_iter().collect(), address_field: None, any_host: false });
        let elsewhere = format!(r#"{{"fetch":"http://127.0.0.1:{port}/admin"}}"#);
        assert_eq!(ask_slot(&origin, "models.call", &elsewhere).await.unwrap(), r#"{"ok":true,"result":{"fetched":"hi"}}"#);
        assert_eq!(accepted.get(), 2);
        let other_port = format!(r#"{{"fetch":"http://127.0.0.1:{other}/v1"}}"#);
        let refused = ask_slot(&origin, "models.call", &other_port).await.unwrap();
        assert!(refused.contains(&format!("this module may not reach 127.0.0.1:{other}: the host refused the request")), "{refused}");
        assert_eq!(reached.get(), 0);
    });
}

/// Answers every request `302` to `location`.
/// A host that answers every request with `status`, sending it on to `location`.
async fn redirecting_to(status: u16, location: String) -> u16 {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::task::spawn_local(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let location = location.clone();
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
                let answer = format!("HTTP/1.1 {status} Moved\r\nlocation: {location}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
                socket.write_all(answer.as_bytes()).await.unwrap();
            });
        }
    });
    port
}

/// A host the module may reach redirects it to one it may not (`localhost`, which reaches the same
/// loopback listener by another name), by each redirect status: no request reaches the second host.
#[test]
fn a_redirect_from_a_host_the_module_may_reach_to_one_it_may_not_sends_no_second_request() {
    on_listen_fires_runtime(async {
        for status in [301, 302, 303, 307, 308] {
            let (other, accepted) = answering_hi().await;
            let allowed = redirecting_to(status, format!("http://localhost:{other}/second")).await;
            let module = models(Reaches { declared: vec![], origins: Origin::of(&format!("http://127.0.0.1:{allowed}")).into_iter().collect(), address_field: None, any_host: false });
            let answered = ask_slot(&module, "models.call", &format!(r#"{{"fetch":"http://127.0.0.1:{allowed}/first"}}"#)).await.unwrap();
            eprintln!("redirected by {status}: {answered}");
            assert_eq!(accepted.get(), 0, "{status}: the host it may not reach was sent no request: {answered}");
            // Not followed: the module reads the redirect's own empty body.
            assert_eq!(answered, r#"{"ok":true,"result":{"fetched":""}}"#, "{status}");
        }
    });
}

#[test]
fn a_role_module_logs_through_the_host() {
    on_listen_fires_runtime(async {
        let module = models(Reaches::default());
        ask_slot(&module, "models.call", r#"{"prompt":"hi"}"#).await.unwrap();
        let lines = module.take_logs();
        assert!(lines.iter().any(|line| line.level == "info" && line.message == "models-echo answers hi"), "{lines:?}");
    });
}

/// What an adapter is lent, and so all a role module built by the kit imports.
const LENT_TO_A_KIT_MODULE: [&str; 24] = [
    "lf:module/host@0.1.0",
    "wasi:cli/environment@0.2.12",
    "wasi:cli/exit@0.2.12",
    "wasi:cli/stderr@0.2.12",
    "wasi:cli/stdin@0.2.12",
    "wasi:cli/stdout@0.2.12",
    "wasi:cli/terminal-input@0.2.12",
    "wasi:cli/terminal-output@0.2.12",
    "wasi:cli/terminal-stderr@0.2.12",
    "wasi:cli/terminal-stdin@0.2.12",
    "wasi:cli/terminal-stdout@0.2.12",
    "wasi:clocks/monotonic-clock@0.2.12",
    "wasi:clocks/monotonic-clock@0.3.0",
    "wasi:clocks/types@0.3.0",
    "wasi:clocks/wall-clock@0.2.12",
    "wasi:filesystem/preopens@0.2.12",
    "wasi:filesystem/types@0.2.12",
    "wasi:http/client@0.3.0",
    "wasi:http/types@0.3.0",
    "wasi:io/error@0.2.12",
    "wasi:io/poll@0.2.12",
    "wasi:io/streams@0.2.12",
    "wasi:random/insecure-seed@0.2.12",
    "wasi:random/random@0.3.0",
];

#[test]
fn a_role_component_imports_what_an_adapter_is_lent_and_nothing_else() {
    for bytes in [models_echo(), judge_echo()] {
        let mut imports = imports_of(&bytes, None).unwrap();
        imports.sort();
        assert_eq!(imports, LENT_TO_A_KIT_MODULE.to_vec());
    }
}

#[test]
fn a_typescript_module_fills_the_judge_role() {
    const JUDGE: &str = "lf:module/judge@0.1.0";
    assert!(exports_of(&judge_echo(), None).unwrap().contains(&JUDGE.to_string()));
    assert!(!exports_of(&judge_echo(), None).unwrap().contains(&MODELS.to_string()));
    on_listen_fires_runtime(async {
        let module = ComponentModule::load_bytes(&judge_echo(), Loading { contract: Contract::Role { export: JUDGE.to_owned() }, ..Loading::new(Reaches::default(), declares_state_and_files()) }).unwrap();
        let answer = ask_slot(&module, "judge.arbitrate", r#"{"candidates":[]}"#).await.unwrap();
        assert_eq!(answer, r#"{"ok":true,"result":{"index":null,"cost":[]}}"#);
    });
}

fn refusal_of(answer: &str) -> (String, String) {
    assert!(answer.starts_with(r#"{"ok":false,"error":{"code":""#), "{answer}");
    let code = answer.split(r#""code":""#).nth(1).and_then(|rest| rest.split('"').next()).unwrap().to_owned();
    let message = answer.split(r#""message":""#).nth(1).and_then(|rest| rest.split('"').next()).unwrap().to_owned();
    (code, message)
}

#[test]
fn an_answer_that_goes_wrong_inside_the_module_comes_back_as_an_answer_and_the_instance_carries_on() {
    on_listen_fires_runtime(async {
        let module = models(Reaches::default());
        for (how, message) in [
            ("throw", "the module threw"),
            ("reject", "the module rejected"),
            ("bigint", ""),
            ("scalar", "the answer is not an object"),
        ] {
            let answer = ask_slot(&module, "probe.misbehave", &format!(r#"{{"how":"{how}"}}"#)).await.unwrap();
            let (code, said) = refusal_of(&answer);
            assert_eq!(code, "module_error", "{how}: {answer}");
            // The engine words a BigInt's refusal; only that it is said matters.
            assert!(if message.is_empty() { !said.is_empty() } else { said == message }, "{how}: {answer}");
            assert_eq!(ask_slot(&module, "models.call", r#"{"prompt":"next"}"#).await.unwrap(), r#"{"ok":true,"result":{"text":"echo: next"}}"#, "after {how}");
        }
    });
}

#[test]
fn a_request_that_is_not_json_is_answered_with_fixed_text_that_quotes_none_of_it() {
    on_listen_fires_runtime(async {
        let module = models(Reaches::default());
        let broken = r#"{"protocolVersion":"2","method":"models.call","params":{},"settings":{"apiKey":"sk-made-up-key-7731""#;
        let answer = String::from_utf8(module.call_role(broken.as_bytes()).await.unwrap()).unwrap();
        assert_eq!(refusal_of(&answer), ("bad_request".to_owned(), "the request is not JSON".to_owned()));
        assert!(!answer.contains("sk-made-up") && !answer.contains("7731") && !answer.contains("apiKey"), "{answer}");
    });
}

/// The package declares state and files: each call is lent what its lending carries.
fn declares_state_and_files() -> module_component::Declared {
    module_component::Declared { state: module_component::Declaration::Declared, files: module_component::Declaration::Declared }
}
