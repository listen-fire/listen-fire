//! Programs that `listen-fire check` passes must not fail when run for a
//! reason the check could see. Each program here checks clean and is run
//! against a crate module, `crm`: two deals, `Alpha` (amount 10, owned by
//! `Ana`, value 5, and `Ben`, value 7) and `Beta` (amount 20, no owner), and
//! the two owners as a root collection. Each test names what the run hands
//! back, or the one diagnostic the check gives instead.

use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};

use module_kit::*;
use serde_json::{Value, json};

/// The retired ceiling: a child process never inherits it, since a host that sets it refuses every run.
const RETIRED_CEILING: &str = "REMOTE_ADAPTER_MAX_CALLS_PER_RUN";

/// The adapter, which keeps each link and unlink it was asked for, and each
/// update, as `<method> <from id> <to id>`.
#[derive(Clone, Default)]
struct Crm {
    edges: Arc<Mutex<Vec<String>>>,
}

const DEALS: [(&str, &str, i64); 2] = [("d1", "Alpha", 10), ("d2", "Beta", 20)];
const OWNERS: [(&str, &str, i64); 2] = [("o1", "Ana", 5), ("o2", "Ben", 7)];

fn owners_of(deal: &str) -> &'static [(&'static str, &'static str, i64)] {
    if deal == "d1" { &OWNERS } else { &[] }
}

fn entry(type_id: &str, collection: &str) -> EntryPoint {
    EntryPoint { type_id: type_id.into(), display_name: type_id.into(), writable: true, readable: true, description: None, rest: obj! { "collectionName" => Js::str(collection) } }
}

fn deal(id: &str, name: &str, amount: i64) -> Position {
    Position::stable("crm", "Deal", id.to_string(), obj! { "Name" => Js::str(name), "Amount" => Js::Num(amount.into()) })
}

fn owner(id: &str, name: &str, value: i64) -> Position {
    Position::stable("crm", "Owner", id.to_string(), obj! { "Name" => Js::str(name), "Value" => Js::Num(value.into()) })
}

impl Adapter for Crm {
    fn manifest(&self) -> AdapterManifest {
        AdapterManifest::new("crm").triggers(["webhook"]).optional(["linkRecords", "unlinkRecords"])
    }

    async fn list_entry_points(&self, _: &Ctx) -> Answer<Vec<EntryPoint>> {
        Ok(vec![entry("Deal", "Deals"), entry("Owner", "Owners")])
    }

    async fn describe(&self, _: &Ctx, request: Describe) -> Answer<Option<TypeDescriptor>> {
        let descriptor = |type_id: &str, number: &str, references: Vec<Reference>| TypeDescriptor {
            type_id: type_id.into(),
            display_name: type_id.into(),
            fields: vec![Field::new("Name", "string", true, false), Field::new(number, "number", true, false)],
            references,
            deletable: None,
            rest: Obj::new(),
        };
        let owners = Reference {
            field_id: "Owners".into(),
            name: "Owners".into(),
            target_type_id: "Owner".into(),
            cardinality: "many".into(),
            direction: "outgoing".into(),
            writable: true,
            rest: Obj::new(),
        };
        Ok(match request.type_id.as_str() {
            "Deal" => Some(descriptor("Deal", "Amount", vec![owners])),
            "Owner" => Some(descriptor("Owner", "Value", vec![])),
            _ => None,
        })
    }

    async fn get_field_value(&self, _: &Ctx, request: GetFieldValue) -> Answer<Js> {
        Ok(request.position.field(&request.field_id).cloned().unwrap_or(Js::Null))
    }

    async fn get_related(&self, _: &Ctx, request: GetRelated) -> Answer<Vec<Related>> {
        let from_deal = request.position.record_id().filter(|id| id.starts_with('d')).map(str::to_string);
        Ok(match (request.field_id.as_str(), from_deal) {
            ("Owners", Some(deal)) => owners_of(&deal).iter().map(|(id, name, value)| Related::new(owner(id, name, *value))).collect(),
            ("Owners", None) => OWNERS.iter().map(|(id, name, value)| Related::new(owner(id, name, *value))).collect(),
            ("Deals", None) => DEALS.iter().map(|(id, name, amount)| Related::new(deal(id, name, *amount))).collect(),
            _ => Vec::new(),
        })
    }

    async fn update_record(&self, _: &Ctx, request: UpdateRecord) -> Answer<Option<Updated>> {
        self.edges.lock().unwrap().push(format!("updateRecord {}", request.external_id));
        let record = RecordRef { adapter_type: "crm".into(), external_id: request.external_id, record_type: request.record_type, data: request.fields, url: None };
        Ok(Some(Updated { written: Written { record, events: None }, association: None }))
    }

    async fn optional(&self, _: &Ctx, method: &str, params: Js) -> Answer<Js> {
        let params: Value = serde_json::from_str(&params.to_json()).unwrap();
        let end = |side: &str| params[side]["externalId"].as_str().unwrap_or("?").to_string();
        self.edges.lock().unwrap().push(format!("{method} {} {}", end("from"), end("to")));
        Ok(match method {
            "linkRecords" => Js::Obj(obj! { "created" => Js::Bool(true) }),
            _ => Js::Obj(obj! { "removed" => Js::Bool(true) }),
        })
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

struct Project(PathBuf);

impl Project {
    /// A project with one movement file per program, each holding the
    /// function `name` and the listen that fires it by hand.
    fn new(label: &str, port: u16, programs: &[(&str, &str)]) -> Project {
        let root = std::env::temp_dir().join(format!("lf-check-and-run-{label}-{}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        assert!(Command::new(env!("CARGO_BIN_EXE_listen-fire")).arg("init").arg(&root).output().unwrap().status.success());
        std::fs::remove_file(root.join("movements/hello.mvt")).unwrap();
        std::fs::create_dir_all(root.join("externals/crm")).unwrap();
        std::fs::write(root.join("externals/crm/lf-external.yaml"), format!("name: crm\nkind: adapter\nprotocol: 2\nurl: http://127.0.0.1:{port}/crm\n")).unwrap();
        for (name, body) in programs {
            let source = format!(
                "import {{ crm }} from adapters\n\nc = connect crm\n\nfunction {name}(run: <manual-[:Invocations]->>) {{\n{body}}}\n\nlisten to manual-[:Invocations]-> fire {name}\n"
            );
            std::fs::write(root.join(format!("movements/{name}.mvt")), source).unwrap();
        }
        Project(root)
    }

    /// A project of one file, written as given.
    fn of_file(label: &str, port: u16, name: &str, source: &str) -> Project {
        let project = Project::new(label, port, &[]);
        std::fs::write(project.0.join(format!("movements/{name}.mvt")), source).unwrap();
        project
    }

    fn lf(&self, args: &[&str]) -> (i32, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_listen-fire")).args(args).current_dir(&self.0).env_remove(RETIRED_CEILING).output().unwrap();
        (out.status.code().unwrap_or(-1), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    }

    fn json(&self, args: &[&str]) -> Value {
        let (_, out) = self.lf(&[args, &["--json"]].concat());
        serde_json::from_str(&out).unwrap_or_else(|e| panic!("listen-fire {args:?}: not JSON ({e}): {out}"))
    }

    fn checks_clean(&self) {
        let (code, checked) = self.lf(&["check"]);
        assert_eq!(code, 0, "{checked}");
        assert!(checked.contains(" 0 error(s)"), "{checked}");
    }

    /// The one run of `name`: what it handed back, after a wake if it parked,
    /// else why it failed.
    fn returned(&self, name: &str) -> Value {
        let ran = self.json(&["run", name]);
        let mut run = ran["runs"][0].clone();
        if run["status"] == "parked" {
            let id = run["runId"].as_str().unwrap().to_string();
            run = self.json(&["resume", &id])["runs"][0].clone();
        }
        match run["status"].as_str() {
            Some("completed") => run["returned"]["value"].clone(),
            _ => json!({ "failed": run }),
        }
    }

    /// Each program's run hands back what it names; every one that does not
    /// is listed.
    fn each_returns(&self, expected: &[(&str, Value)]) {
        let wrong: Vec<String> = expected
            .iter()
            .filter_map(|(name, value)| {
                let got = self.returned(name);
                (&got != value).then(|| format!("{name}: expected {value}, got {got}"))
            })
            .collect();
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

/// Each file's error codes, with their lines, as `check --json` lists them.
fn errors_by_file(checked: &Value) -> std::collections::BTreeMap<String, Vec<(String, u64)>> {
    let mut by_file = std::collections::BTreeMap::<String, Vec<(String, u64)>>::new();
    for diagnostic in checked["diagnostics"].as_array().into_iter().flatten().filter(|d| d["severity"] == "error") {
        let file = std::path::Path::new(diagnostic["file"].as_str().unwrap_or("")).file_stem().unwrap().to_string_lossy().to_string();
        by_file.entry(file).or_default().push((diagnostic["code"].as_str().unwrap_or("").to_string(), diagnostic["span"]["line"].as_u64().unwrap_or(0)));
    }
    by_file
}

/// A file of `functions` and the function `name`, fired by hand, whose body
/// is `body`.
fn program(name: &str, functions: &str, body: &str) -> String {
    format!("import {{ crm }} from adapters\n\nc = connect crm\n\n{functions}\nfunction {name}(run: <manual-[:Invocations]->>) {{\n{body}}}\n\nlisten to manual-[:Invocations]-> fire {name}\n")
}

#[test]
fn a_call_whose_function_can_end_without_a_value_answers_absent_on_that_path() {
    let if_no_else = "function pick(n: <number>) {\n  if (n > 1) {\n    o = first(c-[x:Owners ORDER BY x.Name]->)\n    if (o != null) {\n      return o.Name\n    }\n  }\n}\n";
    let else_if_no_else = "function pick(n: <number>) {\n  if (n > 1) {\n    return \"big\"\n  } else if (n > 0) {\n    return \"small\"\n  }\n}\n";
    let both = "function pick(n: <number>) {\n  if (n > 1) {\n    return \"big\"\n  } else {\n    return \"small\"\n  }\n}\n";
    let fails_after = "function pick(n: <number>) {\n  if (n > 1) {\n    return \"big\"\n  }\n  fail(\"small\")\n}\n";
    let in_a_block = "function pick(n: <number>) {\n  c-[d:Deals]-> {\n    return d.Name\n  }\n}\n";
    // (file, its source, the error codes `check` gives it with their lines):
    // the end of a body another path returns from answers absent, which a
    // use that needs a value refuses; a body with no `return` of its own
    // answers nothing, which binding refuses.
    let files: Vec<(&str, String, Vec<(String, u64)>)> = vec![
        ("ifNoElse", program("ifNoElse", if_no_else, "  result = pick(0)\n  return result\n"), vec![]),
        ("elseIfNoElse", program("elseIfNoElse", else_if_no_else, "  return pick(0)\n"), vec![]),
        ("typedText", program("typedText", else_if_no_else, "  t: <text> = pick(0)\n  return t\n"), vec![("MOV_BINDING_TYPE".into(), 14)]),
        ("closure", program("closure", "", "  pick = (n: <number>) => {\n    if (n > 1) {\n      return \"big\"\n    }\n  }\n  result = pick(0)\n  return result\n"), vec![]),
        ("inABlock", program("inABlock", in_a_block, "  result = pick(0)\n  return result\n"), vec![("MOV_CALL_RETURNS_NOTHING".into(), 12)]),
        ("bothReturn", program("bothReturn", both, "  result = pick(0)\n  return result\n"), vec![]),
        ("failsAfter", program("failsAfter", fails_after, "  result = pick(2)\n  return result\n"), vec![]),
        ("asStatement", program("asStatement", if_no_else, "  pick(0)\n  return \"ran\"\n"), vec![]),
    ];
    let project = Project::new("ends-without-value", serve(Crm::default()), &[]);
    for (name, source, _) in &files {
        std::fs::write(project.0.join(format!("movements/{name}.mvt")), source).unwrap();
    }
    let checked = errors_by_file(&project.json(&["check"]));
    let expected: std::collections::BTreeMap<String, Vec<(String, u64)>> =
        files.iter().filter(|(_, _, errors)| !errors.is_empty()).map(|(name, _, errors)| (name.to_string(), errors.clone())).collect();
    assert_eq!(checked, expected);
    project.each_returns(&[
        ("ifNoElse", Value::Null),
        ("elseIfNoElse", Value::Null),
        ("closure", Value::Null),
        ("bothReturn", json!("small")),
        ("failsAfter", json!("big")),
        ("asStatement", json!("ran")),
    ]);
}

/// Per deal, a block over the deal's owners whose WHERE keeps `kept`; per
/// owner, its value.
fn owners_per_deal(kept: &str) -> String {
    format!("  per = c-[d:Deals ORDER BY d.Name]-> {{\n    return d-[o:Owners WHERE {kept}]-> {{\n      return o.Value\n    }}\n  }}\n")
}

#[test]
fn a_block_over_a_walk_that_reaches_nothing_is_an_empty_list_inside_another_block() {
    let none = owners_per_deal("o.Value < 0");
    let some = owners_per_deal("o.Value > 6");
    let programs: Vec<(String, String, Value)> = vec![
        ("flatNone", format!("{none}  return count(List.flat(per))\n"), json!(0)),
        ("flatSome", format!("{some}  return List.flat(per)\n"), json!([7])),
        ("countEach", format!("{some}  return map(per, (values) => count(values))\n"), json!([1, 0])),
        ("flatMapEach", format!("{some}  return List.flatMap(per, (values) => values)\n"), json!([7])),
        ("blockEach", format!("{none}  sizes = c-[d:Deals]-> {{\n    return count(List.flat(per))\n  }}\n  return sizes\n"), json!([0, 0])),
        ("whereEach", format!("{some}  kept = filter(per, (values) => count(values) == 0)\n  return count(kept)\n"), json!(1)),
        ("woken", format!("{none}  await sleep(1h)\n  return count(List.flat(per))\n"), json!(0)),
        (
            "parkedInside",
            "  per = c-[d:Deals ORDER BY d.Name]-> {\n    await sleep(1h)\n    return d-[o:Owners WHERE o.Value < 0]-> {\n      return o.Value\n    }\n  }\n  return count(List.flat(per))\n".into(),
            json!(0),
        ),
    ]
    .into_iter()
    .map(|(name, body, value)| (name.to_string(), body, value))
    .collect();
    let files: Vec<(&str, &str)> = programs.iter().map(|(name, body, _)| (name.as_str(), body.as_str())).collect();
    let project = Project::new("flat", serve(Crm::default()), &files);
    project.checks_clean();
    project.each_returns(&programs.iter().map(|(name, _, value)| (name.as_str(), value.clone())).collect::<Vec<_>>());
}

#[test]
fn a_record_a_built_in_hands_back_unchanged_is_linked_unlinked_and_written_as_the_record() {
    let deals = "  ana = only(c-[x:Owners WHERE x.Name == \"Ana\"]->)\n  if (ana == null) {\n    fail(\"no owner\")\n  }\n  deals = c-[d:Deals ORDER BY d.Name]->\n";
    let guarded = |picked: &str, then: &str| format!("{deals}  top = {picked}\n  if (top == null) {{\n    fail(\"no deal\")\n  }}\n{then}  return top.Name\n");
    let linked = "  link top -[:Owners]-> ana\n";
    let reduced = "reduce(deals, (a, b) => b.Amount > a.Amount ? b : a)";
    // (file, its body, what the run asked the module, what it handed back)
    let programs: Vec<(&str, String, &str, &str)> = vec![
        ("reduced", guarded(reduced, linked), "linkRecords d2 o1", "Beta"),
        ("indexed", guarded("deals[0]", linked), "linkRecords d1 o1", "Alpha"),
        ("last", guarded("List.last(deals)", linked), "linkRecords d2 o1", "Beta"),
        ("firstOne", guarded("first(deals)", linked), "linkRecords d1 o1", "Alpha"),
        ("chosen", guarded("count(deals) > 1 ? deals[1] : deals[0]", linked), "linkRecords d2 o1", "Beta"),
        ("filled", guarded("only(c-[x:Deals WHERE x.Name == \"Gamma\"]->) ?? List.last(deals)", linked), "linkRecords d2 o1", "Beta"),
        ("woken", guarded(reduced, &format!("  await sleep(1h)\n{linked}")), "linkRecords d2 o1", "Beta"),
        ("unlinked", guarded(reduced, "  unlink top -[:Owners]-> ana\n"), "unlinkRecords d2 o1", "Beta"),
        ("written", guarded(reduced, "  write top { Amount: 30 }\n"), "updateRecord d2", "Beta"),
    ];
    let crm = Crm::default();
    let files: Vec<(&str, &str)> = programs.iter().map(|(name, body, _, _)| (*name, body.as_str())).collect();
    let project = Project::new("picked", serve(crm.clone()), &files);
    project.checks_clean();
    let wrong: Vec<String> = programs
        .iter()
        .filter_map(|(name, _, asked, value)| {
            let got = project.returned(name);
            let edges: Vec<String> = crm.edges.lock().unwrap().drain(..).collect();
            (got != json!(value) || edges != [asked.to_string()]).then(|| format!("{name}: expected {value} and [{asked}], got {got} and {edges:?}"))
        })
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
