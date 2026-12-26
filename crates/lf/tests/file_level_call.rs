//! A call written at the top of a file never runs: code runs only when an
//! export is run, a `fire` in another function starts it, or a listen
//! receives an event. `listen-fire check` refuses it, and no run of the
//! file writes what the called function would.

use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};

use module_kit::*;
use serde_json::Value;

#[derive(Clone, Default)]
struct Crm {
    written: Arc<Mutex<Vec<String>>>,
}

impl Adapter for Crm {
    fn manifest(&self) -> AdapterManifest {
        AdapterManifest::new("crm").triggers(["webhook"])
    }

    async fn list_entry_points(&self, _: &Ctx) -> Answer<Vec<EntryPoint>> {
        Ok(vec![EntryPoint { type_id: "Deals".into(), display_name: "Deals".into(), writable: true, readable: true, description: None, rest: Obj::new() }])
    }

    async fn describe(&self, _: &Ctx, request: Describe) -> Answer<Option<TypeDescriptor>> {
        Ok((request.type_id == "Deals").then(|| TypeDescriptor {
            type_id: "Deals".into(),
            display_name: "Deals".into(),
            fields: vec![Field::new("Name", "string", true, true)],
            references: vec![],
            deletable: None,
            rest: Obj::new(),
        }))
    }

    async fn create_record(&self, _: &Ctx, request: CreateRecord) -> Answer<Written> {
        let name = request.fields.get("Name").and_then(Js::as_str).unwrap_or_default().to_string();
        self.written.lock().unwrap().push(name.clone());
        Ok(Written { record: RecordRef { adapter_type: "crm".into(), external_id: format!("written-{name}"), record_type: "Deals".into(), data: request.fields, url: None }, events: None })
    }
}

fn serve(crm: Crm) -> u16 {
    let (sent, port) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async move {
            let listener = module_kit::Listener::bind(&module_kit::Address::Tcp(([127, 0, 0, 1], 0).into())).await.unwrap();
            sent.send(listener.address().parse::<u16>().unwrap()).unwrap();
            Host::new().adapter(crm).serve(listener).await.unwrap();
        });
    });
    port.recv().unwrap()
}

struct Project(PathBuf);

impl Project {
    fn new(port: u16) -> Project {
        let root = std::env::temp_dir().join(format!("lf-file-level-call-{}-{port}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        assert!(Command::new(env!("CARGO_BIN_EXE_listen-fire")).arg("init").arg(&root).output().unwrap().status.success());
        std::fs::remove_file(root.join("movements/hello.mvt")).unwrap();
        std::fs::create_dir_all(root.join("externals/crm")).unwrap();
        std::fs::write(root.join("externals/crm/lf-external.yaml"), format!("name: crm\nkind: adapter\nprotocol: 2\nurl: http://127.0.0.1:{port}/crm\n")).unwrap();
        Project(root)
    }

    fn lf(&self, args: &[&str]) -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_listen-fire")).args(args).current_dir(&self.0).output().unwrap();
        format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
    }

    /// `movement` written, and each error `listen-fire check` gives it.
    fn checked(&self, movement: &str) -> Vec<String> {
        std::fs::write(self.0.join("movements/m.mvt"), movement).unwrap();
        let out = self.lf(&["check", "--json"]);
        let checked: Value = serde_json::from_str(&out).unwrap_or_else(|e| panic!("not JSON ({e}): {out}"));
        let diagnostics = checked["diagnostics"].as_array().unwrap_or_else(|| panic!("no diagnostics: {checked}"));
        diagnostics.iter().filter(|d| d["severity"] == "error").map(|d| d["code"].as_str().unwrap_or_default().to_string()).collect()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

const PROGRAM: &str = "import { crm } from adapters\nc = connect crm\n\nfunction h() {\n  write c-[:Deals]-> { Name: \"from h\" }\n}\nh()\n\nfunction go(run: <manual-[:Invocations]->>) { }\nlisten to manual-[:Invocations]-> fire go\n";

#[test]
fn a_call_at_the_top_of_a_file_is_refused_and_never_runs() {
    let crm = Crm::default();
    let project = Project::new(serve(crm.clone()));
    let checked = project.checked(PROGRAM);
    let ran = project.lf(&["run", "go", "--json"]);
    project.lf(&["drain", "--until-idle", "--max-seconds", "30"]);
    assert_eq!(*crm.written.lock().unwrap(), Vec::<String>::new(), "{ran}");
    assert_eq!(checked, ["MOV_FILE_STATEMENT_NEVER_RUNS"], "{ran}");
}
