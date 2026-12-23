//! A write's answer may carry `warnings`: each is a warning on the run's
//! trace, naming the connection and the record. The runs here use the
//! scripted host of the refusal tests, with a module that answers every
//! call as `landed` does plus the warnings a test hands it.

use serde_json::{Value as Json, json};

use crate::write_refusal_tests::{Ran, landed, run_answering};

/// Every call lands as usual, and `method` also answers `warnings`.
fn warned(method: &'static str, warnings: Json) -> impl Fn(&str, &Json) -> Json {
    move |called, args| {
        let mut answer = landed(called, args);
        if called == method {
            answer["warnings"] = warnings.clone();
        }
        answer
    }
}

fn run_warned(body: &str, method: &'static str, warnings: Json) -> Ran {
    let ran = run_answering(body, None, |_, _, _| None, warned(method, warnings));
    assert!(ran.completed(), "{}", ran.done);
    ran
}

fn warnings_of(ran: &Ran) -> Vec<(String, String)> {
    ran.trace
        .iter()
        .filter(|entry| entry["kind"] == json!("warning"))
        .map(|entry| (entry["code"].as_str().unwrap().to_string(), entry["message"].as_str().unwrap().to_string()))
        .collect()
}

const CREATE: &str = "  c = write crm0-[:Deal]-> { Name: \"Osprey\" }\n";
const NEEDS_BOTH: &str = "  a = write crm0-[:Deal]-> { Name: \"A\" }\n  n = write crm0-[:Note]-> { Text: \"t\" }\n";

fn warning(record_type: &str, id: &str, text: &str) -> (String, String) {
    ("MOVENG_WRITE_WARNING".to_string(), format!("crm {record_type} {id}: {text}"))
}

#[test]
fn a_create_that_answers_warnings_traces_each_after_the_write() {
    let ran = run_warned(CREATE, "createRecord", json!(["the domain was left out", "second"]));
    assert_eq!(warnings_of(&ran), [warning("Deal", "made-1", "the domain was left out"), warning("Deal", "made-1", "second")], "{:?}", ran.trace);
    let data = crate::env::decode(&ran.done["result"]["writes"]).unwrap();
    let crate::js::Js::Array(writes) = data else { panic!("writes") };
    let record = crate::env::json_of_js(&writes.items()[0]);
    assert!(record["resultData"].get("warnings").is_none(), "{record}");
}

#[test]
fn an_update_that_answers_a_warning_traces_it() {
    let ran = run_warned("  write d { Stage: \"Closed\" }\n", "updateRecord", json!(["kept the old stage"]));
    assert_eq!(warnings_of(&ran), [warning("Deal", "deal-1", "kept the old stage")], "{:?}", ran.trace);
}

#[test]
fn a_delete_that_answers_a_warning_traces_it() {
    let ran = run_warned("  delete d\n", "deleteRecord", json!(["archived instead"]));
    assert_eq!(warnings_of(&ran), [warning("Deal", "deal-1", "archived instead")], "{:?}", ran.trace);
}

#[test]
fn a_link_that_answers_a_warning_traces_it_under_the_source_record() {
    let ran = run_warned(&format!("{NEEDS_BOTH}  link a -[:Notes]-> n\n"), "linkRecords", json!(["linked late"]));
    assert_eq!(warnings_of(&ran), [warning("Deal", "made-1", "linked late")], "{:?}", ran.trace);
}

#[test]
fn an_unlink_that_answers_a_warning_traces_it_under_the_source_record() {
    let ran = run_warned(&format!("{NEEDS_BOTH}  unlink a -[:Notes]-> n\n"), "unlinkRecords", json!(["was already gone"]));
    assert_eq!(warnings_of(&ran), [warning("Deal", "made-1", "was already gone")], "{:?}", ran.trace);
}

#[test]
fn an_empty_list_traces_nothing() {
    let ran = run_warned(CREATE, "createRecord", json!([]));
    assert_eq!(warnings_of(&ran), [], "{:?}", ran.trace);
}

#[test]
fn a_write_with_no_warnings_traces_none() {
    let ran = run_answering(CREATE, None, |_, _, _| None, landed);
    assert!(ran.completed(), "{}", ran.done);
    assert_eq!(warnings_of(&ran), [], "{:?}", ran.trace);
}

#[test]
fn warnings_that_are_not_text_keep_the_write() {
    for sent in [json!("x"), json!([1]), json!(["ok", 2])] {
        let ran = run_warned(CREATE, "createRecord", sent.clone());
        assert_eq!(
            warnings_of(&ran),
            [warning("Deal", "made-1", "the module answered warnings that are not a list of text")],
            "{sent}: {:?}",
            ran.trace
        );
    }
}

fn kinds_of(ran: &Ran) -> Vec<String> {
    ran.trace.iter().map(|entry| entry["kind"].as_str().unwrap()).filter(|kind| matches!(*kind, "write" | "warning")).map(String::from).collect()
}

#[test]
fn warnings_follow_the_writes_own_trace_entry_in_the_order_given() {
    let ran = run_answering(CREATE, Some("values"), |_, _, _| None, warned("createRecord", json!(["first", "second"])));
    assert!(ran.completed(), "{}", ran.done);
    assert_eq!(kinds_of(&ran), ["write", "warning", "warning"], "{:?}", ran.trace);
    assert_eq!(warnings_of(&ran), [warning("Deal", "made-1", "first"), warning("Deal", "made-1", "second")]);
    let update = run_answering("  write d { Stage: \"Closed\" }\n", Some("values"), |_, _, _| None, warned("updateRecord", json!(["kept"])));
    assert_eq!(kinds_of(&update), ["write", "warning"], "{:?}", update.trace);
}

#[test]
fn a_links_warning_follows_the_writes_before_it() {
    let ran = run_answering(&format!("{NEEDS_BOTH}  link a -[:Notes]-> n\n"), Some("values"), |_, _, _| None, warned("linkRecords", json!(["late"])));
    assert_eq!(kinds_of(&ran), ["write", "write", "warning"], "{:?}", ran.trace);
}
