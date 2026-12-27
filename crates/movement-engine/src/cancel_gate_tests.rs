//! When a run its host can cancel asks whether it was cancelled
//! (crate::cancel_gate), through the segment wire, the host answering each
//! request: at most `cancelCheckEvery` statements run between two asks, no
//! request leaves the run after the ask that follows a cancel, and a run
//! cancelled while it waited stops before its first statement on waking.

use std::cell::Cell;
use std::rc::Rc;

use serde_json::{Value as Json, json};

use crate::executor::{PendingRequest, Step};

/// A segment of `input` driven to its end, each request answered by `host`
/// in the order asked: its `done`, and what was asked, by its family and
/// method (an adapter call by its own method).
fn drive(input: &Json, mut host: impl FnMut(&PendingRequest) -> Json) -> (Json, Vec<String>) {
    let mut segment = crate::begin(&input.to_string()).unwrap();
    let mut step = segment.start().unwrap();
    let mut outstanding = std::collections::VecDeque::new();
    let mut seen = Vec::new();
    loop {
        match step {
            Step::Done(done) => return (done, seen),
            Step::Pending(pending) => {
                outstanding.extend(pending);
                let request = outstanding.pop_front().expect("a request to answer");
                let method = request.args.get("method").and_then(Json::as_str).unwrap_or("").to_string();
                seen.push(if method.is_empty() { format!("{}.{}", request.family, request.method) } else { method });
                let answer = host(&request);
                step = segment.answer(request.id, crate::read_answer(&answer.to_string()).unwrap()).unwrap();
            }
        }
    }
}

/// How many `statement` entries a `trace.append` hands over.
fn statements_in(request: &PendingRequest) -> usize {
    let entries = crate::env::json_of_js(&crate::env::decode(&request.args["entries"]).unwrap());
    entries.as_array().unwrap().iter().filter(|entry| entry["kind"] == json!("statement")).count()
}

/// The requests every case answers alike; the cancel gate is `cancelled`'s.
fn common(request: &PendingRequest, cancelled: bool) -> Option<Json> {
    match (request.family, request.method.as_str()) {
        ("check", "program") => Some(json!({ "value": { "diagnostics": [], "stamps": [] } })),
        ("control.cancel", _) => Some(json!({ "value": cancelled })),
        ("trace", "append") | ("locks", "release") | ("park.sink", "commitLimitPause") => Some(json!({})),
        ("clock", "now") => Some(json!({ "value": { "nowIso": "2026-12-27T12:00:00.000Z" } })),
        _ => None,
    }
}

/// 100 statements, the 101st a plugin call, then 500 more: none but the call
/// makes a request.
fn counting() -> String {
    format!(
        "import {{ fetchUrl }} from plugins\n\nfunction Go() {{\n  a = 0\n{}  page = fetchUrl(\"stamp\")\n{}  return a\n}}\n",
        "  a = a + 1\n".repeat(99),
        "  a = a + 1\n".repeat(500),
    )
}

fn pure_input(every: Option<u32>) -> Json {
    let mut input = json!({
        "entry": "segment", "source": counting(), "languageVersion": movement_parser::version::LANGUAGE_VERSION, "segmentId": "g1",
        "serves": [], "now": "2026-12-27T12:00:00.000Z", "event": null, "movementName": "Go", "args": [], "recordsReturned": true,
        "recording": { "level": "places" },
        "catalog": { "adapters": {}, "credentials": {}, "plugins": { "fetch_url": {
            "args": ["url"], "requiredArgs": ["url"], "priced": false, "output": { "kind": "value", "type": "text" },
        } } },
    });
    if let Some(every) = every {
        input["cancelCheckEvery"] = json!(every);
    }
    input
}

/// A run of `counting()` whose host stamps the cancel as it answers the
/// clock read that ends the plugin call, or never: how many statements ran
/// after the call's, how many times the gate was asked, and `done`.
fn stamped_after_the_call(every: Option<u32>, stamps: bool) -> (usize, usize, Json) {
    let ran = Rc::new(Cell::new(0));
    let (invoked, stamped) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(false)));
    let counted = ran.clone();
    let (done, seen) = drive(&pure_input(every), move |request| {
        match (request.family, request.method.as_str()) {
            ("trace", "append") => counted.set(counted.get() + statements_in(request)),
            ("llm.transforms", "invoke") => {
                invoked.set(true);
                return json!({ "value": crate::env::encode_plain(&crate::env::js_of_json(&json!({ "text": "page" }))) });
            }
            ("clock", "now") if invoked.get() => stamped.set(stamps),
            _ => {}
        }
        common(request, stamped.get()).unwrap_or_else(|| panic!("unexpected {}.{}", request.family, request.method))
    });
    let asks = seen.iter().filter(|call| call.starts_with("control.cancel")).count();
    (ran.get().saturating_sub(101), asks, done)
}

#[test]
fn by_default_a_run_of_statements_that_make_no_request_stops_within_256_statements_of_a_cancel() {
    let (after, asks, done) = stamped_after_the_call(None, true);
    assert_eq!(done["result"]["cancelled"], json!(true), "{done}");
    assert_eq!(after, 256, "statements that ran after the cancel");
    // The first statement's ask, one before each of the call's three
    // requests (its clock either side), then one 256 statements on, which
    // finds it.
    assert_eq!(asks, 5);
}

#[test]
fn a_check_every_of_1_lets_one_statement_run_after_the_last_ask() {
    let (after, asks, done) = stamped_after_the_call(Some(1), true);
    assert_eq!(done["result"]["cancelled"], json!(true), "{done}");
    // Each of the first 101 statements' asks, the call's but its first
    // request's (asked at its statement); the ask before the clock read
    // that stamped the cancel counts as the last, so one statement runs
    // before the next ask finds it.
    assert_eq!((after, asks), (1, 104));
}

#[test]
fn a_run_nothing_cancels_asks_once_every_256_statements_and_once_as_it_ends() {
    let (after, asks, done) = stamped_after_the_call(None, false);
    assert_eq!(done["result"]["returned"].as_f64(), Some(599.0), "{done}");
    assert_eq!(after, 501);
    // Before the first statement and each of the call's requests, 256
    // statements on, and the last check.
    assert_eq!(asks, 6);
}

#[test]
fn a_check_every_of_0_is_refused() {
    let (done, seen) = drive(&pure_input(Some(0)), |request| common(request, false).unwrap());
    assert_eq!(done, json!({ "declined": "cancel_check_every_zero" }));
    assert!(seen.is_empty());
}

const WRITES_AFTER_A_READ: &str = "import { email, attio } from adapters
inbox = email()
crm = attio()
movement m(msg: <inbox-[:message]->>) {
  s = msg.`subject`
  t = \"${s}!\"
  co = write crm-[:companies]-> {
    unique by (`name`)
    name: t
  }
}";

fn write_input(every: u32) -> Json {
    let schema = |position: &str, collections: Json| {
        json!({ "constructionArgs": [], "schemas": { "": {
            "positions": { position: { "properties": { "subject": "text", "name": "text" }, "edges": {} } },
            "collections": collections, "writableRoots": {},
        } } })
    };
    json!({
        "entry": "segment", "source": WRITES_AFTER_A_READ, "languageVersion": movement_parser::version::LANGUAGE_VERSION, "segmentId": "g1",
        "serves": [], "now": "2026-12-27T12:00:00.000Z", "cancelCheckEvery": every,
        "event": ["o", [["adapterType", "email"], ["triggerType", "webhook"], ["payload", ["o", [["subject", "Acme"]]]]]],
        "catalog": {
            "adapters": { "email": schema("message", json!({})), "attio": schema("company", json!({ "companies": { "target": "company" } })) },
            "credentials": {}, "plugins": {},
        },
    })
}

/// The host stamps the cancel while it answers the read of the subject: the
/// write two statements on never reaches it, however many statements the
/// gate lets run between asks.
#[test]
fn a_write_that_follows_a_cancel_never_reaches_the_host_at_any_check_every() {
    for every in [1, 2, 256, 100_000] {
        let stamped = Rc::new(Cell::new(false));
        let stamp = stamped.clone();
        let (done, seen) = drive(&write_input(every), move |request| {
            if let Some(answer) = common(request, stamp.get()) {
                return answer;
            }
            match (request.family, request.method.as_str(), request.args.get("method").and_then(Json::as_str)) {
                ("adapters", "resolve", _) => json!({ "value": { "instance": "i1", "adapterType": request.args["adapterType"], "methods": [] } }),
                ("adapters", "call", Some("describe")) => json!({ "value": { "result": null } }),
                ("adapters", "call", Some("getFieldValue")) => {
                    stamp.set(true);
                    json!({ "value": { "result": "Acme" } })
                }
                other => panic!("unexpected {other:?} after the cancel"),
            }
        });
        assert_eq!(done["result"]["cancelled"], json!(true), "every {every}: {done}");
        let read = seen.iter().position(|call| call == "getFieldValue").expect("the subject was read");
        let after: Vec<&String> = seen[read + 1..].iter().filter(|call| !call.starts_with("control.cancel") && *call != "trace.append").collect();
        assert!(after.is_empty(), "every {every}: asked after the cancel: {after:?}");
    }
}

const PAGES: &str = "import { fetchUrl } from plugins

function Go() {
  page = fetchUrl(\"a\")
  more = fetchUrl(\"b\")
  return more
}
";

fn pages_input(spend: Json) -> Json {
    json!({
        "entry": "segment", "source": PAGES, "languageVersion": movement_parser::version::LANGUAGE_VERSION, "segmentId": "g1",
        "serves": ["park.sink.commitSuspension", "park.sink.commitLimitPause"],
        "now": "2026-12-27T12:00:00.000Z", "event": null, "movementName": "Go", "recordsReturned": true, "args": [],
        "recording": { "level": "places" }, "spend": spend,
        "catalog": { "adapters": {}, "credentials": {}, "plugins": { "fetch_url": {
            "args": ["url"], "requiredArgs": ["url"], "priced": true, "output": { "kind": "value", "type": "text" },
        } } },
    })
}

/// A host that fetches each page for a dollar, keeps a suspension, and
/// answers the cancel gate with `cancelled`.
fn pages_host(cancelled: bool, suspended: Rc<std::cell::RefCell<Option<Json>>>, statements: Rc<Cell<usize>>) -> impl FnMut(&PendingRequest) -> Json {
    move |request| {
        if (request.family, request.method.as_str()) == ("trace", "append") {
            statements.set(statements.get() + statements_in(request));
        }
        if let Some(answer) = common(request, cancelled) {
            return answer;
        }
        match (request.family, request.method.as_str()) {
            ("llm.transforms", "invoke") => {
                let answer = json!({ "text": "page", "cost": [{ "source": "service:test.fetch", "microdollars": 1_000_000 }] });
                json!({ "value": crate::env::encode_plain(&crate::env::js_of_json(&answer)) })
            }
            ("park.sink", "commitSuspension") => {
                *suspended.borrow_mut() = Some(request.args["state"].clone());
                json!({})
            }
            other => panic!("unexpected {other:?}"),
        }
    }
}

#[test]
fn a_run_cancelled_while_it_waited_stops_before_its_first_statement_on_waking() {
    let suspended = Rc::new(std::cell::RefCell::new(None));
    let spend = |prior: f64| json!({ "priorMicrodollars": prior, "capBaselineMicrodollars": prior, "capMicrodollars": 1_000_000.0 });
    let (done, _) = drive(&pages_input(spend(0.0)), pages_host(false, suspended.clone(), Rc::default()));
    assert_eq!(done["result"]["parked"], json!(true), "{done}");
    let state = suspended.borrow().clone().expect("the run waits at its cap");

    let mut woken = pages_input(spend(1_000_000.0));
    woken["resume"] = json!({ "state": state, "reenter": true });
    let statements = Rc::new(Cell::new(0));
    let (done, seen) = drive(&woken, pages_host(true, Rc::default(), statements.clone()));
    assert_eq!(done["result"]["cancelled"], json!(true), "{done}");
    assert_eq!(statements.get(), 0, "no statement ran: {seen:?}");
    assert!(!seen.iter().any(|call| call == "llm.transforms.invoke"), "{seen:?}");
}
