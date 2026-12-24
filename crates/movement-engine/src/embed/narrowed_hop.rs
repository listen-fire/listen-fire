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
const GRAFTED: &str = "Organization List Entry \"Master Deals List\"";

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
            // The Deals member as the tool grafts it: the member's own fields
            // and edges, with the general type's own fields read as the
            // general type types them.
            GRAFTED: {
                "properties": { "listName": { "kind": "enum", "options": ["Master Deals List", "Portfolio", "Pipeline"] }, "Status": "text", "Id": "text" },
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
    catalog_of(schema_with(filed))
}

fn catalog_of(schema: Json) -> Catalog {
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
    /// More entries, answered before the Deals entry: none holds a company.
    others: Vec<Data>,
    calls: Vec<(String, Data)>,
}

impl Affinity {
    fn new(companies: usize) -> Affinity {
        Affinity { companies, stamp: DEALS, portfolio: false, others: Vec::new(), calls: Vec::new() }
    }

    fn entries(&self) -> Data {
        let entry = |id: &str, list: &str| other_entry(id, self.stamp, Data::map([("listName", Data::text(list)), ("Status", Data::text("Open")), ("Id", Data::text(id))]));
        let portfolio = self.portfolio.then(|| entry("portfolio-1", "Portfolio"));
        Data::List(portfolio.into_iter().chain(self.others.iter().cloned()).chain([entry("deals-1", "Master Deals List")]).collect())
    }
}

/// An entry the module answers, stamped `stamp`, with `data`.
fn other_entry(id: &str, stamp: &str, data: Data) -> Data {
    Data::map([("position", position(stamp, id, data))])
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
            "getRelated" if call.args.get("position").and_then(|p| p.get("identity")).and_then(|i| i.get("recordId")).and_then(Data::as_text).is_some_and(|id| id.starts_with("portfolio")) => AdapterReply::ok(Data::List(Vec::new())),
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

/// The checker types the hop's alias as the member for the whole WHERE, in
/// any order, so the engine tests the pin first wherever it is written: the
/// Portfolio entry is dropped before the step off it, and the run asks the
/// module exactly what it asks with the pin written first.
#[test]
fn the_pin_written_last_is_tested_first() {
    let truthful = || Affinity { stamp: ENTRY, portfolio: true, ..Affinity::new(1) };
    let first = "  v = only(o-[le:`List Entries` WHERE le.listName == \"Master Deals List\" AND le-[:Company]->.Name == \"Veltha\"]->)?.Status\n";
    let last = "  v = only(o-[le:`List Entries` WHERE le-[:Company]->.Name == \"Veltha\" AND le.listName == \"Master Deals List\"]->)?.Status\n";
    let (pin_first, first_calls) = ran_against(first, truthful(), catalog());
    let (pin_last, last_calls) = ran_against(last, truthful(), catalog());
    assert_eq!(pin_last, Ok(json!("Open")));
    assert_eq!(pin_last, pin_first);
    assert_eq!(last_calls, first_calls);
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

/// What the tool files for a hop's WHERE its members' labels decide: the
/// Deals member as it grafts it, naming the `parts` of the WHERE's top level
/// AND that decided it.
fn filed_by(hop_where: &str, parts: &[usize]) -> Json {
    let mut filed = filed(hop_where, GRAFTED, Some(DEALS));
    let key = movement_parser::catalog::helpers::refinement_key(ENTRY, &serde_json::to_value(filter_of(hop_where)).unwrap());
    filed["selectedBy"] = json!({ key: parts });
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

/// The hop off an organisation with `rest`, then the pin, joined by AND.
fn pin_last(rest: &str) -> String {
    format!("  v = only(o-[le:`List Entries` WHERE {rest} AND le.listName == \"Master Deals List\"]->)?.Status\n")
}

fn pin_first(rest: &str) -> String {
    format!("  v = only(o-[le:`List Entries` WHERE le.listName == \"Master Deals List\" AND {rest}]->)?.Status\n")
}

const COMPANY_IS_VELTHA: &str = "le-[:Company]->.Name == \"Veltha\"";

/// What the run asked of the record `id`, in order: each call's method and field.
fn asked(calls: &[(String, Data)], id: &str) -> Vec<String> {
    let of = |args: &Data| args.get("position").and_then(|p| p.get("identity")).and_then(|i| i.get("recordId")).and_then(Data::as_text).map(str::to_string);
    calls
        .iter()
        .filter(|(_, args)| of(args).as_deref() == Some(id))
        .map(|(method, args)| format!("{method} {}", args.get("fieldId").and_then(Data::as_text).unwrap_or_default()))
        .collect()
}

/// An entry stamped as the member is tested by the WHERE as written: the
/// pin is read where it stands, after the step, once.
#[test]
fn an_entry_stamped_as_the_member_is_tested_as_written() {
    let (written, calls) = ran_against(&pin_last(COMPANY_IS_VELTHA), Affinity::new(1), catalog());
    assert_eq!(written, Ok(json!("Open")));
    assert_eq!(asked(&calls, "deals-1")[..2], ["getRelated Company", "getFieldValue listName"]);
}

/// An entry stamped as another member is dropped before its WHERE reads it.
#[test]
fn an_entry_stamped_as_another_member_is_dropped_unread() {
    let portfolio = other_entry("portfolio-1", "List Entry — Portfolio", Data::map([("listName", Data::text("Portfolio"))]));
    let (written, calls) = ran_against(&pin_last(COMPANY_IS_VELTHA), Affinity { others: vec![portfolio], ..Affinity::new(1) }, catalog());
    assert_eq!(written, Ok(json!("Open")));
    assert_eq!(asked(&calls, "portfolio-1"), Vec::<String>::new());
}

/// An entry with no stamp the schema knows is kept by the pin alone: one
/// whose list is the pinned one is read as the member, and held to the
/// member's count; one of another list, or with no list, null or absent, is
/// dropped after the one read of its list, never an error.
#[test]
fn an_entry_with_no_stamp_is_kept_by_the_pin() {
    let unstamped = |companies| Affinity { stamp: "entry", ..Affinity::new(companies) };
    assert_eq!(ran_against(&pin_last(COMPANY_IS_VELTHA), unstamped(1), catalog()).0, Ok(json!("Open")));
    let two = ran_against(&pin_last(COMPANY_IS_VELTHA), unstamped(2), catalog()).0;
    assert!(two.as_ref().is_err_and(|e| e.contains("answered 2 records") && e.contains("exactly one record")), "{two:?}");
    let others = vec![
        other_entry("portfolio-1", "entry", Data::map([("listName", Data::text("Portfolio"))])),
        other_entry("portfolio-2", ENTRY, Data::map([("listName", Data::Null)])),
        other_entry("portfolio-3", "entry", Data::map([("Status", Data::text("Open"))])),
    ];
    let (written, calls) = ran_against(&pin_last(COMPANY_IS_VELTHA), Affinity { others, ..Affinity::new(1) }, catalog());
    assert_eq!(written, Ok(json!("Open")));
    for id in ["portfolio-1", "portfolio-2", "portfolio-3"] {
        assert_eq!(asked(&calls, id), ["getFieldValue listName"], "{id}");
    }
}

/// A host's narrowing to a union names no member, so no gate: every entry
/// reaches the WHERE as written, read as the union, and a step off one holds
/// any number of records, as the checker types it.
#[test]
fn a_host_narrowing_to_a_union_with_the_pin_last_does_not_fail_the_run() {
    let hop_where = "List.includes(le-[:Company]->.Name, \"Veltha\") AND le.listName == \"Master Deals List\"";
    let read = format!("  v = only(o-[le:`List Entries` WHERE {hop_where}]->)?.Status\n");
    let truthful = Affinity { stamp: ENTRY, portfolio: true, ..Affinity::new(1) };
    assert_eq!(ran_against(&read, truthful, catalog_with(filed(hop_where, "Deal or Pipeline", None))).0, Ok(json!("Open")));
}

/// The tests that select a member are the literal ones at the top level of
/// the WHERE's AND, wherever written, whether or not the host's narrowing
/// also selects; none inside OR or NOT.
#[test]
fn the_tests_that_select_a_member() {
    use movement_checker::types::pinned_member::selected_by;
    let schema = |filed: Json| -> movement_parser::catalog::types::InstanceSchema { serde_json::from_value(schema_with(filed)).unwrap() };
    let tests = |filed: Json, hop_where: &str| {
        let filter = filter_of(hop_where);
        selected_by(&schema(filed), ENTRY, &filter).map(|(selected, tests)| (selected.member, tests.into_iter().cloned().collect::<Vec<_>>()))
    };
    let pin = filter_of("le.listName == \"Master Deals List\"");
    let deals = Some(DEALS.to_string());
    assert_eq!(tests(json!({}), &format!("{COMPANY_IS_VELTHA} AND le.listName == \"Master Deals List\"")), Some((deals.clone(), vec![pin.clone()])));
    assert_eq!(tests(json!({}), &format!("le.listName == \"Master Deals List\" AND {COMPANY_IS_VELTHA}")), Some((deals.clone(), vec![pin.clone()])));
    assert_eq!(tests(json!({}), "le.listName == \"Master Deals List\" AND le.Status == \"Open\" AND le.listName == \"Master Deals List\""), Some((deals.clone(), vec![pin.clone(), pin])));
    // A text on the left selects as it does on the right.
    assert_eq!(tests(json!({}), &format!("{COMPANY_IS_VELTHA} AND \"Master Deals List\" == le.listName")), Some((deals.clone(), vec![filter_of("\"Master Deals List\" == le.listName")])));
    assert_eq!(tests(json!({}), "le.listName == \"Master Deals List\" || le.listName == \"Pipeline\""), None);
    assert_eq!(tests(json!({}), "NOT (le.listName != \"Master Deals List\")"), None);
    assert_eq!(tests(json!({}), "le.Status == \"Open\" AND NOT (le.listName == \"Portfolio\")"), None);
    let open = "le.listName IN [\"Master Deals List\"]";
    assert_eq!(tests(filed(open, DEALS, Some(DEALS)), open), Some((deals.clone(), Vec::new())));
    let pinned_last = format!("{COMPANY_IS_VELTHA} AND le.listName == \"Master Deals List\"");
    assert_eq!(tests(filed(&pinned_last, DEALS, Some(DEALS)), &pinned_last), Some((deals.clone(), vec![filter_of("le.listName == \"Master Deals List\"")])));
    // The parts a host's narrowing names, by their place in the top level AND.
    let open_last = format!("{COMPANY_IS_VELTHA} AND {open}");
    assert_eq!(tests(filed_by(&open_last, &[1]), &open_last), Some((deals.clone(), vec![filter_of(open)])));
    assert_eq!(tests(filed_by(&open_last, &[1, 7]), &open_last), Some((deals, vec![filter_of(open)])));
}

/// The pin written twice, once after the step: moving the pins first asks
/// the module no more than the WHERE as written does. An entry the pin drops
/// is asked its list once; the Deals entry is asked the same calls as the
/// WHERE as written asks of an entry stamped as the member, in another order.
#[test]
fn moving_the_pin_first_adds_no_call() {
    let hop_where = format!("le.listName == \"Master Deals List\" AND {COMPANY_IS_VELTHA} AND le.listName == \"Master Deals List\"");
    let read = format!("  v = only(o-[le:`List Entries` WHERE {hop_where}]->)?.Status\n");
    let (moved, moved_calls) = ran_against(&read, Affinity { stamp: ENTRY, portfolio: true, ..Affinity::new(1) }, catalog());
    let (as_written, written_calls) = ran_against(&read, Affinity { portfolio: true, ..Affinity::new(1) }, catalog());
    assert_eq!(moved, Ok(json!("Open")));
    assert_eq!(moved, as_written);
    assert_eq!(asked(&moved_calls, "portfolio-1"), ["getFieldValue listName"]);
    let sorted = |mut calls: Vec<String>| {
        calls.sort();
        calls
    };
    assert_eq!(asked(&written_calls, "deals-1")[..3], ["getFieldValue listName", "getRelated Company", "getFieldValue listName"]);
    assert_eq!(sorted(asked(&moved_calls, "deals-1")), sorted(asked(&written_calls, "deals-1")));
}

/// Where the module filters by the pinned field itself, the WHERE it is sent
/// is the one written, and the answer and the calls are those of the pin
/// written first, but for the order of the sent WHERE's parts.
#[test]
fn a_where_the_module_applies_is_sent_as_written() {
    let mut schema = schema_with(json!({}));
    schema["positions"]["Organization"]["edges"]["List Entries"]["capability"] = json!({ "filter": "native", "supportsLimit": false });
    let rest = "le.Status == \"Open\"";
    let truthful = || Affinity { stamp: ENTRY, portfolio: true, ..Affinity::new(1) };
    let (last, last_calls) = ran_against(&pin_last(rest), truthful(), catalog_of(schema.clone()));
    let (first, first_calls) = ran_against(&pin_first(rest), truthful(), catalog_of(schema));
    assert_eq!(last, Ok(json!("Open")));
    assert_eq!(last, first);
    let methods = |calls: &[(String, Data)]| calls.iter().map(|(method, _)| method.clone()).collect::<Vec<_>>();
    assert_eq!(methods(&last_calls), methods(&first_calls));
    let sent = |calls: &[(String, Data)]| {
        let (_, args) = calls.iter().find(|(_, args)| args.get("fieldId").and_then(Data::as_text) == Some("List Entries")).unwrap();
        let tested = args.get("where").map(Data::to_json).unwrap_or(Json::Null);
        tested["operands"].as_array().unwrap().iter().map(|test| test["left"]["propertyTypeId"].clone()).collect::<Vec<_>>()
    };
    assert_eq!(sent(&last_calls), [json!("Status"), json!("listName")]);
    assert_eq!(sent(&first_calls), [json!("listName"), json!("Status")]);
}

/// A host's narrowing to one member names no test the engine can apply, so
/// only the stamp tells another member's entry apart: one stamped as another
/// member is dropped before the step. (One stamped as the general type is
/// not: the open case in the report of this fix.)
#[test]
fn a_host_narrowing_drops_an_entry_stamped_as_another_member() {
    let hop_where = "le-[:Company]->.Name == \"Veltha\" AND le.listName IN [\"Master Deals List\"]";
    let read = format!("  v = only(o-[le:`List Entries` WHERE {hop_where}]->)?.Status\n");
    let portfolio = other_entry("portfolio-1", "List Entry — Portfolio", Data::map([("listName", Data::text("Portfolio"))]));
    let (written, calls) = ran_against(&read, Affinity { others: vec![portfolio], ..Affinity::new(1) }, catalog_with(filed(hop_where, DEALS, Some(DEALS))));
    assert_eq!(written, Ok(json!("Open")));
    assert_eq!(asked(&calls, "portfolio-1"), Vec::<String>::new());
}

/// A host's narrowing filed for a WHERE that also writes the pin, as the
/// tool files one: the pin is still tested first on an entry stamped as the
/// general type, and the run asks the module what it asks with the pin
/// written first.
#[test]
fn a_host_narrowing_beside_a_written_pin_tests_the_pin_first() {
    let truthful = || Affinity { stamp: ENTRY, portfolio: true, ..Affinity::new(1) };
    let last = format!("{COMPANY_IS_VELTHA} AND le.listName == \"Master Deals List\"");
    let first = format!("le.listName == \"Master Deals List\" AND {COMPANY_IS_VELTHA}");
    let read = |hop_where: &str| format!("  v = only(o-[le:`List Entries` WHERE {hop_where}]->)?.Status\n");
    let (pin_last, last_calls) = ran_against(&read(&last), truthful(), catalog_with(filed(&last, DEALS, Some(DEALS))));
    let (pin_first, first_calls) = ran_against(&read(&first), truthful(), catalog_with(filed(&first, DEALS, Some(DEALS))));
    assert_eq!(pin_last, Ok(json!("Open")));
    assert_eq!(pin_last, pin_first);
    assert_eq!(last_calls, first_calls);
}

/// A host's narrowing that names no part of a WHERE with no written pin
/// tests the WHERE as written: an entry stamped as the general type reaches
/// the step off it as the member, and a Portfolio entry, which has no
/// company, fails the member's count. The open case of ruling 25.
#[test]
fn a_host_narrowing_that_names_no_parts_is_read_as_before() {
    let hop_where = format!("{COMPANY_IS_VELTHA} AND le.listName IN [\"Master Deals List\"]");
    let read = format!("  v = only(o-[le:`List Entries` WHERE {hop_where}]->)?.Status\n");
    let truthful = Affinity { stamp: ENTRY, portfolio: true, ..Affinity::new(1) };
    let (written, calls) = ran_against(&read, truthful, catalog_with(filed(&hop_where, DEALS, Some(DEALS))));
    assert_eq!(
        written,
        Err(format!("'{DEALS}-[:Company]->' answered no record for the {DEALS} 'portfolio-1' in module 'affinity', and the module declares the edge holds exactly one record. The module declares the edge is never empty, so its declaration or its data is wrong."))
    );
    assert_eq!(asked(&calls, "portfolio-1"), ["getRelated Company"]);
    // A position past the last part names nothing.
    let past = ran_named(&hop_where, &[7]).0;
    assert!(past.as_ref().is_err_and(|e| e.contains("answered no record for the Organization List Entry \"Master Deals List\" 'portfolio-1'")), "{past:?}");
}

/// The read of `hop_where` filed with a narrowing naming `parts`, against a
/// module that stamps every entry as the general type: its answer and calls.
fn ran_named(hop_where: &str, parts: &[usize]) -> (Result<Json, String>, Vec<(String, Data)>) {
    let truthful = Affinity { stamp: ENTRY, portfolio: true, ..Affinity::new(1) };
    let read = format!("  v = only(o-[le:`List Entries` WHERE {hop_where}]->)?.Status\n");
    ran_against(&read, truthful, catalog_with(filed_by(hop_where, parts)))
}

/// The part a host's narrowing names as having decided the member is
/// tested first on an entry stamped as the general type, wherever written:
/// the run asks what it asks with that part written first.
#[test]
fn a_host_narrowing_names_the_part_that_decided_it() {
    let deciding = "le.listName IN [\"Master Deals List\"]";
    let (last, last_calls) = ran_named(&format!("{COMPANY_IS_VELTHA} AND {deciding}"), &[1]);
    let (first, first_calls) = ran_named(&format!("{deciding} AND {COMPANY_IS_VELTHA}"), &[0]);
    assert_eq!(last, Ok(json!("Open")));
    assert_eq!(last, first);
    assert_eq!(last_calls, first_calls);
    // A part named that steps along an edge is not moved; the named test is.
    assert_eq!(ran_named(&format!("{COMPANY_IS_VELTHA} AND {deciding}"), &[0, 1]).1, first_calls);
}

/// The tool decides a member by `!=` against the other lists' names.
#[test]
fn a_host_narrowing_names_a_part_that_decided_it_by_not_equal() {
    let deciding = "le.listName != \"Portfolio\"";
    let (last, last_calls) = ran_named(&format!("{COMPANY_IS_VELTHA} AND {deciding}"), &[1]);
    let (first, first_calls) = ran_named(&format!("{deciding} AND {COMPANY_IS_VELTHA}"), &[0]);
    assert_eq!(last, Ok(json!("Open")));
    assert_eq!(last, first);
    assert_eq!(last_calls, first_calls);
}

/// The tool decides a member by its `Id` label.
#[test]
fn a_host_narrowing_names_a_part_that_decided_it_by_id() {
    let deciding = "le.Id == \"deals-1\"";
    let (last, last_calls) = ran_named(&format!("{COMPANY_IS_VELTHA} AND {deciding}"), &[1]);
    let (first, first_calls) = ran_named(&format!("{deciding} AND {COMPANY_IS_VELTHA}"), &[0]);
    assert_eq!(last, Ok(json!("Open")));
    assert_eq!(last, first);
    assert_eq!(last_calls, first_calls);
}

/// An EXISTS over the hop tests the pin first too, as its records arrive
/// and as it keeps them for a hop after it.
#[test]
fn an_exists_tests_the_pin_written_last_first() {
    let truthful = || Affinity { stamp: ENTRY, portfolio: true, ..Affinity::new(1) };
    let hop = format!("o-[le:`List Entries` WHERE {COMPANY_IS_VELTHA} AND le.listName == \"Master Deals List\"]->");
    assert_eq!(ran_against(&format!("  v = exists({hop})\n"), truthful(), catalog()).0, Ok(json!(true)));
    assert_eq!(ran_against(&format!("  v = exists({hop}-[:Company]->)\n"), truthful(), catalog()).0, Ok(json!(true)));
}

/// 0.18.2: a module not yet released again stamps an entry with a name, and
/// here two members show it. The gate cannot say which member the entry is,
/// so the run stops naming both rather than drop the entry or test it as
/// either.
#[test]
fn an_entry_stamped_with_a_name_two_members_show_stops_the_run() {
    let mut schema = schema_with(json!({}));
    for member in [DEALS, PIPELINE] {
        schema["positions"][member]["displayName"] = json!("Entry");
    }
    let ambiguous = Affinity { stamp: "Entry", ..Affinity::new(1) };
    let failure = ran_against(&format!("{DEAL}  v = deal.Status\n"), ambiguous, catalog_of(schema)).0.unwrap_err();
    assert!(failure.contains("a record's type is 'Entry'") && failure.contains(&format!("'{DEALS}'")) && failure.contains(&format!("'{PIPELINE}'")), "{failure}");
}
