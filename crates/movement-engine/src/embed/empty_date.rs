//! What a run sees of a module record whose declared date field holds the
//! empty text a sheet like source hands back for an empty cell: the field is
//! read as held, not made absent by its declared type. The unasked and asked
//! rewrites of the retired date calls are decided from this fact.

use super::test_time::block_on;
use super::*;
use serde_json::json;

fn catalog() -> Catalog {
    let json = json!({
        "adapters": { "sheet": { "constructionArgs": [], "canFire": true, "schemas": { "": {
            "positions": {
                "Row": { "properties": { "Due": "date", "Seen": "datetime" }, "edges": {} },
                "Owner": { "properties": { "Name": "text" }, "edges": { "Rows": { "target": "Row" } } },
                "Total": { "properties": { "Note": "text" }, "edges": {} }
            },
            "collections": { "Row": { "target": "Row", "readable": false, "listenable": true, "delivery": "connection" }, "Owner": { "target": "Owner", "readable": false, "listenable": true, "delivery": "connection" }, "Totals": { "target": "Total" } },
            "writableRoots": { "Total": { "fields": { "Note": "json" }, "resultShape": { "externalId": "text" } } }
        } } } },
        "credentials": {},
        "plugins": {}
    });
    Catalog::from_json(&json.to_string()).unwrap()
}

#[derive(Default)]
struct Sheet {
    calls: Vec<(String, Data)>,
}

impl Adapters for Sheet {
    fn resolve(&mut self, _request: AdapterRequest) -> HostFuture<AdapterInstance> {
        ready(Ok(AdapterInstance { id: "sheet".into(), methods: ["createRecord", "resolveEntity", "getRelated", "getFieldValue", "describe"].map(String::from).to_vec() }))
    }

    fn call(&mut self, call: AdapterCall) -> HostFuture<AdapterReply> {
        self.calls.push((call.method.clone(), call.args.clone()));
        ready(Ok(match call.method.as_str() {
            "getRelated" => AdapterReply::ok(Data::List(vec![Data::map([(
                "position",
                Data::map([
                    ("recordType", Data::text("Row")),
                    ("identity", Data::map([("kind", Data::text("stable")), ("recordId", Data::text("r1")), ("data", Data::map([("Due", Data::text(""))]))])),
                ]),
            )])])),
            "getFieldValue" => {
                let field = call.args.get("fieldId").and_then(Data::as_text).unwrap_or_default().to_string();
                let data = call.args.get("position").and_then(|p| p.get("identity")).and_then(|i| i.get("data")).cloned();
                AdapterReply::ok(data.and_then(|d| d.get(&field).cloned()).unwrap_or(Data::Null))
            }
            "describe" => AdapterReply::ok(Data::Null),
            "resolveEntity" => AdapterReply::ok(Data::map([("candidates", Data::List(Vec::new()))])),
            "createRecord" => {
                let fields = call.args.get("fields").cloned().unwrap_or(Data::Null);
                AdapterReply::ok(Data::map([("adapterType", Data::text("sheet")), ("externalId", Data::text("t1")), ("recordType", Data::text("Total")), ("data", fields)]))
            }
            other => AdapterReply::error("adapter_error", format!("sheet does not answer {other}")),
        }))
    }
}

/// What `Note: expr` writes when a row arrives whose `Due` is `due`. `Note`
/// holds any data, so a date is handed on as it is read, where a text field
/// would refuse it.
fn noted(expr: &str, due: Data) -> Result<String, String> {
    let source = format!("import {{ sheet }} from adapters\nstore = connect sheet\nfunction m(r: <store-[:Row]->>) {{\n  write store-[:Totals]-> {{ Note: {expr} }}\n}}\nlisten to store-[:Row]-> fire m\n");
    let catalog = catalog();
    let problems: Vec<Problem> = check(&source, &catalog, LANGUAGE_VERSION).into_iter().filter(|p| p.severity == Severity::Error).collect();
    assert_eq!(problems, vec![], "{source}");
    let event = Event::new("sheet", Data::map([("Due", due)])).of_type("row").about("Row", "r1");
    let input = RunInput::new(&source, event, "2026-12-09T12:00:00.000Z").function("m").catalog(catalog);
    let mut sheet = Sheet::default();
    match block_on(run(&mut Hosts::new().adapters(&mut sheet), &input)).unwrap() {
        Outcome::Finished(_) => {}
        Outcome::Failed(failure) => return Err(failure.message),
        other => panic!("not finished: {other:?}"),
    }
    let (_, args) = sheet.calls.iter().find(|(method, _)| method == "createRecord").unwrap_or_else(|| panic!("nothing written: {:?}", sheet.calls));
    let note = args.get("fields").and_then(|f| f.get("Note")).cloned().unwrap_or(Data::Null);
    Ok(format!("{note:?}"))
}

/// The field as the walk of a module's records hands it on.
fn walked(expr: &str) -> Result<String, String> {
    let source = format!("import {{ sheet }} from adapters\nstore = connect sheet\nfunction m(o: <store-[:Owner]->>) {{\n  write store-[:Totals]-> {{ Note: {expr} }}\n}}\nlisten to store-[:Owner]-> fire m\n");
    let catalog = catalog();
    let problems: Vec<Problem> = check(&source, &catalog, LANGUAGE_VERSION).into_iter().filter(|p| p.severity == Severity::Error).collect();
    assert_eq!(problems, vec![], "{source}");
    let event = Event::new("sheet", Data::map([("Name", Data::text("Ada"))])).of_type("owner").about("Owner", "o1");
    let input = RunInput::new(&source, event, "2026-12-09T12:00:00.000Z").function("m").catalog(catalog);
    let mut sheet = Sheet::default();
    match block_on(run(&mut Hosts::new().adapters(&mut sheet), &input)).unwrap() {
        Outcome::Finished(_) => {}
        Outcome::Failed(failure) => return Err(failure.message),
        other => panic!("not finished: {other:?}"),
    }
    let (_, args) = sheet.calls.iter().find(|(method, _)| method == "createRecord").unwrap_or_else(|| panic!("nothing written: {:?}", sheet.calls));
    let note = args.get("fields").and_then(|f| f.get("Note")).cloned().unwrap_or(Data::Null);
    Ok(format!("{note:?}"))
}

/// An empty date field is handed on as the empty text it is held as: a
/// declared type does not make it absent, neither for the arrival that fires
/// a function nor for the records a walk reads.
#[test]
fn an_empty_date_field_reaches_the_program_as_the_empty_text() {
    let said = |text: &str| Ok(format!("Text({text:?})"));
    // The arrival: `??` does not fall back, an interpolation writes
    // nothing either way, a comparison orders the empty text before any
    // date (an absent date is never before one), and a date function reads
    // the empty text as no date.
    assert_eq!(noted("r.Due ?? \"fallback\"", Data::text("")), said(""));
    assert_eq!(noted("r.Due ?? \"fallback\"", Data::Null), said("fallback"));
    assert_eq!(noted("\"${r.Due}\"", Data::text("")), said(""));
    assert_eq!(noted("r.Due <= @current_date ? \"le\" : \"gt\"", Data::text("")), said("le"));
    assert_eq!(noted("r.Due <= @current_date ? \"le\" : \"gt\"", Data::Null), said("gt"));
    for due in [Data::text(""), Data::Null] {
        assert_eq!(noted("Date.format(Date.addDays(r.Due, 1), \"YYYY-MM-DD\") ?? \"absent\"", due), said("absent"));
    }
    // The records a walk reads.
    let walk = "first(o-[r:Rows ORDER BY r.Due]->.Due)";
    assert_eq!(walked(&format!("{walk} ?? \"fallback\"")), said(""));
    assert_eq!(walked(&format!("Date.format(Date.addDays({walk}, 1), \"YYYY-MM-DD\") ?? \"absent\"")), said("absent"));
}

/// The verdict of a listen filtered by `filter` for an arrival whose `Due`
/// is `due`.
fn judged(filter: &str, due: &str) -> ListenVerdict {
    let source = format!("import {{ sheet }} from adapters\nstore = connect sheet\nfunction m(r: <store-[:Row]->>) {{\n  return 1\n}}\nlisten to store-[r:Row WHERE {filter}]-> fire m\n");
    let found = listens(&source, &catalog(), LANGUAGE_VERSION).unwrap();
    assert_eq!(found.len(), 1, "{source}\n{:?}", check(&source, &catalog(), LANGUAGE_VERSION));
    let arrival = PlanArrival {
        edge: "Row".into(),
        key: None,
        landing: ArrivedRecord { record_type: Some("Row".into()), fields: json!({ "Due": due }), unknown: Vec::new() },
        parents: Vec::new(),
        taken_applied: false,
        scoped: false,
    };
    let none = PluginAnswers::default();
    found[0].judge(&arrival, Judging { now_ms: 0.0, answers: &none })
}

/// An arrival whose date field is empty is judged with the empty text: a
/// filter that falls back skips or fires on what it holds, and a rewrite
/// that reads it as a day (`DateTime.at`) cannot judge it, where the old
/// call answered absent.
#[test]
fn an_empty_date_in_an_arrival_is_judged_as_the_empty_text() {
    let reads_as_none = "(Date.format(Date.addDays(r.Due, 1), \"YYYY-MM-DD\") ?? \"none\") == \"none\"";
    assert_eq!(judged(reads_as_none, ""), ListenVerdict::Fires);
    assert_eq!(judged(reads_as_none, "2026-03-12"), ListenVerdict::Skips { hop: 0, reason: None });
    let at_midnight = "(DateTime.toIso(DateTime.at(r.Due, \"00:00\", \"UTC\")) ?? \"none\") == \"none\"";
    let ListenVerdict::Undecided { reason } = judged(at_midnight, "") else { panic!("judged") };
    assert!(format!("{reason:?}").contains("'' is not a calendar date"), "{reason:?}");
}

/// The retired `Text.from(d)` of a date field holding empty text wrote the
/// empty text, as held; its 0.17 spelling, `Date.format(d, "YYYY-MM-DD")`,
/// answers absent for it. So that rewrite waits for `--all`. (The old call
/// is evaluated as the engine evaluates any expression: the checker, which
/// now refuses it, never sees it.)
#[test]
fn text_from_of_an_empty_date_is_the_empty_text_and_its_rewrite_answers_absent() {
    use super::text_joined::evaluated;
    assert_eq!(evaluated("Text.from(d)", json!({ "d": "" })), json!(""));
    assert_eq!(evaluated("Date.format(d, \"YYYY-MM-DD\")", json!({ "d": "" })), Json::Null);
    assert_eq!(evaluated("Text.from(d)", json!({ "d": "2026-03-12" })), json!("2026-03-12"));
    assert_eq!(evaluated("Date.format(d, \"YYYY-MM-DD\")", json!({ "d": "2026-03-12" })), json!("2026-03-12"));
}
