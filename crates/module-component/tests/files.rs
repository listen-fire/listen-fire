// The files interface (`lf:module/call-files`), as far as this release builds it: a component of
// either files world loads, the host says it imports files, and a call to `put` or `read` is
// answered by the host's statement that it serves no files yet. Nothing is stored, opened or read.

use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;

use module_component::{ComponentModule, Lending, Loading, Reaches};

/// Builds the two fixtures once per test binary, with module-kit's tools.
fn built() -> &'static (PathBuf, PathBuf) {
    static BUILT: OnceLock<(PathBuf, PathBuf)> = OnceLock::new();
    BUILT.get_or_init(|| {
        let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixture/filer/build.mjs");
        let output = Command::new("node")
            .arg(&script)
            .output()
            .unwrap_or_else(|e| panic!("running `node {}` (needs Node and `pnpm install`): {e}", script.display()));
        assert!(output.status.success(), "`node {}` failed:\n{}", script.display(), String::from_utf8_lossy(&output.stderr));
        let printed = String::from_utf8(output.stdout).unwrap();
        let mut paths = printed.lines().map(PathBuf::from);
        (paths.next().unwrap(), paths.next().unwrap())
    })
}

fn on_listen_fire_runtime<F: Future>(future: F) -> F::Output {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    tokio::task::LocalSet::new().block_on(&runtime, future)
}

fn loading() -> Loading {
    Loading::new(Reaches::default())
}

const NOT_SERVED: &str = "listen-fire does not serve files yet";

async fn ask(module: &ComponentModule, op: &str) -> String {
    let envelope = format!(r#"{{"op":"{op}"}}"#);
    let calling = module_component::Calling { tenant: "t", envelope: envelope.as_bytes(), header: None, lending: Lending::refusing("no state") };
    String::from_utf8(module.call_with(calling).await.unwrap()).unwrap()
}

#[test]
fn a_component_of_each_files_world_loads_and_says_it_imports_files() {
    let (filer, state_filer) = built();
    on_listen_fire_runtime(async {
        for wasm in [filer, state_filer] {
            let module = ComponentModule::load(wasm, loading()).unwrap_or_else(|e| panic!("{}: {e}", wasm.display()));
            assert!(module.capabilities().files);
            assert_eq!(ask(&module, "echo").await, "echo");
            let bytes = std::fs::read(wasm).unwrap();
            assert!(module_component::capabilities_of(&bytes, None).unwrap().files);
        }
    });
}

#[test]
fn a_component_that_does_not_import_files_does_not_say_so() {
    let hello = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixture/hello/hello.wasm");
    if !hello.exists() {
        let output = Command::new("node").arg(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixture/hello/build.mjs")).output().unwrap();
        assert!(output.status.success());
    }
    on_listen_fire_runtime(async {
        assert!(!ComponentModule::load(&hello, loading()).unwrap().capabilities().files);
    });
}

#[test]
fn put_and_read_answer_that_this_listen_fire_serves_no_files() {
    let (filer, state_filer) = built();
    on_listen_fire_runtime(async {
        for wasm in [filer, state_filer] {
            let module = ComponentModule::load(wasm, loading()).unwrap();
            assert_eq!(ask(&module, "put").await, format!("err:{NOT_SERVED}"));
            assert_eq!(ask(&module, "read").await, format!("err:{NOT_SERVED}"));
        }
    });
}
