//! `Number.sum` handed a walk read for a field adds up what every record the
//! walk lands on holds: the reference's own example,
//! `Number.sum(c-[o:Orders]->.Amount)`, checked and run.

use super::test_time::block_on;
use super::*;

pub(super) fn catalog() -> Catalog {
    let json = serde_json::json!({
        "adapters": { "shop": { "constructionArgs": [], "canFire": true, "schemas": { "": {
            "positions": {
                "Customer": { "properties": { "Name": "text" }, "edges": { "Orders": { "target": "Order" } } },
                "Order": { "properties": { "Amount": "number" }, "edges": {} },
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

/// A customer with three orders, of 1, 2 and 3.
#[derive(Default)]
pub(super) struct Shop {
    pub(super) calls: Vec<(String, Data)>,
}

fn order(id: &str, amount: f64) -> Data {
    Data::map([(
        "position",
        Data::map([
            ("recordType", Data::text("Order")),
            ("identity", Data::map([("kind", Data::text("stable")), ("recordId", Data::text(id)), ("data", Data::map([("Amount", Data::Number(amount))]))])),
        ]),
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
            "getRelated" => AdapterReply::ok(Data::List(vec![order("o1", 1.0), order("o2", 2.0), order("o3", 3.0)])),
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

#[test]
fn a_walk_argument_is_summed_and_runs() {
    let source = "import { shop } from adapters\nstore = connect shop\nfunction m(c: <store-[:Customer]->>) {\n  write store-[:Totals]-> { Sum: Number.sum(c-[o:Orders]->.Amount) }\n}\nlisten to store-[:Customer]-> fire m\n";
    let catalog = catalog();
    let problems: Vec<Problem> = check(source, &catalog, LANGUAGE_VERSION).into_iter().filter(|p| p.severity == Severity::Error).collect();
    assert_eq!(problems, vec![], "{source}");
    let event = Event::new("shop", Data::map([("Name", Data::text("Ada"))])).of_type("customer").about("Customer", "c1");
    let input = RunInput::new(source, event, "2026-12-09T12:00:00.000Z").function("m").catalog(catalog);
    let mut shop = Shop::default();
    let outcome = block_on(run(&mut Hosts::new().adapters(&mut shop), &input));
    match outcome.unwrap() {
        Outcome::Finished(_) => {}
        other => panic!("not finished: {other:?}\n{:?}", shop.calls),
    }
    let (_, args) = shop.calls.iter().find(|(method, _)| method == "createRecord").unwrap_or_else(|| panic!("nothing written: {:?}", shop.calls));
    assert_eq!(args.get("fields").and_then(|f| f.get("Sum")).cloned(), Some(Data::Number(6.0)), "{:?}", shop.calls);
}
