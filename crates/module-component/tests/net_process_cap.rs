// The cap on connections being opened at once in the whole process. A test
// binary of its own, so no other test's connections share the cap.
//
// The probe is built before the tests, never by them:
//   node crates/module-component/tests/fixture/role-probe/build.mjs

mod listeners;

use std::path::PathBuf;
use std::time::Duration;

use listeners::{Listener, Serves, connects, on_listen_fires_runtime};
use module_component::{CONNECTING_IN_PROCESS, ComponentModule, Connecting, Contract, Loading, Reaches, Within};

fn probe() -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixture/role-probe/role-probe.wasm");
    std::fs::read(&path).unwrap_or_else(|e| panic!("reading {} ({e}): build it first", path.display()))
}

#[test]
fn the_process_opens_at_most_8_connections_at_once() {
    on_listen_fires_runtime(async {
        let silent = Listener::open("127.0.0.1", Serves::Silent).await;
        let modules: Vec<ComponentModule> = (0..3)
            .map(|_| {
                let connects = connects(&[("127.0.0.1", silent.port)]).with_limits(Within { connect: Duration::from_secs(10), tls: Duration::from_secs(1) });
                let loading = Loading {
                    contract: Contract::Role { export: "lf:module/limiter@0.1.0".to_owned() },
                    connecting: Connecting::To(connects),
                    ..Loading::new(Reaches::default())
                };
                ComponentModule::load_bytes(&probe(), loading).unwrap()
            })
            .collect();
        let handshake = format!(r#"{{"protocolVersion":2,"method":"probe.connect","params":{{"host":"127.0.0.1","port":{},"tls":"localhost"}},"settings":{{}}}}"#, silent.port);
        let calls = modules.iter().flat_map(|module| (0..4).map(|_| module.call_role(handshake.as_bytes())));
        let answers = futures::future::join_all(calls).await;
        let slow = r#"{"error":{"code":"NET","message":"TLS with localhost did not finish within 1 s"},"ok":false}"#;
        for answer in answers {
            assert_eq!(String::from_utf8(answer.unwrap()).unwrap(), slow);
        }
        assert_eq!(silent.accepted(), 12);
        assert_eq!(silent.most_talking_at_once(), CONNECTING_IN_PROCESS, "handshakes under way at once");
    });
}
