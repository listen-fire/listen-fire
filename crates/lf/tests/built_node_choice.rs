//! A choice's own value written inline into a node the program builds,
//! through `listen-fire check` and `run`: `graph<Found> { Stage: "Won" }`
//! fits `Stage` typed by a choice a `type` declares, or one borrowed off a
//! deal's `Stage` (a choice of "Won" or "Lost") in place or by a `type`,
//! each with `| null` too, as
//! the same value written into a write's field does. A value outside the
//! choices, and a name typed `<text>`, are refused. The module keeps the
//! name of each deal a run writes.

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
        Ok(vec![EntryPoint { type_id: "Deal".into(), display_name: "Deal".into(), writable: true, readable: true, description: None, rest: Obj::new() }])
    }

    async fn describe(&self, _: &Ctx, request: Describe) -> Answer<Option<TypeDescriptor>> {
        let mut stage = Field::new("Stage", "enum", true, false);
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

    async fn create_record(&self, _: &Ctx, request: CreateRecord) -> Answer<Written> {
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
        let root = std::env::temp_dir().join(format!("lf-built-node-choice-{}-{port}", std::process::id()));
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

    /// `movement` written, and the errors `listen-fire check` gives it, as `code: message`.
    fn checked(&self, movement: &str) -> Vec<String> {
        std::fs::write(self.0.join("movements/m.mvt"), movement).unwrap();
        let out = self.lf(&["check", "--json"]);
        let checked: Value = serde_json::from_str(&out).unwrap_or_else(|e| panic!("not JSON ({e}): {out}"));
        let diagnostics = checked["diagnostics"].as_array().unwrap_or_else(|| panic!("no diagnostics: {checked}"));
        diagnostics.iter().filter(|d| d["severity"] == "error").map(|d| format!("{}: {}", d["code"].as_str().unwrap_or_default(), d["message"].as_str().unwrap_or_default())).collect()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

/// Every form of the choice: borrowed in place, declared by a `type`,
/// borrowed by a `type`, and each with `| null`.
const FORMS: [&str; 6] = ["pipeline-[:Deal]->.Stage", "K", "S", "pipeline-[:Deal]->.Stage | null", "K | null", "S | null"];

/// Every place the node is built with the value inline.
const BUILT: [&str; 2] = ["x = graph<Found> { Stage: \"Won\" }", "fire found(graph<Found> { Stage: \"Won\" })"];

#[test]
fn a_choice_s_own_value_written_inline_into_a_built_node_is_taken() {
    let project = Project::new(serve(Crm::default()));
    for form in FORMS {
        for body in BUILT {
            assert_eq!(project.checked(&program(form, body)), Vec::<String>::new(), "<{form}>, {body}");
        }
    }
}

#[test]
fn a_value_outside_the_choices_written_inline_is_refused_naming_the_choices() {
    let project = Project::new(serve(Crm::default()));
    for form in FORMS {
        for body in BUILT {
            let refused = project.checked(&program(form, &body.replace("\"Won\"", "\"Pending\"")));
            assert_eq!(refused.len(), 1, "<{form}>, {body}: {refused:?}");
            assert!(refused[0].contains("\"Won\"") && refused[0].contains("\"Lost\""), "<{form}>, {body}: {refused:?}");
        }
    }
}

#[test]
fn a_name_typed_text_is_refused_where_a_choice_is_taken() {
    let project = Project::new(serve(Crm::default()));
    for form in FORMS {
        let refused = project.checked(&program(form, "t: <text> = \"Won\"\n  x = graph<Found> { Stage: t }"));
        assert_eq!(refused.len(), 1, "<{form}>: {refused:?}");
        assert!(refused[0].contains("\"Won\"") && refused[0].contains("\"Lost\"") && refused[0].contains("text"), "<{form}>: {refused:?}");
    }
}

#[test]
fn a_node_built_with_the_value_inline_runs_its_fire_and_its_write() {
    for form in ["K", "S"] {
        let crm = Crm::default();
        let project = Project::new(serve(crm.clone()));
        let body = "x = graph<Found> { Stage: \"Won\" }\n  write pipeline-[:Deal]-> { Name: \"wrote ${x.Stage}\", Stage: x.Stage }\n  fire found(graph<Found> { Stage: \"Won\" })";
        assert_eq!(project.checked(&program(form, body)), Vec::<String>::new(), "<{form}>");
        let ran = project.lf(&["run", "g"]);
        let drained = project.lf(&["drain", "--until-idle", "--max-seconds", "30"]);
        let mut written = crm.written.lock().unwrap().clone();
        written.sort();
        assert_eq!(written, ["fired Won", "wrote Won"], "<{form}>: {ran}\n{drained}");
    }
}
