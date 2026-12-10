//! A field its catalog declares a list, and does not mark as possibly
//! absent, is typed never absent by the checker (which refuses a null test
//! on it), so a run reads it as a list however the module answers it: a
//! cell the module leaves out (Airtable leaves out an empty cell) or answers
//! null is the empty list. A field marked possibly absent stays absent, and a
//! field that is not a list is read as answered. Each path a module's record
//! becomes a value by is driven here: a walk, the arrival that fires a
//! function, a write's answer, and the judge of a listen's filter.

use super::test_time::block_on;
use super::*;
use serde_json::json;

fn catalog() -> Catalog {
    let tags = json!({ "kind": "list", "of": "text" });
    let json = json!({
        "adapters": { "shelf": { "constructionArgs": [], "canFire": true, "schemas": { "": {
            "positions": {
                "Book": { "properties": { "Title": "text", "Tags": tags, "Maybe": { "kind": "maybeAbsent", "of": tags }, "Blurb": "text" }, "edges": {} },
                "Owner": { "properties": { "Name": "text" }, "edges": { "Pick": { "target": "Book", "holds": "one" } } },
                "Note": { "properties": { "Data": { "kind": "maybeAbsent", "of": "json" } }, "edges": {} }
            },
            "collections": {
                "Book": { "target": "Book", "readable": false, "listenable": true, "delivery": "connection" },
                "Owner": { "target": "Owner", "readable": false, "listenable": true, "delivery": "connection" },
                "Books": { "target": "Book" },
                "Notes": { "target": "Note" }
            },
            "writableRoots": {
                "Note": { "fields": { "Data": { "kind": "maybeAbsent", "of": "json" } }, "resultShape": { "externalId": "text" } },
                "Book": { "fields": { "Title": "text", "Tags": tags }, "resultShape": { "externalId": "text" } }
            }
        } } } },
        "credentials": {},
        "plugins": {}
    });
    Catalog::from_json(&json.to_string()).unwrap()
}

/// How the module answers a book's list cells (`Tags`, `Maybe`) and its
/// text cell (`Blurb`).
#[derive(Clone, Copy, Debug)]
enum Cell {
    Missing,
    Null,
    Present,
}

const CELLS: [Cell; 3] = [Cell::Missing, Cell::Null, Cell::Present];

fn book(cell: Cell) -> Data {
    let mut fields = vec![("Title", Data::text("T"))];
    match cell {
        Cell::Missing => {}
        Cell::Null => fields.extend([("Tags", Data::Null), ("Maybe", Data::Null), ("Blurb", Data::Null)]),
        Cell::Present => fields.extend([("Tags", Data::List(vec![Data::text("x")])), ("Maybe", Data::List(vec![Data::text("m")])), ("Blurb", Data::text("b"))]),
    }
    Data::map(fields)
}

struct Shelf {
    cell: Cell,
    calls: Vec<(String, Data)>,
}

impl Adapters for Shelf {
    fn resolve(&mut self, _request: AdapterRequest) -> HostFuture<AdapterInstance> {
        ready(Ok(AdapterInstance { id: "shelf".into(), methods: ["createRecord", "resolveEntity", "getRelated", "getFieldValue", "describe"].map(String::from).to_vec() }))
    }

    fn call(&mut self, call: AdapterCall) -> HostFuture<AdapterReply> {
        self.calls.push((call.method.clone(), call.args.clone()));
        ready(Ok(match call.method.as_str() {
            "getRelated" => AdapterReply::ok(Data::List(vec![Data::map([(
                "position",
                Data::map([("recordType", Data::text("Book")), ("identity", Data::map([("kind", Data::text("stable")), ("recordId", Data::text("b1")), ("data", book(self.cell))]))]),
            )])])),
            "getFieldValue" => {
                let field = call.args.get("fieldId").and_then(Data::as_text).unwrap_or_default().to_string();
                let data = call.args.get("position").and_then(|p| p.get("identity")).and_then(|i| i.get("data")).cloned();
                AdapterReply::ok(data.and_then(|d| d.get(&field).cloned()).unwrap_or(Data::Null))
            }
            // `Data` takes any value as it is.
            "describe" => AdapterReply::ok(Data::map([("fields", Data::List(vec![Data::map([("displayName", Data::text("Data")), ("kind", Data::text("json"))])]))])),
            "resolveEntity" => AdapterReply::ok(Data::map([("candidates", Data::List(Vec::new()))])),
            "createRecord" => {
                let record_type = call.args.get("recordType").and_then(Data::as_text).unwrap_or("Note").to_string();
                let data = if record_type == "Book" { book(self.cell) } else { call.args.get("fields").cloned().unwrap_or(Data::Null) };
                AdapterReply::ok(Data::map([("adapterType", Data::text("shelf")), ("externalId", Data::text("w1")), ("recordType", Data::text(record_type)), ("data", data)]))
            }
            other => AdapterReply::error("adapter_error", format!("the shelf does not answer {other}")),
        }))
    }
}

/// Where the book `x` comes from.
#[derive(Clone, Copy, Debug)]
enum Path {
    /// A walk over an edge that holds exactly one.
    Walk,
    /// The arrival that fires the function.
    Arrival,
    /// A write's answer.
    Written,
}

const PATHS: [Path; 3] = [Path::Walk, Path::Arrival, Path::Written];

fn source(path: Path, expr: &str) -> String {
    let (parameter, bind) = match path {
        Path::Walk => ("o: <store-[:Owner]->>", "  x = o-[:Pick]->\n"),
        Path::Arrival => ("x: <store-[:Book]->>", ""),
        Path::Written => ("o: <store-[:Owner]->>", "  x = write store-[:Books]-> { Title: \"T\" }\n"),
    };
    let listened = match path {
        Path::Arrival => "Book",
        _ => "Owner",
    };
    format!("import {{ shelf }} from adapters\nstore = connect shelf\nfunction m({parameter}) {{\n{bind}  write store-[:Notes]-> {{ Data: {expr} }}\n}}\nlisten to store-[:{listened}]-> fire m\n")
}

/// What `Data: expr` writes, the book `x` reached by `path` and answered
/// with `cell`; or the check's first error, or the run's failure.
fn noted(path: Path, expr: &str, cell: Cell) -> Result<Json, String> {
    let source = source(path, expr);
    let catalog = catalog();
    if let Some(problem) = check(&source, &catalog, LANGUAGE_VERSION).into_iter().find(|p| p.severity == Severity::Error) {
        return Err(format!("refused {}", problem.code));
    }
    let event = match path {
        Path::Arrival => Event::new("shelf", book(cell)).of_type("book").about("Book", "b1"),
        _ => Event::new("shelf", Data::map([("Name", Data::text("Ada"))])).of_type("owner").about("Owner", "o1"),
    };
    let input = RunInput::new(&source, event, "2026-12-10T12:00:00.000Z").function("m").catalog(catalog);
    let mut shelf = Shelf { cell, calls: Vec::new() };
    match block_on(run(&mut Hosts::new().adapters(&mut shelf), &input)).unwrap() {
        Outcome::Finished(_) => {}
        Outcome::Failed(failure) => return Err(failure.message),
        other => panic!("not finished: {other:?}"),
    }
    let (_, args) = shelf.calls.iter().rev().find(|(method, args)| method == "createRecord" && args.get("recordType").and_then(Data::as_text) == Some("Note")).unwrap_or_else(|| panic!("nothing written: {:?}", shelf.calls));
    Ok(args.get("fields").and_then(|f| f.get("Data")).map_or(Json::Null, Data::to_json))
}

/// Each program, and what it writes for a missing, a null and a present
/// cell, the same over every path.
fn rows() -> Vec<(&'static str, [Json; 3])> {
    vec![
        ("count(x.Tags)", [json!(0.0), json!(0.0), json!(1.0)]),
        ("List.includes(x.Tags, \"x\")", [json!(false), json!(false), json!(true)]),
        ("x.Tags == []", [json!(true), json!(true), json!(false)]),
        ("x.Tags", [json!([]), json!([]), json!(["x"])]),
        ("map(x.Tags, (t) => Text.upper(t))", [json!([]), json!([]), json!(["X"])]),
        // Marked possibly absent: absent, as answered.
        ("x.Maybe == null", [json!(true), json!(true), json!(false)]),
        ("x.Maybe ?? [\"none\"]", [json!(["none"]), json!(["none"]), json!(["m"])]),
        // Not a list: as answered.
        ("x.Blurb", [Json::Null, Json::Null, json!("b")]),
    ]
}

#[test]
fn a_declared_list_field_the_module_leaves_out_or_answers_null_is_read_as_the_empty_list() {
    let mut wrong = Vec::new();
    for path in PATHS {
        for (expr, values) in rows() {
            for (cell, want) in CELLS.into_iter().zip(values) {
                let got = noted(path, expr, cell);
                if got != Ok(want.clone()) {
                    wrong.push(format!("{path:?} {cell:?} `{expr}`: got {got:?}, want {want}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// Whether an arrival whose list cells are `cell` fires a listen filtered by
/// `filter`.
fn judged(filter: &str, cell: Cell) -> ListenVerdict {
    let source = format!("import {{ shelf }} from adapters\nstore = connect shelf\nfunction m(x: <store-[:Book]->>) {{\n  return 1\n}}\nlisten to store-[x:Book WHERE {filter}]-> fire m\n");
    let found = listens(&source, &catalog(), LANGUAGE_VERSION).unwrap();
    assert_eq!(found.len(), 1, "{source}\n{:?}", check(&source, &catalog(), LANGUAGE_VERSION));
    let arrival = PlanArrival {
        edge: "Book".into(),
        key: None,
        landing: ArrivedRecord { record_type: Some("Book".into()), fields: Data::to_json(&book(cell)), unknown: Vec::new() },
        parents: Vec::new(),
        taken_applied: false,
        scoped: false,
    };
    let none = PluginAnswers::default();
    found[0].judge(&arrival, Judging { now_ms: 0.0, answers: &none })
}

/// The judge of a listen's filter reads an arrival's list cells as a run
/// does.
#[test]
fn a_listen_judges_a_declared_list_field_left_out_as_the_empty_list() {
    let skips = ListenVerdict::Skips { hop: 0, reason: None };
    let rows = [
        ("count(x.Tags) == 0", [ListenVerdict::Fires, ListenVerdict::Fires, skips.clone()]),
        ("x.Tags == []", [ListenVerdict::Fires, ListenVerdict::Fires, skips.clone()]),
        ("List.includes(x.Tags, \"x\")", [skips.clone(), skips.clone(), ListenVerdict::Fires]),
        ("x.Maybe == null", [ListenVerdict::Fires, ListenVerdict::Fires, skips.clone()]),
    ];
    let mut wrong = Vec::new();
    for (filter, verdicts) in rows {
        for (cell, want) in CELLS.into_iter().zip(verdicts) {
            let got = judged(filter, cell);
            if got != want {
                wrong.push(format!("{cell:?} `{filter}`: got {got:?}, want {want:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

#[derive(Default)]
struct Traced(Vec<Json>);

impl Trace for Traced {
    fn append(&mut self, entries: Vec<Data>) -> HostFuture<()> {
        self.0.extend(entries.iter().map(Data::to_json));
        ready(Ok(()))
    }
}

/// The book `x` as the run's recording writes it whole, the book reached by
/// a walk and answered with `cell`.
fn recorded(cell: Cell) -> Json {
    let source = source(Path::Walk, "1");
    let event = Event::new("shelf", Data::map([("Name", Data::text("Ada"))])).of_type("owner").about("Owner", "o1");
    let input = RunInput::new(&source, event, "2026-12-10T12:00:00.000Z").function("m").catalog(catalog()).recording(Recording::values());
    let (mut shelf, mut traced) = (Shelf { cell, calls: Vec::new() }, Traced::default());
    let outcome = block_on(run(&mut Hosts::new().adapters(&mut shelf).trace(&mut traced), &input)).unwrap();
    assert!(matches!(outcome, Outcome::Finished(_)), "{outcome:?}");
    let assigned = traced.0.iter().find(|e| e["kind"] == "assign" && e["name"] == "x").unwrap_or_else(|| panic!("{:#?}", traced.0));
    assigned.clone()
}

/// The whole record, as the run's recording writes it: a system's record
/// cannot be written whole into a field (the check refuses it), so the
/// recording is where it is written out.
#[test]
fn a_whole_record_written_out_holds_its_declared_list_as_the_empty_list() {
    let whole = |cell| recorded(cell)["value"]["value"].clone();
    assert_eq!(whole(Cell::Missing), json!({ "Title": "T", "Tags": [] }));
    assert_eq!(whole(Cell::Null), json!({ "Title": "T", "Tags": [], "Maybe": null, "Blurb": null }));
    assert_eq!(whole(Cell::Present), json!({ "Title": "T", "Tags": ["x"], "Maybe": ["m"], "Blurb": "b" }));
}
