//! A run that nests too deep, through the segment wire: a function that
//! calls itself without end stops at the call depth limit, by name, however
//! high the limit; an expression as deep as the parser takes runs to its
//! value; one deeper is refused before it runs. None ends the process.

use serde_json::{Value as Json, json};

use crate::executor::{PendingRequest, Step};

/// `functions`, then `Go` with `body`, run with no event, nothing to cancel.
fn input(functions: &str, body: &str) -> Json {
    json!({
        "entry": "segment", "source": format!("{functions}function Go() {{\n{body}}}\n"), "languageVersion": movement_parser::version::LANGUAGE_VERSION,
        "segmentId": "g1", "serves": [], "now": "2026-12-29T12:00:00.000Z", "event": null, "movementName": "Go", "args": [],
        "recordsReturned": true, "cancellable": false, "catalog": { "adapters": {}, "credentials": {}, "plugins": {} },
    })
}

/// A segment of `input` driven to its end, with the room a host gives each
/// step (lf's segment does the same): its `done`.
pub(crate) fn drive(input: &Json) -> Json {
    let input = input.to_string();
    crate::deep::with_room(move || {
        let mut segment = crate::begin(&input).unwrap();
        let mut step = segment.start().unwrap();
        let mut outstanding = std::collections::VecDeque::new();
        loop {
            match step {
                Step::Done(done) => return done,
                Step::Pending(pending) => {
                    outstanding.extend(pending);
                    let request: PendingRequest = outstanding.pop_front().expect("a request to answer");
                    let answer = match (request.family, request.method.as_str()) {
                        ("check", "program") => json!({ "value": { "diagnostics": [], "stamps": [] } }),
                        ("trace", "append") => json!({}),
                        other => panic!("unexpected {other:?}"),
                    };
                    step = segment.answer(request.id, crate::read_answer(&answer.to_string()).unwrap()).unwrap();
                }
            }
        }
    })
}

const DOWN: &str = "function down(n: <number>): <number> {\n  return down(n + 1)\n}\n\n";
const DOWN_IN_A_SUM: &str = "function down(n: <number>): <number> {\n  return 1 + down(n + 1)\n}\n\n";

#[test]
fn a_function_calling_itself_without_end_stops_at_the_call_depth_limit() {
    for (functions, limit) in [(DOWN, 3), (DOWN, 1500), (DOWN_IN_A_SUM, 1500)] {
        let mut limited = input(functions, "  return down(0)\n");
        limited["maxCallDepth"] = json!(limit);
        let done = drive(&limited);
        let error = &done["failed"]["error"];
        assert_eq!(error["class"], json!("CallDepthExceeded"), "{limit}: {done}");
        assert_eq!(error["limit"], json!(limit), "{done}");
        let chain = error["chain"].as_array().expect("the calls the run was inside");
        assert_eq!(chain.len(), limit + 2, "the run's own movement, each call it is inside, then the refused one");
        assert_eq!(chain[0], json!("Go"));
        assert!(chain[1..].iter().all(|name| name == "down"), "{chain:?}");
    }
}

/// `term` joined by `+`, `terms` times.
fn sum(term: &str, terms: usize) -> String {
    vec![term; terms].join(" + ")
}

#[test]
fn an_expression_as_deep_as_the_parser_takes_runs_to_its_value() {
    let returned = |body: String| {
        let done = drive(&input("", &body));
        done["result"]["returned"].clone()
    };
    assert_eq!(returned(format!("  a = {}\n  return a\n", sum("1", 1024))), json!(1024.0));
    assert_eq!(returned(format!("  x = 2\n  a = {}\n  return a\n", sum("x", 1024))), json!(2048.0));
    assert_eq!(returned(format!("  x = 2\n  a = {}x + 1{}\n  return a\n", "(".repeat(120), ")".repeat(120))), json!(3.0));
    assert_eq!(returned(format!("  x = 2\n  a = {}x{}\n  return a\n", "[".repeat(120), "]".repeat(120)))[1][0][1][0][0], json!("l"));
}

#[test]
fn an_expression_deeper_than_the_parser_takes_is_refused_before_it_runs() {
    let refused = [(format!("  a = {}\n  return a\n", sum("1", 1025)), "chain too long"), (format!("  x = 2\n  a = {}x{}\n  return a\n", "(".repeat(129), ")".repeat(129)), "nesting too deep")];
    for (body, why) in refused {
        let done = drive(&input("", &body));
        let error = &done["failed"]["error"];
        assert_eq!(error["code"], json!("MOVENG_RUNTIME"), "{done}");
        assert!(error["message"].as_str().unwrap().contains(why), "{done}");
        assert_eq!(done["failed"]["result"]["writes"], json!(["l", []]), "{done}");
    }
}
