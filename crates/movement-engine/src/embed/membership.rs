//! A list field holding a value, tested in a hop's WHERE: the module is
//! asked op `contains`, the field on the left, however the program spells it,
//! and the engine's own re-check keeps the records the operator kept. One
//! message of each kind: its list holds the value, holds others, is empty,
//! is absent, holds an absent member.

use movement_parser::lowering::expression::FilterOperator;
use serde_json::json;

use crate::js::Js;

use super::test_time::block_on;
use super::*;

const CATALOG: &str = r#"{
  "adapters": { "mail": { "constructionArgs": [], "canFire": true, "schemas": { "": {
    "positions": {
      "Ping": { "properties": { "Name": "text" }, "edges": {} },
      "Message": { "properties": { "Id": "text", "Labels": { "kind": "list", "of": "text" } }, "edges": {} },
      "Log": { "properties": { "Text": "text" }, "edges": {} }
    },
    "collections": {
      "Messages": { "target": "Message" },
      "Logs": { "target": "Log" },
      "Ping": { "target": "Ping", "readable": false, "listenable": true, "delivery": "connection" }
    },
    "supportsInPlaceUpdate": true,
    "writableRoots": { "Log": { "fields": { "Text": "text" }, "resultShape": { "externalId": "text", "Text": "text" } } }
  } } } },
  "credentials": {},
  "plugins": {}
}"#;

fn movement(where_: &str) -> String {
    format!("import {{ mail }} from adapters\ns = connect mail\nfunction m(p: <s-[:Ping]->>) {{\n  s-[x:Messages WHERE {where_}]-> {{\n    write s-[:Logs]-> {{ Text: x.Id }}\n  }}\n}}\nlisten to s-[:Ping]-> fire m\n")
}

fn message(id: &str, labels: Option<Data>) -> Data {
    let mut fields = vec![("Id", Data::text(id))];
    if let Some(labels) = labels {
        fields.push(("Labels", labels));
    }
    Data::map([(
        "position",
        Data::map([
            ("recordType", Data::text("Message")),
            ("identity", Data::map([("kind", Data::text("stable")), ("recordId", Data::text(id)), ("data", Data::map(fields))])),
        ]),
    )])
}

/// Every kind of message, whatever the module is asked: the engine's
/// re-check alone decides what lands.
#[derive(Default)]
struct Mail {
    wheres: Vec<Json>,
    logs: Vec<String>,
}

impl Adapters for Mail {
    fn resolve(&mut self, request: AdapterRequest) -> HostFuture<AdapterInstance> {
        assert_eq!(request.adapter_type, "mail");
        ready(Ok(AdapterInstance { id: "mail".into(), methods: ["createRecord", "resolveEntity", "getFieldValue", "getRelated", "describe"].map(String::from).to_vec() }))
    }

    fn call(&mut self, call: AdapterCall) -> HostFuture<AdapterReply> {
        let texts = |xs: &[Option<&str>]| Data::List(xs.iter().map(|x| x.map_or(Data::Null, Data::text)).collect());
        ready(Ok(match call.method.as_str() {
            "getRelated" => {
                self.wheres.push(call.args.get("where").map(|w| w.to_json()).unwrap_or(Json::Null));
                AdapterReply::ok(Data::List(vec![
                    message("holds", Some(texts(&[Some("a"), Some("u")]))),
                    message("others", Some(texts(&[Some("a"), Some("b")]))),
                    message("empty", Some(texts(&[]))),
                    message("absent", None),
                    message("absent-member", Some(texts(&[None, Some("a")]))),
                ]))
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
                AdapterReply::ok(Data::map([("adapterType", Data::text("mail")), ("externalId", Data::text(format!("log-{}", self.logs.len()))), ("recordType", Data::text("Log")), ("data", fields)]))
            }
            other => AdapterReply::error("adapter_error", format!("the mail module does not answer {other}")),
        }))
    }
}

/// The run of the walk filtered by `where_`, checked clean first.
fn ran(where_: &str) -> Mail {
    ran_source(movement(where_))
}

fn ran_source(source: String) -> Mail {
    let catalog = Catalog::from_json(CATALOG).unwrap();
    let problems: Vec<Problem> = check(&source, &catalog, LANGUAGE_VERSION).into_iter().filter(|p| p.severity == Severity::Error).collect();
    assert_eq!(problems, vec![], "{source}");
    let event = Event::new("mail", Data::map([("Name", Data::text("ping"))])).of_type("ping").about("Ping", "p1");
    let input = RunInput::new(source.clone(), event, "2026-11-02T12:00:00.000Z").function("m").catalog(catalog);
    let mut mail = Mail::default();
    match block_on(run(&mut Hosts::new().adapters(&mut mail), &input)) {
        Ok(Outcome::Finished(_)) => {}
        other => panic!("{source}\nnot finished: {other:?}"),
    }
    mail
}

#[test]
fn list_includes_in_a_walk_asks_contains_and_keeps_what_the_operator_kept() {
    let asked = json!({ "type": "compare", "op": "contains", "left": { "type": "property", "propertyTypeId": "Labels", "fieldOnly": true }, "right": { "type": "static", "value": "u" } });
    let call = ran("List.includes(x.Labels, \"u\")");
    assert_eq!(call.logs, vec!["holds"]);
    assert_eq!(call.wheres.len(), 1, "{:?}", call.wheres);
    assert_eq!(call.wheres[0]["op"], asked["op"], "{}", call.wheres[0]);
    assert_eq!(call.wheres[0]["left"]["propertyTypeId"], asked["left"]["propertyTypeId"], "{}", call.wheres[0]);
    assert_eq!(call.wheres[0]["right"], asked["right"], "{}", call.wheres[0]);
    // The retired `"u" IN x.Labels` answered by `in`, the value on the
    // left; the one form answers alike for every message here. (The retired
    // `x.Labels CONTAINS "u"` was this form already; neither runs under
    // this release, which refuses them at the check.)
    let texts = |xs: &[Option<&str>]| Js::array(xs.iter().map(|x| x.map_or(Js::Null, |x| Js::String(x.into()))).collect());
    let u = Js::String("u".into());
    for labels in [texts(&[Some("a"), Some("u")]), texts(&[Some("a"), Some("b")]), texts(&[]), Js::Null, Js::Undefined, texts(&[None, Some("a")])] {
        let contains = crate::filter::compare_values(&labels, FilterOperator::Contains, &u).unwrap();
        let held = crate::filter::compare_values(&u, FilterOperator::In, &labels).unwrap();
        assert_eq!(contains, held, "{labels:?}");
    }
    // Negated: every message but the one that holds it.
    let negated = ran("NOT List.includes(x.Labels, \"u\")");
    assert_eq!(negated.logs, vec!["others", "empty", "absent", "absent-member"]);
}

/// A list that is not a field of the walked record (one the movement holds,
/// one it writes) is the engine's to test: the WHERE is not sent, so no
/// module is handed a `contains` whose left side it cannot read, and the
/// engine's own test keeps the records.
#[test]
fn a_list_that_is_no_field_of_the_record_keeps_the_where_from_the_module() {
    for (lists, test) in [("labels = [\"u\"]\n  ", "List.includes(labels, \"u\")"), ("", "List.includes([\"a\", \"u\"], \"u\")")] {
        let source = movement(&format!("{test} AND List.includes(x.Labels, \"u\")")).replace("{\n  s-[x:", &format!("{{\n  {lists}s-[x:"));
        let call = ran_source(source);
        assert_eq!(call.wheres, vec![Json::Null], "{test}");
        assert_eq!(call.logs, vec!["holds"], "{test}");
    }
    // The field on the left is sent as before.
    assert_ne!(ran("List.includes(x.Labels, \"u\")").wheres, vec![Json::Null]);
}
