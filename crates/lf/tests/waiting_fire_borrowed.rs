//! `listen-fire check` of a waiting run whose `fire` hands a node a value
//! outside one of its fields' types: the node's `Stage` typed by a declared
//! choice (the control) and typed by a type borrowed off a deal's `Stage`.
//! The run parks on a sleep before its fire, holding a `Stage` that is text;
//! the text then retypes the node and hands a value that fits, so only the
//! waiting run's own value is outside the type.

use std::path::PathBuf;
use std::process::Command;

use module_kit::*;
use serde_json::Value;

#[derive(Clone, Default)]
struct Crm;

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
}

/// The module host on a loopback port of its own thread; its port.
fn serve() -> u16 {
    let (sent, port) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async move {
            let listener = module_kit::Listener::bind(&module_kit::Address::Tcp(([127, 0, 0, 1], 0).into())).await.unwrap();
            sent.send(listener.address().parse::<u16>().unwrap()).unwrap();
            Host::new().adapter(Crm).serve(listener).await.unwrap();
        });
    });
    port.recv().unwrap()
}

/// `g` runs `body`.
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
        let root = std::env::temp_dir().join(format!("lf-waiting-fire-borrowed-{}-{port}", std::process::id()));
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

    fn write(&self, movement: &str) {
        std::fs::write(self.0.join("movements/m.mvt"), movement).unwrap();
    }

    /// The check's diagnostics, as `code severity: message`.
    fn diagnostics(&self) -> Vec<String> {
        let out = self.lf(&["check", "--json"]);
        let checked: Value = serde_json::from_str(&out).unwrap_or_else(|e| panic!("not JSON ({e}): {out}"));
        let diagnostics = checked["diagnostics"].as_array().unwrap_or_else(|| panic!("no diagnostics: {checked}"));
        diagnostics.iter().map(|d| format!("{} {}: {}", d["code"].as_str().unwrap_or_default(), d["severity"].as_str().unwrap_or_default(), d["message"].as_str().unwrap_or_default())).collect()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

/// A run parked before its fire with `Stage` typed text and handed a text;
/// then the node retyped `<form>` and the fire handed "Won": what `check` says.
fn checked_after_retyping(form: &str) -> Vec<String> {
    let project = Project::new(serve());
    project.write(&program("text", "await sleep(1h)\n  fire found(graph<Found> { Stage: run.Text })"));
    assert_eq!(project.diagnostics(), Vec::<String>::new(), "the old text checks clean");
    let ran = project.lf(&["run", "g"]);
    assert!(ran.contains("parked"), "the run waits: {ran}");
    project.write(&program(form, "idle = true"));
    project.diagnostics()
}

#[test]
fn a_waiting_fire_outside_a_declared_choice_is_warned() {
    let said = checked_after_retyping("K");
    assert!(said.iter().any(|d| d.starts_with("MOV_WAITING_FIRE warning") && d.contains("fire found")), "{said:?}");
}

#[test]
fn a_waiting_fire_outside_a_borrowed_choice_is_warned() {
    let said = checked_after_retyping("S");
    eprintln!("BORROWED SAID: {said:?}");
    assert!(said.iter().any(|d| d.starts_with("MOV_WAITING_FIRE warning") && d.contains("fire found")), "{said:?}");
}
