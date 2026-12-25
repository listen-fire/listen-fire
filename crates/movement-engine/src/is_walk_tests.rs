//! 0.18.2: an `IS` test compares the record's stamp with the key the check
//! resolved the test's type to (the `isKeys` stamp on the condition), read
//! through the one stamp rule (crate::stamp) and the one `is_of`. The run
//! cannot walk a type: it has no selections. Two bases of one connection
//! each hold a table `Deals`: `tblA` in `Pipeline Tracker`, `tblB` in `Ops`.
//! Each run is an arrival on `crm0`'s `Deals` firing `sync(c)`
//! (crate::stamp_tests).

use movement_checker::CheckOptions;
use movement_checker::slots::expression_of_text;
use movement_parser::catalog::helpers::refinement_key;
use movement_parser::catalog::types::CatalogSnapshot;
use movement_parser::lowering::expression::{Expression, TraversalStep};
use movement_parser::util::form::form_of_text;
use serde_json::{Value as Json, json};

use crate::stamp_tests::{Given, Ran, catalog, deals, program_source, run_given, stopped_naming_both};

const OPS: &str = "crm0-[b:Bases WHERE b.Name == \"Ops\"]->-[:Deals]->";

/// The condition of the `if` that opens `sync`'s body.
const CONDITION: &str = "/statements/2/body/0/arms/0/condition";

fn two_bases() -> Json {
    catalog(&[deals("tblA", Some("Deals")), deals("tblB", Some("Deals"))], "tblB")
}

/// The check's word on the test of `written`: its keys.
fn keyed(written: Json, keys: &[&str]) -> Vec<Json> {
    vec![json!({ "path": CONDITION, "isKeys": [{ "type": written, "keys": keys }] })]
}

fn walked(walk: &str) -> Json {
    let hops = walk.strip_prefix("crm0").expect("a walk from crm0");
    json!({ "graph": "crm0", "hopsRaw": hops })
}

/// `c IS <tested>` on an arrival stamped `stamp`, given the check's stamps.
fn decided_by(catalog: &Json, stamp: &str, tested: &str, stamps: Vec<Json>) -> Ran {
    let body = format!("  if (c IS <{tested}>) {{\n    write c {{ Name: \"yes\" }}\n  }} else {{\n    write c {{ Name: \"no\" }}\n  }}\n");
    run_given(catalog, stamp, &body, Given { stamps, ..Given::default() })
}

fn decided(catalog: &Json, stamp: &str, tested: &str, stamps: Vec<Json>) -> Vec<Json> {
    let ran = decided_by(catalog, stamp, tested, stamps);
    assert!(ran.completed(), "{}", ran.done);
    ran.names_written()
}

#[test]
fn an_is_test_written_by_a_walk_is_true_for_a_row_of_the_table_it_lands_on() {
    let ops = || keyed(walked(OPS), &["tblB"]);
    assert_eq!(decided(&two_bases(), "tblB", OPS, ops()), [json!("yes")], "a row of Ops' Deals");
    assert_eq!(decided(&two_bases(), "tblA", OPS, ops()), [json!("no")], "a row of Pipeline Tracker's Deals");
    // The stamp rule reads a stamp both tables show as their name as
    // ambiguous: the test itself stops the run naming both, rather than
    // pick an arm. Neither arm reads the record, so only the test can.
    let body = format!("  if (c IS <{OPS}>) {{\n    x = 1\n  }} else {{\n    fail(\"the test chose no\")\n  }}\n");
    stopped_naming_both(&run_given(&two_bases(), "Deals", &body, Given { stamps: ops(), ..Given::default() }));
}

/// Ops' `Deals` owned by a `Party`: a `Person` or a `Company`.
fn owners() -> Json {
    let mut catalog = catalog(&[deals("tblB", Some("Deals")), deals("tblP", Some("Person")), deals("tblC", Some("Company"))], "tblB");
    catalog["adapters"]["crm"]["schemas"][""]["unions"] = json!({ "Party": ["tblP", "tblC"] });
    catalog
}

#[test]
fn a_walk_landing_on_an_edge_of_several_types_holds_of_any_member() {
    let walk = format!("{OPS}-[:Owner]->");
    let party = || keyed(walked(&walk), &["Party"]);
    assert_eq!(decided(&owners(), "tblP", &walk, party()), [json!("yes")], "a Person");
    assert_eq!(decided(&owners(), "tblC", &walk, party()), [json!("yes")], "a Company");
    assert_eq!(decided(&owners(), "tblB", &walk, party()), [json!("no")], "a Deal");
}

/// The WHERE of the walk's last hop is the record's own, decided on its
/// fields as one hop's is; the arrival is named "Osprey".
#[test]
fn a_where_on_the_walk_s_last_hop_holds_on_the_record_s_own_fields() {
    let named = |name: &str| format!("crm0-[b:Bases WHERE b.Name == \"Ops\"]->-[d:Deals WHERE d.Name == \"{name}\"]->");
    let tested = |walk: &str| decided(&two_bases(), "tblB", walk, keyed(walked(walk), &["tblB"]));
    assert_eq!(tested(&named("Osprey")), [json!("yes")]);
    assert_eq!(tested(&named("Heron")), [json!("no")]);
}

/// The record alone cannot say what an earlier hop held, so a last hop's
/// WHERE that reads one stops the run rather than pick an arm.
#[test]
fn a_where_on_the_last_hop_that_reads_an_earlier_hop_stops_the_run() {
    let walk = "crm0-[b:Bases WHERE b.Name == \"Ops\"]->-[d:Deals WHERE d.Name == b.Name]->";
    let ran = decided_by(&two_bases(), "tblB", walk, keyed(walked(walk), &["tblB"]));
    assert!(ran.failure().contains("this test's WHERE reads 'b', an earlier hop of its walk"), "{}", ran.done);
    assert!(ran.names_written().is_empty(), "{}", ran.done);
}

/// A program checked before 0.18.2 carries no key: a walk's type is typed
/// through selections only the check has, so the run stops where the test
/// is, naming the test as written and saying what to do; a one hop test
/// runs as it did.
#[test]
fn a_walk_tested_with_no_key_from_its_check_stops_the_run_naming_the_test() {
    let ran = decided_by(&two_bases(), "tblB", OPS, Vec::new());
    let failure = ran.failure();
    assert!(failure.starts_with(&format!("the type test '<{OPS}>' walks more than one hop, and the check this run was handed did not say")), "{}", ran.done);
    assert!(failure.contains("check the program again"), "{failure}");
    assert!(ran.names_written().is_empty(), "{}", ran.done);
    let one_table = catalog(&[deals("tblB", Some("Deals"))], "tblB");
    assert_eq!(decided(&one_table, "tblB", "crm0-[:Deals]->", Vec::new()), [json!("yes")], "the name read by the checker's rule");
}

#[test]
fn an_is_test_of_one_hop_compares_the_key_the_check_resolved() {
    let catalog = catalog(&[deals("Deals", Some("Old Deals")), deals("tblB", Some("Deals"))], "tblB");
    let one_hop = json!({ "graph": "crm0", "position": "Deals" });
    let tested = "crm0-[:Deals]->";
    let checked = || keyed(one_hop.clone(), &["tblB"]);
    assert_eq!(decided(&catalog, "tblB", tested, checked()), [json!("yes")], "the type that shows the name");
    assert_eq!(decided(&catalog, "Deals", tested, checked()), [json!("no")], "the type keyed by the name, which shows another");
    // The check's key decides, not a reading of the name of the run's own.
    assert_eq!(decided(&catalog, "Deals", tested, keyed(one_hop.clone(), &["Deals"])), [json!("yes")]);
}

/// A check before 0.18.2 hands no keys, and the connection holds two types
/// that show `Deals`. A test the subject cannot pass (a text, a record of
/// another connection) was false there before the written type was read, so
/// it is false still, not a stop at a name it never needed.
fn answered_with_no_key(prelude: &str, subject: &str, tested: &str) -> Vec<Json> {
    let body = format!("{subject}  if ({} IS <{tested}>) {{\n    write c {{ Name: \"yes\" }}\n  }} else {{\n    write c {{ Name: \"no\" }}\n  }}\n", if subject.is_empty() { "c" } else { "t" });
    let ran = run_given(&two_bases(), "tblB", &body, Given { prelude, ..Given::default() });
    assert!(ran.completed(), "{}", ran.done);
    ran.names_written()
}

#[test]
fn a_test_of_a_text_with_no_key_is_false_as_before() {
    let text = "  t = \"Osprey\"\n";
    assert_eq!(answered_with_no_key("", text, "crm0-[:Deals]->"), [json!("no")], "a name two types show");
    assert_eq!(answered_with_no_key("", text, "crm0-[d:Deals WHERE d.Name == \"Osprey\"]->"), [json!("no")], "a hop with a WHERE");
}

#[test]
fn a_test_of_the_arrival_against_another_connection_with_no_key_is_false_as_before() {
    assert_eq!(answered_with_no_key("crm1 = connect crm\n\n", "", "crm1-[:Deals]->"), [json!("no")]);
}

const OPS_BASE: &str = "crm0-[:Workspaces]->-[b:Bases WHERE b.Name == \"Ops\"]->";

/// Workspaces hold bases. Every base's record is stamped `Base`; the host
/// files the selection of the one called Ops under a position of its own,
/// which only a check can see.
fn workspaces() -> Json {
    let selection = "-[b:Bases WHERE b.Name == \"Ops\"]->";
    let Ok(Expression::Traverse { steps, .. }) = expression_of_text(&format!("__movement_path_root__{selection}.`__probe__`")) else { panic!("{selection}") };
    let [TraversalStep::Edge(edge)] = steps.as_slice() else { panic!("{selection}") };
    let key = refinement_key("Base", &serde_json::to_value(edge.expression_filter.as_deref().unwrap()).unwrap());
    let mut catalog = catalog(&[deals("tblB", Some("Deals"))], "Base");
    let schema = &mut catalog["adapters"]["crm"]["schemas"][""];
    schema["positions"]["Base"] = json!({ "properties": { "id": "text", "Name": "text" }, "edges": {} });
    schema["positions"]["Base \"Ops\""] = json!({ "properties": { "id": "text", "Name": "text" }, "edges": { "Deals": { "target": "tblB" } } });
    schema["positions"]["Workspace"] = json!({ "properties": { "id": "text", "Name": "text" }, "edges": { "Bases": { "target": "Base" } } });
    schema["collections"]["Workspaces"] = json!({ "target": "Workspace" });
    schema["refinements"] = json!({ key: "Base \"Ops\"" });
    catalog
}

/// The check's own answer on the test, not stamps written by hand.
fn checked_stamps(catalog: &Json, tested: &str) -> Vec<Json> {
    let body = test_body(tested);
    let source = program_source("", &body);
    let program = movement_parser::stmt::parse_program(&form_of_text(&source), false).unwrap_or_else(|e| panic!("{source}: {}", e.message));
    let snapshot = CatalogSnapshot::load(&catalog.to_string()).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &crate::env_services::EnvZones };
    let answer = movement_checker::answer::check_answer(&program, &snapshot, options);
    // The scripted catalog announces no arrivals, which only the listen the
    // harness writes is refused for.
    let errors: Vec<_> = answer.diagnostics.iter().filter(|d| d.is_error() && !d.code.starts_with("MOV_LISTEN_")).map(|d| format!("{} {}", d.code, d.message)).collect();
    assert_eq!(errors, Vec::<String>::new());
    assert_eq!(answer.unplaced, Vec::<String>::new());
    answer.stamps
}

fn test_body(tested: &str) -> String {
    format!("  if (c is <{tested}>) {{\n    write c {{ Name: \"yes\" }}\n  }} else {{\n    write c {{ Name: \"no\" }}\n  }}\n")
}

/// What the test answers of an arrival stamped `stamp` and named `named`,
/// given the check's own stamps.
fn answered_by_the_check(catalog: &Json, stamp: &str, named: &str, tested: &str) -> Vec<Json> {
    let stamps = checked_stamps(catalog, tested);
    let ran = run_given(catalog, stamp, &test_body(tested), Given { stamps, named: Some(named), ..Given::default() });
    assert!(ran.completed(), "{}", ran.done);
    ran.names_written()
}

#[test]
fn a_test_of_a_walk_whose_last_hop_selects_a_member_holds_of_the_record_the_hop_lands_on() {
    let tested = |stamp: &str, named: &str| answered_by_the_check(&workspaces(), stamp, named, OPS_BASE);
    assert_eq!(tested("Base", "Ops"), [json!("yes")], "the base the walk names");
    assert_eq!(tested("Base", "Pipeline Tracker"), [json!("no")], "a base the last hop's WHERE leaves out");
    assert_eq!(tested("tblB", "Ops"), [json!("no")], "a record of another type");
}
