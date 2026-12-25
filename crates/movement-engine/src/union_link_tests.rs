//! An edge may land on a union: a link joins a record to any member of it,
//! as a type test holds of any member. Each run is an arrival on `crm0`'s
//! `Deals` whose `Notes` edge lands on the union `party` (crate::stamp_tests).

use serde_json::{Value as Json, json};

use crate::stamp_tests::{Given, catalog, deals, run_given};

/// `Notes` lands on `party`, which lists `members`; the edge is not marked polymorphic.
fn party_catalog(members: &[&str]) -> Json {
    let mut parties = catalog(&[deals("tblA", Some("Deal"))], "tblA");
    let schema = &mut parties["adapters"]["crm"]["schemas"][""];
    schema["positions"]["tblA"]["edges"]["Notes"]["target"] = json!("party");
    schema["unions"] = json!({ "party": members });
    parties
}

const LINK_A_NOTE: &str = "  a = write crm0-[:Deals]-> { Name: \"A\" }\n  n = write crm0-[:Notes]-> { Text: \"t\" }\n  link a -[:Notes]-> n\n";

#[test]
fn a_link_joins_a_record_to_a_member_of_the_union_the_edge_lands_on() {
    let ran = run_given(&party_catalog(&["note"]), "tblA", LINK_A_NOTE, Given::default());
    assert!(ran.completed(), "{}", ran.done);
}

#[test]
fn a_link_joins_a_record_to_a_member_of_a_union_of_unions() {
    let mut parties = party_catalog(&["everyone"]);
    parties["adapters"]["crm"]["schemas"][""]["unions"]["everyone"] = json!(["note"]);
    let ran = run_given(&parties, "tblA", LINK_A_NOTE, Given::default());
    assert!(ran.completed(), "{}", ran.done);
}

#[test]
fn a_link_to_a_record_outside_the_union_still_stops_the_run() {
    let ran = run_given(&party_catalog(&["tblA"]), "tblA", LINK_A_NOTE, Given::default());
    assert!(ran.failure().contains("connects"), "{}", ran.done);
}
