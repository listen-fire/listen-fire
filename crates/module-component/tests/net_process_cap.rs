// The cap on connections being opened at once in the whole process. A test
// binary of its own, so no other test's connections share the cap. The cap
// on connects under way is tested in src/net.rs, where a lookup can be held.
//
// The probe is built before the tests, never by them:
//   node crates/module-component/tests/fixture/role-probe/build.mjs

mod listeners;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use listeners::{Listener, Serves, connects, on_listen_fires_runtime};
use module_component::{CONNECTING_IN_PROCESS, ComponentModule, Connecting, Contract, Loading, Reaches, Within};

fn probe() -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixture/role-probe/role-probe.wasm");
    std::fs::read(&path).unwrap_or_else(|e| panic!("reading {} ({e}): build it first", path.display()))
}

fn limiter(port: u16, within: Within) -> ComponentModule {
    let loading = Loading {
        contract: Contract::Role { export: "lf:module/limiter@0.1.0".to_owned() },
        connecting: Connecting::To(connects(&[("127.0.0.1", port)]).with_limits(within)),
        ..Loading::new(Reaches::default(), declares_state_and_files())
    };
    ComponentModule::load_bytes(&probe(), loading).unwrap()
}

async fn until(what: &str, within: Duration, done: impl Fn() -> bool) {
    let waiting = async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(within, waiting).await.unwrap_or_else(|_| panic!("{what} within {within:?}"));
}

#[test]
fn the_process_opens_at_most_8_connections_at_once() {
    on_listen_fires_runtime(async {
        let silent = Listener::open("127.0.0.1", Serves::Silent).await;
        let port = silent.port;
        let modules: Vec<ComponentModule> = (0..3).map(|_| limiter(port, Within { connect: Duration::from_secs(10), tls: Duration::from_secs(5) })).collect();
        let handshake = format!(r#"{{"protocolVersion":2,"method":"probe.connect","params":{{"host":"127.0.0.1","port":{port},"tls":"localhost"}},"settings":{{}}}}"#);
        let calls = modules.iter().flat_map(|module| (0..4).map(|_| module.call_role(handshake.as_bytes())));
        let answering = futures::future::join_all(calls);
        let late = limiter(port, Within { connect: Duration::from_secs(1), tls: Duration::from_secs(5) });
        let checking = async {
            // 12 handshakes asked for, against a server that never answers one.
            until("8 handshakes under way", Duration::from_secs(4), || silent.talking_now() >= CONNECTING_IN_PROCESS).await;
            tokio::time::sleep(Duration::from_millis(300)).await;
            assert_eq!(silent.talking_now(), CONNECTING_IN_PROCESS, "handshakes under way at once");
            // A connect that waits for the cap is held to its own time limit.
            let plain = format!(r#"{{"protocolVersion":2,"method":"probe.connect","params":{{"host":"127.0.0.1","port":{port}}},"settings":{{}}}}"#);
            let started = Instant::now();
            let waited = tokio::time::timeout(Duration::from_secs(4), late.call_role(plain.as_bytes())).await.expect("a connect waiting for the cap was not held to its time limit of 1 s");
            let slow = format!(r#"{{"error":{{"code":"NET","message":"127.0.0.1:{port} did not accept a connection within 1 s"}},"ok":false}}"#);
            assert_eq!(String::from_utf8(waited.unwrap()).unwrap(), slow);
            assert!(started.elapsed() < Duration::from_secs(3), "answered after {:?}", started.elapsed());
        };
        let (answers, ()) = futures::join!(answering, checking);
        // A handshake that waited for the cap past its time limit never began,
        // and is answered as one that did not finish.
        let slow = r#"{"error":{"code":"NET","message":"TLS with localhost did not finish within 5 s"},"ok":false}"#;
        for answer in answers {
            assert_eq!(String::from_utf8(answer.unwrap()).unwrap(), slow);
        }
        assert!((CONNECTING_IN_PROCESS..=12).contains(&silent.ever_talked()), "{} handshakes began", silent.ever_talked());
    });
}

/// The package declares state and files: each call is lent what its lending carries.
fn declares_state_and_files() -> module_component::Declared {
    module_component::Declared { state: module_component::Declaration::Declared, files: module_component::Declaration::Declared }
}
