//! A function's parameter typed by a `type` that borrows a field of a
//! connected system, through `listen-fire check`, `run` and `drain`: it
//! takes a value, as the same parameter typed by a declared choice does,
//! whether the function is fired or called. The module holds one deal,
//! whose `Stage` is a choice of "Won" or "Lost" and whose `Value` is a
//! record of `amount` and `currency`, and keeps the name of each deal a run
//! writes.

use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};

use module_kit::*;
use serde_json::Value;

#[derive(Clone, Default)]
struct Crm {
    written: Arc<Mutex<Vec<String>>>,
}

fn held_deal() -> Obj {
    obj! { "Name" => Js::str("a"), "Stage" => Js::str("Won"), "Value" => Js::from(obj! { "amount" => Js::Num(5usize.into()), "currency" => Js::str("EUR") }) }
}

impl Adapter for Crm {
    fn manifest(&self) -> AdapterManifest {
        AdapterManifest::new("crm").triggers(["webhook"])
    }

    async fn list_entry_points(&self, _: &Ctx) -> Answer<Vec<EntryPoint>> {
        Ok(vec![
            EntryPoint { type_id: "Deals".into(), display_name: "Deals".into(), writable: true, readable: true, description: None, rest: Obj::new() },
            EntryPoint { type_id: "money".into(), display_name: "money".into(), writable: false, readable: false, description: None, rest: Obj::new() },
        ])
    }

    async fn describe(&self, _: &Ctx, request: Describe) -> Answer<Option<TypeDescriptor>> {
        let descriptor = |type_id: &str, fields: Vec<Field>| TypeDescriptor { type_id: type_id.into(), display_name: type_id.into(), fields, references: vec![], deletable: None, rest: Obj::new() };
        Ok(match request.type_id.as_str() {
            "Deals" => {
                let mut stage = Field::new("Stage", "enum", true, false);
                stage.enum_values = Some(vec!["Won".into(), "Lost".into()]);
                let mut value = Field::new("Value", "record", true, false);
                value.rest = obj! { "record" => Js::from(obj! { "typeId" => Js::str("money") }) };
                Some(descriptor("Deals", vec![Field::new("Name", "string", true, true), stage, value]))
            }
            "money" => Some(descriptor("money", vec![Field::new("amount", "number", false, true), Field::new("currency", "string", false, true)])),
            _ => None,
        })
    }

    async fn get_field_value(&self, _: &Ctx, request: GetFieldValue) -> Answer<Js> {
        Ok(request.position.field(&request.field_id).cloned().unwrap_or(Js::Null))
    }

    async fn get_related(&self, _: &Ctx, request: GetRelated) -> Answer<Vec<Related>> {
        Ok(match request.field_id.as_str() {
            "Deals" => vec![request.related(Position::stable("crm", "Deals", "d1", held_deal()))],
            _ => Vec::new(),
        })
    }

    async fn create_record(&self, _: &Ctx, request: CreateRecord) -> Answer<Written> {
        let name = request.fields.get("Name").and_then(Js::as_str).unwrap_or_default().to_string();
        self.written.lock().unwrap().push(name.clone());
        Ok(Written { record: RecordRef { adapter_type: "crm".into(), external_id: format!("written-{name}"), record_type: "Deals".into(), data: request.fields, url: None }, events: None })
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

/// The program: `found` takes a `Stage` typed `<stage>`, `priced` a
/// `Value` typed `<V>`, and `g`'s body is `body`.
fn program(stage: &str, body: &str) -> String {
    format!(
        "import {{ crm }} from adapters\npipeline = connect crm\n\n\
         type K = <\"Won\" | \"Lost\">\ntype S = <pipeline-[:Deals]->.Stage>\ntype V = <pipeline-[:Deals]->.Value>\n\n\
         function found(s: <{stage}>) {{\n  write pipeline-[:Deals]-> {{ Name: \"found ${{s}}\" }}\n}}\n\n\
         function priced(v: <V>) {{\n  write pipeline-[:Deals]-> {{ Name: \"priced ${{v.amount}} ${{v.currency}}\" }}\n}}\n\n\
         function g(run: <manual-[:Invocations]->>) {{\n  {body}\n}}\n\n\
         listen to manual-[:Invocations]-> fire g\n"
    )
}

struct Project(PathBuf);

impl Project {
    fn new(port: u16) -> Project {
        let root = std::env::temp_dir().join(format!("lf-function-parameter-borrowed-{}-{port}", std::process::id()));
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

    /// `g` run, every run it fires drained, and what each run said.
    fn ran(&self) -> String {
        let ran = self.lf(&["run", "g", "--json"]);
        let drained = self.lf(&["drain", "--until-idle", "--max-seconds", "30"]);
        let shown: Value = serde_json::from_str(&ran).unwrap_or(Value::Null);
        let runs = shown["runs"].as_array().into_iter().flatten().filter_map(|run| run["runId"].as_str()).map(|id| self.lf(&["runs", "show", id, "--json"]));
        format!("{ran}\n{drained}\n{}", runs.collect::<Vec<_>>().join("\n"))
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

/// The program, `found` typed `<stage>` and `g`'s body `body`, checked
/// clean and run: the names of the deals its runs write.
fn written(stage: &str, body: &str) -> Vec<String> {
    let crm = Crm::default();
    let project = Project::new(serve(crm.clone()));
    assert_eq!(project.checked(&program(stage, body)), Vec::<String>::new(), "`{body}` with <{stage}> checks clean");
    let said = project.ran();
    let written = crm.written.lock().unwrap().clone();
    assert!(!written.is_empty(), "`{body}` with <{stage}> writes nothing: {said}");
    written
}

#[test]
fn a_fired_function_takes_a_value_for_a_parameter_typed_by_a_borrowed_choice() {
    assert_eq!(written("K", "fire found(\"Won\")"), ["found Won"], "the declared choice");
    assert_eq!(written("S", "fire found(\"Won\")"), ["found Won"], "the borrowed choice is taken as the declared one is");
}

#[test]
fn a_called_function_takes_a_value_for_a_parameter_typed_by_a_borrowed_choice() {
    assert_eq!(written("K", "found(\"Won\")"), ["found Won"], "the declared choice");
    assert_eq!(written("S", "found(\"Won\")"), ["found Won"], "the borrowed choice is taken as the declared one is");
}

#[test]
fn a_fired_function_takes_a_record_value_for_a_parameter_typed_by_a_borrowed_record() {
    assert_eq!(written("K", "pipeline-[d:Deals]-> {\n    fire priced(d.Value)\n  }"), ["priced 5 EUR"]);
}

#[test]
fn a_called_function_takes_a_record_value_for_a_parameter_typed_by_a_borrowed_record() {
    assert_eq!(written("K", "pipeline-[d:Deals]-> {\n    priced(d.Value)\n  }"), ["priced 5 EUR"]);
}
