//! 0.17.1: a write ending `else (why) { … }` hands a refusal of a kind its
//! record type declares to that handler. Each run here is an arrival on
//! `crm0`'s `Deal` firing `sync(d)`, against a scripted host whose module
//! answers each call as the test says.

use std::cell::RefCell;

use serde_json::{Value as Json, json};

use crate::executor::{PendingRequest, Step};
use crate::js::Js;

pub(crate) const CATALOG: &str = r#"{"adapters":{"crm":{"constructionArgs":[],"schemas":{"":{
  "positions":{
    "Deal":{"properties":{"id":"text","Name":"text","Stage":"text"},"edges":{"Notes":{"target":"Note","writable":true}}},
    "Note":{"properties":{"id":"text","Text":"text"},"edges":{}}},
  "collections":{"Deal":{"target":"Deal"},"Note":{"target":"Note"}},
  "supportsInPlaceUpdate":true,
  "writableRoots":{
    "Deal":{"fields":{"Name":"text","Stage":"text"},"requiredFields":[],"resultShape":{"Name":"text"}},
    "Note":{"fields":{"Text":"text"},"requiredFields":[],"resultShape":{"Text":"text"}}},
  "refusals":{
    "Deal":[
      {"kind":"LegalHold","description":"A legal rule blocks this change.","fields":{"Rule":"text","Until":"date","Tags":{"kind":"list","of":"text"}}},
      {"kind":"InvalidTransition","fields":{"From":"text","To":"text"}}],
    "Note":[{"kind":"TooLong","fields":{"Limit":"number"}}]}}}}},
  "credentials":{},"plugins":{}}"#;

/// The module's error for a write it refused as `kind`, with `fields`.
fn refused(kind: &str, fields: Json) -> Json {
    json!({
        "kind": "adapter_error",
        "message": format!("Remote adapter error for method \"updateRecord\": write_not_applied ({kind}) — Held for case C-7"),
        "name": "RemoteProtocolError",
        "detail": { "code": "write_not_applied", "refusal": { "kind": kind, "message": "Held for case C-7", "fields": fields } },
    })
}

/// That error as a module that names no kind sends it: what every run
/// before refusals met.
fn not_applied() -> Json {
    json!({
        "kind": "adapter_error",
        "message": "Remote adapter error for method \"updateRecord\": write_not_applied (LegalHold) — Held for case C-7",
        "name": "RemoteProtocolError",
        "detail": { "code": "write_not_applied" },
    })
}

fn legal_hold() -> Json {
    refused("LegalHold", json!({ "Rule": "R-12" }))
}

/// What the module does with each call that is not scripted: a write lands.
pub(crate) fn landed(method: &str, args: &Json) -> Json {
    match method {
        "describe" => {
            let deal = args["recordType"] == json!("Deal");
            let field = |name: &str| json!({ "fieldId": name, "displayName": name, "kind": "string", "writable": true, "required": false });
            let fields = if deal { vec![field("Name"), field("Stage")] } else { vec![field("Text")] };
            json!({ "typeId": args["recordType"], "displayName": args["recordType"], "fields": fields, "references": [] })
        }
        "resolveEntity" => json!({ "candidates": [] }),
        "createRecord" => json!({ "adapterType": "crm", "externalId": "made-1", "recordType": args["recordType"], "data": {} }),
        "updateRecord" => json!({ "adapterType": "crm", "externalId": args["externalId"], "recordType": args["recordType"], "data": {} }),
        "deleteRecord" => json!({}),
        "linkRecords" => json!({ "created": true }),
        "unlinkRecords" => json!({ "removed": true }),
        other => panic!("unexpected adapter method {other}"),
    }
}

/// One run's ending: what it finished with, each adapter call with its
/// arguments, and every trace entry it handed over.
pub(crate) struct Ran {
    pub(crate) done: Json,
    pub(crate) calls: Vec<(String, Json)>,
    pub(crate) trace: Vec<Json>,
}

impl Ran {
    fn methods(&self) -> Vec<&str> {
        self.calls.iter().map(|(method, _)| method.as_str()).filter(|method| *method != "describe").collect()
    }

    /// The run's writes: under `failed` for a run that failed.
    fn writes(&self) -> usize {
        let result = self.done.get("failed").unwrap_or(&self.done);
        match crate::env::decode(&result["result"]["writes"]) {
            Ok(Js::Array(writes)) => writes.items().len(),
            _ => panic!("its writes: {}", self.done),
        }
    }

    /// The fields of each `method` call, in order.
    fn sent(&self, method: &str) -> Vec<Json> {
        self.calls.iter().filter(|(called, _)| called == method).map(|(_, args)| args["fields"].clone()).collect()
    }

    fn write_entries(&self) -> Vec<&Json> {
        self.trace.iter().filter(|entry| entry["kind"] == json!("write")).collect()
    }

    fn failed(&self) -> &Json {
        assert!(self.done.get("failed").is_some(), "the run failed: {}", self.done);
        &self.done["failed"]["error"]
    }

    pub(crate) fn completed(&self) -> bool {
        self.done.get("failed").is_none() && self.done.get("result").is_some()
    }
}

/// `body` as `sync(d)`'s, run with `recording` (none: the host asked
/// nothing); `script` names the error the module fails a call with (given
/// its method, its arguments and how many of that method came before), and
/// every other call lands.
fn run(body: &str, recording: Option<&str>, script: impl Fn(&str, &Json, usize) -> Option<Json>) -> Ran {
    run_answering(body, recording, script, landed)
}

/// `run`, with `answer` as what a call that is not failed answers.
pub(crate) fn run_answering(body: &str, recording: Option<&str>, script: impl Fn(&str, &Json, usize) -> Option<Json>, answer: impl Fn(&str, &Json) -> Json) -> Ran {
    run_handler("d: <crm0-[:Deal]->>", body, recording, script, answer)
}

/// `run_answering` with the handler's parameter list written out.
pub(crate) fn run_handler(params: &str, body: &str, recording: Option<&str>, script: impl Fn(&str, &Json, usize) -> Option<Json>, answer: impl Fn(&str, &Json) -> Json) -> Ran {
    let source = format!("import {{ crm }} from adapters\n\ncrm0 = connect crm\n\nfunction sync({params}) {{\n{body}}}\n\nlisten to crm0-[:Deal]-> fire sync\n");
    let landing = crate::env::object_of(vec![
        ("recordId", Js::str("deal-1")),
        ("recordType", Js::str("Deal")),
        ("fields", crate::env::object_of(vec![("id", Js::str("deal-1")), ("Name", Js::str("Osprey")), ("Stage", Js::str("Open"))])),
    ]);
    let arrival = crate::env::object_of(vec![("adapterType", Js::str("crm")), ("edge", Js::str("Deal")), ("landing", landing)]);
    let event = crate::env::object_of(vec![("pipelineInputId", Js::str("p")), ("adapterType", Js::str("crm")), ("triggerType", Js::str("arrival")), ("arrival", arrival)]);
    let mut input = json!({
        "entry": "segment", "source": source, "languageVersion": movement_parser::version::LANGUAGE_VERSION, "segmentId": "g1", "serves": [],
        "now": "2026-12-11T12:00:00.000Z", "movementName": "sync", "event": crate::env::encode_plain(&event),
        "catalog": serde_json::from_str::<Json>(CATALOG).unwrap(),
    });
    if let Some(level) = recording {
        input["recording"] = json!({ "level": level });
    }
    let methods = json!(["describe", "resolveEntity", "createRecord", "updateRecord", "deleteRecord", "linkRecords", "unlinkRecords", "getFieldValue"]);
    let calls: RefCell<Vec<(String, Json)>> = RefCell::default();
    let trace: RefCell<Vec<Json>> = RefCell::default();
    let serve = |request: &PendingRequest| match (request.family, request.method.as_str()) {
        ("check", "program") => json!({ "value": { "diagnostics": [], "stamps": [] } }),
        ("adapters", "resolve") => json!({ "value": { "instance": "i1", "adapterType": "crm", "methods": methods } }),
        ("control.cancel", _) => json!({ "value": false }),
        ("locks", "acquire") => json!({ "value": { "token": "k1" } }),
        ("locks", "release") => json!({}),
        ("trace", "append") => {
            let Ok(Js::Array(entries)) = crate::env::decode(&request.args["entries"]) else { panic!("a list of entries") };
            trace.borrow_mut().extend(entries.items().iter().map(crate::env::json_of_js));
            json!({})
        }
        ("adapters", "call") => {
            let method = request.args["method"].as_str().unwrap().to_string();
            let args = match crate::env::decode(&request.args["args"]) {
                Ok(args) => crate::env::json_of_js(&args),
                Err(e) => panic!("{method}'s arguments: {e}"),
            };
            let before = calls.borrow().iter().filter(|(called, _)| *called == method).count();
            calls.borrow_mut().push((method.clone(), args.clone()));
            match script(&method, &args, before) {
                Some(error) => json!({ "value": { "error": error } }),
                None => json!({ "value": { "result": crate::env::encode_plain(&crate::env::js_of_json(&answer(&method, &args))) } }),
            }
        }
        other => panic!("unexpected {other:?}"),
    };
    let mut segment = crate::begin(&input.to_string()).unwrap();
    let mut step = segment.start().unwrap();
    let mut outstanding = std::collections::VecDeque::new();
    let done = loop {
        crate::assert_written_as_through_value(&step);
        match step {
            Step::Done(done) => break done,
            Step::Pending(pending) => {
                outstanding.extend(pending);
                let request = outstanding.pop_front().expect("a request to answer");
                let answer = crate::read_answer(&serve(&request).to_string()).unwrap();
                step = segment.answer(request.id, answer).unwrap();
            }
        }
    };
    Ran { done, calls: calls.into_inner(), trace: trace.into_inner() }
}

/// The first update of the deal is refused as `answer` says; every other
/// call lands.
fn first_update(answer: fn() -> Json) -> impl Fn(&str, &Json, usize) -> Option<Json> {
    move |method, _, before| (method == "updateRecord" && before == 0).then(answer)
}

const HANDLED: &str = "  write d { Stage: \"Closed\" } else (why) {\n    write d { Name: why.Kind, Stage: why.Message }\n  }\n";

#[test]
fn a_declared_refusal_runs_the_handler_and_the_run_completes() {
    let ran = run(HANDLED, None, first_update(legal_hold));
    assert!(ran.completed(), "{}", ran.done);
    assert_eq!(ran.methods(), ["updateRecord", "updateRecord"], "{}", ran.done);
    assert_eq!(ran.sent("updateRecord")[1], json!({ "Name": "LegalHold", "Stage": "Held for case C-7" }));
    assert_eq!(ran.writes(), 1, "the handler's write is the run's one write: {}", ran.done);
}

#[test]
fn why_holds_the_kind_the_sentence_and_the_refused_kinds_own_fields() {
    let ran = run("  write d { Stage: \"Closed\" } else (why) {\n    write d { Name: why }\n  }\n", None, first_update(legal_hold));
    assert_eq!(
        ran.sent("updateRecord")[1]["Name"],
        json!({ "Kind": "LegalHold", "Message": "Held for case C-7", "Rule": "R-12", "Until": null, "Tags": [] }),
        "{}",
        ran.done
    );
}

#[test]
fn a_field_the_module_left_out_is_null_and_a_list_is_empty() {
    let why = |answer: fn() -> Json| {
        let ran = run("  write d { Stage: \"Closed\" } else (why) {\n    write d { Name: why }\n  }\n", None, first_update(answer));
        ran.sent("updateRecord")[1]["Name"].clone()
    };
    let left_out = why(legal_hold);
    assert_eq!((&left_out["Until"], &left_out["Tags"]), (&json!(null), &json!([])), "{left_out}");
    assert_eq!(why(|| refused("LegalHold", json!({ "Tags": ["a", "b"] })))["Tags"], json!(["a", "b"]), "a list the module sent is what it sent");
    assert_eq!(why(|| refused("LegalHold", json!({ "Tags": null })))["Tags"], json!([]), "a list sent as null is empty");
    assert_eq!(
        why(|| refused("LegalHold", json!({ "Until": "2027-01-01", "Other": 1 }))),
        json!({ "Kind": "LegalHold", "Message": "Held for case C-7", "Rule": null, "Until": "2027-01-01", "Tags": [] }),
        "a field no kind declares is not passed on"
    );
    assert_eq!(
        why(|| refused("InvalidTransition", json!({ "From": "Open", "Rule": "R-12" }))),
        json!({ "Kind": "InvalidTransition", "Message": "Held for case C-7", "From": "Open", "To": null }),
        "a field another kind declares is not passed on"
    );
}

#[test]
fn without_a_handler_the_run_fails_exactly_as_today() {
    for recording in [None, Some("none"), Some("places"), Some("values")] {
        let body = "  write d { Stage: \"Closed\" }\n";
        let refused = run(body, recording, first_update(legal_hold));
        let today = run(body, recording, first_update(not_applied));
        refused.failed();
        assert_eq!(refused.done, today.done, "{recording:?}");
        assert_eq!(refused.trace, today.trace, "{recording:?}");
        assert_eq!(refused.calls, today.calls, "{recording:?}");
        assert!(refused.trace.iter().all(|entry| entry.get("refused").is_none()), "{recording:?}: {:?}", refused.trace);
    }
}

#[test]
fn an_undeclared_kind_fails_the_run_naming_module_type_and_kind() {
    let ran = run(HANDLED, None, first_update(|| refused("Frozen", json!({}))));
    let error = ran.failed();
    assert_eq!(error["code"], json!("MOVENG_WRITE_REFUSAL_UNDECLARED"), "{}", ran.done);
    assert_eq!(error["message"], json!("module `crm` refused a write of `Deal` as `Frozen`, which `Deal` does not declare"), "{}", ran.done);
    assert_eq!(ran.methods(), ["updateRecord"], "the handler never ran");
    let traced = run(HANDLED, Some("values"), first_update(|| refused("Frozen", json!({}))));
    assert!(traced.trace.iter().all(|entry| entry.get("refused").is_none()), "{:?}", traced.trace);
}

#[test]
fn an_undeclared_kind_names_the_failed_call_so_a_host_can_say_the_write_was_not_applied() {
    let mut sent = refused("Frozen", json!({}));
    sent["ref"] = json!(7);
    let ran = run(HANDLED, None, move |method, _, before| (method == "updateRecord" && before == 0).then(|| sent.clone()));
    assert_eq!(
        ran.done["failed"]["error"],
        json!({
            "class": "MovementEngineError",
            "code": "MOVENG_WRITE_REFUSAL_UNDECLARED",
            "message": "module `crm` refused a write of `Deal` as `Frozen`, which `Deal` does not declare",
            "refusedBy": 7,
        }),
        "{}",
        ran.done
    );
}

fn many_refused(recording: Option<&str>) -> Ran {
    let names: Vec<String> = (0..60).map(|n| format!("\"m{n}\"")).collect();
    let body = format!("  map([{}], (n) => {{\n    write crm0-[:Deal]-> {{ Name: n }} else (why) {{\n      x = 1\n    }}\n  }})\n", names.join(", "));
    run(&body, recording, |method, _, _| (method == "createRecord").then(legal_hold))
}

#[test]
fn a_handled_refusal_past_the_cap_traces_nothing_at_every_recording() {
    for recording in [None, Some("none"), Some("places"), Some("values")] {
        let ran = many_refused(recording);
        assert!(ran.completed(), "{recording:?}: {}", ran.done);
        let refused = ran.write_entries().into_iter().filter(|entry| entry.get("refused").is_some()).count();
        assert_eq!(refused, 20, "{recording:?}");
        assert_eq!(ran.write_entries().len(), 20, "{recording:?}: every write of this program is refused");
    }
}

#[test]
fn a_not_applied_answer_with_no_kind_fails_the_run() {
    let handled = run(HANDLED, None, first_update(not_applied));
    assert_eq!(handled.methods(), ["updateRecord"], "the handler never ran: {}", handled.done);
    let unhandled = run("  write d { Stage: \"Closed\" }\n", None, first_update(not_applied));
    assert_eq!(handled.failed(), unhandled.failed());
    let empty_kind = run(HANDLED, None, first_update(|| refused("", json!({}))));
    assert_eq!(empty_kind.methods(), ["updateRecord"], "an empty kind is no kind: {}", empty_kind.done);
    empty_kind.failed();
}

#[test]
fn a_may_have_applied_answer_never_reaches_the_handler() {
    let may_have = || {
        let mut error = legal_hold();
        error["detail"]["code"] = json!("write_may_have_applied");
        error
    };
    let ran = run(HANDLED, None, first_update(may_have));
    assert_eq!(ran.methods(), ["updateRecord"], "{}", ran.done);
    let unhandled = run("  write d { Stage: \"Closed\" }\n", None, first_update(may_have));
    assert_eq!(ran.failed(), unhandled.failed());
}

#[test]
fn a_refusal_on_the_find_before_the_write_fails_the_run() {
    let body = "  write crm0-[:Deal]-> { Name: \"Kestrel\" } else (why) {\n    write d { Name: why.Kind }\n  }\n";
    let ran = run(body, None, |method, _, _| (method == "resolveEntity").then(legal_hold));
    assert_eq!(ran.methods(), ["resolveEntity"], "{}", ran.done);
    ran.failed();
}

#[test]
fn a_refusal_on_a_create_reaches_the_handler() {
    let body = "  write crm0-[:Deal]-> { Name: \"Kestrel\" } else (why) {\n    write d { Name: why.Kind }\n  }\n";
    let ran = run(body, None, |method, _, _| (method == "createRecord").then(legal_hold));
    assert!(ran.completed(), "{}", ran.done);
    assert_eq!(ran.methods(), ["resolveEntity", "createRecord", "updateRecord"], "{}", ran.done);
}

#[test]
fn a_handler_may_write_the_same_record_again() {
    let body = "  write d { Stage: \"Closed\" } else (why) {\n    write d { Stage: \"Review\" }\n  }\n";
    let ran = run(body, None, first_update(legal_hold));
    assert!(ran.completed(), "{}", ran.done);
    let ids: Vec<Json> = ran.calls.iter().filter(|(method, _)| method == "updateRecord").map(|(_, args)| args["externalId"].clone()).collect();
    assert_eq!(ids, [json!("deal-1"), json!("deal-1")], "{}", ran.done);
    assert_eq!(ran.sent("updateRecord")[1], json!({ "Stage": "Review" }));
}

#[test]
fn a_refusal_inside_map_is_handled_per_member() {
    let body = "  map([\"a\", \"b\", \"c\"], (n) => {\n    write crm0-[:Deal]-> { Name: n } else (why) {\n      fail(why.Message)\n    }\n  }, { onError: \"warn\" })\n";
    let ran = run(body, None, |method, args, _| (method == "createRecord" && args["fields"]["Name"] == json!("b")).then(legal_hold));
    assert!(ran.completed(), "{}", ran.done);
    assert_eq!(ran.writes(), 2, "{}", ran.done);
    let warned: Vec<&Json> = ran.trace.iter().filter(|entry| entry["code"] == json!("MOVENG_COLLECTION_MEMBER_FAILED")).collect();
    assert_eq!(warned.len(), 1, "{:?}", ran.trace);
    assert!(warned[0]["message"].as_str().unwrap().ends_with("MOVENG_ERROR: Held for case C-7"), "{:?}", warned);
}

#[test]
fn a_bound_write_after_a_handler_that_finished_is_absent() {
    let body = "  e = write d { Stage: \"Closed\" } else (why) {\n    x = 1\n  }\n  write d { Name: e }\n";
    let ran = run(body, None, first_update(legal_hold));
    assert!(ran.completed(), "{}", ran.done);
    assert_eq!(ran.sent("updateRecord")[1], json!({ "Name": null }), "{}", ran.done);
}

#[test]
fn a_return_inside_a_handler_returns_from_the_function() {
    for body in [
        "  write d { Stage: \"Closed\" } else (why) {\n    return 1\n  }\n  write d { Name: \"after\" }\n",
        "  e = write d { Stage: \"Closed\" } else (why) {\n    return 1\n  }\n  write d { Name: \"after\" }\n",
    ] {
        let ran = run(body, None, first_update(legal_hold));
        assert!(ran.completed(), "{}", ran.done);
        assert_eq!(ran.methods(), ["updateRecord"], "nothing after the return runs: {body}");
    }
}

#[test]
fn a_refusal_on_a_write_with_two_parents_reaches_the_handler() {
    let body = "  e = write crm0-[:Deal]-> { Name: \"Kestrel\" }\n  write (d-[:Notes]->, e-[:Notes]->) { Text: \"long\" } else (why) {\n    write d { Name: why.Limit }\n  }\n";
    let ran = run(body, None, |method, args, _| {
        (method == "createRecord" && args["recordType"] == json!("Note")).then(|| refused("TooLong", json!({ "Limit": 140 })))
    });
    assert!(ran.completed(), "{}", ran.done);
    assert_eq!(ran.sent("updateRecord"), [json!({ "Name": 140 })], "{}", ran.done);
}

#[test]
fn a_refusal_on_an_update_in_place_reaches_the_handler() {
    let body = "  write d { Stage: \"Closed\" } else (why) {\n    write d { Name: why.From ?? why.Kind }\n  }\n";
    let ran = run(body, None, first_update(|| refused("InvalidTransition", json!({ "From": "Open", "To": "Closed" }))));
    assert!(ran.completed(), "{}", ran.done);
    assert_eq!(ran.sent("updateRecord")[1], json!({ "Name": "Open" }), "{}", ran.done);
}

#[test]
fn a_handled_refusal_is_traced_as_refused_at_every_recording() {
    let body = "  write d { Stage: \"Closed\" } else (why) {\n    x = 1\n  }\n";
    for recording in [None, Some("none"), Some("places"), Some("values")] {
        let ran = run(body, recording, first_update(legal_hold));
        assert!(ran.completed(), "{recording:?}: {}", ran.done);
        let refused: Vec<&Json> = ran.write_entries().into_iter().filter(|entry| entry.get("refused").is_some()).collect();
        assert_eq!(refused.len(), 1, "{recording:?}: {:?}", ran.trace);
        assert_eq!(ran.write_entries().len(), 1, "one entry for the write, never a second: {recording:?}: {:?}", ran.trace);
        assert_eq!(refused[0]["refused"], json!("LegalHold"));
        assert_eq!(refused[0]["outcome"], json!("failed"));
        assert!(refused[0].get("writeIndex").is_none(), "{:?}", refused[0]);
        assert_eq!(ran.writes(), 0, "{recording:?}");
        if recording == Some("values") {
            assert_eq!(refused[0]["error"]["value"], json!("Remote adapter error for method \"updateRecord\": write_not_applied (LegalHold) — Held for case C-7"), "{:?}", refused[0]);
        } else {
            assert!(refused[0].get("error").is_none(), "{recording:?}: {:?}", refused[0]);
        }
    }
}

#[test]
fn a_handled_refusal_s_entry_is_exactly_this() {
    let body = "  write d { Stage: \"Closed\" } else (why) {\n    x = 1\n  }\n";
    let entry = |recording| run(body, recording, first_update(legal_hold)).write_entries().into_iter().next().cloned().expect("a write entry");
    assert_eq!(entry(None), json!({ "kind": "write", "outcome": "failed", "refused": "LegalHold" }));
    let mut values = entry(Some("values"));
    assert!(values["place"]["file"].as_str().is_some_and(|file| file.starts_with("sha256:")), "{values}");
    values["place"]["file"] = json!("sha256:…");
    assert_eq!(
        values,
        json!({
            "kind": "write", "outcome": "failed", "refused": "LegalHold",
            "error": { "value": "Remote adapter error for method \"updateRecord\": write_not_applied (LegalHold) — Held for case C-7" },
            "address": "s0", "place": { "file": "sha256:…", "line": 6, "col": 3 },
        })
    );
}
