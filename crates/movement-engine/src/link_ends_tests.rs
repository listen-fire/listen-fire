//! A `link` or `unlink` joins two records the run itself wrote or matched;
//! a record the run read (here the arrival) stops the run, and the checker
//! refuses that program (MOV_LINK_READ_RECORD). What that refusal names
//! instead, a write through the edge off the record read, runs. Each run is
//! an arrival on `crm0`'s `Deals`, whose `Notes` edge is writable
//! (crate::stamp_tests).

use crate::stamp_tests::{Given, catalog, deals, run_given};

fn deals_catalog() -> serde_json::Value {
    catalog(&[deals("tblA", Some("Deal"))], "tblA")
}

#[test]
fn a_link_from_the_arrival_stops_the_run() {
    let ran = run_given(&deals_catalog(), "tblA", "  n = write crm0-[:Notes]-> { Text: \"t\" }\n  link c -[:Notes]-> n\n", Given::default());
    assert!(ran.failure().contains("link statements connect written handles — 'c' is"), "{}", ran.done);
}

#[test]
fn an_unlink_from_the_arrival_stops_the_run() {
    let ran = run_given(&deals_catalog(), "tblA", "  n = write crm0-[:Notes]-> { Text: \"t\" }\n  unlink c -[:Notes]-> n\n", Given::default());
    assert!(ran.failure().contains("link statements connect written handles — 'c' is"), "{}", ran.done);
}

#[test]
fn a_write_through_the_edge_off_the_arrival_runs() {
    let ran = run_given(&deals_catalog(), "tblA", "  n = write c-[:Notes]-> { Text: \"t\" }\n", Given::default());
    assert!(ran.completed(), "{}", ran.done);
}
