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
const PIPELINE: &str = "List Entry — Pipeline";
const ENTRY: &str = "Organization List Entry";

fn catalog() -> Catalog {
    catalog_with(json!({}))
}

/// The schema, as a host extends it with what it `filed` (its narrowings).
fn schema_with(filed: Json) -> Json {
    let mut schema = json!({
        "positions": {
            "Organization": {
                "properties": { "Name": "text" },
                "edges": { "List Entries": { "target": "Organization List Entry", "writable": true, "linkable": false } }
            },
            "Organization List Entry": { "properties": { "listName": { "kind": "enum", "options": ["Master Deals List", "Portfolio", "Pipeline"] } }, "edges": {} },
            DEALS: {
                "properties": { "listName": { "kind": "enum", "options": ["Master Deals List"] }, "Status": "text" },
                "edges": {
                    "Organization": { "target": "Organization", "holds": "oneOrZero" },
                    "Company": { "target": "Organization", "holds": "one" }
                }
            },
            "List Entry — Portfolio": { "properties": { "listName": { "kind": "enum", "options": ["Portfolio"] } }, "edges": {} },
            PIPELINE: {
                "properties": { "listName": { "kind": "enum", "options": ["Pipeline"] }, "Status": "text" },
                "edges": { "Company": { "target": "Organization", "holds": "one" } }
            }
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
                        "Portfolio": { "fields": { "listName": "text" }, "resultShape": { "externalId": "text" }, "position": "List Entry — Portfolio" },
                        "Pipeline": { "fields": { "listName": "text" }, "resultShape": { "externalId": "text" }, "position": PIPELINE }
                    }
                }
            }
        }
    });
    let (Json::Object(schema), Json::Object(filed)) = (&mut schema, filed) else { unreachable!("both are objects") };
    schema.extend(filed);
    Json::Object(schema.clone())
}

fn catalog_with(filed: Json) -> Catalog {
    let schema = schema_with(filed);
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

/// The organisation `o1` on the Deals list, and, with `portfolio`, first on
/// the Portfolio list, whose entries hold no company; each entry is stamped
/// `stamp`. Each edge off the Deals entry answers `companies` organisations
/// (`Veltha`, then `Second`).
struct Affinity {
    companies: usize,
    stamp: &'static str,
    portfolio: bool,
    calls: Vec<(String, Data)>,
}

impl Affinity {
    fn new(companies: usize) -> Affinity {
        Affinity { companies, stamp: DEALS, portfolio: false, calls: Vec::new() }
    }

    fn entries(&self) -> Data {
        let entry = |id: &str, list: &str| Data::map([("position", position(self.stamp, id, Data::map([("listName", Data::text(list)), ("Status", Data::text("Open"))])))]);
        let portfolio = self.portfolio.then(|| entry("portfolio-1", "Portfolio"));
        Data::List(portfolio.into_iter().chain([entry("deals-1", "Master Deals List")]).collect())
    }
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
            "getRelated" if edge == "List Entries" => AdapterReply::ok(self.entries()),
            "getRelated" if call.args.get("position").and_then(|p| p.get("identity")).and_then(|i| i.get("recordId")).and_then(Data::as_text) == Some("portfolio-1") => AdapterReply::ok(Data::List(Vec::new())),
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
    ran_against(lines, Affinity::new(companies), catalog())
}

fn ran_against(lines: &str, mut affinity: Affinity, catalog: Catalog) -> (Result<Json, String>, Vec<(String, Data)>) {
    let source = program(lines);
    let problems: Vec<Problem> = check(&source, &catalog, LANGUAGE_VERSION).into_iter().filter(|p| p.severity == Severity::Error).collect();
    assert_eq!(problems, vec![], "{source}");
    let event = Event::new("affinity", Data::map([("Name", Data::text("Veltha"))])).of_type("organization").about("Organization", "o1");
    let input = RunInput::new(source.clone(), event, "2026-12-23T12:00:00.000Z").function("m").catalog(catalog);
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
    // A text test, since a write of a list of one text writes that text.
    let read = format!("{DEAL}  v = Text.includes(deal-[:Company]->.Name, \"Velt\")\n");
    assert_eq!(wrote(&read, 1), Ok(json!(true)));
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

/// A module that stamps every entry as the general type tells the truth: the
/// Portfolio entry has no company. The pin, tested first, rejects that entry
/// before the step off it, so the count the Deals list declares for
/// `Company` is never its to break.
#[test]
fn an_entry_of_another_list_stamped_as_the_general_type_does_not_fail_the_run() {
    let truthful = Affinity { stamp: ENTRY, portfolio: true, ..Affinity::new(1) };
    let read = "  v = only(o-[le:`List Entries` WHERE le.listName == \"Master Deals List\" AND le-[:Company]->.Name == \"Veltha\"]->)?.Status\n";
    assert_eq!(ran_against(read, truthful, catalog()).0, Ok(json!("Open")));
}

/// The hop of `hop_where` off an organisation: its WHERE as the engine runs it.
fn filter_of(hop_where: &str) -> movement_parser::lowering::expression::Expression {
    let hop = format!("-[le:`List Entries` WHERE {hop_where}]->");
    let Ok(crate::traverse::Probe::Walk(steps)) = crate::traverse::head_probe("o", &hop, &[]) else { panic!("{hop}") };
    let [movement_parser::lowering::expression::TraversalStep::Edge(step)] = steps.as_slice() else { panic!("{hop}") };
    *step.expression_filter.clone().unwrap_or_else(|| panic!("{hop}"))
}

/// What a host files for a hop's WHERE: the position its records are read
/// as and, where it is one member, the member type they carry.
fn filed(hop_where: &str, reads_as: &str, member: Option<&str>) -> Json {
    let key = movement_parser::catalog::helpers::refinement_key(ENTRY, &serde_json::to_value(filter_of(hop_where)).unwrap());
    let mut filed = json!({ "refinements": { key.clone(): reads_as }, "unions": { "Deal or Pipeline": [DEALS, PIPELINE] } });
    if let Some(member) = member {
        filed["selectedMembers"] = json!({ key: member });
    }
    filed
}

/// What a hop's WHERE selects, by the one rule the checker types the hop by
/// and the engine reads and gates its records by.
#[test]
fn what_a_where_selects() {
    use movement_checker::types::pinned_member::{Selected, selected_member};
    let of = |filed: Json, hop_where: &str| {
        let schema: movement_parser::catalog::types::InstanceSchema = serde_json::from_value(schema_with(filed)).unwrap();
        selected_member(&schema, ENTRY, &filter_of(hop_where))
    };
    let deals = Some(Selected { reads_as: DEALS.into(), member: Some(DEALS.into()) });
    // A literal pins its member, on either side of `==`, beside other tests.
    assert_eq!(of(json!({}), "le.listName == \"Master Deals List\""), deals);
    assert_eq!(of(json!({}), "\"Master Deals List\" == le.listName"), deals);
    assert_eq!(of(json!({}), "le.listName == \"Master Deals List\" AND le.Status == \"Open\""), deals);
    // Only `==` pins; an `||` is not split.
    assert_eq!(of(json!({}), "le.listName IN [\"Master Deals List\"]"), None);
    assert_eq!(of(json!({}), "le.listName IN [\"Master Deals List\", \"Pipeline\"]"), None);
    assert_eq!(of(json!({}), "le.listName == \"Master Deals List\" || le.listName == \"Pipeline\""), None);
    // The host's narrowing answers first, a member or a union of members.
    let open = "le.listName IN [\"Master Deals List\"]";
    assert_eq!(of(filed(open, DEALS, Some(DEALS)), open), deals);
    let pinned = "le.listName == \"Master Deals List\"";
    assert_eq!(of(filed(pinned, "Deal or Pipeline", None), pinned), Some(Selected { reads_as: "Deal or Pipeline".into(), member: None }));
    // A narrowing that names nothing the schema describes leaves the literal.
    assert_eq!(of(filed(pinned, "Nowhere", Some("Nowhere")), pinned), deals);
    // With no WHERE, the hop lands on the edge's own target.
    let schema: movement_parser::catalog::types::InstanceSchema = serde_json::from_value(schema_with(json!({}))).unwrap();
    let Ok(crate::traverse::Probe::Walk(steps)) = crate::traverse::head_probe("o", "-[le:`List Entries`]->", &[]) else { panic!() };
    let [movement_parser::lowering::expression::TraversalStep::Edge(step)] = steps.as_slice() else { panic!() };
    assert_eq!(crate::edge_count::landing_of(Some(&schema), Some("Organization"), step).as_deref(), Some(ENTRY));
}

/// A host's narrowing to one member, of a WHERE no literal pins: the hop's
/// records are that member's, and a step off one is held to its count.
#[test]
fn a_host_narrowing_to_one_member_is_read_as_that_member() {
    let open = "le.listName IN [\"Master Deals List\"]";
    let read = format!("  deal = only(o-[le:`List Entries` WHERE {open}]->)\n  if (deal == null) {{ fail(\"no entry\") }}\n  v = deal-[:Company]->.Name\n");
    let filed = || catalog_with(filed(open, DEALS, Some(DEALS)));
    assert_eq!(ran_against(&read, Affinity::new(1), filed()).0, Ok(json!("Veltha")));
    assert!(ran_against(&read, Affinity::new(2), filed()).0.is_err_and(|e| e.contains("answered 2 records")));
}

/// A host's narrowing to a union of members answers before the literal: the
/// checker types a step off a union as many records, and so does the run.
#[test]
fn a_host_narrowing_to_a_union_is_read_as_the_union() {
    let pinned = "le.listName == \"Master Deals List\"";
    let read = format!("  deal = only(o-[le:`List Entries` WHERE {pinned}]->)\n  if (deal == null) {{ fail(\"no entry\") }}\n  v = List.includes(deal-[:Company]->.Name, \"Second\")\n");
    let filed = || catalog_with(filed(pinned, "Deal or Pipeline", None));
    assert_eq!(ran_against(&read, Affinity::new(2), filed()).0, Ok(json!(true)));
    assert_eq!(ran_against(&read, Affinity::new(1), filed()).0, Ok(json!(false)));
}
