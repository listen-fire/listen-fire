//! When the run's trace reaches its host (`traceHandOver`), through the
//! segment wire: held by default, until just before the engine's next other
//! request, the end of the segment, or `maxHeldTraceEntries` entries; after
//! each statement when the host asks for it.

use serde_json::{Value as Json, json};
use sha2::Digest;

use crate::executor::{PendingRequest, Step};
use crate::js::Js;

/// One request as the host saw it: `trace.append` with how many entries it
/// carried and whether it closed the segment, an adapter call by its own
/// method, any other by its family and method.
#[derive(Debug, Clone, PartialEq)]
enum Seen {
    Append { entries: usize, closing: bool },
    Other(String),
}

fn entries_of(request: &PendingRequest) -> Vec<Json> {
    let Ok(Js::Array(entries)) = crate::env::decode(&request.args["entries"]) else { panic!("a list of entries") };
    entries.items().iter().map(crate::env::json_of_js).collect()
}

/// A segment of `input` driven to its end, every request answered in the
/// order asked, a write landing: its `done`, what was asked, and every entry
/// handed over.
fn drive(input: &Json) -> (Json, Vec<Seen>, Vec<Json>) {
    let mut segment = crate::begin(&input.to_string()).unwrap();
    let mut step = segment.start().unwrap();
    let mut outstanding = std::collections::VecDeque::new();
    let (mut seen, mut trace) = (Vec::new(), Vec::new());
    loop {
        match step {
            Step::Done(done) => return (done, seen, trace),
            Step::Pending(pending) => {
                outstanding.extend(pending);
                let request: PendingRequest = outstanding.pop_front().expect("a request to answer");
                let answer = match (request.family, request.method.as_str()) {
                    ("trace", "append") => {
                        let entries = entries_of(&request);
                        seen.push(Seen::Append { entries: entries.len(), closing: request.args["closing"] == json!(true) });
                        trace.extend(entries);
                        json!({})
                    }
                    ("check", "program") => json!({ "value": { "diagnostics": [], "stamps": [] } }),
                    ("control.cancel", _) => json!({ "value": false }),
                    ("adapters", "resolve") => json!({ "value": { "instance": "i1", "adapterType": "crm", "methods": ["describe", "resolveEntity", "createRecord"] } }),
                    ("adapters", "call") => {
                        let method = request.args["method"].as_str().unwrap().to_string();
                        let args = crate::env::json_of_js(&crate::env::decode(&request.args["args"]).unwrap());
                        let landed = crate::write_refusal_tests::landed(&method, &args);
                        seen.push(Seen::Other(method));
                        json!({ "value": { "result": crate::env::encode_plain(&crate::env::js_of_json(&landed)) } })
                    }
                    ("park.sink", "commitSuspension") => json!({}),
                    other => panic!("unexpected {other:?}"),
                };
                if request.family != "trace" && request.family != "adapters" || request.method == "resolve" {
                    seen.push(Seen::Other(format!("{}.{}", request.family, request.method)));
                }
                step = segment.answer(request.id, crate::read_answer(&answer.to_string()).unwrap()).unwrap();
            }
        }
    }
}

/// `n` statements at the run's own level, each an `if` whose arm runs:
/// each traces one `gate`.
fn ifs(n: usize) -> String {
    "  if 1 < 2 {\n    a = 1\n  }\n".repeat(n)
}

/// `body` as an arrival's handler on `crm0`'s `Deal`, which may write.
fn handler_input(body: &str) -> Json {
    let source = format!("import {{ crm }} from adapters\n\ncrm0 = connect crm\n\nfunction sync(d: <crm0-[:Deal]->>) {{\n{body}}}\n\nlisten to crm0-[:Deal]-> fire sync\n");
    let landing = crate::env::object_of(vec![
        ("recordId", Js::str("deal-1")),
        ("recordType", Js::str("Deal")),
        ("fields", crate::env::object_of(vec![("id", Js::str("deal-1")), ("Name", Js::str("Osprey")), ("Stage", Js::str("Open"))])),
    ]);
    let arrival = crate::env::object_of(vec![("adapterType", Js::str("crm")), ("edge", Js::str("Deal")), ("landing", landing)]);
    let event = crate::env::object_of(vec![("pipelineInputId", Js::str("p")), ("adapterType", Js::str("crm")), ("triggerType", Js::str("arrival")), ("arrival", arrival)]);
    json!({
        "entry": "segment", "source": source, "languageVersion": movement_parser::version::LANGUAGE_VERSION, "segmentId": "g1", "serves": [],
        "now": "2026-12-11T12:00:00.000Z", "movementName": "sync", "event": crate::env::encode_plain(&event),
        "catalog": serde_json::from_str::<Json>(crate::write_refusal_tests::CATALOG).unwrap(),
    })
}

/// `body` as a function the run fires with no arguments, which nothing can
/// cancel: it asks nothing of the host but what it hands over.
fn pure_input(body: &str) -> Json {
    json!({
        "entry": "segment", "source": format!("function Go() {{\n{body}}}\n"), "languageVersion": movement_parser::version::LANGUAGE_VERSION,
        "segmentId": "g1", "serves": ["park.sink.commitSuspension"], "now": "2026-12-27T12:00:00.000Z", "event": null, "movementName": "Go", "args": [],
        "cancellable": false, "catalog": { "adapters": {}, "credentials": {}, "plugins": {} },
    })
}

fn appends(seen: &[Seen]) -> Vec<(usize, bool)> {
    seen.iter()
        .filter_map(|s| match s {
            Seen::Append { entries, closing } => Some((*entries, *closing)),
            Seen::Other(_) => None,
        })
        .collect()
}

fn gates(trace: &[Json]) -> usize {
    trace.iter().filter(|entry| entry["kind"] == json!("gate")).count()
}

const WRITE: &str = "  c = write crm0-[:Deal]-> { Name: \"Osprey\" }\n";

/// Where the write's requests start: the last resolution, of the connection
/// it writes through (the first is the arrival's, before any statement).
fn write_starts(seen: &[Seen]) -> usize {
    let resolved = seen.iter().rposition(|s| *s == Seen::Other("adapters.resolve".into())).expect("a resolution");
    assert!(seen[resolved..].contains(&Seen::Other("createRecord".into())), "{seen:?}");
    resolved
}

#[test]
fn several_ifs_then_a_write_hand_over_once_before_the_write() {
    let (done, seen, trace) = drive(&handler_input(&format!("{}{WRITE}", ifs(3))));
    assert!(done.get("result").is_some(), "{done}");
    assert_eq!(appends(&seen), [(3, false)], "{seen:?}");
    let handed = seen.iter().position(|s| matches!(s, Seen::Append { .. })).unwrap();
    // Just before the write's first request: the resolution of the connection it writes through.
    let next = seen[handed + 1..].iter().find(|s| **s != Seen::Other("control.cancel.cancelled".into()));
    assert_eq!(next, Some(&Seen::Other("adapters.resolve".into())), "{seen:?}");
    assert!(handed < write_starts(&seen), "{seen:?}");
    assert_eq!(gates(&trace), 3);
}

#[test]
fn after_each_statement_when_the_host_asks_for_it() {
    let mut input = handler_input(&format!("{}{WRITE}", ifs(3)));
    input["traceHandOver"] = json!("eachStatement");
    let (done, seen, _) = drive(&input);
    assert!(done.get("result").is_some(), "{done}");
    assert_eq!(appends(&seen), [(1, false), (1, false), (1, false)], "{seen:?}");
    let last = seen.iter().rposition(|s| matches!(s, Seen::Append { .. })).unwrap();
    assert!(last < write_starts(&seen), "{seen:?}");
}

#[test]
fn held_is_what_a_host_that_names_no_hand_over_gets() {
    let mut input = handler_input(&format!("{}{WRITE}", ifs(3)));
    let (_, by_default, _) = drive(&input);
    input["traceHandOver"] = json!("held");
    let (_, asked, _) = drive(&input);
    assert_eq!(by_default, asked);
}

#[test]
fn more_ifs_than_the_number_hand_over_each_time_it_is_reached_then_as_the_segment_ends() {
    let (done, seen, trace) = drive(&pure_input(&ifs(300)));
    assert!(done.get("result").is_some(), "{done}");
    assert_eq!(appends(&seen), [(256, false), (44, true)], "{seen:?}");
    assert_eq!(gates(&trace), 300);
}

#[test]
fn the_number_is_the_hosts_to_override() {
    let mut input = pure_input(&ifs(5));
    input["maxHeldTraceEntries"] = json!(2);
    let (_, seen, _) = drive(&input);
    assert_eq!(appends(&seen), [(2, false), (2, false), (1, true)], "{seen:?}");
}

#[test]
fn an_unknown_hand_over_and_a_number_of_0_are_refused() {
    let mut unknown = pure_input(&ifs(1));
    unknown["traceHandOver"] = json!("sometimes");
    let (done, seen, _) = drive(&unknown);
    assert_eq!(done, json!({ "declined": "trace_hand_over_unknown" }));
    assert!(seen.is_empty(), "{seen:?}");
    let mut zero = pure_input(&ifs(1));
    zero["maxHeldTraceEntries"] = json!(0);
    let (done, seen, _) = drive(&zero);
    assert_eq!(done, json!({ "declined": "max_held_trace_entries_zero" }));
    assert!(seen.is_empty(), "{seen:?}");
}

/// The step limit stops the run partway through its `if`s: what it held
/// goes as the segment ends, every entry a host asking after each statement
/// is handed.
#[test]
fn a_failure_hands_over_what_was_held() {
    let mut input = pure_input(&ifs(10));
    input["limits"] = json!({ "maxSteps": 15 });
    let (done, seen, trace) = drive(&input);
    let failed = done.pointer("/thrown/code").or_else(|| done.pointer("/failed/error/code"));
    assert_eq!(failed, Some(&json!("MOVENG_LIMIT_STEPS")), "{done}");
    input["traceHandOver"] = json!("eachStatement");
    let (_, each_seen, each_trace) = drive(&input);
    assert!(appends(&each_seen).len() > 1, "{each_seen:?}");
    assert_eq!(appends(&seen), [(each_trace.len(), true)], "{seen:?}");
    assert_eq!(trace, each_trace);
}

/// A run suspended before its fourth statement hands over the three
/// statements' entries before it commits the suspension.
#[test]
fn a_park_hands_over_what_was_held() {
    let mut input = pure_input(&ifs(5));
    input["suspendAt"] = json!(["s3"]);
    let (done, seen, trace) = drive(&input);
    assert_eq!(done.pointer("/result/parked"), Some(&json!(true)), "{done}");
    let committed = seen.iter().position(|s| *s == Seen::Other("park.sink.commitSuspension".into())).expect("a suspension");
    assert!(matches!(seen[..committed], [.., Seen::Append { entries: 3, closing: false }]), "{seen:?}");
    // The park's own entry (a false `gate`, with no recording) goes as the segment ends.
    assert!(matches!(seen[committed..], [.., Seen::Append { entries: 1, closing: true }]), "{seen:?}");
    input["traceHandOver"] = json!("eachStatement");
    let (_, _, each_trace) = drive(&input);
    assert_eq!(trace, each_trace);
}

/// Each `trace.append`'s entries exactly as they cross the wire (the file's
/// hash written `FILE`), a run of `input` that asks nothing else.
fn wire_lists(input: &Json) -> Vec<String> {
    let file = crate::recording::file_hash(input["source"].as_str().unwrap());
    let mut segment = crate::begin(&input.to_string()).unwrap();
    let mut step = segment.start().unwrap();
    let mut outstanding = std::collections::VecDeque::new();
    let mut lists = Vec::new();
    loop {
        match step {
            Step::Done(done) => {
                assert!(done.pointer("/result").is_some(), "{done}");
                return lists;
            }
            Step::Pending(pending) => {
                outstanding.extend(pending);
                let request: PendingRequest = outstanding.pop_front().expect("a request to answer");
                let answer = match (request.family, request.method.as_str()) {
                    ("trace", "append") => {
                        lists.push(request.args["entries"].to_string().replace(&file, "FILE"));
                        json!({})
                    }
                    ("check", "program") => json!({ "value": { "diagnostics": [], "stamps": [] } }),
                    other => panic!("unexpected {other:?}"),
                };
                step = segment.answer(request.id, crate::read_answer(&answer.to_string()).unwrap()).unwrap();
            }
        }
    }
}

/// An `if`'s entries, and the statements' around them, cross the wire as
/// these very bytes at each recording level, under either hand-over.
#[test]
fn an_if_crosses_the_wire_as_the_same_bytes_at_each_level() {
    let body = "  x = 3\n  y = \"a\"\n  if x > 2 && y == \"a\" {\n    a = 1\n  } else if x > 5 {\n    a = 2\n  }\n  if x > 5 {\n    a = 3\n  }\n";
    let handed = |level: Option<&str>, hand_over: &str| {
        let mut input = pure_input(body);
        input["traceHandOver"] = json!(hand_over);
        if let Some(level) = level {
            input["recording"] = json!({ "level": level });
        }
        wire_lists(&input)
    };
    let gate = |outcome: bool| format!(r#"["o",[["kind","gate"],["outcome",{outcome}]]]"#);
    assert_eq!(handed(None, "held"), [format!(r#"["l",[{},{}]]"#, gate(true), gate(false))]);
    assert_eq!(handed(None, "eachStatement"), [format!(r#"["l",[{}]]"#, gate(true)), format!(r#"["l",[{}]]"#, gate(false))]);
    // The recorded lists are long: each is pinned by how many lists it
    // crossed in and the SHA-256 of their bytes, one list a line.
    let pinned = [
        (Some("places"), "held", 1, "7d84f902ba44e56052cb82fc813343a3ec9631448fafe8b19a9da57e269eef56"),
        (Some("places"), "eachStatement", 2, "8bc273c37cf05d7a5898e042e5dbd10d9d54673b555e8214de8660dbf6703cd5"),
        (Some("values"), "held", 1, "7f129bf177114831267dbc5d07418555f6f7d411e0a2552c422debfd28e1f602"),
        (Some("values"), "eachStatement", 2, "bc740ae335f5ae895bfdcdefd5359e19f6d28e46fe4c44fc356389c47e38d36d"),
    ];
    for (level, hand_over, lists, digest) in pinned {
        let handed = handed(level, hand_over);
        let hex: String = sha2::Sha256::digest(handed.join("\n").as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect();
        assert_eq!((handed.len(), hex.as_str()), (lists, digest), "{level:?} {hand_over}: {handed:?}");
    }
}
