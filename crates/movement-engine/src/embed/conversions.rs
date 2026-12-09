//! 0.17's conversions checked and run: `Number.toText`, `Boolean.toText`,
//! `DateTime.parse`, `DateTime.toDate` and `DateTime.format`. Every example
//! the reference prints for them runs here and answers what its comment
//! says; inside a walk's brackets each is evaluated per record.

use super::test_time::block_on;
use super::*;

/// Orders whose dates and times are written with offsets that put two of
/// them on another calendar date in UTC than the one written.
fn catalog() -> Catalog {
    let json = serde_json::json!({
        "adapters": { "shop": { "constructionArgs": [], "canFire": true, "schemas": { "": {
            "positions": {
                "Customer": { "properties": { "Name": "text" }, "edges": { "Orders": { "target": "Order" } } },
                "Order": { "properties": { "Amount": "number", "At": "datetime", "Seen": "datetime", "AtText": "text", "SeenText": "text" }, "edges": {} },
                "Total": { "properties": { "Sum": "number", "Note": "text" }, "edges": {} }
            },
            "collections": { "Customer": { "target": "Customer", "readable": false, "listenable": true, "delivery": "connection" }, "Totals": { "target": "Total" } },
            "writableRoots": { "Total": { "fields": { "Sum": "number", "Note": "text" }, "resultShape": { "externalId": "text" } } }
        } } } },
        "credentials": {},
        "plugins": {}
    });
    Catalog::from_json(&json.to_string()).unwrap()
}

#[derive(Default)]
struct Shop {
    calls: Vec<(String, Data)>,
}

/// Each order was seen at 11:00 UTC on the 12th, written with a space as
/// Postgres writes a timestamp; `AtText` and `SeenText` hold the same texts
/// typed as text.
fn order(id: &str, amount: f64, at: &str) -> Data {
    const SEEN: &str = "2026-03-12 11:00:00+00:00";
    let data = Data::map([
        ("Amount", Data::Number(amount)),
        ("At", Data::text(at)),
        ("Seen", Data::text(SEEN)),
        ("AtText", Data::text(at)),
        ("SeenText", Data::text(SEEN)),
    ]);
    Data::map([(
        "position",
        Data::map([("recordType", Data::text("Order")), ("identity", Data::map([("kind", Data::text("stable")), ("recordId", Data::text(id)), ("data", data)]))]),
    )])
}

impl Adapters for Shop {
    fn resolve(&mut self, request: AdapterRequest) -> HostFuture<AdapterInstance> {
        assert_eq!(request.adapter_type, "shop");
        ready(Ok(AdapterInstance { id: "shop".into(), methods: ["createRecord", "resolveEntity", "getRelated", "getFieldValue", "describe"].map(String::from).to_vec() }))
    }

    fn call(&mut self, call: AdapterCall) -> HostFuture<AdapterReply> {
        self.calls.push((call.method.clone(), call.args.clone()));
        ready(Ok(match call.method.as_str() {
            // In UTC: the 13th, the 12th and the 13th.
            "getRelated" => AdapterReply::ok(Data::List(vec![
                order("o1", 1.0, "2026-03-12T23:30:00-05:00"),
                order("o2", 2.0, "2026-03-12T10:00:00Z"),
                order("o3", 3.0, "2026-03-14T00:00:00+01:00"),
            ])),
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

/// The fields `m` writes, from `lines` and the field `written`, checked and run.
fn written(lines: &str, written: &str) -> Data {
    let source = format!("import {{ shop }} from adapters\nstore = connect shop\nfunction m(c: <store-[:Customer]->>) {{\n{lines}\n  write store-[:Totals]-> {{ {written} }}\n}}\nlisten to store-[:Customer]-> fire m\n");
    let catalog = catalog();
    let problems: Vec<Problem> = check(&source, &catalog, LANGUAGE_VERSION).into_iter().filter(|p| p.severity == Severity::Error).collect();
    assert_eq!(problems, vec![], "{source}");
    let event = Event::new("shop", Data::map([("Name", Data::text("Ada"))])).of_type("customer").about("Customer", "c1");
    let input = RunInput::new(&source, event, "2026-12-09T12:00:00.000Z").function("m").catalog(catalog);
    let mut shop = Shop::default();
    match block_on(run(&mut Hosts::new().adapters(&mut shop), &input)).unwrap() {
        Outcome::Finished(_) => {}
        other => panic!("not finished: {other:?}\n{:?}", shop.calls),
    }
    let (_, args) = shop.calls.iter().find(|(method, _)| method == "createRecord").unwrap_or_else(|| panic!("nothing written: {:?}", shop.calls));
    args.get("fields").cloned().unwrap_or(Data::Null)
}

/// The text `note` answers after `lines`.
fn noted(lines: &str, note: &str) -> Data {
    written(lines, &format!("Note: {note}")).get("Note").cloned().unwrap_or(Data::Null)
}

const REFERENCE: &str = include_str!("../../../movement-language/src/builtins.md");

/// The one example line under the reference's `### heading`, as `name =
/// expression` and the text its comment says it answers.
fn example(heading: &str) -> (String, String, String) {
    let at = REFERENCE.find(&format!("\n### {heading}\n")).unwrap_or_else(|| panic!("no section {heading}"));
    let fenced = REFERENCE[at..].split("```\n").nth(1).unwrap_or_else(|| panic!("no example under {heading}"));
    let lines: Vec<&str> = fenced.lines().collect();
    assert_eq!(lines.len(), 1, "{heading}: one example line");
    let (code, answer) = lines[0].split_once(" # ").unwrap_or_else(|| panic!("{heading}: the example says what it answers"));
    let (name, _) = code.split_once(" = ").unwrap_or_else(|| panic!("{heading}: the example binds a name"));
    let answer: String = serde_json::from_str(answer.trim()).unwrap_or_else(|e| panic!("{heading}: {answer}: {e}"));
    (code.trim_end().to_string(), name.trim().to_string(), answer)
}

#[test]
fn every_example_the_reference_prints_answers_what_it_says() {
    for heading in ["Number.toText", "Boolean.toText", "DateTime.parse", "DateTime.toDate", "DateTime.format", "DateTime.toIso"] {
        let (code, name, answer) = example(heading);
        assert_eq!(noted(&format!("  {code}"), &format!("\"${{{name}}}\"")), Data::text(&answer), "{heading}: {code}");
    }
}

/// `Number.toText` writes what interpolation writes, for every kind of
/// number: whole, fractional, past 1e21, below 1e-6, the sum that is not
/// 0.3, and negative zero.
#[test]
fn number_to_text_is_what_interpolation_writes() {
    let lines = "  xs = [2, 1.5, 1000000000000000000000, 0.0000001, 0.1 + 0.2, -0, 5.0, -3.25, 123456789.125]";
    let note = "Text.join(map(xs, (x) => Boolean.toText(Number.toText(x) == \"${x}\")), \",\")";
    assert_eq!(noted(lines, note), Data::text("true,true,true,true,true,true,true,true,true"));
    assert_eq!(noted(lines, "Text.join(map(xs, (x) => Number.toText(x)), \"|\")"), Data::text("2|1.5|1e+21|1e-7|0.30000000000000004|0|5|-3.25|123456789.125"));
    assert_eq!(noted("  b = 1 > 2", "Boolean.toText(b) == \"${b}\" ? Boolean.toText(b) : \"differs\""), Data::text("false"));
}

/// A conversion of a value that may be absent answers absent, and `??`
/// gives the fallback.
#[test]
fn an_absent_argument_answers_absent() {
    assert_eq!(noted("  t = Number.toText(Number.smallest([])) ?? \"none\"", "t"), Data::text("none"));
    assert_eq!(noted("  t = DateTime.format(DateTime.parse(\"soon\"), \"YYYY\") ?? \"none\"", "t"), Data::text("none"));
}

/// Inside a hop's brackets each is evaluated for each record the hop lands
/// on: `DateTime.toDate` takes the UTC date (the 13th for two orders written
/// on the 12th and the 14th).
#[test]
fn the_new_conversions_are_evaluated_in_walk_brackets() {
    let sum = |condition: &str| written("", &format!("Sum: count(c-[o:Orders WHERE {condition}]->)")).get("Sum").cloned();
    assert_eq!(sum("Number.toText(o.Amount) == \"2\""), Some(Data::Number(1.0)));
    assert_eq!(sum("DateTime.toDate(o.At) == Date.parse(\"2026-03-13\")"), Some(Data::Number(2.0)));
    assert_eq!(sum("DateTime.format(o.At, \"D\") == \"12\""), Some(Data::Number(1.0)));
    assert_eq!(sum("Boolean.toText(o.Amount > 1) == \"true\""), Some(Data::Number(2.0)));
}

/// A date and time written with a space is read with its time: by the
/// conversions, and by a comparison, which orders two texts that both read
/// as dates and times by their instants (not as text, where the space sorts
/// before any `T`) whether the module typed them as date and times or as
/// text. Only the order written on the 12th at 10:00 UTC was seen after it.
#[test]
fn a_date_and_time_written_with_a_space_keeps_its_time() {
    let sum = |condition: &str| written("", &format!("Sum: count(c-[o:Orders WHERE {condition}]->)")).get("Sum").cloned();
    assert_eq!(sum("o.Seen > o.At"), Some(Data::Number(1.0)));
    assert_eq!(sum("o.SeenText > o.AtText"), Some(Data::Number(1.0)));
    assert_eq!(sum("DateTime.format(o.Seen, \"HH:mm\") == \"11:00\""), Some(Data::Number(3.0)));
    assert_eq!(noted("  t = DateTime.parse(\"2026-03-12 10:00:30+01:00\")", "DateTime.toIso(t) ?? \"none\""), Data::text("2026-03-12T09:00:30.000Z"));
    assert_eq!(noted("  t = DateTime.parse(\"2026-03-12 garbage\")", "DateTime.toIso(t) ?? \"none\""), Data::text("2026-03-12T00:00:00.000Z"));
}
