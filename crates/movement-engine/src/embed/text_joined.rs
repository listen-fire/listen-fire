//! 0.17's `Text.concat` and `Text.join` take text, and `listen-fire upgrade`
//! writes a number, a boolean or a date as text first. Each rewrite is held
//! to the old call here: the old program (which this release's checker
//! refuses) and its rewrite (which it checks clean) run over the same values,
//! present and absent, and answer the same, or differ where the design says
//! the rewrite waits for `--all`.

use super::test_time::block_on;
use super::*;
use serde_json::{Value as Json, json};

fn catalog() -> Catalog {
    let json = serde_json::json!({
        "adapters": { "shop": { "constructionArgs": [], "canFire": true, "schemas": { "": {
            "positions": {
                "Customer": { "properties": { "Name": "text", "Nums": { "kind": "maybeAbsent", "of": { "kind": "list", "of": "number" } } }, "edges": { "Orders": { "target": "Order" } } },
                "Order": { "properties": {
                    "Amount": "number", "Maybe": { "kind": "maybeAbsent", "of": "number" }, "Done": "boolean",
                    "Day": "date", "At": "datetime"
                }, "edges": {} },
                "Total": { "properties": { "Note": "text" }, "edges": {} }
            },
            "collections": { "Customer": { "target": "Customer", "readable": false, "listenable": true, "delivery": "connection" }, "Totals": { "target": "Total" } },
            "writableRoots": { "Total": { "fields": { "Note": "text" }, "resultShape": { "externalId": "text" } } }
        } } } },
        "credentials": {},
        "plugins": {}
    });
    Catalog::from_json(&json.to_string()).unwrap()
}

/// Two orders: the first's `Maybe` is absent, the second's `Day` is a date
/// a module handed back with a time on it (the 13th in UTC).
fn orders() -> Data {
    let order = |id: &str, fields: Data| {
        Data::map([(
            "position",
            Data::map([("recordType", Data::text("Order")), ("identity", Data::map([("kind", Data::text("stable")), ("recordId", Data::text(id)), ("data", fields)]))]),
        )])
    };
    Data::List(vec![
        order("o1", Data::map([("Amount", Data::Number(1.0)), ("Maybe", Data::Null), ("Done", Data::Bool(true)), ("Day", Data::text("2026-03-12")), ("At", Data::text("2026-03-12T23:30:00-05:00"))])),
        order("o2", Data::map([("Amount", Data::Number(2.5)), ("Maybe", Data::Number(3.0)), ("Done", Data::Bool(false)), ("Day", Data::text("2026-03-12T23:30:00-05:00")), ("At", Data::text("2026-03-12T10:00:00Z"))])),
    ])
}

#[derive(Default)]
pub(super) struct Shop {
    pub(super) calls: Vec<(String, Data)>,
}

impl Adapters for Shop {
    fn resolve(&mut self, request: AdapterRequest) -> HostFuture<AdapterInstance> {
        assert_eq!(request.adapter_type, "shop");
        ready(Ok(AdapterInstance { id: "shop".into(), methods: ["createRecord", "resolveEntity", "getRelated", "getFieldValue", "describe"].map(String::from).to_vec() }))
    }

    fn call(&mut self, call: AdapterCall) -> HostFuture<AdapterReply> {
        self.calls.push((call.method.clone(), call.args.clone()));
        ready(Ok(match call.method.as_str() {
            "getRelated" => AdapterReply::ok(orders()),
            "getFieldValue" => {
                let field = call.args.get("fieldId").and_then(Data::as_text).unwrap_or_default().to_string();
                let data = call.args.get("position").and_then(|p| p.get("identity")).and_then(|i| i.get("data")).cloned();
                AdapterReply::ok(data.and_then(|d| d.get(&field).cloned()).unwrap_or(Data::Null))
            }
            "describe" => AdapterReply::ok(Data::Null),
            "resolveEntity" => AdapterReply::ok(Data::map([("candidates", Data::List(Vec::new()))])),
            "createRecord" => {
                let fields = call.args.get("fields").cloned().unwrap_or(Data::Null);
                AdapterReply::ok(Data::map([("adapterType", Data::text("shop")), ("externalId", Data::text("t1")), ("recordType", Data::text("Total")), ("data", fields)]))
            }
            other => AdapterReply::error("adapter_error", format!("shop does not answer {other}")),
        }))
    }
}

/// What `Note: note` writes after `lines`, the customer holding `nums` (or
/// nothing), checked clean and run.
fn noted(lines: &str, note: &str, nums: Option<Data>) -> String {
    let source = format!("import {{ shop }} from adapters\nstore = connect shop\nfunction m(c: <store-[:Customer]->>) {{\n{lines}\n  write store-[:Totals]-> {{ Note: {note} }}\n}}\nlisten to store-[:Customer]-> fire m\n");
    let catalog = catalog();
    let problems: Vec<Problem> = check(&source, &catalog, LANGUAGE_VERSION).into_iter().filter(|p| p.severity == Severity::Error).collect();
    assert_eq!(problems, vec![], "{source}");
    let mut fields = vec![("Name", Data::text("Ada"))];
    fields.extend(nums.map(|n| ("Nums", n)));
    let event = Event::new("shop", Data::map(fields)).of_type("customer").about("Customer", "c1");
    let input = RunInput::new(&source, event, "2026-12-09T12:00:00.000Z").function("m").catalog(catalog);
    let mut shop = Shop::default();
    match block_on(run(&mut Hosts::new().adapters(&mut shop), &input)).unwrap() {
        Outcome::Finished(_) => {}
        other => panic!("not finished: {other:?}\n{source}\n{:?}", shop.calls),
    }
    let (_, args) = shop.calls.iter().find(|(method, _)| method == "createRecord").unwrap_or_else(|| panic!("nothing written: {:?}", shop.calls));
    let note = args.get("fields").and_then(|f| f.get("Note")).cloned().unwrap_or(Data::Null);
    note.as_text().unwrap_or_else(|| panic!("{note:?}")).to_string()
}

/// What the old call `text` answers over `bindings` (each a value as the
/// run holds it), evaluated as the engine evaluates any expression: the
/// checker, which now refuses it, never sees it.
fn old(text: &str, bindings: Json) -> String {
    match evaluated(text, bindings) {
        Json::String(text) => text,
        other => panic!("{text}: {other}"),
    }
}

/// What `text` answers over `bindings`, as the run would hold it.
pub(super) fn evaluated(text: &str, bindings: Json) -> Json {
    crate::env::encode_plain(&held_answer(text, bindings))
}

/// What `text` answers over `bindings`: the value the run holds.
pub(super) fn held_answer(text: &str, bindings: Json) -> crate::js::Js {
    tried_answer(text, bindings).unwrap_or_else(|e| panic!("{text}: {e}"))
}

/// `held_answer`, or the run's failure as it reads.
pub(super) fn tried_answer(text: &str, bindings: Json) -> Result<crate::js::Js, String> {
    use movement_parser::lowering::{Mode, lower_json_bytes};
    let tree = movement_parser::parse_expression(text).unwrap_or_else(|e| panic!("{text}: {e:?}"));
    let lowered = lower_json_bytes(&tree.to_string(), text, Mode::Expression).unwrap_or_else(|e| panic!("{}", String::from_utf8_lossy(&e)));
    let expr = crate::js_string::from_json_text(std::str::from_utf8(&lowered).unwrap()).unwrap();
    // A list crosses the wire tagged (`["l", items]`).
    fn wire(v: &Json) -> Json {
        match v {
            Json::Array(items) => json!(["l", items.iter().map(wire).collect::<Vec<_>>()]),
            other => other.clone(),
        }
    }
    let bindings: serde_json::Map<String, Json> = bindings.as_object().unwrap().iter().map(|(k, v)| (k.clone(), json!({ "value": wire(v) }))).collect();
    let envelope = crate::env::read_envelope(&json!({ "bindings": bindings }).to_string()).unwrap();
    let around = crate::stdlib::Surroundings { services: crate::env_services::current(), now: envelope.now, limits: Default::default() };
    let evaluator = crate::eval::Evaluator::new(&envelope.env, around, envelope.origins);
    evaluator.eval_pure(&expr).map(|answer| answer.value).map_err(|e| format!("{e:?}"))
}

const WALK: &str = "c-[o:Orders ORDER BY o.Amount]->";

/// What the walk's records hold, field by field, in its order.
fn held() -> Json {
    json!({
        "amounts": [1, 2.5],
        "maybes": [null, 3],
        "days": ["2026-03-12", "2026-03-12T23:30:00-05:00"],
        "ats": ["2026-03-12T23:30:00-05:00", "2026-03-12T10:00:00Z"],
        "nums": [1, null, 2.5],
    })
}

#[test]
fn a_rewritten_join_answers_what_the_old_join_answered() {
    let nan = "  z = 0\n  nan = z / z";
    for (old_call, lines, new_call, answer) in [
        // Numbers and absent members among them (`null`, and `0 / 0`, which
        // answers absent): skipped both ways.
        ("Text.join([1, 2.5, null, 0 / 0], \", \")", nan, "Text.join(map([1, 2.5, null, nan], (x) => Number.toText(x)), \", \")".to_string(), "1, 2.5"),
        ("Text.join(maybes, \", \")", "", format!("Text.join(map({WALK}, (o) => Number.toText(o.Maybe)), \", \")"), "3"),
        ("Text.join(amounts)", "", format!("Text.join(map({WALK}, (o) => Number.toText(o.Amount)))"), "1, 2.5"),
        // Booleans.
        ("Text.join([true, false, null], \"-\")", "", "Text.join(map([true, false, null], (x) => Boolean.toText(x)), \"-\")".into(), "true-false"),
        // A ten character date.
        ("Text.join([\"2026-03-12\"], \", \")", "", "Text.join(map([Date.parse(\"12 March 2026\")], (x) => Date.format(x, \"YYYY-MM-DD\")), \", \")".into(), "2026-03-12"),
        // An empty list.
        ("Text.join([], \", \")", "", "Text.join(map(map([], (x) => x + 1), (y) => Number.toText(y)), \", \")".into(), ""),
    ] {
        assert_eq!((old(old_call, held()), noted(lines, &new_call, None)), (answer.to_string(), answer.to_string()), "{old_call}");
    }
    // A list that is there, and one that is absent.
    let new_call = "Text.join(map(c.Nums ?? [], (x) => Number.toText(x)), \", \")";
    let nums = Data::List(vec![Data::Number(1.0), Data::Null, Data::Number(2.5)]);
    assert_eq!((old("Text.join(nums ?? [], \", \")", held()), noted("", new_call, Some(nums))), ("1, 2.5".into(), "1, 2.5".into()));
    assert_eq!((old("Text.join(none ?? [], \", \")", json!({ "none": null })), noted("", new_call, None)), (String::new(), String::new()));
    assert_eq!(old("Text.join(none, \", \")", json!({ "none": null })), "");
}

/// `map` of a list that is absent fails the run, where the join of it
/// answered empty text: the rewrite of a list that may be absent maps
/// `xs ?? []`.
#[test]
fn a_list_that_may_be_absent_is_mapped_as_empty() {
    let source = "import { shop } from adapters\nstore = connect shop\nfunction m(c: <store-[:Customer]->>) {\n  write store-[:Totals]-> { Note: Text.join(map(c.Nums, (x) => Number.toText(x)), \", \") }\n}\nlisten to store-[:Customer]-> fire m\n";
    let event = Event::new("shop", Data::map([("Name", Data::text("Ada"))])).of_type("customer").about("Customer", "c1");
    let input = RunInput::new(source, event, "2026-12-09T12:00:00.000Z").function("m").catalog(catalog());
    match block_on(run(&mut Hosts::new().adapters(&mut Shop::default()), &input)).unwrap() {
        Outcome::Failed(failure) => assert!(failure.message.contains("'MAP' reads a collection of values and got nothing"), "{}", failure.message),
        other => panic!("{other:?}"),
    }
    assert_eq!(old("Text.join(none, \", \")", json!({ "none": null })), noted("", "Text.join(map(c.Nums ?? [], (x) => Number.toText(x)), \", \")", None));
}

/// Where the design says the rewrite waits: a date a module handed back
/// with a time on it is written as its UTC day (the old call kept it as
/// held), and a date and time is written in UTC.
#[test]
fn a_join_of_held_dates_and_times_differs() {
    assert_eq!(old("Text.join(days, \", \")", held()), "2026-03-12, 2026-03-12T23:30:00-05:00");
    assert_eq!(noted("", &format!("Text.join(map({WALK}, (o) => Date.format(o.Day, \"YYYY-MM-DD\")), \", \")"), None), "2026-03-12, 2026-03-13");
    assert_eq!(old("Text.join(ats, \", \")", held()), "2026-03-12T23:30:00-05:00, 2026-03-12T10:00:00Z");
    assert_eq!(noted("", &format!("Text.join(map({WALK}, (o) => DateTime.toIso(o.At)), \", \")"), None), "2026-03-13T04:30:00.000Z, 2026-03-12T10:00:00.000Z");
}

#[test]
fn a_rewritten_concat_answers_what_the_old_concat_answered() {
    let first = |field: &str| format!("first({WALK}.{field})");
    let last = |field: &str| format!("List.last({WALK}.{field})");
    let nan = "  z = 0\n  nan = z / z";
    for (old_call, lines, new_call, answer) in [
        ("Text.concat(\"Total: \", 2)", "", "Text.concat(\"Total: \", Number.toText(2))".to_string(), "Total: 2"),
        // `0 / 0` answers absent, which adds nothing both ways.
        ("Text.concat(\"n: \", 0 / 0, 1.5)", nan, "Text.concat(\"n: \", Number.toText(nan), Number.toText(1.5))".into(), "n: 1.5"),
        ("Text.concat(\"a\", 1 > 2)", "", "Text.concat(\"a\", Boolean.toText(1 > 2))".into(), "afalse"),
        ("Text.concat(\"on \", first(days))", "", format!("Text.concat(\"on \", Date.format({}, \"YYYY-MM-DD\"))", first("Day")), "on 2026-03-12"),
        // An absent number adds nothing, and its text is absent, which adds
        // nothing too.
        ("Text.concat(\"a\", first(maybes), \"b\")", "", format!("Text.concat(\"a\", Number.toText({}), \"b\")", first("Maybe")), "ab"),
        ("Text.concat(\"a\", last(maybes))", "", format!("Text.concat(\"a\", Number.toText({}))", last("Maybe")), "a3"),
    ] {
        assert_eq!((old(old_call, held()), noted(lines, &new_call, None)), (answer.to_string(), answer.to_string()), "{old_call}");
    }
    // A date and time: as held, against UTC; a date held with a time: as
    // held, against its UTC day.
    assert_eq!(old("Text.concat(\"at \", first(ats))", held()), "at 2026-03-12T23:30:00-05:00");
    assert_eq!(noted("", &format!("Text.concat(\"at \", DateTime.toIso({}))", first("At")), None), "at 2026-03-13T04:30:00.000Z");
    assert_eq!(old("Text.concat(\"on \", last(days))", held()), "on 2026-03-12T23:30:00-05:00");
    assert_eq!(noted("", &format!("Text.concat(\"on \", Date.format({}, \"YYYY-MM-DD\"))", last("Day")), None), "on 2026-03-13");
}
