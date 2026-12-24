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
    Catalog::from_json(&catalog_json().to_string()).unwrap()
}

fn catalog_json() -> Json {
    let tags = json!({ "kind": "list", "of": "text" });
    json!({
        "adapters": { "shelf": { "constructionArgs": [], "canFire": true, "schemas": { "": {
            "positions": {
                "Book": { "properties": {
                    "Title": "text", "Tags": tags, "Maybe": { "kind": "maybeAbsent", "of": tags }, "Blurb": "text",
                    "Mark": { "kind": "maybeAbsent", "of": { "kind": "record", "position": { "kind": "position", "position": "Mark" } } }
                }, "edges": { "Again": { "target": "Book", "holds": "one" } } },
                "Mark": { "properties": { "Items": tags, "Inner": { "kind": "record", "position": { "kind": "position", "position": "Depth" } } }, "edges": {} },
                "Depth": { "properties": { "Marks": tags }, "edges": {} },
                "Owner": { "properties": { "Name": "text" }, "edges": { "Pick": { "target": "Book", "holds": "one" } } },
                "Note": { "properties": { "Data": { "kind": "maybeAbsent", "of": "json" } }, "edges": {} },
                "Case": { "properties": { "Extra": { "kind": "record", "position": { "kind": "position", "position": "Mark" } } }, "edges": {} }
            },
            "collections": {
                "Book": { "target": "Book", "readable": false, "listenable": true, "delivery": "connection" },
                "Owner": { "target": "Owner", "readable": false, "listenable": true, "delivery": "connection" },
                "Case": { "target": "Case", "readable": false, "listenable": true, "delivery": "connection" },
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
    })
}

/// How the module answers a book's list cells (`Tags`, `Maybe`) and its
/// text cell (`Blurb`).
#[derive(Clone, Copy, Debug)]
enum Cell {
    Missing,
    Null,
    Present,
    /// `Tags` answered as the empty list, the rest left out.
    Empty,
}

const CELLS: [Cell; 3] = [Cell::Missing, Cell::Null, Cell::Present];

fn book(cell: Cell) -> Data {
    let mut fields = vec![("Title", Data::text("T"))];
    match cell {
        Cell::Missing => {}
        Cell::Empty => fields.push(("Tags", Data::List(Vec::new()))),
        Cell::Null => fields.extend([("Tags", Data::Null), ("Maybe", Data::Null), ("Blurb", Data::Null)]),
        Cell::Present => fields.extend([("Tags", Data::List(vec![Data::text("x")])), ("Maybe", Data::List(vec![Data::text("m")])), ("Blurb", Data::text("b"))]),
    }
    Data::map(fields)
}

struct Shelf {
    /// The type a walked book is stamped with (`Book` where None).
    stamp: Option<&'static str>,
    /// What `readRecord` answers, where the shelf lists it.
    read_record: Option<Data>,
    cell: Cell,
    calls: Vec<(String, Data)>,
}

impl Adapters for Shelf {
    fn resolve(&mut self, _request: AdapterRequest) -> HostFuture<AdapterInstance> {
        let mut methods = ["createRecord", "resolveEntity", "getRelated", "getFieldValue", "describe"].map(String::from).to_vec();
        methods.extend(self.read_record.as_ref().map(|_| "readRecord".to_string()));
        ready(Ok(AdapterInstance { id: "shelf".into(), methods }))
    }

    fn call(&mut self, call: AdapterCall) -> HostFuture<AdapterReply> {
        self.calls.push((call.method.clone(), call.args.clone()));
        ready(Ok(match call.method.as_str() {
            "getRelated" => AdapterReply::ok(Data::List(vec![Data::map([(
                "position",
                Data::map([("recordType", Data::text(self.stamp.unwrap_or("Book"))), ("identity", Data::map([("kind", Data::text("stable")), ("recordId", Data::text("b1")), ("data", book(self.cell))]))]),
            )])])),
            "getFieldValue" => {
                let field = call.args.get("fieldId").and_then(Data::as_text).unwrap_or_default().to_string();
                let data = call.args.get("position").and_then(|p| p.get("identity")).and_then(|i| i.get("data")).cloned();
                AdapterReply::ok(data.and_then(|d| d.get(&field).cloned()).unwrap_or(Data::Null))
            }
            // `Data` takes any value as it is.
            "describe" => AdapterReply::ok(Data::map([("fields", Data::List(vec![Data::map([("displayName", Data::text("Data")), ("kind", Data::text("json"))])]))])),
            "resolveEntity" => AdapterReply::ok(Data::map([("candidates", Data::List(Vec::new()))])),
            "readRecord" => AdapterReply::ok(self.read_record.clone().unwrap_or(Data::Null)),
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
    let mut shelf = Shelf { stamp: None, read_record: None, cell, calls: Vec::new() };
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
    judged_in(&catalog(), "Book", filter, cell)
}

/// `judged`, against `catalog`, the arrival stamped `stamp`.
fn judged_in(catalog: &Catalog, stamp: &str, filter: &str, cell: Cell) -> ListenVerdict {
    let source = format!("import {{ shelf }} from adapters\nstore = connect shelf\nfunction m(x: <store-[:Book]->>) {{\n  return 1\n}}\nlisten to store-[x:Book WHERE {filter}]-> fire m\n");
    let found = listens(&source, catalog, LANGUAGE_VERSION).unwrap();
    assert_eq!(found.len(), 1, "{source}\n{:?}", check(&source, catalog, LANGUAGE_VERSION));
    let arrival = PlanArrival {
        edge: "Book".into(),
        key: None,
        landing: ArrivedRecord { record_type: Some(stamp.into()), fields: Data::to_json(&book(cell)), unknown: Vec::new() },
        parents: Vec::new(),
        taken_applied: false,
        scoped: false,
    };
    let none = PluginAnswers::default();
    found[0].judge(&arrival, Judging { now_ms: 0.0, answers: &none })
}

/// 0.18.2: an arrival a module not yet released again stamped `Shelved`,
/// where both `Book` and `Case` show that name. Which fields are lists
/// depends on which type the record is, so the judge cannot judge it: it is
/// undecided, saying why, where read as no type its left out list would be
/// absent and the listen would not fire.
#[test]
fn a_listen_on_an_arrival_whose_stamp_two_types_show_is_undecided_naming_both() {
    let mut json = catalog_json();
    let positions = &mut json["adapters"]["shelf"]["schemas"][""]["positions"];
    for shown in ["Book", "Case"] {
        positions[shown]["displayName"] = json!("Shelved");
    }
    let catalog = Catalog::from_json(&json.to_string()).unwrap();
    let ListenVerdict::Undecided { reason: UndecidedReason::Unjudgeable(reason) } = judged_in(&catalog, "Shelved", "count(x.Tags) == 0", Cell::Missing) else {
        panic!("not undecided: {:?}", judged_in(&catalog, "Shelved", "count(x.Tags) == 0", Cell::Missing));
    };
    assert!(reason.contains("a record's type is 'Shelved'") && reason.contains("'Book'") && reason.contains("'Case'"), "{reason}");
}

/// 0.18.2: a listen of one hop reads no record its arrival carries from
/// further up, so a parent whose stamp both `Book` and `Case` show leaves
/// the arrival judged by its landing alone.
#[test]
fn a_parent_a_one_hop_listen_never_reads_leaves_its_arrival_judged_whatever_its_stamp() {
    let mut json = catalog_json();
    let positions = &mut json["adapters"]["shelf"]["schemas"][""]["positions"];
    for shown in ["Book", "Case"] {
        positions[shown]["displayName"] = json!("Shelved");
    }
    let catalog = Catalog::from_json(&json.to_string()).unwrap();
    let source = "import { shelf } from adapters\nstore = connect shelf\nfunction m(x: <store-[:Book]->>) {\n  return 1\n}\nlisten to store-[x:Book WHERE count(x.Tags) == 0]-> fire m\n";
    let found = listens(source, &catalog, LANGUAGE_VERSION).unwrap();
    let parent = ArrivedRecord { record_type: Some("Shelved".into()), fields: json!({}), unknown: Vec::new() };
    let arrival = PlanArrival {
        edge: "Book".into(),
        key: None,
        landing: ArrivedRecord { record_type: Some("Book".into()), fields: Data::to_json(&book(Cell::Missing)), unknown: Vec::new() },
        parents: vec![Some(parent)],
        taken_applied: false,
        scoped: false,
    };
    let none = PluginAnswers::default();
    assert_eq!(found[0].judge(&arrival, Judging { now_ms: 0.0, answers: &none }), ListenVerdict::Fires);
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
    let (mut shelf, mut traced) = (Shelf { stamp: None, read_record: None, cell, calls: Vec::new() }, Traced::default());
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

/// A real arrival (adapter protocol 2.6) of the book answered with `cell`,
/// naming its record or not, and saying its module could not read `unknown`.
fn book_arrival(cell: Cell, named: bool, unknown: &[&str]) -> Arrival {
    let landing = Landing::new("Book", book(cell)).unknown(unknown.iter().copied());
    Arrival::new("shelf", "Book", if named { landing.id("b1") } else { landing })
}

/// What `body` (the arrival bound as `x`) writes to the shelf: each
/// `createRecord`'s record type and fields; or the run's failure.
fn arrived(body: &str, arrival: Arrival) -> Result<Vec<(String, Json)>, String> {
    arrived_at(body, arrival, Shelf { stamp: None, read_record: None, cell: Cell::Missing, calls: Vec::new() })
}

/// `arrived`, the shelf `shelf`.
fn arrived_at(body: &str, arrival: Arrival, mut shelf: Shelf) -> Result<Vec<(String, Json)>, String> {
    let source = format!("import {{ shelf }} from adapters\nstore = connect shelf\nfunction m(x: <store-[:Book]->>) {{\n{body}}}\nlisten to store-[:Book]-> fire m\n");
    let catalog = catalog();
    if let Some(problem) = check(&source, &catalog, LANGUAGE_VERSION).into_iter().find(|p| p.severity == Severity::Error) {
        return Err(format!("refused {}", problem.code));
    }
    let input = RunInput::new(&source, arrival, "2026-12-10T12:00:00.000Z").function("m").catalog(catalog);
    let outcome = block_on(run(&mut Hosts::new().adapters(&mut shelf), &input)).unwrap();
    let written = shelf.calls.iter().filter(|(method, _)| method == "createRecord").map(|(_, args)| (args.get("recordType").and_then(Data::as_text).unwrap_or_default().to_string(), args.get("fields").map_or(Json::Null, Data::to_json))).collect();
    match outcome {
        Outcome::Finished(_) => Ok(written),
        Outcome::Failed(failure) => Err(format!("{} (written: {written:?})", failure.message)),
        other => panic!("not finished: {other:?}"),
    }
}

const SPLICED_NULL: &str = "'...' splices a list's members into a list, and this value is null (written: [])";

/// A field the module said it could not read (`unknown` on the arrival's
/// landing) is read as its module answers it, never filled to the empty
/// list: appended to and written back, it would replace the real list in
/// the outside system with the one member appended. The run fails there,
/// as it did before the fill existed, and writes nothing. A field it did
/// read is filled as before.
#[test]
fn a_list_field_the_module_could_not_read_is_never_filled() {
    let write_back = "  write store-[:Books]-> { Title: \"T\", Tags: [...x.Tags, \"n\"] }\n";
    let value = "  write store-[:Notes]-> { Data: x.Tags }\n";
    let tags = |written: Vec<(String, Json)>| written.into_iter().map(|(_, fields)| fields.get("Tags").or(fields.get("Data")).cloned().unwrap_or(Json::Null)).collect::<Vec<_>>();
    for named in [true, false] {
        for cell in [Cell::Missing, Cell::Null] {
            let what = format!("named {named}, {cell:?}");
            assert_eq!(arrived(write_back, book_arrival(cell, named, &["Tags"])), Err(SPLICED_NULL.to_string()), "{what}");
            assert_eq!(arrived(value, book_arrival(cell, named, &["Tags"])).map(tags), Ok(vec![Json::Null]), "{what}");
            // Read, and left out: the empty list.
            assert_eq!(arrived(write_back, book_arrival(cell, named, &[])).map(tags), Ok(vec![json!(["n"])]), "{what}");
            assert_eq!(arrived(value, book_arrival(cell, named, &[])).map(tags), Ok(vec![json!([])]), "{what}");
        }
        // A value the module did answer is read as it is.
        assert_eq!(arrived(write_back, book_arrival(Cell::Present, named, &["Tags"])).map(tags), Ok(vec![json!(["x", "n"])]), "named {named}");
    }
}

/// The whole record as the run's recording writes it: a field the module
/// could not read is left as answered (absent), the others filled.
#[test]
fn a_whole_record_written_out_leaves_a_field_the_module_could_not_read_as_answered() {
    let source = "import { shelf } from adapters\nstore = connect shelf\nfunction m(x: <store-[:Book]->>) {\n  y = x\n}\nlisten to store-[:Book]-> fire m\n";
    let whole = |unknown: &[&str]| {
        let input = RunInput::new(source, book_arrival(Cell::Missing, true, unknown), "2026-12-10T12:00:00.000Z").function("m").catalog(catalog()).recording(Recording::values());
        let (mut shelf, mut traced) = (Shelf { stamp: None, read_record: None, cell: Cell::Missing, calls: Vec::new() }, Traced::default());
        let outcome = block_on(run(&mut Hosts::new().adapters(&mut shelf).trace(&mut traced), &input)).unwrap();
        assert!(matches!(outcome, Outcome::Finished(_)), "{outcome:?}");
        let assigned = traced.0.iter().find(|e| e["kind"] == "assign" && e["name"] == "y").unwrap_or_else(|| panic!("{:#?}", traced.0));
        assigned["value"]["value"].clone()
    };
    assert_eq!(whole(&[]), json!({ "Title": "T", "Tags": [] }));
    assert_eq!(whole(&["Tags"]), json!({ "Title": "T" }));
}

/// Held across a wait, the record keeps the fields its module could not
/// read: the resumed run reads one as answered, never filled.
#[test]
fn a_field_the_module_could_not_read_stays_unfilled_across_a_park() {
    let source = "import { shelf } from adapters\nstore = connect shelf\nfunction m(x: <store-[:Book]->>) {\n  await sleep(1h)\n  write store-[:Books]-> { Title: \"T\", Tags: [...x.Tags, \"n\"] }\n}\nlisten to store-[:Book]-> fire m\n";
    let resumed = |unknown: &[&str]| {
        let input = RunInput::new(source, book_arrival(Cell::Missing, true, unknown), "2026-12-10T12:00:00.000Z").function("m").catalog(catalog());
        let (mut shelf, mut parks) = (Shelf { stamp: None, read_record: None, cell: Cell::Missing, calls: Vec::new() }, super::end_to_end::Parks::default());
        let outcome = block_on(run(&mut Hosts::new().adapters(&mut shelf).store(&mut parks), &input)).unwrap();
        assert!(matches!(outcome, Outcome::Parked(_)), "{outcome:?}");
        let timer = parks.timers.remove(0);
        assert_eq!(timer.state.0.to_string().contains(r#"["unknown",["l",["Tags"]]]"#), !unknown.is_empty(), "{}", timer.state.0);
        match block_on(resume(&mut Hosts::new().adapters(&mut shelf).store(&mut parks), &input, &timer.state, Wake::Timer)).unwrap() {
            Outcome::Finished(_) => Ok(shelf.calls.iter().filter(|(m, _)| m == "createRecord").map(|(_, a)| a.get("fields").and_then(|f| f.get("Tags")).map_or(Json::Null, Data::to_json)).collect::<Vec<_>>()),
            Outcome::Failed(failure) => Err(failure.message),
            other => panic!("not finished: {other:?}"),
        }
    };
    assert_eq!(resumed(&[]), Ok(vec![json!(["n"])]));
    assert_eq!(resumed(&["Tags"]), Err("'...' splices a list's members into a list, and this value is null".to_string()));
}

/// The judge of a listen's filter: a field the module could not read is
/// undecided, never judged as the empty list.
#[test]
fn a_listen_on_a_list_field_the_module_could_not_read_is_undecided() {
    let source = "import { shelf } from adapters\nstore = connect shelf\nfunction m(x: <store-[:Book]->>) {\n  return 1\n}\nlisten to store-[x:Book WHERE x.Tags == []]-> fire m\n";
    let found = listens(source, &catalog(), LANGUAGE_VERSION).unwrap();
    let arrival = |unknown: Vec<String>| PlanArrival {
        edge: "Book".into(),
        key: None,
        landing: ArrivedRecord { record_type: Some("Book".into()), fields: Data::to_json(&book(Cell::Missing)), unknown },
        parents: Vec::new(),
        taken_applied: false,
        scoped: false,
    };
    let none = PluginAnswers::default();
    assert_eq!(found[0].judge(&arrival(Vec::new()), Judging { now_ms: 0.0, answers: &none }), ListenVerdict::Fires);
    assert!(matches!(found[0].judge(&arrival(vec!["Tags".into()]), Judging { now_ms: 0.0, answers: &none }), ListenVerdict::Undecided { .. }), "a field it could not read is judged");
}

/// A list field never absent inside a held record the arrival carries
/// (`x.Mark?.Items`, and a level deeper `x.Mark?.Inner.Marks`), left out by
/// the module: the empty list at each depth, as on a walk's record. The
/// held record left out is its own absence.
#[test]
fn a_list_field_left_out_inside_a_held_record_of_an_arrival_is_the_empty_list() {
    let mark = |mark: Option<Data>| {
        let mut fields = vec![("Title", Data::text("T")), ("Tags", Data::List(Vec::new()))];
        fields.extend(mark.map(|mark| ("Mark", mark)));
        Arrival::new("shelf", "Book", Landing::new("Book", Data::map(fields)).id("b1"))
    };
    let value = |expr: &str, arrival: Arrival| arrived(&format!("  write store-[:Notes]-> {{ Data: {expr} }}\n"), arrival).map(|written| written[0].1["Data"].clone());
    let held = || Some(Data::map([("Inner", Data::map(Vec::<(&str, Data)>::new()))]));
    assert_eq!(value("x.Mark?.Items", mark(held())), Ok(json!([])));
    assert_eq!(value("x.Mark?.Inner.Marks", mark(held())), Ok(json!([])));
    assert_eq!(value("x.Mark", mark(held())), Ok(json!({ "Inner": { "Marks": [] }, "Items": [] })));
    assert_eq!(value("x.Mark?.Items", mark(None)), Ok(Json::Null));
    // A held record its module could not read is left as answered, inside too.
    let unread = Arrival::new("shelf", "Book", Landing::new("Book", Data::map([("Title", Data::text("T")), ("Mark", Data::map([("Inner", Data::map(Vec::<(&str, Data)>::new()))]))])).id("b1").unknown(["Mark"]));
    assert_eq!(value("x.Mark?.Items", unread), Ok(Json::Null));
}

/// What the run's recording holds for `y = x.Tags` and `z = x`, the book
/// reached by a walk and answered with `cell`.
fn recorded_reads(cell: Cell) -> Vec<Json> {
    let source = "import { shelf } from adapters\nstore = connect shelf\nfunction m(o: <store-[:Owner]->>) {\n  x = o-[:Pick]->\n  y = x.Tags\n  z = x\n}\nlisten to store-[:Owner]-> fire m\n";
    let event = Event::new("shelf", Data::map([("Name", Data::text("Ada"))])).of_type("owner").about("Owner", "o1");
    let input = RunInput::new(source, event, "2026-12-10T12:00:00.000Z").function("m").catalog(catalog()).recording(Recording::values());
    let (mut shelf, mut traced) = (Shelf { stamp: None, read_record: None, cell, calls: Vec::new() }, Traced::default());
    let outcome = block_on(run(&mut Hosts::new().adapters(&mut shelf).trace(&mut traced), &input)).unwrap();
    assert!(matches!(outcome, Outcome::Finished(_)), "{outcome:?}");
    traced.0.into_iter().filter(|e| e["kind"] == "assign" && (e["name"] == "y" || e["name"] == "z")).collect()
}

/// A recording made where the module left the list out holds the empty
/// list, as one made where the module answered it empty: the two read back
/// equal, so a run replayed from either reads the same.
#[test]
fn a_recording_of_a_filled_list_equals_one_of_a_list_answered_empty() {
    let filled = recorded_reads(Cell::Missing);
    assert_eq!(filled.len(), 2, "{filled:#?}");
    assert_eq!(filled, recorded_reads(Cell::Empty));
    assert_eq!(filled[0]["value"]["value"], json!([]), "{filled:#?}");
}

/// A walk off the connection (`store-[:Books]->`, a collection root) reads
/// its records as the collection's target, a Book, as the checker types
/// them, whatever the module stamps them (here an Owner, which declares no
/// `Tags`): a list left out is the empty list.
#[test]
fn a_list_left_out_on_a_record_walked_off_the_connection_is_the_empty_list() {
    let source = "import { shelf } from adapters\nstore = connect shelf\nfunction m(o: <store-[:Owner]->>) {\n  write store-[:Notes]-> { Data: map(store-[:Books]->, (b) => b.Tags) }\n}\nlisten to store-[:Owner]-> fire m\n";
    assert!(check(source, &catalog(), LANGUAGE_VERSION).iter().all(|p| p.severity != Severity::Error), "{:?}", check(source, &catalog(), LANGUAGE_VERSION));
    let noted = |stamp: Option<&'static str>, cell: Cell| {
        let event = Event::new("shelf", Data::map([("Name", Data::text("Ada"))])).of_type("owner").about("Owner", "o1");
        let input = RunInput::new(source, event, "2026-12-10T12:00:00.000Z").function("m").catalog(catalog());
        let mut shelf = Shelf { stamp, read_record: None, cell, calls: Vec::new() };
        let outcome = block_on(run(&mut Hosts::new().adapters(&mut shelf), &input)).unwrap();
        assert!(matches!(outcome, Outcome::Finished(_)), "{outcome:?}");
        let (_, args) = shelf.calls.iter().find(|(method, _)| method == "createRecord").unwrap_or_else(|| panic!("{:?}", shelf.calls));
        args.get("fields").and_then(|f| f.get("Data")).map_or(Json::Null, Data::to_json)
    };
    for stamp in [None, Some("Owner")] {
        assert_eq!(noted(stamp, Cell::Missing), json!([[]]), "{stamp:?}");
        assert_eq!(noted(stamp, Cell::Present), json!([["x"]]), "{stamp:?}");
    }
}

/// The judge of a listen's filter fills a list left out at every depth, as a
/// run does: inside a held record (`x.Mark?.Items`) and a level deeper
/// (`x.Mark?.Inner.Marks`). A held record left out is its own absence, and a
/// held record the module could not read is left for the judge to call
/// undecided.
#[test]
fn a_listen_judges_a_list_left_out_inside_a_held_record_as_the_empty_list() {
    let judge = |filter: &str, fields: Data, unknown: Vec<String>| {
        let source = format!("import {{ shelf }} from adapters\nstore = connect shelf\nfunction m(x: <store-[:Book]->>) {{\n  return 1\n}}\nlisten to store-[x:Book WHERE {filter}]-> fire m\n");
        let found = listens(&source, &catalog(), LANGUAGE_VERSION).unwrap();
        assert_eq!(found.len(), 1, "{source}\n{:?}", check(&source, &catalog(), LANGUAGE_VERSION));
        let arrival = PlanArrival {
            edge: "Book".into(),
            key: None,
            landing: ArrivedRecord { record_type: Some("Book".into()), fields: Data::to_json(&fields), unknown },
            parents: Vec::new(),
            taken_applied: false,
            scoped: false,
        };
        found[0].judge(&arrival, Judging { now_ms: 0.0, answers: &PluginAnswers::default() })
    };
    let held = Data::map([("Title", Data::text("T")), ("Mark", Data::map([("Inner", Data::map(Vec::<(&str, Data)>::new()))]))]);
    let skips = ListenVerdict::Skips { hop: 0, reason: None };
    assert_eq!(judge("count(x.Mark?.Items) == 0", held.clone(), Vec::new()), ListenVerdict::Fires);
    assert_eq!(judge("count(x.Mark?.Inner.Marks) == 0", held.clone(), Vec::new()), ListenVerdict::Fires);
    assert_eq!(judge("x.Mark?.Inner.Marks == []", held.clone(), Vec::new()), ListenVerdict::Fires);
    assert_eq!(judge("List.includes(x.Mark?.Items, \"x\")", held.clone(), Vec::new()), skips);
    // The held record left out: its own absence.
    assert_eq!(judge("x.Mark == null", Data::map([("Title", Data::text("T"))]), Vec::new()), ListenVerdict::Fires);
    assert!(matches!(judge("count(x.Mark?.Items) == 0", held, vec!["Mark".into()]), ListenVerdict::Undecided { .. }), "a held record it could not read is undecided");
}

/// A refresh keeps what its module could not read: a field the arrival
/// listed in `unknown` stays read as answered (never filled to the empty
/// list) after a refresh, unless the refreshed answer carries a value for
/// it (the module's `readRecord` answered it). Without `readRecord`, a
/// refresh reads the snapshot's fields again through the module, the
/// unread one as answered.
#[test]
fn a_refreshed_record_keeps_a_field_its_module_could_not_read_unless_the_refresh_answers_it() {
    // The event's record itself has no refresh: a name bound to it has.
    let body = "  y = x\n  refresh y\n  write store-[:Books]-> { Title: \"T\", Tags: [...y.Tags, \"n\"] }\n";
    let tags = |written: Vec<(String, Json)>| written.into_iter().map(|(_, fields)| fields["Tags"].clone()).collect::<Vec<_>>();
    let shelf = |read_record: Option<Data>| Shelf { stamp: None, read_record, cell: Cell::Missing, calls: Vec::new() };
    for cell in [Cell::Missing, Cell::Null] {
        let unread = || book_arrival(cell, true, &["Tags"]);
        // Read through `getFieldValue`: still unread.
        assert_eq!(arrived_at(body, unread(), shelf(None)).map(tags), Err(SPLICED_NULL.to_string()), "{cell:?}");
        // `readRecord` answers without it: still unread.
        assert_eq!(arrived_at(body, unread(), shelf(Some(Data::map([("Title", Data::text("T"))])))).map(tags), Err(SPLICED_NULL.to_string()), "{cell:?}");
        // `readRecord` answers it: read.
        assert_eq!(arrived_at(body, unread(), shelf(Some(Data::map([("Tags", Data::List(vec![Data::text("r")]))])))).map(tags), Ok(vec![json!(["r", "n"])]), "{cell:?}");
        // Read, and left out: the empty list, before a refresh and after.
        assert_eq!(arrived_at(body, book_arrival(cell, true, &[]), shelf(None)).map(tags), Ok(vec![json!(["n"])]), "{cell:?}");
    }
}

/// A walk back to the record an arrival carried (`x-[:Again]->`, here the
/// same book) is a read by the module: its `getRelated` answers the record
/// whole, so a list left out there is the module's own answer of it, and is
/// filled, whatever the arrival could not read.
#[test]
fn a_walk_back_to_a_record_whose_arrival_could_not_read_a_field_reads_it_afresh() {
    let body = "  y = x-[:Again]->\n  write store-[:Books]-> { Title: \"T\", Tags: [...y.Tags, \"n\"] }\n";
    let tags = |written: Vec<(String, Json)>| written.into_iter().map(|(_, fields)| fields["Tags"].clone()).collect::<Vec<_>>();
    assert_eq!(arrived(body, book_arrival(Cell::Missing, true, &["Tags"])).map(tags), Ok(vec![json!(["n"])]));
}

/// A delivery, judged and then run, as a host takes it: the listen's judge
/// decides whether the arrival fires, and the run it fires reads the same
/// arrival. A list left out of a record the arrival holds (`x.Extra.Items`)
/// is the empty list to both: the judge fires on `count(…) == 0`, and the
/// run counts none. A list the module answered is judged and read as it is.
#[test]
fn a_delivery_with_a_list_left_out_of_a_held_record_fires_and_runs_on_the_empty_list() {
    let source = "import { shelf } from adapters\nstore = connect shelf\nfunction m(x: <store-[:Case]->>) {\n  write store-[:Notes]-> { Data: count(x.Extra.Items) }\n}\nlisten to store-[x:Case WHERE count(x.Extra.Items) == 0]-> fire m\n";
    let found = listens(source, &catalog(), LANGUAGE_VERSION).unwrap();
    assert_eq!(found.len(), 1, "{:?}", check(source, &catalog(), LANGUAGE_VERSION));
    let delivered = |extra: Data| -> (ListenVerdict, Option<Json>) {
        let fields = Data::map([("Extra", extra)]);
        let planned = PlanArrival {
            edge: "Case".into(),
            key: None,
            landing: ArrivedRecord { record_type: Some("Case".into()), fields: Data::to_json(&fields), unknown: Vec::new() },
            parents: Vec::new(),
            taken_applied: false,
            scoped: false,
        };
        let none = PluginAnswers::default();
        let verdict = found[0].judge(&planned, Judging { now_ms: 0.0, answers: &none });
        if verdict != ListenVerdict::Fires {
            return (verdict, None);
        }
        let arrival = Arrival::new("shelf", "Case", Landing::new("Case", fields).id("c1"));
        let input = RunInput::new(source, arrival, "2026-12-10T12:00:00.000Z").function("m").catalog(catalog());
        let mut shelf = Shelf { stamp: None, read_record: None, cell: Cell::Missing, calls: Vec::new() };
        let outcome = block_on(run(&mut Hosts::new().adapters(&mut shelf), &input)).unwrap();
        assert!(matches!(outcome, Outcome::Finished(_)), "{outcome:?}");
        let written = shelf.calls.iter().find(|(method, _)| method == "createRecord").map(|(_, args)| args.get("fields").map_or(Json::Null, Data::to_json));
        (verdict, written)
    };
    let inner = || ("Inner", Data::map(Vec::<(&str, Data)>::new()));
    assert_eq!(delivered(Data::map([inner()])), (ListenVerdict::Fires, Some(json!({ "Data": 0.0 }))));
    assert_eq!(delivered(Data::map([("Items", Data::Null), inner()])), (ListenVerdict::Fires, Some(json!({ "Data": 0.0 }))));
    let (verdict, written) = delivered(Data::map([("Items", Data::List(vec![Data::text("i")])), inner()]));
    assert_eq!((matches!(verdict, ListenVerdict::Skips { .. }), written), (true, None));
}
