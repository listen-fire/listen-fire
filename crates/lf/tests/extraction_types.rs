//! An extraction's node field typed by a `type` whose type is a borrowed
//! field, through `listen-fire check` and `run`, with the models role a
//! stand-in that replies with a script: the run offers the choices the check
//! typed the field as, and a reply outside them is taken as no value, as it
//! is for a field typed by a declared option set. `crm` holds one base,
//! `Ops` (b2), whose table `Deals` (`tblO`) has a `Stage` choice of "Won" or
//! "Lost", reached by the root collection `Deals` and by the base; and a
//! writable `Notes`, where the run writes what each extraction read.

use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};

use module_kit::*;
use serde_json::{Value, json};

/// The retired ceiling: a child process never inherits it, since a host that sets it refuses every run.
const RETIRED_CEILING: &str = "REMOTE_ADAPTER_MAX_CALLS_PER_RUN";

/// The module, which keeps each note written as its `Title`.
#[derive(Clone, Default)]
struct Crm {
    written: Arc<Mutex<Vec<String>>>,
}

fn stage() -> Field {
    let mut stage = Field::new("Stage", "enum", false, false);
    stage.enum_values = Some(vec!["Won".into(), "Lost".into()]);
    stage
}

fn deals() -> TypeDescriptor {
    TypeDescriptor { type_id: "tblO".into(), display_name: "Deals".into(), fields: vec![Field::new("Name", "string", false, false), stage()], references: vec![], deletable: None, rest: Obj::new() }
}

fn wire_position(record_type: &str, record_id: &str, data: Value) -> Value {
    json!({ "adapterType": "crm", "recordType": record_type, "identity": { "kind": "stable", "recordId": record_id, "data": data } })
}

fn edges_from(params: &Value) -> Value {
    let at = &params["position"];
    match (at["recordType"].as_str(), at["identity"]["recordId"].as_str()) {
        (Some("meta"), _) => json!({
            "descriptor": { "typeId": "meta", "displayName": "meta", "fields": [], "references": [
                { "fieldId": "Bases", "name": "Bases", "targetTypeId": "Base", "cardinality": "many", "readable": true, "writable": false }
            ] },
            "targetPositions": { "b2": wire_position("Base", "b2", json!({ "Name": "Ops" })) },
        }),
        (Some("Base"), Some("b2")) => json!({
            "descriptor": { "typeId": "Base — Ops", "displayName": "Base — Ops", "fields": [{ "fieldId": "Name", "displayName": "Name", "kind": "string", "writable": false, "required": false }], "references": [{ "fieldId": "tblO", "name": "Deals", "targetTypeId": "tblO", "cardinality": "many", "readable": true, "writable": false }] },
            "targetPositions": { "tblO": wire_position("Table", "tblO", json!({ "Name": "Deals" })) },
        }),
        (Some("Table"), Some("tblO")) => json!({ "descriptor": {
            "typeId": "tblO", "displayName": "Deals", "references": [],
            "fields": [
                { "fieldId": "Name", "displayName": "Name", "kind": "string", "writable": false, "required": false },
                { "fieldId": "Stage", "displayName": "Stage", "kind": "enum", "enumValues": ["Won", "Lost"], "writable": false, "required": false }
            ]
        } }),
        _ => Value::Null,
    }
}

impl Adapter for Crm {
    fn manifest(&self) -> AdapterManifest {
        AdapterManifest::new("crm").optional(["edgesFrom"])
    }

    async fn list_entry_points(&self, _: &Ctx) -> Answer<Vec<EntryPoint>> {
        let entry = |type_id: &str, collection: &str, readable: bool, writable: bool| EntryPoint {
            type_id: type_id.into(),
            display_name: type_id.into(),
            writable,
            readable,
            description: None,
            rest: obj! { "collectionName" => Js::str(collection) },
        };
        Ok(vec![entry("Base", "Bases", true, false), entry("tblO", "Deals", true, false), entry("Notes", "Notes", false, true)])
    }

    async fn describe(&self, _: &Ctx, request: Describe) -> Answer<Option<TypeDescriptor>> {
        let plain = |type_id: &str, field: Field| TypeDescriptor { type_id: type_id.into(), display_name: type_id.into(), fields: vec![field], references: vec![], deletable: None, rest: Obj::new() };
        Ok(match request.type_id.as_str() {
            "Base" => Some(plain("Base", Field::new("Name", "string", false, false))),
            "tblO" => Some(deals()),
            "Notes" => Some(plain("Notes", Field::new("Title", "string", true, true))),
            _ => None,
        })
    }

    async fn create_record(&self, _: &Ctx, request: CreateRecord) -> Answer<Written> {
        let title = request.fields.get("Title").and_then(Js::as_str).unwrap_or_default().to_string();
        self.written.lock().unwrap().push(title.clone());
        Ok(Written { record: RecordRef { adapter_type: "crm".into(), external_id: format!("note-{title}"), record_type: request.record_type, data: request.fields, url: None }, events: None })
    }

    async fn optional(&self, _: &Ctx, method: &str, params: Js) -> Answer<Js> {
        let params: Value = serde_json::from_str(&params.to_json()).unwrap_or(Value::Null);
        let answer = match method {
            "edgesFrom" => edges_from(&params),
            _ => Value::Null,
        };
        Ok(Js::parse(answer.to_string().as_bytes()).unwrap())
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

/// Three nodes whose one field is the same choice: `K` by a declared option
/// set, `S` by a `type` that borrows `Stage` through one hop, `A` by one
/// that names its record by a walk. Each extraction's value, or `none`, is
/// written to `Notes` in that order.
const MOVEMENT: &str = "import { crm } from adapters\n\nat = connect crm\n\n\
    type K = <\"Won\" | \"Lost\">\n\
    type S = <at-[:Deals]->.Stage>\n\
    type A = <at-[b:Bases WHERE b.Name == \"Ops\"]->-[:Deals]->.Stage>\n\n\
    node FoundK {\n  Stage: <K>\n}\n\n\
    node FoundS {\n  Stage: <S>\n}\n\n\
    node FoundA {\n  Stage: <A>\n}\n\n\
    function each(go: <manual-[:Invocations]->>) {\n\
    \x20 k = extractOne([\"a deal\"], FoundK)?.Stage ?? \"none\"\n\
    \x20 write at-[:Notes]-> { Title: k }\n\
    \x20 s = extractOne([\"a deal\"], FoundS)?.Stage ?? \"none\"\n\
    \x20 write at-[:Notes]-> { Title: s }\n\
    \x20 a = extractOne([\"a deal\"], FoundA)?.Stage ?? \"none\"\n\
    \x20 write at-[:Notes]-> { Title: a }\n\
    }\n\n\
    listen to manual-[:Invocations]-> fire each\n";

struct Project(PathBuf);

impl Project {
    /// A project of `MOVEMENT` against the module on `port`, its models role
    /// the tool's own stand-in, which replies to every call with a `Stage` of
    /// `replied`.
    fn new(port: u16, replied: &str) -> Project {
        let root = std::env::temp_dir().join(format!("lf-extraction-types-{}-{replied}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        let tool = env!("CARGO_BIN_EXE_listen-fire");
        assert!(Command::new(tool).arg("init").arg(&root).output().unwrap().status.success());
        std::fs::remove_file(root.join("movements/hello.mvt")).unwrap();
        std::fs::create_dir_all(root.join("externals/crm")).unwrap();
        std::fs::write(root.join("externals/crm/lf-external.yaml"), format!("name: crm\nkind: adapter\nprotocol: 2\nurl: http://127.0.0.1:{port}/crm\n")).unwrap();
        std::fs::create_dir_all(root.join("externals/kit_models_stand_in")).unwrap();
        let command = [tool, "--kit-models-stand-in", "--dir", &root.display().to_string()].iter().map(|word| json!(word).to_string()).collect::<Vec<_>>().join(", ");
        std::fs::write(root.join("externals/kit_models_stand_in/lf-external.yaml"), format!("name: kit_models_stand_in\nkind: core\nslot: models\ncommand: [{command}]\n")).unwrap();
        std::fs::create_dir_all(root.join(".lf")).unwrap();
        std::fs::write(root.join(".lf/kit-models-calls.jsonl"), "").unwrap();
        let record = json!({ "record": { "Stage": { "value": replied, "evidence": { "item": 0, "quote": "a deal" } } } });
        std::fs::write(root.join(".lf/kit-models.json"), json!({ "answers": [{ "text": record.to_string() }] }).to_string()).unwrap();
        let config = std::fs::read_to_string(root.join("lf.yaml")).unwrap();
        assert!(!config.contains("core:"), "{config}");
        std::fs::write(root.join("lf.yaml"), format!("{config}\ncore:\n  models: \"kit_models_stand_in\"\n")).unwrap();
        std::fs::write(root.join("movements/each.mvt"), MOVEMENT).unwrap();
        Project(root)
    }

    fn lf(&self, args: &[&str]) -> (i32, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_listen-fire")).args(args).current_dir(&self.0).env_remove(RETIRED_CEILING).output().unwrap();
        (out.status.code().unwrap_or(-1), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    }

    /// How many calls the stand-in was sent.
    fn asks(&self) -> usize {
        std::fs::read_to_string(self.0.join(".lf/kit-models-calls.jsonl")).unwrap().lines().filter(|line| !line.trim().is_empty()).count()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

#[test]
fn an_extraction_holds_a_field_typed_by_a_type_borrowed_off_a_record_to_the_choice_the_check_typed_it_as() {
    for (replied, written) in [("Won", ["Won", "Won", "Won"]), ("Pending", ["none", "none", "none"])] {
        let crm = Crm::default();
        let project = Project::new(serve(crm.clone()), replied);
        let (code, checked) = project.lf(&["check"]);
        assert_eq!(code, 0, "{checked}");
        assert!(checked.contains("0 error(s)"), "{checked}");
        let (code, ran) = project.lf(&["run", "each"]);
        assert_eq!(code, 0, "{ran}");
        assert_eq!(project.asks(), 3, "one call for each extraction: {ran}");
        assert_eq!(crm.written.lock().unwrap().clone(), written, "the model replying {replied}: {ran}");
    }
}
