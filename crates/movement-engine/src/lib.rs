//! The movement engine. A segment runs inside one WASM instance as one
//! future (`executor`); whatever it needs from the world it asks the
//! TypeScript host for, one request at a time or several at once (`host`),
//! and the host answers each by id. `abi` carries that conversation across
//! the boundary.
//!
//! A whole run is the `segment` entry (`run`), which
//! packages/movement-engine/services/movement_engine/rust_engine.ts drives;
//! its expressions are the evaluator's (`eval`, with `stdlib` and `filter`).
//! JavaScript's value semantics are `js`'s, and values cross on `env`'s
//! wire.
//!
//! Natively, a Rust program embeds the engine through [`embed`]: typed run
//! inputs and outcomes, and one trait per host family, over the same
//! segment and requests.

// A list's cells are a `RefCell`; a borrow held across an await would let a
// concurrent member's push panic.
#![deny(clippy::await_holding_refcell_ref)]

pub mod abi;
pub mod address;
mod awaits;
pub mod chunks;
pub mod bindings;
pub mod call;
mod cancel_gate;
#[cfg(test)]
mod cancel_gate_tests;
mod carried;
pub mod check_cache;
#[cfg(test)]
mod check_cache_tests;
mod code;
pub mod collection;
mod combinator;
mod deep;
mod edge_count;
pub use deep::with_room;
pub mod env;
pub mod env_services;
// Native only: the WASM artifact is the JSON boundary, and stays as it is.
#[cfg(not(target_arch = "wasm32"))]
pub mod embed;
pub mod eval;
pub mod executor;
pub mod extract;
pub mod file;
// Native only, as `embed` is: a piece of listen-fire inside another language's file.
#[cfg(not(target_arch = "wasm32"))]
pub mod fragment;
pub mod is_test;
pub mod filter;
pub mod fire;
pub mod flow;
pub mod host;
pub mod js;
pub mod js_date;
pub mod js_string;
pub mod js_regex;
pub mod limits;
pub mod listen_judge;
pub mod listen_landing;
pub mod listen_walk;
pub mod marks;
pub mod ledger;
pub mod local;
mod nested;
pub mod node;
mod prepared;
mod list_builtins;
mod number;
pub mod random;
mod text_builtins;
mod url_builtins;
pub mod order_limit;
pub mod park;
pub mod plugin;
pub mod program;
pub mod reading;
mod resume;
pub mod record;
pub mod recording;
pub mod run;
pub mod stamp;
pub mod stdlib;
pub mod still_runs;
pub mod trace;
#[cfg(test)]
mod trace_hand_over_tests;
pub mod traverse;
pub mod unique;
pub mod url_parts;
pub mod verbs;
mod waits;
pub mod waiting_fires;
pub mod write;
#[cfg(test)]
pub(crate) mod write_refusal_tests;
#[cfg(test)]
mod optional_parameter_tests;
#[cfg(test)]
mod list_function_tests;
#[cfg(test)]
mod nested_wait_tests;
#[cfg(test)]
mod walk_head_call_tests;
#[cfg(test)]
mod plugin_binding_tests;
#[cfg(test)]
mod write_warnings_tests;
#[cfg(test)]
mod stamp_tests;
#[cfg(test)]
mod is_where_tests;
#[cfg(test)]
mod is_walk_tests;
#[cfg(test)]
mod written_types_tests;
#[cfg(test)]
mod union_link_tests;
#[cfg(test)]
mod link_ends_tests;
#[cfg(test)]
mod random_place_tests;
#[cfg(test)]
mod list_scaling_tests;
#[cfg(test)]
mod run_depth_tests;

use serde_json::Value as Json;
#[cfg(test)]
use serde_json::json;

use executor::{Answer, HostError, ProtocolError, Segment};
#[cfg(test)]
use executor::join_all;
#[cfg(test)]
use host::{Family, Request};

/// A step's JSON as the ABI writes it, held to what the `Value` path
/// (`to_value`, then `to_vec`) wrote before `to_sorted_json` wrote straight.
#[cfg(test)]
pub(crate) fn assert_written_as_through_value(step: &executor::Step) {
    let through_value = serde_json::to_vec(&serde_json::to_value(step).unwrap()).unwrap();
    assert!(movement_parser::to_sorted_json(step) == through_value, "a step's sorted JSON moved: {step:?}");
}

/// The segment `start`'s input asks for, by its `entry`:
///
/// - `segment`: a run, executed whole (crate::run says what it runs);
/// - `walk`: a segment's input plus `connection` and `hops`, a listen's
///   earlier hops walked through the program's connections, and the
///   records they land on (crate::listen_walk).
///
/// Two probes exist in test builds only, so they never ship: `echo` issues
/// each of `requests` (`{family, method, args}`) at once and finishes with
/// `{answers}`, each in the answer envelope it came in; `panic` panics with
/// `message` on the first poll.
pub fn begin(input_text: &str) -> Result<Segment, ProtocolError> {
    // A lone surrogate's escape is U+FFFD (crate::js_string).
    let input_text = &js_string::read_json_text(input_text);
    let input: Json = serde_json::from_str(input_text).map_err(|e| ProtocolError(format!("the input is not JSON: {e}")))?;
    match input.get("entry").and_then(Json::as_str) {
        #[cfg(test)]
        Some("echo") => {
            let requests = input
                .get("requests")
                .and_then(Json::as_array)
                .ok_or_else(|| ProtocolError("an echo needs `requests`, an array".into()))?
                .iter()
                .map(echo_request)
                .collect::<Result<Vec<_>, _>>()?;
            Ok(Segment::new(|host| async move {
                let answers = join_all(requests.into_iter().map(|request| host.request(request)).collect()).await;
                json!({ "answers": answers.iter().map(answer_envelope).collect::<Vec<_>>() })
            }))
        }
        Some("segment") => {
            let segment: run::SegmentInput =
                serde_json::from_str(input_text).map_err(|e| ProtocolError(format!("a segment's input does not read: {e}")))?;
            Ok(Segment::new(|host| run::segment(host, segment)))
        }
        Some("walk") => {
            let segment: run::SegmentInput =
                serde_json::from_str(input_text).map_err(|e| ProtocolError(format!("a walk's input does not read: {e}")))?;
            let walk: listen_walk::Walk = serde_json::from_str(input_text).map_err(|e| ProtocolError(format!("a walk's input does not read: {e}")))?;
            Ok(Segment::new(|host| listen_walk::segment(host, segment, walk)))
        }
        #[cfg(test)]
        Some("panic") => {
            let message = input.get("message").and_then(Json::as_str).unwrap_or("").to_string();
            Ok(Segment::new(|_host| async move { panic!("{message}") }))
        }
        Some(other) => Err(ProtocolError(format!("no entry `{other}`"))),
        None => Err(ProtocolError("the input names no `entry`".into())),
    }
}

#[cfg(test)]
fn echo_request(request: &Json) -> Result<Request, ProtocolError> {
    let text = |name: &str| {
        request
            .get(name)
            .and_then(Json::as_str)
            .ok_or_else(|| ProtocolError(format!("an echo request needs `{name}`, a string: {request}")))
    };
    let family = text("family")?;
    let family = Family::parse(family).ok_or_else(|| ProtocolError(format!("no host family `{family}`")))?;
    Ok(Request { family, method: text("method")?.to_string(), args: request.get("args").cloned().unwrap_or(Json::Null) })
}

/// An answer's JSON: `{"value": …}`, `{}` for `undefined`, or
/// `{"error": {message, …}}` for a request the host could not serve.
pub fn read_answer(json: &str) -> Result<Answer, ProtocolError> {
    let envelope: Json = js_string::from_json_text(json).map_err(|e| ProtocolError(format!("the answer is not JSON: {e}")))?;
    let Some(object) = envelope.as_object() else {
        return Err(ProtocolError(format!("an answer is an object, not {envelope}")));
    };
    match (object.get("value"), object.get("error"), object.len()) {
        (Some(value), None, 1) => Ok(Ok(Some(value.clone()))),
        (None, None, 0) => Ok(Ok(None)),
        (None, Some(error), 1) if error.get("message").is_some_and(Json::is_string) => {
            Ok(Err(HostError { detail: error.clone() }))
        }
        _ => Err(ProtocolError(format!("an answer is {{value}}, {{}} or {{error: {{message}}}}, not {envelope}"))),
    }
}

#[cfg(test)]
fn answer_envelope(answer: &Answer) -> Json {
    match answer {
        Ok(Some(value)) => json!({ "value": value }),
        Ok(None) => json!({}),
        Err(error) => json!({ "error": error.detail }),
    }
}

#[cfg(test)]
mod tests {
    use movement_parser::lowering::expression::Expression;
    use serde_json::{Value as Json, json};

    use crate::eval::{ErrorClass, EvalError, Evaluator, Prov};
    use crate::{env, env_services, js_string, stdlib};

    /// One expression evaluated against value bindings (`env::read_envelope`),
    /// for the evaluator's unit tests: `{value, provenance}`, `{error: {class,
    /// code?, message}}` or `{fallback: reason}`.
    fn evaluate(expr: &str, bindings: &str) -> Result<Json, String> {
        let expr: Expression = js_string::from_json_text(expr).map_err(|e| format!("the expression does not read: {e}"))?;
        let envelope = env::read_envelope(bindings)?;
        let around = stdlib::Surroundings { services: env_services::current(), now: envelope.now, limits: Default::default() };
        let evaluator = Evaluator::new(&envelope.env, around, envelope.origins);
        Ok(match evaluator.eval_pure(&expr) {
            Ok(result) => json!({
                "value": env::encode_plain(&result.value),
                "provenance": match result.prov {
                    Prov::Binding(name) => json!({ "binding": name }),
                    Prov::Built(trail) => match trail.direct {
                        Some(direct) => json!({ "origins": trail.origins, "direct": direct }),
                        None => json!({ "origins": trail.origins }),
                    },
                },
            }),
            Err(EvalError::Thrown { class, message }) => json!({ "error": match class {
                ErrorClass::Engine(code) => json!({ "class": "MovementEngineError", "code": code, "message": message }),
                ErrorClass::Error => json!({ "class": "Error", "message": message }),
                ErrorClass::RangeError => json!({ "class": "RangeError", "message": message }),
                ErrorClass::TypeError => json!({ "class": "TypeError", "message": message }),
                ErrorClass::Unreproduced => json!({ "class": "MovementEngineError", "code": "MOVENG_UNSUPPORTED", "message": message }),
            } }),
            Err(EvalError::Fallback(reason)) => json!({ "fallback": reason }),
            Err(EvalError::Host(_) | EvalError::CapExceeded(_) | EvalError::Limit(_) | EvalError::CallDepth { .. }) => unreachable!("an evaluation with no reader asks no host"),
        })
    }

    /// `text` parsed and lowered as the TypeScript's `parseMovementExpression`
    /// does, as the JSON the engine is handed.
    fn lowered(text: &str) -> String {
        let tree = movement_parser::parse_expression(text).unwrap();
        let bytes = movement_parser::lowering::lower_json_bytes(&tree.to_string(), text, movement_parser::lowering::Mode::Expression)
            .unwrap_or_else(|e| panic!("{}", String::from_utf8_lossy(&e)));
        String::from_utf8(bytes).unwrap()
    }

    fn eval_with(text: &str, envelope: Json) -> Json {
        evaluate(&lowered(text), &envelope.to_string()).unwrap()
    }

    fn eval(text: &str, bindings: Json) -> Json {
        let bindings: serde_json::Map<String, Json> =
            bindings.as_object().unwrap().iter().map(|(k, v)| (k.clone(), json!({ "value": v }))).collect();
        eval_with(text, json!({ "bindings": bindings }))
    }

    fn value(text: &str, bindings: Json) -> Json {
        let reply = eval(text, bindings);
        reply.get("value").cloned().unwrap_or_else(|| panic!("{text}: {reply}"))
    }

    #[test]
    fn the_lowered_shape_reads_back_as_it_was_written() {
        for text in [
            "a % b * c",
            "IF x THEN \"t\" ELSE CONCAT(\"a\", y) END",
            "{ type: \"section\", ...m, n: [1, ...xs] }",
            "COALESCE(a, DATE.ADD_DAYS(d, -1), NUMBER.FORMAT(n, \"compact\"))",
            "m-[x:Edge { description: \"d\", data: [a, b], tier: \"fast\" }]->.`Field`",
            "COUNT(c-[:deals WHERE stage == \"Seed\"]->)",
        ] {
            let json = lowered(text);
            let expr: movement_parser::lowering::expression::Expression = serde_json::from_str(&json).unwrap();
            assert_eq!(serde_json::to_string(&expr).unwrap(), json, "{text}");
        }
    }

    #[test]
    fn arithmetic_keeps_javascript_semantics() {
        assert_eq!(value("a % b", json!({ "a": -7, "b": 20 })), json!(-7.0));
        assert_eq!(value("a % b", json!({ "a": 7, "b": 0 })), json!(null));
        // NaN and -0 cross the wire as null.
        assert_eq!(value("-x", json!({ "x": "abc" })), json!(null));
        assert_eq!(value("-x", json!({ "x": 0 })), json!(null));
        assert_eq!(value("a + b", json!({ "a": "1", "b": 2 })), json!(3.0));
    }

    #[test]
    fn absence_reads_as_typescript_reads_it() {
        assert_eq!(value("\"said: ${x}!\"", json!({ "x": null })), json!("said: !"));
        assert_eq!(value("\"[${AT(d, k)}]\"", json!({ "d": ["o", [["a", "x"]]], "k": "b" })), json!("[]"));
        assert_eq!(value("x == null", json!({ "x": false })), json!(false));
        assert_eq!(value("x == 0", json!({ "x": "0" })), json!(false));
        assert_eq!(value("IF x THEN \"then\" ELSE \"else\" END", json!({ "x": null })), json!("else"));
        assert_eq!(value("AT(l, -1)", json!({ "l": ["l", [1, 2, 3]] })), json!(3.0));
        assert_eq!(value("AT(l, 0)", json!({ "l": "solo" })), json!("solo"));
        assert_eq!(value("AT(l, 1.5)", json!({ "l": ["l", [1, 2]] })), json!(null));
    }

    /// Nothing crosses by identity: two equal maps from the caller are two
    /// maps.
    #[test]
    fn the_callers_maps_cross_as_copies() {
        let d = json!(["o", [["a", 1]]]);
        assert_eq!(value("d == { a: 1 }", json!({ "d": d })), json!(false));
        assert_eq!(value("[d, d]", json!({ "d": d })), json!(["l", [["o", [["a", 1.0]]], ["o", [["a", 1.0]]]]]));
    }

    #[test]
    fn maps_keep_their_keys_in_the_order_first_set() {
        assert_eq!(value("{ b: 1, a: 2, b: 3 }", json!({})), json!(["o", [["b", 3.0], ["a", 2.0]]]));
        // Keys in the order first set, a number-like key no exception.
        assert_eq!(
            value("{ z: 0, ...m }", json!({ "m": ["o", [["10", true], ["2", false]]] })),
            json!(["o", [["z", 0.0], ["10", true], ["2", false]]])
        );
        let refused = eval("{ ...m }", json!({ "m": 5 }));
        assert_eq!(refused["error"]["code"], "MOVENG_UNSUPPORTED");
        assert_eq!(
            refused["error"]["message"],
            "copying the keys of a number into a map is not supported by the movement engine yet (a spread copies a map's keys or a record's fields — write the value under a key instead (the checker should have caught this))"
        );
        let refused = eval("[...m]", json!({ "m": "x" }));
        assert_eq!(refused["error"]["message"], "'...' splices a list's members into a list, and this value is not a list (string)");
        assert_eq!(value("{ ...m }", json!({ "m": ["o", [["kind", "nope"]]] })), json!(["o", [["kind", "nope"]]]));
        // A dict whose `kind` names a binding's is the dict it is.
        assert_eq!(value("{ ...m }", json!({ "m": ["o", [["kind", "event"]]] })), json!(["o", [["kind", "event"]]]));
    }

    #[test]
    fn provenance_follows_the_typescript_rules() {
        let envelope = json!({
            "bindings": {
                "x": { "value": "a", "provenance": { "origins": [0], "direct": 0 } },
                "y": { "value": null, "provenance": { "origins": [1, 0] } },
                "z": { "value": 2 },
            },
            "origins": 2,
        });
        let prov = |text: &str| eval_with(text, envelope.clone())["provenance"].clone();
        assert_eq!(prov("x"), json!({ "binding": "x" }));
        assert_eq!(prov("IF z THEN x ELSE y END"), json!({ "binding": "x" }));
        assert_eq!(prov("COALESCE(y, x)"), json!({ "binding": "x" }));
        assert_eq!(prov("CONCAT(x, y, z)"), json!({ "origins": [0, 1] }));
        assert_eq!(prov("\"lit\""), json!({ "origins": [2], "direct": 2 }));
        assert_eq!(prov("CONCAT(\"a\", \"b\")"), json!({ "origins": [2, 3] }));
        assert_eq!(prov("x == null"), json!({ "binding": "x" }));
        assert_eq!(prov("UPPER(x)"), json!({ "origins": [0] }));
    }

    #[test]
    fn coalesce_short_circuits() {
        let text = "COALESCE(x, DATE.ADD_DAYS(\"2026-01-01\", 1000000000))";
        assert_eq!(eval_with(text, json!({ "bindings": { "x": { "value": 1 } } }))["value"], json!(1.0));
        let text = "x ?? DATE.ADD_DAYS(\"2026-01-01\", 1000000000)";
        assert_eq!(eval_with(text, json!({ "bindings": { "x": { "value": 1 } } }))["value"], json!(1.0));
    }

    #[test]
    fn nullish_coalescing_is_coalesce() {
        let bindings = json!({ "bindings": { "x": { "value": null }, "y": { "value": "b" }, "z": { "value": "c" } } });
        assert_eq!(eval_with("x ?? y ?? z", bindings.clone())["value"], "b");
        assert_eq!(eval_with("x ?? x ?? z", bindings.clone())["value"], "c");
        assert_eq!(eval_with("x ?? x", bindings.clone())["value"], json!(null));
        assert_eq!(eval_with("x ?? y", bindings.clone())["provenance"], eval_with("COALESCE(x, y)", bindings)["provenance"]);
    }

    #[test]
    fn date_today_reads_the_pinned_instant_in_the_zone() {
        let envelope = json!({ "bindings": {}, "now": "2026-03-11T23:30:00.000Z" });
        assert_eq!(eval_with("DATE.TODAY(\"Europe/Berlin\")", envelope.clone())["value"], "2026-03-12");
        assert_eq!(eval_with("DATE.TODAY(\"UTC\")", envelope.clone())["value"], "2026-03-11");
        assert_eq!(
            eval_with("DATE.TODAY(\"Mars/Base\")", envelope.clone())["error"],
            json!({ "class": "Error", "message": "DATE.TODAY(zone) — 'Mars/Base' is not a recognised IANA time zone (e.g. \"Europe/London\", \"America/New_York\", \"UTC\")" })
        );
        assert_eq!(
            eval_with("DATETIME.AT(DATE.TODAY(\"Europe/Berlin\"), \"07:00\", \"Europe/Berlin\")", envelope)["value"],
            "2026-03-12T06:00:00.000Z"
        );
    }

    #[test]
    fn what_needs_the_host_is_handed_back() {
        assert!(eval("@current_date", json!({}))["fallback"].is_string());
        assert!(eval("x WITHIN \"30d\"", json!({ "x": 1 }))["fallback"].is_string());
        assert_eq!(eval("x", json!({}))["error"]["message"], "'x' is not in scope — the checker should have caught this");
    }
}
