//! A type test written by its full walk, through `listen-fire check`, `run`
//! and `runs show`: the check hands the run the key the test's type
//! resolved to, so the run compares each record with that key. `crm` is
//! connected at no base and hands over two bases, `Pipeline Tracker` (b1)
//! and `Ops` (b2); each holds a table `Deals` keyed by its own id, the
//! tracker's (`tblP`) with `Stage`, the ops base's (`tblO`) with `Amount`.

use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};

use module_kit::*;
use serde_json::{Value, json};

/// The retired ceiling: a child process never inherits it, since a host that sets it refuses every run.
const RETIRED_CEILING: &str = "REMOTE_ADAPTER_MAX_CALLS_PER_RUN";

/// The module, which keeps each record written as `type:Name`.
#[derive(Clone, Default)]
struct Crm {
    written: Arc<Mutex<Vec<String>>>,
    /// Both bases' `Deals` given one id, `tblD`, described alike, as a
    /// module that keys a table by its name gives them.
    one_table_id: bool,
}

fn wire_field(name: &str) -> Value {
    json!({ "fieldId": name, "displayName": name, "kind": "string", "writable": true, "required": false })
}

fn wire_position(record_type: &str, record_id: &str, data: Value) -> Value {
    json!({ "adapterType": "crm", "recordType": record_type, "identity": { "kind": "stable", "recordId": record_id, "data": data } })
}

fn base(type_id: &str, table_id: &str) -> Value {
    json!({
        "descriptor": { "typeId": type_id, "displayName": type_id, "fields": [wire_field("Name")], "references": [{ "fieldId": table_id, "name": "Deals", "targetTypeId": table_id, "cardinality": "many", "readable": true, "writable": true }] },
        "targetPositions": { table_id: wire_position("Table", table_id, json!({ "Name": "Deals" })) },
    })
}

fn table(type_id: &str, own_field: &str) -> TypeDescriptor {
    TypeDescriptor {
        type_id: type_id.into(),
        display_name: "Deals".into(),
        fields: vec![Field::new("Name", "string", true, false), Field::new(own_field, "string", true, false), Field::new("Source", "string", true, false)],
        references: vec![],
        deletable: None,
        rest: Obj::new(),
    }
}

fn edges_from(params: &Value, one_table_id: bool) -> Value {
    let at = &params["position"];
    match (at["recordType"].as_str(), at["identity"]["recordId"].as_str()) {
        (Some("Base"), Some("b1")) if one_table_id => base("Base — Pipeline Tracker", "tblD"),
        (Some("Base"), Some("b2")) if one_table_id => base("Base — Ops", "tblD"),
        (Some("Table"), Some("tblD")) => json!({ "descriptor": wire_descriptor(&table("tblD", "Amount")) }),
        (Some("meta"), _) => json!({
            "descriptor": { "typeId": "meta", "displayName": "meta", "fields": [], "references": [
                { "fieldId": "Bases", "name": "Bases", "targetTypeId": "Base", "cardinality": "many", "readable": true, "writable": false },
                { "fieldId": "Companies", "name": "Companies", "targetTypeId": "Company", "cardinality": "many", "readable": true, "writable": false }
            ] },
            "targetPositions": {
                "b1": wire_position("Base", "b1", json!({ "Name": "Pipeline Tracker" })),
                "b2": wire_position("Base", "b2", json!({ "Name": "Ops" })),
                "c1": wire_position("Company", "c1", json!({ "Name": "Gannet", "Tier": "Gold" })),
                "c2": wire_position("Company", "c2", json!({ "Name": "Plover", "Tier": "Silver" })),
            },
        }),
        (Some("Base"), Some("b1")) => base("Base — Pipeline Tracker", "tblP"),
        (Some("Base"), Some("b2")) => base("Base — Ops", "tblO"),
        (Some("Company"), Some("c1" | "c2")) => base("Company", "tblQ"),
        (Some("Table"), Some("tblQ")) => json!({ "descriptor": wire_descriptor(&table("tblQ", "Amount")) }),
        (Some("Table"), Some("tblP")) => json!({ "descriptor": wire_descriptor(&table("tblP", "Stage")) }),
        (Some("Table"), Some("tblO")) => json!({ "descriptor": wire_descriptor(&table("tblO", "Amount")) }),
        _ => Value::Null,
    }
}

fn wire_descriptor(descriptor: &TypeDescriptor) -> Value {
    let fields: Vec<Value> = descriptor.fields.iter().map(|field| wire_field(&field.field_id)).collect();
    json!({ "typeId": descriptor.type_id, "displayName": descriptor.display_name, "fields": fields, "references": [] })
}

fn row(record_type: &str, id: &str, fields: Obj) -> Position {
    Position::stable("crm", record_type, id.to_string(), fields)
}

impl Adapter for Crm {
    fn manifest(&self) -> AdapterManifest {
        AdapterManifest::new("crm").optional(["edgesFrom"])
    }

    async fn list_entry_points(&self, _: &Ctx) -> Answer<Vec<EntryPoint>> {
        let entry = |type_id: &str, collection: &str| EntryPoint {
            type_id: type_id.into(),
            display_name: type_id.into(),
            writable: false,
            readable: true,
            description: None,
            rest: obj! { "collectionName" => Js::str(collection) },
        };
        Ok(vec![entry("Base", "Bases"), entry("Company", "Companies"), entry("tblQ", "Quotes")])
    }

    async fn describe(&self, _: &Ctx, request: Describe) -> Answer<Option<TypeDescriptor>> {
        Ok(match request.type_id.as_str() {
            "Base" => Some(TypeDescriptor {
                type_id: "Base".into(),
                display_name: "Base".into(),
                fields: vec![Field::new("Name", "string", false, false)],
                references: vec![],
                deletable: None,
                rest: Obj::new(),
            }),
            "Company" => Some(TypeDescriptor {
                type_id: "Company".into(),
                display_name: "Company".into(),
                fields: vec![Field::new("Name", "string", false, false), Field::new("Tier", "string", false, false)],
                references: vec![Reference {
                    field_id: "Deals".into(),
                    name: "Deals".into(),
                    target_type_id: "tblQ".into(),
                    cardinality: "many".into(),
                    direction: "outgoing".into(),
                    writable: false,
                    rest: Obj::new(),
                }],
                deletable: None,
                rest: Obj::new(),
            }),
            "tblP" => Some(table("tblP", "Stage")),
            "tblO" => Some(table("tblO", "Amount")),
            "tblQ" => Some(table("tblQ", "Amount")),
            "tblD" => Some(table("tblD", "Amount")),
            _ => None,
        })
    }

    async fn get_related(&self, _: &Ctx, request: GetRelated) -> Answer<Vec<Related>> {
        let rows = match (request.field_id.as_str(), request.position.record_id()) {
            ("Deals", Some("b1")) if self.one_table_id => vec![row("tblD", "d1", obj! { "Name" => Js::str("Kestrel"), "Amount" => Js::str("9"), "Source" => Js::str("Tracker") })],
            ("Deals", Some("b2")) if self.one_table_id => vec![
                row("tblD", "d2", obj! { "Name" => Js::str("Osprey"), "Amount" => Js::str("5"), "Source" => Js::str("Ops") }),
                row("tblD", "d3", obj! { "Name" => Js::str("Heron"), "Amount" => Js::str("7"), "Source" => Js::str("Ops") }),
            ],
            ("Bases", _) =>vec![row("Base", "b1", obj! { "Name" => Js::str("Pipeline Tracker") }), row("Base", "b2", obj! { "Name" => Js::str("Ops") })],
            ("Deals", Some("b2")) => vec![
                row("tblO", "o1", obj! { "Name" => Js::str("Osprey"), "Amount" => Js::str("5") }),
                row("tblO", "o2", obj! { "Name" => Js::str("Heron"), "Amount" => Js::str("7") }),
            ],
            ("Deals", Some("b1")) => vec![row("tblP", "p1", obj! { "Name" => Js::str("Kestrel"), "Stage" => Js::str("Won") })],
            ("Companies", _) => vec![
                row("Company", "c1", obj! { "Name" => Js::str("Gannet"), "Tier" => Js::str("Gold") }),
                row("Company", "c2", obj! { "Name" => Js::str("Plover"), "Tier" => Js::str("Silver") }),
            ],
            ("Deals", Some("c1")) => vec![row("tblQ", "q1", obj! { "Name" => Js::str("Osprey"), "Amount" => Js::str("5") })],
            ("Deals", Some("c2")) => vec![row("tblQ", "q2", obj! { "Name" => Js::str("Heron"), "Amount" => Js::str("7") })],
            _ => Vec::new(),
        };
        Ok(rows.into_iter().map(Related::new).collect())
    }

    async fn create_record(&self, _: &Ctx, request: CreateRecord) -> Answer<Written> {
        let name = request.fields.get("Name").and_then(Js::as_str).unwrap_or_default().to_string();
        self.written.lock().unwrap().push(format!("{}:{name}", request.record_type));
        Ok(Written { record: RecordRef { adapter_type: "crm".into(), external_id: format!("new-{name}"), record_type: request.record_type, data: request.fields, url: None }, events: None })
    }

    async fn optional(&self, _: &Ctx, method: &str, params: Js) -> Answer<Js> {
        let params: Value = serde_json::from_str(&params.to_json()).unwrap_or(Value::Null);
        let answer = match method {
            "edgesFrom" => edges_from(&params, self.one_table_id),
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

const OPS: &str = "at-[o:Bases WHERE o.Name == \"Ops\"]->-[:Deals]->";

/// The design's program, its write made off the base's alias (a write's
/// target walks one edge), and a walk to the tracker's `Deals` whose rows
/// the same test must refuse: a true test there writes to the tracker.
fn movement() -> String {
    movement_testing("d is <{OPS}>", "k is <{OPS}>")
}

/// `movement` with the condition each walk's `if` holds: `ops` for a Deal of
/// the Ops base (bound as `d`), `tracker` for one of the tracker base's
/// (bound as `k`). `{OPS}` in either stands for the walk's text.
fn movement_testing(ops: &str, tracker: &str) -> String {
    let (ops, tracker) = (ops.replace("{OPS}", OPS), tracker.replace("{OPS}", OPS));
    format!(
        "import {{ crm }} from adapters\n\nat = connect crm\n\n\
         function opsAmount(d: <{OPS}>) {{\n  return d.Amount\n}}\n\n\
         function each(go: <manual-[:Invocations]->>) {{\n\
         \x20 at-[b:Bases WHERE b.Name == \"Ops\"]->-[d:Deals]-> {{\n\
         \x20   if ({ops}) {{\n\
         \x20     write b-[:Deals]-> {{\n\
         \x20       unique by (`Name`)\n\
         \x20       Name: d.Name\n\
         \x20       Amount: opsAmount(d)\n\
         \x20     }}\n\
         \x20   }}\n\
         \x20 }}\n\
         \x20 at-[t:Bases WHERE t.Name == \"Pipeline Tracker\"]->-[k:Deals]-> {{\n\
         \x20   if ({tracker}) {{\n\
         \x20     write t-[:Deals]-> {{\n\
         \x20       unique by (`Name`)\n\
         \x20       Name: \"a tracker row\"\n\
         \x20     }}\n\
         \x20   }}\n\
         \x20 }}\n\
         }}\n\n\
         listen to manual-[:Invocations]-> fire each\n"
    )
}

struct Project(PathBuf);

impl Project {
    fn new(port: u16, movement: &str) -> Project {
        static PROJECTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!("lf-is-walk-{}-{}", std::process::id(), PROJECTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        std::fs::remove_dir_all(&root).ok();
        assert!(Command::new(env!("CARGO_BIN_EXE_listen-fire")).arg("init").arg(&root).output().unwrap().status.success());
        std::fs::remove_file(root.join("movements/hello.mvt")).unwrap();
        std::fs::create_dir_all(root.join("externals/crm")).unwrap();
        std::fs::write(root.join("externals/crm/lf-external.yaml"), format!("name: crm\nkind: adapter\nprotocol: 2\nurl: http://127.0.0.1:{port}/crm\n")).unwrap();
        std::fs::write(root.join("movements/each.mvt"), movement).unwrap();
        Project(root)
    }

    fn lf(&self, args: &[&str]) -> (i32, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_listen-fire")).args(args).current_dir(&self.0).env_remove(RETIRED_CEILING).output().unwrap();
        (out.status.code().unwrap_or(-1), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

#[test]
fn a_type_test_written_by_a_walk_holds_of_the_rows_of_the_table_it_lands_on() {
    let crm = Crm::default();
    let project = Project::new(serve(crm.clone()), &movement());

    let (code, checked) = project.lf(&["check"]);
    assert_eq!(code, 0, "{checked}");
    assert!(checked.contains("0 error(s)"), "{checked}");

    let (code, ran) = project.lf(&["run", "each"]);
    assert_eq!(code, 0, "{ran}");
    assert_eq!(crm.written.lock().unwrap().clone(), ["tblO:Osprey", "tblO:Heron"], "each Ops row is written to Ops' table, no tracker row: {ran}");

    let (_, runs) = project.lf(&["runs"]);
    let run_id = runs.lines().next().and_then(|line| line.split_whitespace().next()).unwrap_or_else(|| panic!("no run: {runs}")).to_string();
    let (code, shown) = project.lf(&["runs", "show", &run_id]);
    assert_eq!(code, 0, "{shown}");
    assert!(shown.contains("each:each completed"), "{shown}");
    let gates: Vec<&str> = shown.lines().map(str::trim).filter(|line| line.starts_with("if: ")).collect();
    assert_eq!(gates, ["if: true", "if: true", "if: false"], "each Ops row's test is true, the tracker row's false: {shown}");
    assert!(shown.contains("create crm tblO new-Osprey") && shown.contains("create crm tblO new-Heron") && !shown.contains("tblP"), "{shown}");
}

/// A type test tells types apart, not where a record came from. With an id
/// each for the two bases' tables the test holds of the Ops rows only; where
/// the module gives both one id they are one type, so it holds of a row of
/// either base, and a field compared beside the test tells them apart.
#[test]
fn a_type_test_picking_a_base_holds_of_its_rows_only_where_its_table_has_an_id_of_its_own() {
    let crm = Crm::default();
    let project = Project::new(serve(crm.clone()), &movement());
    let (code, checked) = project.lf(&["check"]);
    assert_eq!(code, 0, "{checked}");
    let (code, ran) = project.lf(&["run", "each"]);
    assert_eq!(code, 0, "{ran}");
    assert_eq!(crm.written.lock().unwrap().clone(), ["tblO:Osprey", "tblO:Heron"], "{ran}");

    let shared = Crm { one_table_id: true, ..Crm::default() };
    let project = Project::new(serve(shared.clone()), &movement());
    let (code, checked) = project.lf(&["check"]);
    assert_eq!(code, 0, "{checked}");
    let (code, ran) = project.lf(&["run", "each"]);
    assert_eq!(code, 0, "{ran}");
    assert_eq!(shared.written.lock().unwrap().clone(), ["tblD:Osprey", "tblD:Heron", "tblD:a tracker row"], "a row of either base holds the one type: {ran}");

    let by_field = Crm { one_table_id: true, ..Crm::default() };
    let movement = movement_testing("d is <{OPS}> && d.Source == \"Ops\"", "k is <{OPS}> && k.Source == \"Ops\"");
    let project = Project::new(serve(by_field.clone()), &movement);
    let (code, checked) = project.lf(&["check"]);
    assert_eq!(code, 0, "{checked}");
    let (code, ran) = project.lf(&["run", "each"]);
    assert_eq!(code, 0, "{ran}");
    assert_eq!(by_field.written.lock().unwrap().clone(), ["tblD:Osprey", "tblD:Heron"], "a field each base's rows hold of their own tells them apart, both Ops rows and no tracker row: {ran}");
}

/// A function testing each Deal of every company against `walk`; what the
/// run cannot decide about `walk` must be refused by `check`, since a run
/// of it would answer true of every Deal or stop at the first.
fn testing(walk: &str) -> String {
    format!(
        "import {{ crm }} from adapters\n\nat = connect crm\n\n\
         function each(go: <manual-[:Invocations]->>) {{\n\
         \x20 at-[c:Companies]->-[d:Deals]-> {{\n\
         \x20   if (d is <{walk}>) {{\n\
         \x20     x = d.Name\n\
         \x20   }}\n\
         \x20 }}\n\
         }}\n\n\
         listen to manual-[:Invocations]-> fire each\n"
    )
}

fn refused_by_check(walk: &str) -> String {
    let project = Project::new(serve(Crm::default()), &testing(walk));
    let (code, checked) = project.lf(&["check"]);
    assert_ne!(code, 0, "a test the run cannot decide is refused where it is written: {checked}");
    checked
}

#[test]
fn a_walk_whose_earlier_where_filters_records_is_refused_not_answered_true_of_every_deal() {
    let checked = refused_by_check("at-[g:Companies WHERE g.Tier == \"Gold\" || g.Tier == \"Silver\"]->-[:Deals]->");
    assert!(checked.contains("MOV_IS_WALK_WHERE_UNDECIDED") && checked.contains("picks no member"), "{checked}");
}

/// `Tier == "Gold"` is a selection the module's own data decides (it names
/// the member the companies of that tier are), so it is accepted: it names a
/// type, and the other tier's companies have that same type by id.
#[test]
fn a_walk_whose_earlier_where_only_selects_a_member_is_accepted_though_another_member_has_the_same_type() {
    let project = Project::new(serve(Crm::default()), &testing("at-[g:Companies WHERE g.Tier == \"Gold\"]->-[:Deals]->"));
    let (code, checked) = project.lf(&["check"]);
    assert_eq!(code, 0, "{checked}");
    assert!(checked.contains("0 error(s)"), "{checked}");
}

#[test]
fn a_walk_whose_last_where_reads_an_earlier_hop_is_refused_not_left_to_stop_the_run() {
    let checked = refused_by_check("at-[g:Companies]->-[k:Deals WHERE k.Name == g.Name]->");
    assert!(checked.contains("MOV_IS_WALK_WHERE_UNDECIDED"), "{checked}");
}

/// A program that tests each deal with `test`, beside a top level `owner`.
fn owned(test: &str) -> String {
    format!(
        "import {{ crm }} from adapters\n\nat = connect crm\n\nowner = \"Osprey\"\n\n\
         function each(go: <manual-[:Invocations]->>) {{\n\
         \x20 at-[c:Companies]->-[d:Deals]-> {{\n\
         \x20   if ({test}) {{\n\
         \x20     x = d.Name\n\
         \x20   }}\n\
         \x20 }}\n\
         }}\n\n\
         listen to manual-[:Invocations]-> fire each\n"
    )
}

/// A type test whose WHERE reads a value is refused by `check`.
#[test]
fn a_type_test_whose_where_reads_a_value_is_refused_by_check() {
    let project = Project::new(serve(Crm::default()), &owned("d is <at-[q:Quotes WHERE q.Name == owner]->>"));
    let (code, checked) = project.lf(&["check"]);
    assert_ne!(code, 0, "{checked}");
    assert!(checked.contains("MOV_TYPE_WHERE_NOT_LITERAL") && checked.contains("'owner' is neither"), "{checked}");
}

/// The comparison beside a type test, `d is <type> && d.Name == owner`,
/// holds of the record whose `Name` is the value and of no other.
#[test]
fn the_comparison_beside_a_type_test_holds_of_the_record_with_the_value_and_not_of_another() {
    let project = Project::new(serve(Crm::default()), &owned("d is <at-[:tblQ]->> && d.Name == owner"));
    let (code, checked) = project.lf(&["check"]);
    assert_eq!(code, 0, "{checked}");
    assert!(checked.contains("0 error(s)"), "{checked}");

    let (code, ran) = project.lf(&["run", "each"]);
    assert_eq!(code, 0, "{ran}");
    let (_, runs) = project.lf(&["runs"]);
    let run_id = runs.lines().next().and_then(|line| line.split_whitespace().next()).unwrap_or_else(|| panic!("no run: {runs}")).to_string();
    let (code, shown) = project.lf(&["runs", "show", &run_id]);
    assert_eq!(code, 0, "{shown}");
    let gates: Vec<&str> = shown.lines().map(str::trim).filter(|line| line.starts_with("if: ")).collect();
    assert_eq!(gates, ["if: true", "if: false"], "the Osprey deal's test is true, the Heron deal's false: {shown}");
}
