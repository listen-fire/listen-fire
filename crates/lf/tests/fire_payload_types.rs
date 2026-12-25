//! A fire's payload node, through `listen-fire check`, `run`, `drain` and
//! `runs rerun`: a node whose `Stage` is typed by a `type` that borrows a
//! deal's `Stage` (a choice of "Won" or "Lost") takes a fired value as the
//! same node typed by a declared choice does. The check refuses a value
//! outside the choice wherever a program builds one, so the value reaches
//! the run's own judge of a fire the one way it can: a fired run that failed
//! is rerun after its function's node changed, and the rerun is judged
//! against the arguments the fire kept. The module holds two deals, named
//! "Won" and "Pending"; it refuses every write until told otherwise, and
//! keeps the name of each deal a run writes. A node built through the
//! `<text>` form is fired as data, as a node built through any form is.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use module_kit::*;
use serde_json::Value;

#[derive(Clone, Default)]
struct Crm {
    writes: Arc<AtomicBool>,
    written: Arc<Mutex<Vec<String>>>,
}

fn deal(name: &str) -> Obj {
    obj! { "Name" => Js::str(name), "Stage" => Js::str("Won") }
}

impl Adapter for Crm {
    fn manifest(&self) -> AdapterManifest {
        AdapterManifest::new("crm").triggers(["webhook"])
    }

    async fn list_entry_points(&self, _: &Ctx) -> Answer<Vec<EntryPoint>> {
        Ok(vec![EntryPoint { type_id: "Deal".into(), display_name: "Deal".into(), writable: true, readable: true, description: None, rest: Obj::new() }])
    }

    async fn describe(&self, _: &Ctx, request: Describe) -> Answer<Option<TypeDescriptor>> {
        let mut stage = Field::new("Stage", "enum", false, false);
        stage.enum_values = Some(vec!["Won".into(), "Lost".into()]);
        Ok((request.type_id == "Deal").then(|| TypeDescriptor {
            type_id: "Deal".into(),
            display_name: "Deal".into(),
            fields: vec![Field::new("Name", "string", true, true), stage],
            references: vec![],
            deletable: None,
            rest: Obj::new(),
        }))
    }

    async fn get_field_value(&self, _: &Ctx, request: GetFieldValue) -> Answer<Js> {
        Ok(request.position.field(&request.field_id).cloned().unwrap_or(Js::Null))
    }

    async fn get_related(&self, _: &Ctx, request: GetRelated) -> Answer<Vec<Related>> {
        Ok(match request.field_id.as_str() {
            "Deal" => vec![request.related(Position::stable("crm", "Deal", "d1", deal("Won"))), request.related(Position::stable("crm", "Deal", "d2", deal("Pending")))],
            _ => Vec::new(),
        })
    }

    async fn create_record(&self, _: &Ctx, request: CreateRecord) -> Answer<Written> {
        if !self.writes.load(Ordering::SeqCst) {
            return Err(ModuleError::bad_request("no writes yet"));
        }
        let name = request.fields.get("Name").and_then(Js::as_str).unwrap_or_default().to_string();
        self.written.lock().unwrap().push(name.clone());
        Ok(Written { record: RecordRef { adapter_type: "crm".into(), external_id: format!("written-{name}"), record_type: "Deal".into(), data: request.fields, url: None }, events: None })
    }
}

/// The module host on a loopback port of its own thread; its port.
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

/// `g` firing `found` for each deal with a node of the deal's name.
const FIRES: &str = "pipeline-[d:Deal]-> {\n    fire found(graph<Found> { Stage: d.Name })\n  }";

/// The program, its node's `Stage` typed `<form>`, `g`'s body `body`.
fn program(form: &str, body: &str) -> String {
    format!(
        "import {{ crm }} from adapters\npipeline = connect crm\n\n\
         type K = <\"Won\" | \"Lost\">\ntype S = <pipeline-[:Deal]->.Stage>\n\n\
         node Found {{\n  Stage: <{form}>\n}}\n\n\
         function found(f: <Found>) {{\n  write pipeline-[:Deal]-> {{ Name: \"fired ${{f.Stage}}\" }}\n}}\n\n\
         function g(run: <manual-[:Invocations]->>) {{\n  {body}\n}}\n\n\
         listen to manual-[:Invocations]-> fire g\n"
    )
}

struct Project(PathBuf);

impl Project {
    fn new(port: u16) -> Project {
        let root = std::env::temp_dir().join(format!("lf-fire-payload-types-{}-{port}", std::process::id()));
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

    /// `movement` written, and the errors `listen-fire check` gives it.
    fn checked(&self, movement: &str) -> Vec<String> {
        std::fs::write(self.0.join("movements/m.mvt"), movement).unwrap();
        let out = self.lf(&["check", "--json"]);
        let checked: Value = serde_json::from_str(&out).unwrap_or_else(|e| panic!("not JSON ({e}): {out}"));
        let diagnostics = checked["diagnostics"].as_array().unwrap_or_else(|| panic!("no diagnostics: {checked}"));
        diagnostics.iter().filter(|d| d["severity"] == "error").map(|d| format!("{}: {}", d["code"].as_str().unwrap_or_default(), d["message"].as_str().unwrap_or_default())).collect()
    }

    /// Each run `g`'s run fired, by its id.
    fn fired_runs(&self) -> Vec<String> {
        let ran: Value = serde_json::from_str(&self.lf(&["run", "g", "--json"])).unwrap();
        let drained = self.lf(&["drain", "--until-idle", "--max-seconds", "30"]);
        let ids: Vec<String> = ran["runs"].as_array().into_iter().flatten().filter_map(|run| run["runId"].as_str().map(String::from)).collect();
        let fired = ids.iter().flat_map(|id| {
            let shown: Value = serde_json::from_str(&self.lf(&["runs", "show", id, "--json"])).unwrap_or(Value::Null);
            shown["run"]["fired"].as_array().into_iter().flatten().filter_map(|fired| fired["run"].as_str().map(String::from)).collect::<Vec<_>>()
        });
        let fired: Vec<String> = fired.collect();
        assert_eq!(fired.len(), 2, "one fire for each deal: {ran}\n{drained}");
        fired
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

/// A node first typed `<text>`, fired once for each deal and failed at its
/// write; then retyped `<form>`, and each failed run rerun: what the reruns
/// write, and each line the tool says of a rerun it refuses.
fn reran(form: &str) -> (Vec<String>, Vec<String>) {
    let crm = Crm::default();
    let project = Project::new(serve(crm.clone()));
    assert_eq!(project.checked(&program("text", FIRES)), Vec::<String>::new());
    let fired = project.fired_runs();
    // The check refuses a deal's name built into a choice, so `g` fires no more.
    assert_eq!(project.checked(&program(form, "idle = true")), Vec::<String>::new(), "<{form}> checks clean");
    crm.writes.store(true, Ordering::SeqCst);
    // A refusal names its run, which differs from project to project.
    let refused = fired.iter().map(|id| project.lf(&["runs", "rerun", id, "--force"])).filter_map(|said| said.find("found's parameter").map(|at| said[at..].trim().to_string())).collect();
    let mut written = crm.written.lock().unwrap().clone();
    written.sort();
    (written, refused)
}

#[test]
fn a_fire_holds_a_payload_field_typed_by_a_borrowed_choice_as_it_holds_a_declared_choice() {
    let declared = reran("K");
    assert_eq!(declared.0, ["fired Won"], "only the rerun whose value is one of the choices runs: {declared:?}");
    assert_eq!(declared.1.len(), 1, "{declared:?}");
    assert!(declared.1[0].contains("`Stage` is text, not one of \"Won\", \"Lost\""), "{declared:?}");
    let borrowed = reran("S");
    assert_eq!(borrowed, declared, "the borrowed choice is held as the declared one is");
}
