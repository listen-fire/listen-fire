//! A hop's LIMIT goes to the module only with its whole WHERE: a module
//! that honours `limit` answers its first N records, and a WHERE the engine
//! keeps to itself would then be applied to those N alone, missing every
//! match past them. Ten records, A from 1 to 10, the WHERE matching 6 to 10;
//! the module here honours whatever it is sent: the WHERE, the order, the
//! limit. Where the catalog declares what the source filters by, the module
//! applies only the tests it declares, and the LIMIT goes only when that is
//! every test of the WHERE.

use serde_json::json;

use super::test_time::block_on;
use super::*;

/// `CAPABILITY` and `ITEM_CAPABILITIES` are spliced in (`catalog`); with
/// both empty the source declares nothing, so it is sent no LIMIT with a
/// WHERE.
const CATALOG: &str = r#"{
  "adapters": { "store": { "constructionArgs": [], "canFire": true, "schemas": { "": {
    "positions": {
      "Ping": { "properties": { "Name": "text" }, "edges": { "Items": { "target": "Item", "sequenced": "chronological" } } },
      "Item": { "properties": { "Id": "text", "A": "number", "B": "text" }, "edges": {} ITEM_CAPABILITIES },
      "Log": { "properties": { "Text": "text" }, "edges": {} }
    },
    "collections": {
      "Items": { "target": "Item" CAPABILITY },
      "Logs": { "target": "Log" },
      "Ping": { "target": "Ping", "readable": false, "listenable": true, "delivery": "connection" }
    },
    "supportsInPlaceUpdate": true,
    "writableRoots": { "Log": { "fields": { "Text": "text" }, "resultShape": { "externalId": "text", "Text": "text" } } }
  } } } },
  "credentials": {},
  "plugins": {}
}"#;

fn catalog(capability: &str, item_capabilities: &str) -> Catalog {
    Catalog::from_json(&CATALOG.replace("ITEM_CAPABILITIES", item_capabilities).replace("CAPABILITY", capability)).unwrap()
}

/// B is "y" for records 6 to 10.
fn b_of(n: u32) -> &'static str {
    if n >= 6 { "y" } else { "n" }
}

fn item(n: u32) -> Data {
    let id = format!("r{n}");
    Data::map([(
        "position",
        Data::map([
            ("recordType", Data::text("Item")),
            ("identity", Data::map([("kind", Data::text("stable")), ("recordId", Data::text(id.clone())), ("data", Data::map([("Id", Data::text(id)), ("A", Data::Number(f64::from(n))), ("B", Data::text(b_of(n)))]))])),
        ]),
    )])
}

/// What the walk's one fetch was sent, and the records the run wrote out,
/// in the order the walk answered them. `applies`: the (field, operator)
/// tests the module applies of a WHERE, ignoring the rest; None, every one.
#[derive(Default)]
struct Store {
    applies: Option<&'static [(&'static str, &'static str)]>,
    /// The type the module stamps on the `Boxes` it answers (`Box` unless
    /// set).
    box_stamp: Option<&'static str>,
    sent: Vec<Json>,
    logs: Vec<String>,
}

/// Whether record `n` passes the tests of `where_` this module applies, as
/// a module does: the top level `AND` conjuncts that compare `A` with a
/// number (or a list of them, by `in`) or `B` with a text by an operator it
/// applies, and an `OR` of `==` tests of one field. It ignores any other
/// shape (a `NOT`, an `OR` across fields, arithmetic, a value it is sent as
/// an expression): those let every record through.
fn holds(where_: &Json, n: u32, applies: Option<&[(&str, &str)]>) -> bool {
    let tests = |field: &str, op: &str| match applies {
        Some(tests) => tests.contains(&(field, op)),
        None => true,
    };
    let test = |compare: &Json| -> Option<bool> {
        let (field, op) = (compare["left"]["propertyTypeId"].as_str()?, compare["op"].as_str()?);
        if compare["type"] != "compare" || !tests(field, op) {
            return None;
        }
        let right = &compare["right"];
        if op == "in" {
            let values: Option<Vec<f64>> = right["elements"].as_array()?.iter().map(|e| (e["type"] == "static").then(|| e["value"].as_f64()).flatten()).collect();
            return Some(values?.contains(&f64::from(n)));
        }
        if right["type"] != "static" || right["value"].is_null() {
            return None;
        }
        let value = &right["value"];
        Some(match (field, op) {
            ("A", "gte") => f64::from(n) >= value.as_f64().unwrap(),
            ("A", "eq") => f64::from(n) == value.as_f64().unwrap(),
            ("B", "eq") => b_of(n) == value.as_str().unwrap(),
            other => panic!("a test this module cannot read: {other:?}"),
        })
    };
    match where_["type"].as_str() {
        Some("logical") if where_["op"] == "and" => where_["operands"].as_array().unwrap().iter().all(|o| holds(o, n, applies)),
        Some("logical") => {
            let branches: Vec<&Json> = where_["operands"].as_array().unwrap().iter().collect();
            let field = branches[0]["left"]["propertyTypeId"].as_str();
            let one_field_by_eq = field.is_some() && branches.iter().all(|b| b["type"] == "compare" && b["op"] == "eq" && b["left"]["propertyTypeId"].as_str() == field);
            if !one_field_by_eq {
                return true;
            }
            branches.iter().map(|b| test(b)).collect::<Option<Vec<bool>>>().is_none_or(|each| each.contains(&true))
        }
        _ => test(where_).unwrap_or(true),
    }
}

impl Adapters for Store {
    fn resolve(&mut self, request: AdapterRequest) -> HostFuture<AdapterInstance> {
        assert_eq!(request.adapter_type, "store");
        ready(Ok(AdapterInstance { id: "store".into(), methods: ["createRecord", "resolveEntity", "getFieldValue", "getRelated", "describe"].map(String::from).to_vec() }))
    }

    fn call(&mut self, call: AdapterCall) -> HostFuture<AdapterReply> {
        ready(Ok(match call.method.as_str() {
            "getRelated" if call.args.get("fieldId").and_then(Data::as_text) == Some("Boxes") => {
                let stamp = self.box_stamp.unwrap_or("Box");
                let position = Data::map([("recordType", Data::text(stamp)), ("identity", Data::map([("kind", Data::text("stable")), ("recordId", Data::text("b1"))]))]);
                AdapterReply::ok(Data::List(vec![Data::map([("position", position)])]))
            }
            "getRelated" => {
                let member = |key: &str| call.args.get(key).map(|w| w.to_json()).unwrap_or(Json::Null);
                let (where_, order_by, limit) = (member("where"), member("orderBy"), member("limit"));
                self.sent.push(json!({ "where": where_, "orderBy": order_by, "limit": limit }));
                // Arrival order, unsorted: 10 down to 1.
                let mut answered: Vec<u32> = (1..=10).rev().filter(|&n| where_.is_null() || holds(&where_, n, self.applies)).collect();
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
    ran_over(root, brackets, catalog("", ""), Store::default())
}

fn ran_over(root: &str, brackets: &str, catalog: Catalog, store: Store) -> Store {
    ran_after("", root, brackets, catalog, store)
}

/// `ran_over`, the function's body opening with `prelude`.
fn ran_after(prelude: &str, root: &str, brackets: &str, catalog: Catalog, mut store: Store) -> Store {
    let source = format!(
        "import {{ store }} from adapters\ns = connect store\nfunction m(p: <s-[:Ping]->>) {{\n{prelude}  {root}-[x:Items {brackets}]-> {{\n    write s-[:Logs]-> {{ Text: x.Id }}\n  }}\n}}\nlisten to s-[:Ping]-> fire m\n"
    );
    let problems: Vec<Problem> = check(&source, &catalog, LANGUAGE_VERSION).into_iter().filter(|p| p.severity == Severity::Error).collect();
    assert_eq!(problems, vec![], "{source}");
    let event = Event::new("store", Data::map([("Name", Data::text("ping"))])).of_type("ping").about("Ping", "p1");
    let input = RunInput::new(source.clone(), event, "2026-11-02T12:00:00.000Z").function("m").catalog(catalog);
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

/// The WHERE sent whole to a source that declares it: the module filters,
/// sorts and limits.
#[test]
fn a_where_sent_whole_sends_the_limit_with_it() {
    let (catalog, store) = declaring("native", false);
    let store = ran_over("s", "WHERE x.A >= 6 ORDER BY x.A LIMIT 3", catalog, store);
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
/// matches in the order the module answered. With the WHERE sent to a
/// source that declares nothing it filters by, the limit is withheld too.
#[test]
fn a_withheld_where_with_no_order_sends_neither() {
    let sent = ran_from("p", "WHERE x.A >= 6 LIMIT 3");
    assert_eq!((&sent.sent[0]["orderBy"], &sent.sent[0]["limit"]), (&Json::Null, &Json::Null));
    assert_eq!(sent.logs, vec!["r10", "r9", "r8"]);
    let store = ran_from("p", "WHERE Number.round(x.A) >= 6 LIMIT 3");
    assert_eq!(store.sent, vec![json!({ "where": null, "orderBy": null, "limit": null })]);
    assert_eq!(store.logs, vec!["r10", "r9", "r8"]);
}

/// The tests the declaring module applies: `A >=`, and `B ==` where `b_eq`.
fn declaring(filter: &str, b_eq: bool) -> (Catalog, Store) {
    let b = if b_eq { r#", "B": { "filterOperators": ["eq"] }"# } else { "" };
    let catalog = catalog(
        &format!(r#", "capability": {{ "filter": "{filter}", "order": "{filter}", "supportsLimit": true }}"#),
        &format!(r#", "propertyCapabilities": {{ "A": {{ "filterOperators": ["gte"], "orderable": true }}{b} }}"#),
    );
    let applies: &'static [(&str, &str)] = match (filter, b_eq) {
        ("native", true) => &[("A", "gte"), ("B", "eq")],
        ("native", false) => &[("A", "gte")],
        _ => &[],
    };
    (catalog, Store { applies: Some(applies), ..Store::default() })
}

const DECLARED_AND_NOT: &str = r#"WHERE x.A >= 2 AND x.B == "y" ORDER BY x.A LIMIT 3"#;

/// The WHERE sent whole to a module that applies only `A >= 2` of it: the
/// module is sent the WHERE and the order and no limit, so the engine's
/// `B == "y"` (records 6 to 10) sees every record the module let through.
/// With the limit, the module's first three by `A >= 2` (2, 3, 4) would
/// hold no match.
#[test]
fn a_where_the_source_applies_only_part_of_keeps_the_limit_from_the_module() {
    let (catalog, store) = declaring("native", false);
    let store = ran_over("s", DECLARED_AND_NOT, catalog, store);
    let sent = &store.sent[0];
    assert_eq!(sent["where"]["type"], "logical", "{sent}");
    assert_eq!((&sent["orderBy"], &sent["limit"]), (&order_a(), &Json::Null));
    assert_eq!(store.logs, vec!["r6", "r7", "r8"]);
}

/// Every test of the WHERE one the source declares: the limit goes.
#[test]
fn a_where_the_source_applies_whole_sends_the_limit() {
    let (catalog, store) = declaring("native", true);
    let store = ran_over("s", DECLARED_AND_NOT, catalog, store);
    let sent = &store.sent[0];
    assert_eq!(sent["where"]["type"], "logical", "{sent}");
    assert_eq!((&sent["orderBy"], &sent["limit"]), (&order_a(), &json!(3.0)));
    assert_eq!(store.logs, vec!["r6", "r7", "r8"]);
}

/// A source that runs the WHERE in the app (it applies none of it): no
/// limit is sent.
#[test]
fn a_source_that_runs_the_where_in_the_app_is_sent_no_limit() {
    let (catalog, store) = declaring("bounded", true);
    let store = ran_over("s", DECLARED_AND_NOT, catalog, store);
    let sent = &store.sent[0];
    assert_eq!(sent["where"]["type"], "logical", "{sent}");
    assert_eq!((&sent["orderBy"], &sent["limit"]), (&order_a(), &Json::Null));
    assert_eq!(store.logs, vec!["r6", "r7", "r8"]);
}

/// A source that declares nothing of what it filters by (no capability on
/// the edge), or filters natively over a landing that declares no field it
/// filters by, is not known to apply the whole WHERE: the module here
/// applies only `A >= 2` and honours the limit, so a limit sent with the
/// WHERE would answer records 2 to 4 and the engine's `B == "y"` none of
/// them. The engine keeps the limit and cuts after its own test.
#[test]
fn a_source_that_declares_no_filter_ability_is_sent_no_limit_with_a_where() {
    let native = r#", "capability": { "filter": "native", "order": "native", "supportsLimit": true }"#;
    for edge in ["", native] {
        let store = ran_over("s", DECLARED_AND_NOT, catalog(edge, ""), Store { applies: Some(&[("A", "gte")]), ..Store::default() });
        let sent = &store.sent[0];
        assert_eq!(sent["where"]["type"], "logical", "{edge}: {sent}");
        assert_eq!((&sent["orderBy"], &sent["limit"]), (&order_a(), &Json::Null), "{edge}");
        assert_eq!(store.logs, vec!["r6", "r7", "r8"], "{edge}");
    }
}

/// The gate's reading and the engine's, side by side over one table: the
/// LIMIT goes to the module exactly where the checker says the source
/// applies the whole WHERE (no `MOV_HOP_FILTER_RESIDUAL`, no
/// `MOV_HOP_FILTER_ENGINE`), the one function both read
/// (movement-checker walks.rs `source_applies_where`). An edge that declares
/// nothing is warned as a `bounded` one is: the engine tests every record.
#[test]
fn the_limit_goes_where_the_gate_finds_the_whole_where_applied() {
    let native = r#", "capability": { "filter": "native", "order": "native", "supportsLimit": true }"#;
    let a_only = r#", "propertyCapabilities": { "A": { "filterOperators": ["gte"], "orderable": true } }"#;
    let a_and_b = r#", "propertyCapabilities": { "A": { "filterOperators": ["gte"], "orderable": true }, "B": { "filterOperators": ["eq"] } }"#;
    let bounded = r#", "capability": { "filter": "bounded", "order": "bounded", "supportsLimit": true }"#;
    let a: &'static [(&str, &str)] = &[("A", "gte")];
    let none: &'static [(&str, &str)] = &[];
    // (what the edge declares, what its landing declares, what the module applies, the gate's finding, the limit sent)
    let table: [(&str, &str, Option<&'static [(&str, &str)]>, Option<&str>, Json); 5] = [
        ("", "", None, Some("MOV_HOP_FILTER_ENGINE"), Json::Null),
        (native, "", None, None, Json::Null),
        (native, a_and_b, None, None, json!(3.0)),
        (native, a_only, Some(a), Some("MOV_HOP_FILTER_RESIDUAL"), Json::Null),
        (bounded, a_and_b, Some(none), Some("MOV_HOP_FILTER_ENGINE"), Json::Null),
    ];
    let source = format!(
        "import {{ store }} from adapters\ns = connect store\nfunction m(p: <s-[:Ping]->>) {{\n  s-[x:Items {DECLARED_AND_NOT}]-> {{\n    write s-[:Logs]-> {{ Text: x.Id }}\n  }}\n}}\nlisten to s-[:Ping]-> fire m\n"
    );
    for (edge, landing, applies, finding, limit) in table {
        let found: Vec<String> = check(&source, &catalog(edge, landing), LANGUAGE_VERSION).into_iter().map(|p| p.code).filter(|c| c.starts_with("MOV_HOP_FILTER_")).collect();
        assert_eq!(found, finding.into_iter().map(String::from).collect::<Vec<_>>(), "{edge} {landing}");
        let store = ran_over("s", DECLARED_AND_NOT, catalog(edge, landing), Store { applies, ..Store::default() });
        assert_eq!(store.sent[0]["limit"], limit, "{edge} {landing}");
        assert_eq!(store.logs, vec!["r6", "r7", "r8"], "{edge} {landing}");
    }
}

/// A native source that applies `A` by `==`, `>=` and `IN`, and `B` by `==`.
fn declaring_a_and_b() -> (Catalog, Store) {
    let catalog = catalog(
        r#", "capability": { "filter": "native", "order": "native", "supportsLimit": true }"#,
        r#", "propertyCapabilities": { "A": { "filterOperators": ["eq", "gte", "in"], "orderable": true }, "B": { "filterOperators": ["eq"] } }"#,
    );
    (catalog, Store { applies: Some(&[("A", "eq"), ("A", "gte"), ("A", "in"), ("B", "eq")]), ..Store::default() })
}

/// What a module is sent for `where_` over ten records ordered by `A`, with
/// a limit of three: the WHERE and the order go, and the limit only where
/// the source applies the whole WHERE. Returns the limit sent and the
/// records the walk answered.
fn limited(where_: &str) -> (Json, Vec<String>, Json) {
    limited_after("", where_)
}

/// `limited`, the function's body opening with `prelude`.
fn limited_after(prelude: &str, where_: &str) -> (Json, Vec<String>, Json) {
    let (catalog, store) = declaring_a_and_b();
    let store = ran_after(prelude, "s", &format!("WHERE {where_} ORDER BY x.A LIMIT 3"), catalog, store);
    assert_eq!(store.sent.len(), 1);
    (store.sent[0]["limit"].clone(), store.logs, store.sent[0]["where"].clone())
}

/// A WHERE the source applies only part of (a `NOT`, an `OR` across two
/// fields, arithmetic on the field) is sent whole with the order and no
/// limit: the module's first three by `A` would hold fewer than three that
/// pass the engine's own test, so the engine takes the first three of all.
#[test]
fn a_where_a_module_ignores_is_sent_without_the_limit() {
    for (where_, answered) in [
        ("NOT (x.A == 1)", vec!["r2", "r3", "r4"]),
        (r#"x.A == 1 OR x.B == "y""#, vec!["r1", "r6", "r7"]),
        ("x.A + 1 > 3", vec!["r3", "r4", "r5"]),
    ] {
        let (limit, logs, sent) = limited(where_);
        assert_eq!((limit, logs), (Json::Null, answered.into_iter().map(String::from).collect()), "{where_}");
        assert!(!sent.is_null(), "{where_}");
    }
}

/// Any `OR`, even of `==` on one field the source applies, is sent without
/// the limit: a module may drop an OR it does not read. One of several
/// values is `IN`, which goes with the limit where the field declares `in`.
#[test]
fn an_or_is_sent_without_the_limit_and_in_with_it() {
    let (limit, logs, sent) = limited("x.A == 1 OR x.A == 2");
    assert_eq!((limit, logs), (Json::Null, vec!["r1".to_string(), "r2".to_string()]));
    assert_eq!(sent["type"], "logical");
    let (limit, logs, _) = limited("x.A IN [1, 2]");
    assert_eq!((limit, logs), (json!(3.0), vec!["r1".to_string(), "r2".to_string()]));
}

/// The limit goes only where every value the WHERE compares with reaches the
/// module written out, once the engine has put in what the scope holds: a
/// name holding a text or a list of numbers is; a template, a `?:` and
/// arithmetic reach the module as expressions it ignores, and a null is a
/// presence question. Each answers the first three of records 6 to 10.
#[test]
fn the_limit_goes_only_with_values_the_module_is_sent_written_out() {
    let prelude = "  v = \"y\"\n  flag = true\n  k = 5\n  vs = [6, 7, 8, 9]\n";
    let first_three: Vec<String> = ["r6", "r7", "r8"].map(String::from).to_vec();
    for (where_, limit) in [
        ("x.B == v", json!(3.0)),
        ("x.A IN vs", json!(3.0)),
        ("x.A IN [6, 7, 8, 9]", json!(3.0)),
        (r#"x.B == "${v}""#, Json::Null),
        (r#"x.B == (flag ? v : "none")"#, Json::Null),
        (r#"x.A >= 2 AND x.B == "${v}""#, Json::Null),
        ("x.A >= k + 1", Json::Null),
    ] {
        let (sent_limit, logs, sent) = limited_after(prelude, where_);
        assert_eq!((sent_limit, logs), (limit, first_three.clone()), "{where_}");
        assert!(!sent.is_null(), "{where_}");
    }
    let (limit, logs, sent) = limited_after(prelude, "x.B == NULL");
    assert_eq!((limit, logs), (Json::Null, Vec::<String>::new()));
    assert!(!sent.is_null());
}

/// A walk reads a record as the type its edge lands on, whatever the module
/// stamps on it: the capability of the next hop's edge is the one that type
/// declares. A `Box` (its `Items` filtered natively, `A` by `>=` only) that
/// the module stamps `Other` (no `Items` edge at all) is still a `Box`, so a
/// WHERE that also tests `B` keeps the limit from the module.
#[test]
fn the_capability_is_the_one_on_the_type_the_walk_reads_the_record_as() {
    let catalog = Catalog::from_json(&CATALOG.replace("ITEM_CAPABILITIES", r#", "propertyCapabilities": { "A": { "filterOperators": ["gte"], "orderable": true } }"#).replace("CAPABILITY", "").replace(
        r#""Log": { "properties": { "Text": "text" }, "edges": {} }"#,
        r#""Log": { "properties": { "Text": "text" }, "edges": {} },
      "Box": { "properties": {}, "edges": { "Items": { "target": "Item", "capability": { "filter": "native", "order": "native", "supportsLimit": true } } } },
      "Other": { "properties": {}, "edges": {} }"#,
    ).replace(r#""Logs": { "target": "Log" },"#, r#""Logs": { "target": "Log" }, "Boxes": { "target": "Box" },"#))
    .unwrap();
    for stamp in ["Box", "Other"] {
        let store = Store { applies: Some(&[("A", "gte")]), box_stamp: Some(stamp), ..Store::default() };
        let store = ran_over("s-[b:Boxes]->", DECLARED_AND_NOT, catalog.clone(), store);
        let sent = &store.sent[0];
        assert_eq!(sent["where"]["type"], "logical", "{stamp}: {sent}");
        assert_eq!((&sent["orderBy"], &sent["limit"]), (&order_a(), &Json::Null), "{stamp}");
        assert_eq!(store.logs, vec!["r6", "r7", "r8"], "{stamp}");
    }
}
