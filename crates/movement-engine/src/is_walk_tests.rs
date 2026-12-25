//! 0.18.2: an `IS` test compares the record's stamp with the key the check
//! resolved the test's type to (the `isKeys` stamp on the condition), read
//! through the one stamp rule (crate::stamp) and the one `is_of`. The run
//! cannot walk a type: it has no selections. Two bases of one connection
//! each hold a table `Deals`: `tblA` in `Pipeline Tracker`, `tblB` in `Ops`.
//! Each run is an arrival on `crm0`'s `Deals` firing `sync(c)`
//! (crate::stamp_tests).

use serde_json::{Value as Json, json};

use crate::stamp_tests::{Given, Ran, catalog, deals, run_given, stopped_naming_both};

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
