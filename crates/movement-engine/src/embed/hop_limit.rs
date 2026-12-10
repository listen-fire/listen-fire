//! A hop's LIMIT goes to the module only with its whole WHERE: a module
//! that honours `limit` answers its first N records, and a WHERE the engine
//! keeps to itself would then be applied to those N alone, missing every
//! match past them. Ten records, A from 1 to 10, the WHERE matching 6 to 10;
//! the module here honours whatever it is sent: the WHERE (one shape), the
//! order, the limit.

use serde_json::json;

use super::test_time::block_on;
use super::*;

const CATALOG: &str = r#"{
  "adapters": { "store": { "constructionArgs": [], "canFire": true, "schemas": { "": {
    "positions": {
      "Ping": { "properties": { "Name": "text" }, "edges": { "Items": { "target": "Item", "sequenced": "chronological" } } },
      "Item": { "properties": { "Id": "text", "A": "number" }, "edges": {} },
      "Log": { "properties": { "Text": "text" }, "edges": {} }
    },
    "collections": {
      "Items": { "target": "Item" },
      "Logs": { "target": "Log" },
      "Ping": { "target": "Ping", "readable": false, "listenable": true, "delivery": "connection" }
    },
    "supportsInPlaceUpdate": true,
    "writableRoots": { "Log": { "fields": { "Text": "text" }, "resultShape": { "externalId": "text", "Text": "text" } } }
  } } } },
  "credentials": {},
  "plugins": {}
}"#;

fn item(n: u32) -> Data {
    let id = format!("r{n}");
    Data::map([(
        "position",
        Data::map([
            ("recordType", Data::text("Item")),
            ("identity", Data::map([("kind", Data::text("stable")), ("recordId", Data::text(id.clone())), ("data", Data::map([("Id", Data::text(id)), ("A", Data::Number(f64::from(n)))]))])),
        ]),
    )])
}

/// What the walk's one fetch was sent, and the records the run wrote out,
/// in the order the walk answered them.
#[derive(Default)]
struct Store {
    sent: Vec<Json>,
    logs: Vec<String>,
}

/// The one WHERE shape this module reads, `A >= n`.
fn holds(where_: &Json, a: f64) -> bool {
    assert_eq!((&where_["op"], &where_["left"]["propertyTypeId"]), (&json!("gte"), &json!("A")), "a WHERE this module cannot read: {where_}");
    a >= where_["right"]["value"].as_f64().unwrap()
}

impl Adapters for Store {
    fn resolve(&mut self, request: AdapterRequest) -> HostFuture<AdapterInstance> {
        assert_eq!(request.adapter_type, "store");
        ready(Ok(AdapterInstance { id: "store".into(), methods: ["createRecord", "resolveEntity", "getFieldValue", "getRelated", "describe"].map(String::from).to_vec() }))
    }

    fn call(&mut self, call: AdapterCall) -> HostFuture<AdapterReply> {
        ready(Ok(match call.method.as_str() {
            "getRelated" => {
                let member = |key: &str| call.args.get(key).map(|w| w.to_json()).unwrap_or(Json::Null);
                let (where_, order_by, limit) = (member("where"), member("orderBy"), member("limit"));
                self.sent.push(json!({ "where": where_, "orderBy": order_by, "limit": limit }));
                // Arrival order, unsorted: 10 down to 1.
                let mut answered: Vec<u32> = (1..=10).rev().filter(|&n| where_.is_null() || holds(&where_, f64::from(n))).collect();
                if !order_by.is_null() {
                    assert_eq!(order_by["fieldId"], "A");
                    answered.sort();
                    if order_by["direction"] == "desc" {
                        answered.reverse();
                    }
                }
                if let Some(limit) = limit.as_u64() {
                    answered.truncate(limit as usize);
                }
                AdapterReply::ok(Data::List(answered.into_iter().map(item).collect()))
            }
            "getFieldValue" => {
                let field = call.args.get("fieldId").and_then(Data::as_text).unwrap_or_default().to_string();
                let data = call.args.get("position").and_then(|p| p.get("identity")).and_then(|i| i.get("data")).cloned();
                AdapterReply::ok(data.and_then(|d| d.get(&field).cloned()).unwrap_or(Data::Null))
            }
            "describe" => AdapterReply::ok(Data::Null),
            "resolveEntity" => AdapterReply::ok(Data::map([("candidates", Data::List(Vec::new()))])),
            "createRecord" => {
                let fields = call.args.get("fields").cloned().unwrap_or(Data::Null);
                self.logs.push(fields.get("Text").and_then(Data::as_text).unwrap_or_default().to_string());
                AdapterReply::ok(Data::map([("adapterType", Data::text("store")), ("externalId", Data::text(format!("log-{}", self.logs.len()))), ("recordType", Data::text("Log")), ("data", fields)]))
            }
            other => AdapterReply::error("adapter_error", format!("the store module does not answer {other}")),
        }))
    }
}

/// The run of `s-[x:Items <brackets>]->`, checked clean first.
fn ran(brackets: &str) -> Store {
    ran_from("s", brackets)
}

/// The run of `<root>-[x:Items <brackets>]->`: off `s`, the collection; off
/// `p`, the event's record, whose `Items` come back in sequence.
fn ran_from(root: &str, brackets: &str) -> Store {
    let source = format!(
        "import {{ store }} from adapters\ns = connect store\nfunction m(p: <s-[:Ping]->>) {{\n  {root}-[x:Items {brackets}]-> {{\n    write s-[:Logs]-> {{ Text: x.Id }}\n  }}\n}}\nlisten to s-[:Ping]-> fire m\n"
    );
    let catalog = Catalog::from_json(CATALOG).unwrap();
    let problems: Vec<Problem> = check(&source, &catalog, LANGUAGE_VERSION).into_iter().filter(|p| p.severity == Severity::Error).collect();
    assert_eq!(problems, vec![], "{source}");
    let event = Event::new("store", Data::map([("Name", Data::text("ping"))])).of_type("ping").about("Ping", "p1");
    let input = RunInput::new(source.clone(), event, "2026-11-02T12:00:00.000Z").function("m").catalog(catalog);
    let mut store = Store::default();
    match block_on(run(&mut Hosts::new().adapters(&mut store), &input)) {
        Ok(Outcome::Finished(_)) => {}
        other => panic!("{source}\nnot finished: {other:?}"),
    }
    store
}

fn order_a() -> Json {
    json!({ "fieldId": "A", "direction": "asc" })
}

/// The WHERE kept by the engine (it holds a call no module takes): the
/// order goes, the limit does not, and the engine takes three of the
/// matches after its own test.
#[test]
fn a_withheld_where_keeps_the_limit_from_the_module() {
    let store = ran("WHERE Number.round(x.A) >= 6 ORDER BY x.A LIMIT 3");
    assert_eq!(store.sent, vec![json!({ "where": null, "orderBy": order_a(), "limit": null })]);
    assert_eq!(store.logs, vec!["r6", "r7", "r8"]);
}

/// The WHERE sent whole: the module filters, sorts and limits.
#[test]
fn a_where_sent_whole_sends_the_limit_with_it() {
    let store = ran("WHERE x.A >= 6 ORDER BY x.A LIMIT 3");
    let where_ = &store.sent[0]["where"];
    assert_eq!((&where_["op"], &where_["right"]["value"]), (&json!("gte"), &json!(6.0)), "{where_}");
    assert_eq!((&store.sent[0]["orderBy"], &store.sent[0]["limit"]), (&order_a(), &json!(3.0)));
    assert_eq!(store.logs, vec!["r6", "r7", "r8"]);
}

/// No WHERE: nothing is lost by a limit, so it goes.
#[test]
fn no_where_sends_the_limit() {
    let store = ran("ORDER BY x.A LIMIT 3");
    assert_eq!(store.sent, vec![json!({ "where": null, "orderBy": order_a(), "limit": 3.0 })]);
    assert_eq!(store.logs, vec!["r1", "r2", "r3"]);
}

/// No ORDER BY (an edge that comes back in sequence), the WHERE withheld:
/// nothing is sent but the edge, and the engine keeps the first three
/// matches in the order the module answered. With the WHERE sent whole,
/// the limit goes with it.
#[test]
fn a_withheld_where_with_no_order_sends_neither() {
    let sent = ran_from("p", "WHERE x.A >= 6 LIMIT 3");
    assert_eq!((&sent.sent[0]["orderBy"], &sent.sent[0]["limit"]), (&Json::Null, &json!(3.0)));
    assert_eq!(sent.logs, vec!["r10", "r9", "r8"]);
    let store = ran_from("p", "WHERE Number.round(x.A) >= 6 LIMIT 3");
    assert_eq!(store.sent, vec![json!({ "where": null, "orderBy": null, "limit": null })]);
    assert_eq!(store.logs, vec!["r10", "r9", "r8"]);
}
