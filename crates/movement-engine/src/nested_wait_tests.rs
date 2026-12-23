//! A function that waits, called inside an expression: the run parks in the
//! callee's body and its resume hands the callee's value back to the
//! expression, whether the function is called by its own name or through a
//! name bound to it. The checker's word on such a program is not asked here
//! (the host answers the check with no findings).

use serde_json::{Value as Json, json};

use crate::executor::{PendingRequest, Step};

const CATALOG: &str = r#"{"adapters":{},"credentials":{},"plugins":{}}"#;

const SLOW: &str = "function slow(u: <text>): <text> {\n  await sleep(1h)\n  return u\n}\n";

fn input(source: &str, resume: Option<&Json>) -> Json {
    let mut input = json!({
        "entry": "segment", "source": source, "languageVersion": movement_parser::version::LANGUAGE_VERSION, "segmentId": "g1",
        "serves": ["park.sink.commitTimerPark"], "now": "2026-12-23T12:00:00.000Z", "event": null, "movementName": "Go",
        "recordsReturned": true, "args": [], "recording": { "level": "none" }, "catalog": serde_json::from_str::<Json>(CATALOG).unwrap(),
    });
    if let Some(state) = resume {
        input["resume"] = json!({ "state": state });
    }
    input
}

/// A segment driven to its end: its `done`, and the state of the timer park it committed.
fn drive(input: Json) -> (Json, Option<Json>) {
    let mut segment = crate::begin(&input.to_string()).unwrap();
    let mut parked = None;
    let mut step = segment.start().unwrap();
    let mut outstanding = std::collections::VecDeque::<PendingRequest>::new();
    loop {
        match step {
            Step::Done(done) => return (done, parked),
            Step::Pending(pending) => {
                outstanding.extend(pending);
                let request = outstanding.pop_front().expect("a request to answer");
                let value = match (request.family, request.method.as_str()) {
                    ("check", "program") => json!({ "value": { "diagnostics": [], "stamps": [] } }),
                    ("control.cancel", _) => json!({ "value": false }),
                    ("trace", "append") => json!({}),
                    ("clock", "now") => json!({ "value": { "nowIso": "2026-12-23T12:00:00.000Z" } }),
                    ("park.sink", "commitTimerPark") => {
                        parked = Some(request.args["state"].clone());
                        json!({})
                    }
                    other => panic!("unexpected {other:?}"),
                };
                step = segment.answer(request.id, crate::read_answer(&value.to_string()).unwrap()).unwrap();
            }
        }
    }
}

/// The run parks, then its resume returns what `Go` returns.
fn parked_then_resumed(body: &str) -> Json {
    let source = format!("{SLOW}function Go(): <boolean> {{\n{body}\n  return x\n}}\n");
    let (done, parked) = drive(input(&source, None));
    assert_eq!(done["result"]["parked"], json!(true), "{body}: {done}");
    let state = parked.unwrap_or_else(|| panic!("{body}: no timer park committed: {done}"));
    let (done, again) = drive(input(&source, Some(&state)));
    assert!(again.is_none(), "{body}: parked again: {done}");
    done["result"].get("returned").cloned().unwrap_or_else(|| panic!("{body}: no value returned: {done}"))
}

#[test]
fn a_function_that_waits_called_inside_an_expression_resumes_with_its_value() {
    assert_eq!(parked_then_resumed("  x = slow(\"a\") == \"a\""), json!(true));
}

#[test]
fn a_function_that_waits_called_through_a_name_inside_an_expression_resumes_with_its_value() {
    assert_eq!(parked_then_resumed("  f = slow\n  x = f(\"a\") == \"a\""), json!(true));
}
