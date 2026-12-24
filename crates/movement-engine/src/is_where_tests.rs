//! 0.18.2: `x IS <walk>` asks whether `x` is a record the same walk would
//! land on: the type the hop lands on is `x`'s, and the hop's WHERE holds on
//! `x`'s own fields, decided as a walk's WHERE is. From 0.13.0 to 0.18.1 a
//! test with a WHERE answered no for every record. Each run is an arrival on
//! `crm0`'s `Deals`, a Deal named "Osprey", firing `sync(c)` (crate::stamp_tests).

use serde_json::{Value as Json, json};

use crate::stamp_tests::{Given, Ran, catalog, deals, run_given};

/// A Deal keyed by an id, showing `Deal`, which the root collection `Deals` holds.
fn deal_catalog() -> Json {
    catalog(&[deals("tblA", Some("Deal"))], "tblA")
}

fn ran(body: &str, given: Given) -> Ran {
    run_given(&deal_catalog(), "tblA", body, given)
}

/// What `c IS <crm0-[tested]->>` decides of the arrival, written to it.
fn tested(tested: &str) -> Vec<Json> {
    let body = format!("  if (c IS <crm0-[{tested}]->>) {{\n    write c {{ Name: \"yes\" }}\n  }} else {{\n    write c {{ Name: \"no\" }}\n  }}\n");
    let ran = ran(&body, Given::default());
    assert!(ran.completed(), "{}", ran.done);
    ran.names_written()
}

#[test]
fn a_record_whose_fields_satisfy_the_where_is_the_walks() {
    assert_eq!(tested("x:Deals WHERE x.Name == \"Osprey\""), [json!("yes")], "by the collection the walk takes");
    assert_eq!(tested("x:Deal WHERE x.Name == \"Osprey\""), [json!("yes")], "by the name the type shows");
}

#[test]
fn a_record_of_the_type_whose_fields_do_not_satisfy_the_where_is_not() {
    assert_eq!(tested("x:Deals WHERE x.Name == \"Heron\""), [json!("no")]);
}

#[test]
fn a_record_of_another_type_is_not_whatever_its_fields() {
    assert_eq!(tested("x:Note WHERE x.Name == \"Osprey\""), [json!("no")]);
    assert_eq!(tested("x:Notes WHERE x.Name == \"Osprey\""), [json!("no")]);
}

#[test]
fn a_hop_named_with_no_where_is_its_type() {
    assert_eq!(tested("x:Deal"), [json!("yes")]);
    assert_eq!(tested("x:Note"), [json!("no")]);
}

#[test]
fn a_where_of_several_conjuncts_holds_only_when_each_does() {
    for and in ["AND", "&&"] {
        assert_eq!(tested(&format!("x:Deal WHERE x.Name == \"Osprey\" {and} x.id == \"deal-1\"")), [json!("yes")], "{and}");
        assert_eq!(tested(&format!("x:Deal WHERE x.Name == \"Osprey\" {and} x.id == \"deal-2\"")), [json!("no")], "{and}: the second decides");
        assert_eq!(tested(&format!("x:Deal WHERE x.Name == \"Heron\" {and} x.id == \"deal-1\"")), [json!("no")], "{and}: the first decides");
    }
}

#[test]
fn a_record_without_the_field_the_where_reads_stops_the_run_saying_so() {
    let body = "  if (c IS <crm0-[x:Deal WHERE x.Name == \"Osprey\"]->>) {\n    write c { Name: \"yes\" }\n  } else {\n    write c { Name: \"no\" }\n  }\n";
    let ran = ran(body, Given { unread: &["Name"], ..Given::default() });
    let failure = ran.failure();
    assert!(failure.contains("'c'") && failure.contains("could not read 'Name'"), "{}", ran.done);
    assert!(ran.names_written().is_empty(), "no arm runs: {}", ran.done);
}

#[test]
fn a_field_the_where_never_reaches_is_not_asked_for() {
    let body = "  if (c IS <crm0-[x:Deal WHERE x.id == \"deal-2\" AND x.Name == \"Osprey\"]->>) {\n    write c { Name: \"yes\" }\n  } else {\n    write c { Name: \"no\" }\n  }\n";
    let ran = ran(body, Given { unread: &["Name"], ..Given::default() });
    assert!(ran.completed(), "a false conjunct decides it first: {}", ran.done);
    assert_eq!(ran.names_written(), [json!("no")]);
}

#[test]
fn an_else_after_the_test_sees_what_is_left() {
    let body = "  if (c IS <crm0-[x:Deal WHERE x.Name == \"Heron\"]->>) {\n    write c { Name: \"heron\" }\n  } else if (c IS <crm0-[x:Deal WHERE x.Name == \"Osprey\"]->>) {\n    write c { Name: \"osprey\" }\n  } else {\n    write c { Name: \"neither\" }\n  }\n";
    let ran = ran(body, Given::default());
    assert!(ran.completed(), "{}", ran.done);
    assert_eq!(ran.names_written(), [json!("osprey")]);
}

#[test]
fn a_record_whose_stamp_two_types_show_stops_the_run_as_the_plain_test_does() {
    // The test names its hop by a collection only `tblA` is held in, so what
    // cannot be told is the record's stamp, never the written name.
    let mut two_deals = crate::stamp_tests::two_deals();
    two_deals["adapters"]["crm"]["schemas"][""]["collections"]["Ours"] = json!({ "target": "tblA" });
    for tested in [":Ours", "x:Ours WHERE x.Name == \"Osprey\""] {
        let body = format!("  if (c IS <crm0-[{tested}]->>) {{\n    write crm0-[:Notes]-> {{ Text: \"yes\" }}\n  }}\n");
        crate::stamp_tests::stopped_naming_both(&run_given(&two_deals, "Deals", &body, Given::default()));
    }
}

#[test]
fn a_where_that_reads_a_name_the_function_holds_reads_it() {
    let body = "  wanted = \"Osprey\"\n  if (c IS <crm0-[x:Deal WHERE x.Name == wanted]->>) {\n    write c { Name: \"yes\" }\n  } else {\n    write c { Name: \"no\" }\n  }\n";
    let ran = ran(body, Given::default());
    assert!(ran.completed(), "{}", ran.done);
    assert_eq!(ran.names_written(), [json!("yes")]);
}
