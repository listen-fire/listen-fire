//! A hop whose WHERE narrows its records to one member of their type (an
//! organisation's `List Entries`, pinned to one list by `listName`) lands
//! records of that member, and every later step off one of them reads the
//! member's own edges: the type the checker typed them by. Here the type
//! the edge lands on, `Organization List Entry`, declares no edges; the
//! Deals list's entries declare `Organization`, one record or none, and
//! `Company`, exactly one. A hop over either off a Deals entry holds one
//! record, not a list, and is held to that count.

use super::test_time::block_on;
use super::*;
use serde_json::json;

const DEALS: &str = "List Entry — Master Deals List";

fn catalog() -> Catalog {
    let schema = json!({
        "positions": {
            "Organization": {
                "properties": { "Name": "text" },
                "edges": { "List Entries": { "target": "Organization List Entry", "writable": true, "linkable": false } }
            },
            "Organization List Entry": { "properties": { "listName": { "kind": "enum", "options": ["Master Deals List", "Portfolio"] } }, "edges": {} },
            DEALS: {
                "properties": { "listName": { "kind": "enum", "options": ["Master Deals List"] }, "Status": "text" },
                "edges": {
                    "Organization": { "target": "Organization", "holds": "oneOrZero" },
                    "Company": { "target": "Organization", "holds": "one" }
                }
            },
            "List Entry — Portfolio": { "properties": { "listName": { "kind": "enum", "options": ["Portfolio"] } }, "edges": {} }
        },
        "collections": {
            "Organizations": { "target": "Organization" },
            "Organization": { "target": "Organization", "readable": false, "listenable": true, "delivery": "connection" }
        },
        "supportsInPlaceUpdate": true,
        "writableRoots": {
            "Organization": { "fields": { "Name": { "kind": "maybeAbsent", "of": "text" }, "Data": { "kind": "maybeAbsent", "of": "json" } }, "resultShape": { "externalId": "text", "Name": "text" } }
        },
        "createShapes": {
            "Organization List Entry": {
                "fields": { "listName": "text" },
                "resultShape": { "externalId": "text" },
                "discriminated": {
                    "discriminant": "listName",
                    "variants": {
                        "Master Deals List": { "fields": { "listName": "text" }, "resultShape": { "externalId": "text" }, "position": DEALS },
                        "Portfolio": { "fields": { "listName": "text" }, "resultShape": { "externalId": "text" }, "position": "List Entry — Portfolio" }
                    }
                }
            }
        }
    });
    let json = json!({
        "adapters": { "affinity": { "constructionArgs": [], "canFire": true, "schemas": { "": schema } } },
        "credentials": {},
        "plugins": {}
    });
    Catalog::from_json(&json.to_string()).unwrap()
}

/// `lines` in the listener's body, then an organisation written with `Data: v`.
fn program(lines: &str) -> String {
    format!("import {{ affinity }} from adapters\ncrm = connect affinity\nfunction m(o: <crm-[:Organization]->>) {{\n{lines}  write crm-[:Organizations]-> {{ Data: v }}\n}}\nlisten to crm-[:Organization]-> fire m\n")
}

const DEAL: &str = "  deal = only(o-[le:`List Entries` WHERE le.`listName` == \"Master Deals List\"]->)\n  if (deal == null) { fail(\"no entry\") }\n";

fn position(record_type: &str, id: &str, data: Data) -> Data {
    Data::map([("recordType", Data::text(record_type)), ("identity", Data::map([("kind", Data::text("stable")), ("recordId", Data::text(id)), ("data", data)]))])
}

/// The organisation `o1` on the Deals list; each edge off its entry answers
/// `companies` organisations (`Veltha`, then `Second`).
struct Affinity {
    companies: usize,
    calls: Vec<(String, Data)>,
}

impl Adapters for Affinity {
    fn resolve(&mut self, request: AdapterRequest) -> HostFuture<AdapterInstance> {
        assert_eq!(request.adapter_type, "affinity");
        ready(Ok(AdapterInstance { id: "affinity".into(), methods: ["createRecord", "updateRecord", "resolveEntity", "getRelated", "getFieldValue", "describe"].map(String::from).to_vec() }))
    }

    fn call(&mut self, call: AdapterCall) -> HostFuture<AdapterReply> {
        self.calls.push((call.method.clone(), call.args.clone()));
        let edge = call.args.get("fieldId").and_then(Data::as_text).unwrap_or_default().to_string();
        ready(Ok(match call.method.as_str() {
            "getRelated" if edge == "List Entries" => AdapterReply::ok(Data::List(vec![Data::map([(
                "position",
                position(DEALS, "deals-1", Data::map([("listName", Data::text("Master Deals List")), ("Status", Data::text("Open"))])),
            )])])),
            "getRelated" => AdapterReply::ok(Data::List(
                ["Veltha", "Second"][..self.companies].iter().map(|name| Data::map([("position", position("Organization", &format!("org-{name}"), Data::map([("Name", Data::text(*name))])))])).collect(),
            )),
            "getFieldValue" => {
                let data = call.args.get("position").and_then(|p| p.get("identity")).and_then(|i| i.get("data")).cloned();
                AdapterReply::ok(data.and_then(|d| d.get(&edge).cloned()).unwrap_or(Data::Null))
            }
            "describe" => AdapterReply::ok(Data::Null),
            "resolveEntity" => AdapterReply::ok(Data::map([("candidates", Data::List(Vec::new()))])),
            "createRecord" | "updateRecord" => {
                let id = call.args.get("externalId").and_then(Data::as_text).unwrap_or("o9").to_string();
                let fields = call.args.get("fields").cloned().unwrap_or(Data::Null);
                AdapterReply::ok(Data::map([("adapterType", Data::text("affinity")), ("externalId", Data::text(id)), ("recordType", Data::text("Organization")), ("data", fields)]))
            }
            other => AdapterReply::error("adapter_error", format!("affinity does not answer {other}")),
        }))
    }
}

/// The run of `lines` where each edge off the entry answers `companies`
/// organisations: the `Data` it wrote last, or its failure; with every call.
fn ran(lines: &str, companies: usize) -> (Result<Json, String>, Vec<(String, Data)>) {
    let source = program(lines);
    let catalog = catalog();
    let problems: Vec<Problem> = check(&source, &catalog, LANGUAGE_VERSION).into_iter().filter(|p| p.severity == Severity::Error).collect();
    assert_eq!(problems, vec![], "{source}");
    let event = Event::new("affinity", Data::map([("Name", Data::text("Veltha"))])).of_type("organization").about("Organization", "o1");
    let input = RunInput::new(source.clone(), event, "2026-12-23T12:00:00.000Z").function("m").catalog(catalog);
    let mut affinity = Affinity { companies, calls: Vec::new() };
    let outcome = block_on(run(&mut Hosts::new().adapters(&mut affinity), &input)).unwrap();
    let written = match outcome {
        Outcome::Finished(_) => {
            let (_, args) = affinity.calls.iter().rev().find(|(method, _)| method == "createRecord").unwrap_or_else(|| panic!("nothing written: {:?}", affinity.calls));
            Ok(args.get("fields").and_then(|f| f.get("Data")).map_or(Json::Null, Data::to_json))
        }
        Outcome::Failed(failure) => Err(failure.message),
        other => panic!("not finished: {other:?}\n{source}"),
    };
    (written, affinity.calls)
}

fn wrote(lines: &str, companies: usize) -> Result<Json, String> {
    ran(lines, companies).0
}

#[test]
fn a_field_read_through_a_hop_off_a_narrowed_entry_is_one_value() {
    let read = format!("{DEAL}  v = deal-[:Organization]->?.Name\n");
    assert_eq!(wrote(&read, 1), Ok(json!("Veltha")));
    assert_eq!(wrote(&read, 0), Ok(Json::Null));
    // The guide's interim spelling for 0.18.0 reads the same.
    assert_eq!(wrote(&format!("{DEAL}  v = only(deal-[:Organization]->)?.Name\n"), 1), Ok(json!("Veltha")));
}

#[test]
fn a_text_test_on_a_field_read_through_the_hop_sees_the_text() {
    let read = format!("{DEAL}  org = deal-[:Organization]->\n  if (org == null) {{ fail(\"no company\") }}\n  v = Text.includes(org.Name, \"Velt\")\n");
    assert_eq!(wrote(&read, 1), Ok(json!(true)));
}

#[test]
fn an_edge_of_the_member_that_holds_exactly_one_is_one_value() {
    let read = format!("{DEAL}  v = deal-[:Company]->.Name\n");
    assert_eq!(wrote(&read, 1), Ok(json!("Veltha")));
}

#[test]
fn the_members_declared_count_is_enforced() {
    let failed = |edge: &str, holds: &str, n: usize| {
        let answered = if n == 0 { "no record".to_string() } else { format!("{n} records") };
        let tail = if n == 0 {
            "The module declares the edge is never empty, so its declaration or its data is wrong."
        } else {
            "The module's declaration or its data is wrong: a walk over this edge cannot be read as many."
        };
        Err(format!("'{DEALS}-[:{edge}]->' answered {answered} for the {DEALS} 'deals-1' in module 'affinity', and the module declares the edge holds {holds}. {tail}"))
    };
    assert_eq!(wrote(&format!("{DEAL}  v = deal-[:Organization]->?.Name\n"), 2), failed("Organization", "one record or none", 2));
    assert_eq!(wrote(&format!("{DEAL}  v = deal-[:Company]->.Name\n"), 2), failed("Company", "exactly one record", 2));
    assert_eq!(wrote(&format!("{DEAL}  v = deal-[:Company]->.Name\n"), 0), failed("Company", "exactly one record", 0));
}

#[test]
fn a_hop_off_the_narrowed_entry_inside_a_where_reads_one_value() {
    let read = "  v = only(o-[le:`List Entries` WHERE le.`listName` == \"Master Deals List\" AND Text.includes(le-[:Company]->.Name, \"Velt\")]->)?.Status\n";
    assert_eq!(wrote(read, 1), Ok(json!("Open")));
}

#[test]
fn a_hop_after_the_narrowing_hop_in_the_same_walk_is_counted_by_the_member() {
    let read = "  v = only(o-[le:`List Entries` WHERE le.`listName` == \"Master Deals List\"]->-[:Company]->)?.Name\n";
    assert_eq!(wrote(read, 1), Ok(json!("Veltha")));
    assert!(wrote(read, 2).is_err_and(|e| e.contains("answered 2 records")), "{:?}", wrote(read, 2));
}

#[test]
fn a_write_to_the_record_the_hop_reached_writes_that_one_record() {
    let read = format!("{DEAL}  org = deal-[:Organization]->\n  if (org == null) {{ fail(\"no company\") }}\n  u = write org {{ Name: \"Renamed\" }}\n  v = u.Name\n");
    let (written, calls) = ran(&read, 1);
    assert_eq!(written, Ok(json!("Renamed")));
    let updates: Vec<_> = calls.iter().filter(|(method, _)| method == "updateRecord").map(|(_, args)| args.get("externalId").cloned()).collect();
    assert_eq!(updates, vec![Some(Data::text("org-Veltha"))]);
}
