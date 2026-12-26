//! A `link` or `unlink` joins one record to one record of one connection,
//! however the run came to hold each: the arrival, a walk's alias, a
//! variable that holds one record, a record held across a wait, a record the
//! run wrote. Each end is found as `write x { … }` and `delete x` find
//! theirs: by its id, its type (the module's stamp for a record read) and
//! its connection. A read end's row carries an empty trail. Two connections,
//! a list and a value each stop the run, naming the link. Each run is an
//! arrival on `crm0`'s `Deals` (`deal-1`), whose `Notes` edge is writable
//! (crate::stamp_tests).

use serde_json::{Value as Json, json};

use crate::stamp_tests::{Given, Ran, catalog, deals, run_given, two_deals};

fn deals_catalog() -> Json {
    catalog(&[deals("tblA", Some("Deal"))], "tblA")
}

/// A record of `crm0` as a walk lands on it.
fn found(record_type: &str, id: &str) -> Json {
    json!({ "adapterType": "crm", "recordType": record_type, "identity": { "kind": "stable", "recordId": id, "data": { "id": id, "Text": "t" } } })
}

/// A walk over `Notes` finds `note-7`.
const NOTE_FOUND: &[(&str, Json)] = &[];

fn note_found() -> Vec<(&'static str, Json)> {
    vec![("Notes", json!([found("note", "note-7")]))]
}

fn ran(body: &str, related: &[(&str, Json)]) -> Ran {
    run_given(&deals_catalog(), "tblA", body, Given { related, ..Given::default() })
}

/// The one edge call `method` sent: its from end, its edge and its to end.
fn edge_sent(ran: &Ran, method: &str) -> (Json, Json, Json) {
    let sent = ran.sent(method);
    assert_eq!(sent.len(), 1, "one {method}: {}", ran.done);
    (sent[0]["from"].clone(), sent[0]["edgeName"].clone(), sent[0]["to"].clone())
}

fn end(record_type: &str, id: &str) -> Json {
    json!({ "recordType": record_type, "externalId": id })
}

/// The run's last row: the link's or the unlink's.
fn edge_row(ran: &Ran) -> Json {
    ran.writes().last().cloned().unwrap_or_else(|| panic!("no row: {}", ran.done))
}

fn locked_edge(ran: &Ran, from: &str, to: &str) {
    let lock = ran.locks.iter().find(|name| name.starts_with("edge ")).unwrap_or_else(|| panic!("no edge lock: {:?}", ran.locks));
    assert!(lock.contains(from) && lock.contains("Notes") && lock.contains(to), "{lock}");
}

#[test]
fn a_link_from_the_arrival_to_a_written_record_runs() {
    let ran = ran("  n = write crm0-[:Notes]-> { Text: \"t\" }\n  link c -[:Notes]-> n\n", NOTE_FOUND);
    assert!(ran.completed(), "{}", ran.done);
    assert_eq!(edge_sent(&ran, "linkRecords"), (end("tblA", "deal-1"), json!("Notes"), end("note", "made-1")));
    locked_edge(&ran, "deal-1", "made-1");
    let row = edge_row(&ran);
    assert_eq!(row["kind"], json!("link"), "{row}");
    assert_eq!(row["provenance"]["from"], json!([]), "a read end's trail is empty: {row}");
}

#[test]
fn an_unlink_from_the_arrival_runs() {
    let ran = ran("  n = write crm0-[:Notes]-> { Text: \"t\" }\n  unlink c -[:Notes]-> n\n", NOTE_FOUND);
    assert!(ran.completed(), "{}", ran.done);
    assert_eq!(edge_sent(&ran, "unlinkRecords"), (end("tblA", "deal-1"), json!("Notes"), end("note", "made-1")));
    locked_edge(&ran, "deal-1", "made-1");
    assert_eq!(edge_row(&ran)["kind"], json!("unlink"));
}

#[test]
fn a_link_from_the_arrival_to_a_walks_alias_runs() {
    for (verb, method) in [("link", "linkRecords"), ("unlink", "unlinkRecords")] {
        let ran = ran(&format!("  crm0-[x:Notes]-> {{\n    {verb} c -[:Notes]-> x\n  }}\n"), &note_found());
        assert!(ran.completed(), "{}", ran.done);
        assert_eq!(edge_sent(&ran, method), (end("tblA", "deal-1"), json!("Notes"), end("note", "note-7")));
        locked_edge(&ran, "deal-1", "note-7");
        let row = edge_row(&ran);
        assert_eq!((&row["provenance"]["from"], &row["provenance"]["to"]), (&json!([]), &json!([])), "{row}");
    }
}

/// The plan's first risk: a record a walk read and one a write made on the
/// same connection are on one connection.
#[test]
fn a_walked_record_linked_to_a_written_one_runs() {
    let related = [("Deals", json!([found("tblA", "deal-9")]))];
    let ran = ran("  n = write crm0-[:Notes]-> { Text: \"t\" }\n  crm0-[d:Deals]-> {\n    link d -[:Notes]-> n\n  }\n", &related);
    assert!(ran.completed(), "{}", ran.done);
    assert_eq!(edge_sent(&ran, "linkRecords"), (end("tblA", "deal-9"), json!("Notes"), end("note", "made-1")));
}

#[test]
fn a_link_to_a_tested_only_of_a_walk_runs() {
    for (verb, method) in [("link", "linkRecords"), ("unlink", "unlinkRecords")] {
        let ran = ran(&format!("  p = only(crm0-[x:Notes]->)\n  if (p != null) {{\n    {verb} c -[:Notes]-> p\n  }}\n"), &note_found());
        assert!(ran.completed(), "{}", ran.done);
        assert_eq!(edge_sent(&ran, method), (end("tblA", "deal-1"), json!("Notes"), end("note", "note-7")));
    }
}

#[test]
fn a_link_to_a_record_held_across_a_wait_runs_with_the_id_the_park_saved() {
    let body = "  p = only(crm0-[x:Notes]->)\n  await sleep(1h)\n  if (p != null) {\n    link c -[:Notes]-> p\n  }\n";
    let related = note_found();
    let parked = ran(body, &related);
    assert!(parked.sent("linkRecords").is_empty(), "{}", parked.done);
    let state = parked.parked().cloned().unwrap_or_else(|| panic!("no timer park committed: {}", parked.done));
    let resumed = run_given(&deals_catalog(), "tblA", body, Given { resume: Some(&state), ..Given::default() });
    assert!(resumed.completed(), "{}", resumed.done);
    assert_eq!(edge_sent(&resumed, "linkRecords"), (end("tblA", "deal-1"), json!("Notes"), end("note", "note-7")));
    assert!(resumed.sent("getRelated").is_empty(), "the end is read from the saved scope: {}", resumed.done);
}

#[test]
fn a_rehearsal_captures_the_link_of_a_read_record() {
    let given = Given { related: &note_found(), dry_run: true, ..Given::default() };
    let ran = run_given(&deals_catalog(), "tblA", "  crm0-[x:Notes]-> {\n    link c -[:Notes]-> x\n  }\n", given);
    assert!(ran.completed(), "{}", ran.done);
    assert_eq!(edge_sent(&ran, "linkRecords"), (end("tblA", "deal-1"), json!("Notes"), end("note", "note-7")));
    assert_eq!(edge_row(&ran)["committed"], json!(false), "{}", ran.done);
}

#[test]
fn a_link_to_a_record_of_another_connection_stops_the_run_naming_the_link() {
    let given = Given { prelude: "crm1 = connect crm\n\n", related: &note_found(), ..Given::default() };
    let ran = run_given(&deals_catalog(), "tblA", "  q = only(crm1-[x:Notes]->)\n  if (q != null) {\n    link c -[:Notes]-> q\n  }\n", given);
    let failure = ran.failure();
    assert!(failure.contains("link c -[:Notes]-> q") && failure.contains("crm0") && failure.contains("crm1"), "{}", ran.done);
    assert!(ran.sent("linkRecords").is_empty(), "{}", ran.done);
}

#[test]
fn a_list_at_an_end_stops_the_run_naming_the_link() {
    let ran = ran("  ps = crm0-[:Notes]->\n  link c -[:Notes]-> ps\n", &note_found());
    assert!(ran.failure().contains("link c -[:Notes]-> ps"), "{}", ran.done);
    assert!(ran.sent("linkRecords").is_empty(), "{}", ran.done);
}

#[test]
fn a_value_at_an_end_stops_the_run_naming_the_link() {
    let ran = ran("  v = c.Name\n  link c -[:Notes]-> v\n", NOTE_FOUND);
    assert!(ran.failure().contains("link c -[:Notes]-> v"), "{}", ran.done);
    assert!(ran.sent("linkRecords").is_empty(), "{}", ran.done);
}

/// The plan's second risk: a read record's type is the module's stamp.
/// Stamped with its id, it is that type where two types show one name;
/// stamped with the name both show, the run stops, as a type test does.
#[test]
fn a_read_record_stamped_with_its_id_is_linked_where_two_types_show_its_name() {
    let given = Given { related: &note_found(), ..Given::default() };
    let ran = run_given(&two_deals(), "tblA", "  crm0-[x:Notes]-> {\n    link c -[:Notes]-> x\n  }\n", given);
    assert!(ran.completed(), "{}", ran.done);
    assert_eq!(edge_sent(&ran, "linkRecords"), (end("tblA", "deal-1"), json!("Notes"), end("note", "note-7")));
    let given = Given { related: &note_found(), ..Given::default() };
    let stopped = run_given(&two_deals(), "Deals", "  crm0-[x:Notes]-> {\n    link c -[:Notes]-> x\n  }\n", given);
    let failure = stopped.failure();
    assert!(failure.contains("a record's type is 'Deals'") && failure.contains("'tblA'") && failure.contains("'tblB'"), "{}", stopped.done);
    assert!(stopped.sent("linkRecords").is_empty(), "{}", stopped.done);
}

#[test]
fn a_write_through_the_edge_off_the_arrival_runs() {
    let ran = ran("  n = write c-[:Notes]-> { Text: \"t\" }\n", NOTE_FOUND);
    assert!(ran.completed(), "{}", ran.done);
}
