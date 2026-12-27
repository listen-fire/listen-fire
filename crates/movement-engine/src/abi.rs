//! The engine's exports, beside the parser's (crates/movement-parser/src/
//! abi.rs, whose `alloc`, `dealloc` and `last_panic` this artifact shares and
//! whose conventions these follow: UTF-8 JSON in through `alloc`ed buffers,
//! UTF-8 JSON out through two out slots, status 0 or 1, the caller frees the
//! output).
//!
//! One instance runs one segment. `engine_start` begins it, `engine_answer`
//! hands it one answer, each returns the next `Step` (status 0) or
//! `{"error": {message}}` for a misuse of the protocol (status 1).
//! `engine_finish` drops the segment and everything it held; the loader then
//! discards the instance.

use std::cell::RefCell;

use movement_parser::abi::{install_panic_hook, utf8, write_out};
use movement_parser::to_sorted_json;
use serde_json::json;

use crate::executor::{ProtocolError, Segment, Step};

const OK: u32 = 0;
const ERROR: u32 = 1;

thread_local! {
    static SEGMENT: RefCell<Option<Segment>> = const { RefCell::new(None) };
}

/// # Safety
/// `input_ptr..input_ptr+input_len` must be readable; the out slots writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn engine_start(
    input_ptr: *const u8,
    input_len: u32,
    out_ptr_ptr: *mut usize,
    out_len_ptr: *mut usize,
) -> u32 {
    install_panic_hook();
    let result = unsafe { utf8(input_ptr, input_len, "the input") }
        .map_err(|e| ProtocolError(e["message"].as_str().unwrap_or_default().to_string()))
        .and_then(start);
    unsafe { emit(result, out_ptr_ptr, out_len_ptr) }
}

/// `answer` is `{"value": …}`, `{}` (`undefined`) or `{"error": {message, …}}`.
///
/// # Safety
/// As `engine_start`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn engine_answer(
    id: u32,
    answer_ptr: *const u8,
    answer_len: u32,
    out_ptr_ptr: *mut usize,
    out_len_ptr: *mut usize,
) -> u32 {
    install_panic_hook();
    let result = unsafe { utf8(answer_ptr, answer_len, "the answer") }
        .map_err(|e| ProtocolError(e["message"].as_str().unwrap_or_default().to_string()))
        .and_then(|answer| answer_json(id, answer));
    unsafe { emit(result, out_ptr_ptr, out_len_ptr) }
}

#[unsafe(no_mangle)]
pub extern "C" fn engine_finish() {
    finish();
}

pub fn start(input: &str) -> Result<Step, ProtocolError> {
    if SEGMENT.with_borrow(Option::is_some) {
        return Err(ProtocolError("a segment is already running in this instance".into()));
    }
    let mut segment = crate::begin(input)?;
    let step = segment.start();
    SEGMENT.set(Some(segment));
    step
}

pub fn answer_json(id: u32, answer: &str) -> Result<Step, ProtocolError> {
    let answer = crate::read_answer(answer)?;
    SEGMENT.with_borrow_mut(|segment| match segment {
        Some(segment) => segment.answer(id, answer),
        None => Err(ProtocolError(format!("request {id} was answered with no segment running"))),
    })
}

pub fn finish() {
    // Taken out before it drops, so a future's drop that panics does not
    // leave the slot borrowed.
    drop(SEGMENT.take());
}

unsafe fn emit(result: Result<Step, ProtocolError>, out_ptr_ptr: *mut usize, out_len_ptr: *mut usize) -> u32 {
    let (status, bytes) = match result {
        Ok(step) => (OK, to_sorted_json(&step)),
        Err(ProtocolError(message)) => (ERROR, to_sorted_json(&json!({ "error": { "message": message } }))),
    };
    unsafe { write_out(bytes, out_ptr_ptr, out_len_ptr) };
    status
}


/// The checker's export (`movement_checker::abi::check_program_with`), its
/// zone database this engine's environment services.
///
/// # Safety
/// Both input ranges must be readable; the out slots writable.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)] // the C ABI's arguments
pub unsafe extern "C" fn check_program(
    src_ptr: *const u8,
    src_len: u32,
    catalog_ptr: *const u8,
    catalog_len: u32,
    options_ptr: *const u8,
    options_len: u32,
    out_ptr_ptr: *mut usize,
    out_len_ptr: *mut usize,
) -> u32 {
    unsafe {
        movement_checker::abi::check_program_with(
            &crate::env_services::EnvZones,
            src_ptr,
            src_len,
            catalog_ptr,
            catalog_len,
            options_ptr,
            options_len,
            out_ptr_ptr,
            out_len_ptr,
        )
    }
}

/// The checker's `check.program` answer (`movement_checker::abi::check_answer_with`),
/// its zone database this engine's environment services.
///
/// # Safety
/// Both input ranges must be readable; the out slots writable.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)] // the C ABI's arguments
pub unsafe extern "C" fn check_answer(
    src_ptr: *const u8,
    src_len: u32,
    catalog_ptr: *const u8,
    catalog_len: u32,
    options_ptr: *const u8,
    options_len: u32,
    out_ptr_ptr: *mut usize,
    out_len_ptr: *mut usize,
) -> u32 {
    unsafe {
        movement_checker::abi::check_answer_with(
            &crate::env_services::EnvZones,
            src_ptr,
            src_len,
            catalog_ptr,
            catalog_len,
            options_ptr,
            options_len,
            out_ptr_ptr,
            out_len_ptr,
        )
    }
}

/// The entry a stretch of the request's text would hand back for its host's
/// check cache (`crate::run::check_cache_entry`): `{freshCheck}`,
/// `{refused: true}`, or `{error}` and 1.
///
/// # Safety
/// The input range must be readable; the out slots writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn check_cache_entry(request_ptr: *const u8, request_len: u32, out_ptr_ptr: *mut usize, out_len_ptr: *mut usize) -> u32 {
    install_panic_hook();
    let answer = match unsafe { utf8(request_ptr, request_len, "request") } {
        Ok(request) => crate::run::check_cache_entry(request),
        Err(error) => json!({ "error": error }),
    };
    let status = if answer.get("error").is_some() { ERROR } else { OK };
    let bytes = movement_parser::util::form::external_bytes(to_sorted_json(&answer));
    unsafe { write_out(bytes, out_ptr_ptr, out_len_ptr) };
    status
}

/// The checker's `check.compatible` answer (`movement_checker::abi::check_compatible_with`).
///
/// # Safety
/// The input range must be readable; the out slots writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn check_compatible(request_ptr: *const u8, request_len: u32, out_ptr_ptr: *mut usize, out_len_ptr: *mut usize) -> u32 {
    unsafe { movement_checker::abi::check_compatible_with(request_ptr, request_len, out_ptr_ptr, out_len_ptr) }
}

/// The checker's built-in table (`movement_checker::abi::standard_library_with`).
///
/// # Safety
/// The out slots must be writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn standard_library(out_ptr_ptr: *mut usize, out_len_ptr: *mut usize) -> u32 {
    unsafe { movement_checker::abi::standard_library_with(out_ptr_ptr, out_len_ptr) }
}

/// The checker's story analysis (`movement_checker::abi::story_analysis_with`),
/// its zone database this engine's environment services.
///
/// # Safety
/// The three input ranges must be readable; the out slots writable.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)] // the C ABI's arguments
pub unsafe extern "C" fn story_analysis(
    src_ptr: *const u8,
    src_len: u32,
    catalog_ptr: *const u8,
    catalog_len: u32,
    options_ptr: *const u8,
    options_len: u32,
    out_ptr_ptr: *mut usize,
    out_len_ptr: *mut usize,
) -> u32 {
    unsafe {
        movement_checker::abi::story_analysis_with(
            &crate::env_services::EnvZones,
            src_ptr,
            src_len,
            catalog_ptr,
            catalog_len,
            options_ptr,
            options_len,
            out_ptr_ptr,
            out_len_ptr,
        )
    }
}

/// The language service's answer (`movement_language::abi::language_query_with`),
/// its zone database this engine's environment services.
///
/// # Safety
/// The three input ranges must be readable; the out slots writable.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)] // the C ABI's arguments
pub unsafe extern "C" fn language_query(
    src_ptr: *const u8,
    src_len: u32,
    catalog_ptr: *const u8,
    catalog_len: u32,
    query_ptr: *const u8,
    query_len: u32,
    out_ptr_ptr: *mut usize,
    out_len_ptr: *mut usize,
) -> u32 {
    unsafe {
        movement_language::abi::language_query_with(
            &crate::env_services::EnvZones,
            src_ptr,
            src_len,
            catalog_ptr,
            catalog_len,
            query_ptr,
            query_len,
            out_ptr_ptr,
            out_len_ptr,
        )
    }
}

/// The describing query (`movement_language::abi::describe_query_with`):
/// what a catalog snapshot holds, or the one connection or place an address
/// names, as the description value; its zone database this engine's
/// environment services.
///
/// # Safety
/// The two input ranges must be readable; the out slots writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn describe_query(catalog_ptr: *const u8, catalog_len: u32, request_ptr: *const u8, request_len: u32, out_ptr_ptr: *mut usize, out_len_ptr: *mut usize) -> u32 {
    unsafe { movement_language::abi::describe_query_with(&crate::env_services::EnvZones, catalog_ptr, catalog_len, request_ptr, request_len, out_ptr_ptr, out_len_ptr) }
}

/// `language_version()`: the language this artifact reads, which is its
/// release's version (`movement_parser::version::LANGUAGE_VERSION`), as a
/// JSON string, and 0.
///
/// # Safety
/// The out slots must be writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn language_version(out_ptr_ptr: *mut usize, out_len_ptr: *mut usize) -> u32 {
    install_panic_hook();
    unsafe { write_out(to_sorted_json(&json!(movement_parser::version::LANGUAGE_VERSION)), out_ptr_ptr, out_len_ptr) };
    OK
}

/// `language_standing(pin)`: how a pin stands against this artifact's
/// release, `{standing: "compatible" | "newer" | "olderKey" | "malformed",
/// message}` (the refusal's text, null when compatible), and 0; `{error}`
/// and 1 for a pin that is not text. A host asks this before choosing
/// whether to run a movement on this artifact.
///
/// # Safety
/// The input range must be readable; the out slots writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn language_standing(pin_ptr: *const u8, pin_len: u32, out_ptr_ptr: *mut usize, out_len_ptr: *mut usize) -> u32 {
    install_panic_hook();
    let (status, answer) = match unsafe { utf8(pin_ptr, pin_len, "the pin") } {
        Ok(pin) => (OK, standing_json(pin)),
        Err(error) => (ERROR, json!({ "error": error })),
    };
    unsafe { write_out(to_sorted_json(&answer), out_ptr_ptr, out_len_ptr) };
    status
}

fn standing_json(pin: &str) -> serde_json::Value {
    use movement_parser::version::{LANGUAGE_VERSION, Standing, refusal_message, standing};
    let standing = standing(pin, LANGUAGE_VERSION);
    let name = match standing {
        Standing::Compatible => "compatible",
        Standing::Newer => "newer",
        Standing::OlderKey => "olderKey",
        Standing::Malformed => "malformed",
    };
    json!({ "standing": name, "message": refusal_message(pin, LANGUAGE_VERSION, standing) })
}

/// `judge_arrival({plan, arrival, nowMs, answers?})`: whether the arrival
/// fires the listen (crate::listen_judge), `answers` what the host answered
/// the questions it was asked — `{"fires":true}`, `{"skips":n}` (with
/// `"reason"` when a record's type, not a filter, skipped it),
/// `{"undecided":"…"}` (with `"unreachable"` naming a host function the host
/// could not answer) or `{"asks":[{plugin, args}]}` — and 0; `{error}` and 1
/// for an input that does not read.
///
/// # Safety
/// The input range must be readable; the out slots writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn judge_arrival(input_ptr: *const u8, input_len: u32, out_ptr_ptr: *mut usize, out_len_ptr: *mut usize) -> u32 {
    install_panic_hook();
    let judged = unsafe { utf8(input_ptr, input_len, "the input") }.and_then(|input| explained_json(input, "judge_arrival"));
    let (status, answer) = match judged {
        Ok(explained) => (OK, serde_json::to_value(explained.verdict).expect("a verdict is always JSON")),
        Err(error) => (ERROR, json!({ "error": error })),
    };
    unsafe { write_out(to_sorted_json(&answer), out_ptr_ptr, out_len_ptr) };
    status
}

/// `explain_arrival({plan, arrival, nowMs, answers?})`: `judge_arrival`'s
/// verdict with the term of the filter that skipped the arrival, as
/// `{verdict, firstFailed?}`, and 0; `{error}` and 1 for an input that does
/// not read. What a host says when asked why a listen did not fire.
///
/// # Safety
/// The input range must be readable; the out slots writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn explain_arrival(input_ptr: *const u8, input_len: u32, out_ptr_ptr: *mut usize, out_len_ptr: *mut usize) -> u32 {
    install_panic_hook();
    let explained = unsafe { utf8(input_ptr, input_len, "the input") }.and_then(|input| explained_json(input, "explain_arrival"));
    let (status, answer) = match explained {
        Ok(explained) => (OK, serde_json::to_value(explained).expect("an explanation is always JSON")),
        Err(error) => (ERROR, json!({ "error": error })),
    };
    unsafe { write_out(to_sorted_json(&answer), out_ptr_ptr, out_len_ptr) };
    status
}

/// `listen_identity(plan)`: what makes the listen one listen
/// (`ListenPlan::identity`), as `{"identity": "…"}`, and 0; `{error}` and 1
/// for a plan that does not read. A host names a listen's pipeline by it, as
/// listen-fire does (crates/lf/src/routing.rs `Listen::pipeline`).
///
/// # Safety
/// The input range must be readable; the out slots writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn listen_identity(plan_ptr: *const u8, plan_len: u32, out_ptr_ptr: *mut usize, out_len_ptr: *mut usize) -> u32 {
    install_panic_hook();
    let (status, answer) = match unsafe { utf8(plan_ptr, plan_len, "the plan") }.and_then(identity_json) {
        Ok(identity) => (OK, identity),
        Err(error) => (ERROR, json!({ "error": error })),
    };
    unsafe { write_out(to_sorted_json(&answer), out_ptr_ptr, out_len_ptr) };
    status
}

fn identity_json(plan: &str) -> Result<serde_json::Value, serde_json::Value> {
    let plan: movement_parser::listen_plan::ListenPlan =
        serde_json::from_str(plan).map_err(|e| json!({ "message": format!("listen_identity's input is not a plan: {e}") }))?;
    Ok(json!({ "identity": plan.identity() }))
}

/// `landing_node({source, node, types?})`: the node `node` a listen states
/// its landing is, as `source` declares it (crate::listen_landing), each
/// field typed by `types` (the check's `resolvedType` stamps of `source`,
/// as its answer gave them) when handed, as data — `{"declared": …}` and 0
/// — for `landing_misfits` to check each arrival against without parsing
/// the source again; `{error}` and 1 for an input that does not read, a
/// source that does not parse, types that do not fit it, one that declares
/// no such node, or, handed no types, a field only the check types.
///
/// # Safety
/// The input range must be readable; the out slots writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn landing_node(input_ptr: *const u8, input_len: u32, out_ptr_ptr: *mut usize, out_len_ptr: *mut usize) -> u32 {
    install_panic_hook();
    let (status, answer) = match unsafe { utf8(input_ptr, input_len, "the input") }.and_then(declared_json) {
        Ok(declared) => (OK, declared),
        Err(error) => (ERROR, json!({ "error": error })),
    };
    unsafe { write_out(to_sorted_json(&answer), out_ptr_ptr, out_len_ptr) };
    status
}

fn declared_json(input: &str) -> Result<serde_json::Value, serde_json::Value> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Node {
        source: String,
        node: String,
        #[serde(default)]
        types: Option<serde_json::Value>,
    }
    let asked: Node = serde_json::from_str(input).map_err(|e| json!({ "message": format!("landing_node's input is not a source and a node: {e}") }))?;
    let stated = crate::listen_landing::Stated { source: &asked.source, node: &asked.node, types: asked.types.as_ref() };
    let declared = crate::listen_landing::landing_node(&stated).map_err(|message| json!({ "message": format!("landing_node: {message}") }))?;
    Ok(json!({ "declared": serde_json::to_value(declared).expect("a declared node is always JSON") }))
}

/// `landing_misfits({source, node, types?, landing})`, or `({declared, landing})`
/// with what `landing_node` answered: what of an arrival's landing (its
/// record's fields) does not fit the node `node` the listen states it is,
/// as `source` declares it (crate::listen_landing) — `{"node": "…",
/// "misfits": ["…"]}`, empty when it fits — and 0; `{error}` and 1 for an
/// input that does not read, a source that does not parse or one that
/// declares no such node. A host runs nothing for an arrival that misfits,
/// as listen-fire does (crates/lf/src/runs.rs `fire_arrivals_to`).
///
/// # Safety
/// The input range must be readable; the out slots writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn landing_misfits(input_ptr: *const u8, input_len: u32, out_ptr_ptr: *mut usize, out_len_ptr: *mut usize) -> u32 {
    install_panic_hook();
    let (status, answer) = match unsafe { utf8(input_ptr, input_len, "the input") }.and_then(misfits_json) {
        Ok(misfits) => (OK, misfits),
        Err(error) => (ERROR, json!({ "error": error })),
    };
    unsafe { write_out(to_sorted_json(&answer), out_ptr_ptr, out_len_ptr) };
    status
}

fn misfits_json(input: &str) -> Result<serde_json::Value, serde_json::Value> {
    #[derive(serde::Deserialize)]
    #[serde(untagged)]
    enum Landing {
        Declared(Declared),
        Written(Written),
    }
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Declared {
        declared: crate::listen_landing::DeclaredPayload,
        landing: serde_json::Value,
    }
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Written {
        source: String,
        node: String,
        #[serde(default)]
        types: Option<serde_json::Value>,
        landing: serde_json::Value,
    }
    let refused = |e: serde_json::Error| json!({ "message": format!("landing_misfits's input is not a source, a node and a landing, or a declared node and a landing: {e}") });
    let (declared, landing) = match serde_json::from_str(input).map_err(refused)? {
        Landing::Declared(Declared { declared, landing }) => (declared, landing),
        Landing::Written(Written { source, node, types, landing }) => {
            let stated = crate::listen_landing::Stated { source: &source, node: &node, types: types.as_ref() };
            (crate::listen_landing::landing_node(&stated).map_err(|message| json!({ "message": format!("landing_misfits: {message}") }))?, landing)
        }
    };
    let misfits = declared.misfits(&landing);
    Ok(json!({ "node": declared.name, "misfits": misfits }))
}

/// `waiting_fires({catalog, runs})`: the `fire` statements each waiting run
/// can still reach, held to the project's current text
/// (crate::waiting_fires) — `{findings, compared, unjudged, skipped}` and 0;
/// `{error}` and 1 for an input that does not read. A host supplies the
/// waiting runs; nothing is written.
///
/// # Safety
/// The input range must be readable; the out slots writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn waiting_fires(input_ptr: *const u8, input_len: u32, out_ptr_ptr: *mut usize, out_len_ptr: *mut usize) -> u32 {
    install_panic_hook();
    let (status, answer) = match unsafe { utf8(input_ptr, input_len, "the input") }.and_then(waiting_fires_json) {
        Ok(answer) if answer.get("error").is_none() => (OK, answer),
        Ok(answer) => (ERROR, answer),
        Err(error) => (ERROR, json!({ "error": error })),
    };
    unsafe { write_out(to_sorted_json(&answer), out_ptr_ptr, out_len_ptr) };
    status
}

fn waiting_fires_json(input: &str) -> Result<serde_json::Value, serde_json::Value> {
    let request: serde_json::Value = serde_json::from_str(input).map_err(|e| json!({ "message": format!("waiting_fires's input is not JSON: {e}") }))?;
    Ok(crate::waiting_fires::waiting_fires(&request))
}

/// The judgement `export` (`judge_arrival` or `explain_arrival`) is asked
/// for, explained.
fn explained_json(input: &str, export: &str) -> Result<crate::listen_judge::Explanation, serde_json::Value> {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Asked {
        plan: movement_parser::listen_plan::ListenPlan,
        arrival: crate::listen_judge::PlanArrival,
        now_ms: f64,
        #[serde(default)]
        answers: crate::listen_judge::PluginAnswers,
    }
    let asked: Asked = serde_json::from_str(input).map_err(|e| json!({ "message": format!("{export}'s input is not a plan, an arrival, nowMs and the answers held: {e}") }))?;
    let judging = crate::listen_judge::Judging { now_ms: asked.now_ms, answers: &asked.answers };
    Ok(crate::listen_judge::explain_arrival(&asked.plan, &asked.arrival, judging))
}

#[cfg(test)]
mod tests {
    use movement_parser::abi::{alloc, dealloc, last_panic};
    use movement_parser::catalog::types::CatalogSnapshot;
    use serde_json::{Value as Json, json};

    use super::*;

    fn input(text: &str) -> (*mut u8, u32) {
        let len = u32::try_from(text.len()).unwrap();
        let ptr = alloc(len);
        unsafe { std::ptr::copy_nonoverlapping(text.as_ptr(), ptr, text.len()) };
        (ptr, len)
    }

    fn output(out_ptr: usize, out_len: usize) -> Json {
        let bytes = unsafe { std::slice::from_raw_parts(out_ptr as *const u8, out_len) }.to_vec();
        unsafe { dealloc(out_ptr as *mut u8, u32::try_from(out_len).unwrap()) };
        serde_json::from_slice(&bytes).unwrap()
    }

    fn call_start(text: &str) -> (u32, Json) {
        let (ptr, len) = input(text);
        let (mut out_ptr, mut out_len) = (0usize, 0usize);
        let status = unsafe { engine_start(ptr, len, &mut out_ptr, &mut out_len) };
        unsafe { dealloc(ptr, len) };
        (status, output(out_ptr, out_len))
    }

    fn call_answer(id: u32, text: &str) -> (u32, Json) {
        let (ptr, len) = input(text);
        let (mut out_ptr, mut out_len) = (0usize, 0usize);
        let status = unsafe { engine_answer(id, ptr, len, &mut out_ptr, &mut out_len) };
        unsafe { dealloc(ptr, len) };
        (status, output(out_ptr, out_len))
    }

    #[test]
    fn echo_round_trips_start_pending_answer_done() {
        let requests = json!({ "entry": "echo", "requests": [
            { "family": "adapters", "method": "credentialId", "args": { "credentialName": "crm" } },
            { "family": "echo", "method": "ping", "args": [1] },
        ] });
        let (status, step) = call_start(&requests.to_string());
        assert_eq!(status, OK);
        assert_eq!(
            step,
            json!({ "pending": [
                { "id": 1, "family": "adapters", "method": "credentialId", "args": { "credentialName": "crm" } },
                { "id": 2, "family": "echo", "method": "ping", "args": [1] },
            ] })
        );
        assert_eq!(call_answer(2, r#"{"error":{"message":"no ping"}}"#), (OK, json!({ "pending": [] })));
        assert_eq!(
            call_answer(1, r#"{"value":"cred-1"}"#),
            (OK, json!({ "done": { "answers": [{ "value": "cred-1" }, { "error": { "message": "no ping" } }] } }))
        );
        finish();
    }

    #[test]
    fn one_segment_per_instance_until_finish() {
        let echo = r#"{"entry":"echo","requests":[{"family":"echo","method":"m"}]}"#;
        assert_eq!(call_start(echo).0, OK);
        assert_eq!(
            call_start(echo),
            (ERROR, json!({ "error": { "message": "a segment is already running in this instance" } }))
        );
        finish();
        assert_eq!(call_start(echo).0, OK);
        finish();
        assert_eq!(
            call_answer(1, "{}"),
            (ERROR, json!({ "error": { "message": "request 1 was answered with no segment running" } }))
        );
    }

    #[test]
    fn bad_input_is_a_protocol_error() {
        assert_eq!(call_start("nope").0, ERROR);
        assert_eq!(call_start(r#"{"entry":"run"}"#), (ERROR, json!({ "error": { "message": "no entry `run`" } })));
        assert_eq!(call_start(r#"{"entry":"echo","requests":[{"family":"x","method":"m"}]}"#).0, ERROR);
        let (_, step) = call_start(r#"{"entry":"echo","requests":[{"family":"echo","method":"m"}]}"#);
        assert_eq!(step["pending"][0]["id"], 1);
        assert_eq!(call_answer(1, r#"{"value":1,"extra":2}"#).0, ERROR);
        assert_eq!(call_answer(1, r#"{"error":{}}"#).0, ERROR);
        finish();
    }

    #[test]
    fn the_standard_library_is_the_checker_table() {
        let (mut out_ptr, mut out_len) = (0usize, 0usize);
        let status = unsafe { standard_library(&mut out_ptr, &mut out_len) };
        assert_eq!(status, OK);
        let table = output(out_ptr, out_len);
        let rows = table.as_array().unwrap();
        assert_eq!(rows.len(), movement_checker::types::stdlib::STANDARD_LIBRARY.len());
        assert_eq!(
            rows[13],
            json!({
                "name": "SPLIT",
                "params": [{ "name": "text", "type": "text" }, { "name": "separator", "type": "text", "optional": true }],
                "returns": "text[]",
                "summary": "text cut into its trimmed, non-empty parts",
            })
        );
    }

    #[test]
    fn the_artifact_names_its_language_and_how_a_pin_stands_against_it() {
        let own = movement_parser::version::LANGUAGE_VERSION;
        let (mut out_ptr, mut out_len) = (0usize, 0usize);
        assert_eq!(unsafe { language_version(&mut out_ptr, &mut out_len) }, OK);
        assert_eq!(output(out_ptr, out_len), json!(own));
        let standing_of = |pin: &str| {
            let (ptr, len) = input(pin);
            let (mut out_ptr, mut out_len) = (0usize, 0usize);
            let status = unsafe { language_standing(ptr, len, &mut out_ptr, &mut out_len) };
            unsafe { dealloc(ptr, len) };
            (status, output(out_ptr, out_len))
        };
        assert_eq!(standing_of(own), (OK, json!({ "standing": "compatible", "message": null })));
        let (status, newer) = standing_of("99.0.0");
        assert_eq!((status, &newer["standing"]), (OK, &json!("newer")));
        assert_eq!(newer["message"], json!(format!("this automation pins language 99.0.0, newer than this release ({own}); upgrade the engine")));
        assert_eq!(standing_of("0.11.0").1["standing"], json!("olderKey"));
        assert_eq!(standing_of("5").1["standing"], json!("malformed"));
    }

    #[test]
    fn the_judge_answers_a_verdict_and_refuses_an_input_that_does_not_read() {
        let judge = |text: &str| {
            let (ptr, len) = input(text);
            let (mut out_ptr, mut out_len) = (0usize, 0usize);
            let status = unsafe { judge_arrival(ptr, len, &mut out_ptr, &mut out_len) };
            unsafe { dealloc(ptr, len) };
            (status, output(out_ptr, out_len))
        };
        let plan = json!({
            "movement": "f", "connection": "chat", "adapter": "chat",
            "hops": [{ "edge": "Messages", "from": "", "to": "Message", "judged": "arrival",
                "checked": { "type": "compare", "op": "eq", "left": { "type": "edge_property", "propertyTypeId": "Topic", "fieldOnly": true }, "right": { "type": "static", "value": "lunch" } } }]
        });
        let judging = |topic: &str| json!({ "plan": plan, "arrival": { "edge": "Messages", "landing": { "recordType": "Message", "fields": { "Topic": topic } } }, "nowMs": 0 }).to_string();
        assert_eq!(judge(&judging("lunch")), (OK, json!({ "fires": true })));
        assert_eq!(judge(&judging("standup")), (OK, json!({ "skips": 0 })));
        let (status, answer) = judge(r#"{"plan":{},"arrival":{},"nowMs":0}"#);
        assert_eq!(status, ERROR);
        assert!(answer["error"]["message"].as_str().unwrap().starts_with("judge_arrival's input is not a plan, an arrival, nowMs and the answers held: "), "{answer}");
    }

    #[test]
    fn the_judge_reads_the_answers_it_is_handed_and_explains_a_skip() {
        let call = |export: unsafe extern "C" fn(*const u8, u32, *mut usize, *mut usize) -> u32, text: &str| {
            let (ptr, len) = input(text);
            let (mut out_ptr, mut out_len) = (0usize, 0usize);
            let status = unsafe { export(ptr, len, &mut out_ptr, &mut out_len) };
            unsafe { dealloc(ptr, len) };
            (status, output(out_ptr, out_len))
        };
        let member = json!({ "type": "function", "fn": "@lf-platform/team/isMember", "args": [{ "type": "edge_property", "propertyTypeId": "From", "fieldOnly": true }] });
        let plan = json!({
            "movement": "f", "connection": "chat", "adapter": "chat",
            "hops": [{ "edge": "Messages", "from": "", "to": "Message", "alias": "m", "judged": "arrival", "asksHost": true, "checked": member }]
        });
        let arrival = json!({ "edge": "Messages", "landing": { "recordType": "Message", "fields": { "From": "a@acme.com" } } });
        let asked = |answers: Json| json!({ "plan": plan, "arrival": arrival, "nowMs": 0, "answers": answers }).to_string();
        let question = json!({ "plugin": "@lf-platform/team/isMember", "args": ["a@acme.com"] });
        assert_eq!(call(judge_arrival, &asked(json!([]))), (OK, json!({ "asks": [question] })));
        let no = json!([{ "plugin": "@lf-platform/team/isMember", "args": ["a@acme.com"], "value": false }]);
        assert_eq!(call(judge_arrival, &asked(no.clone())), (OK, json!({ "skips": 0 })));
        assert_eq!(call(explain_arrival, &asked(no)), (OK, json!({ "verdict": { "skips": 0 }, "firstFailed": "@lf-platform/team/isMember(m.From)" })));
        let both = json!([{ "plugin": "@lf-platform/team/isMember", "args": ["a@acme.com"], "value": true, "unreachable": "down" }]);
        let (status, answer) = call(judge_arrival, &asked(both));
        assert_eq!(status, ERROR);
        assert!(answer["error"]["message"].as_str().unwrap().contains("never both or neither"), "{answer}");
    }

    #[test]
    fn the_identity_of_a_plan_is_the_one_listen_fire_names_its_listen_by_and_a_plan_that_does_not_read_is_refused() {
        let identify = |text: &str| {
            let (ptr, len) = input(text);
            let (mut out_ptr, mut out_len) = (0usize, 0usize);
            let status = unsafe { listen_identity(ptr, len, &mut out_ptr, &mut out_len) };
            unsafe { dealloc(ptr, len) };
            (status, output(out_ptr, out_len))
        };
        let plan = json!({ "movement": "f", "alias": "lane", "connection": "chat", "adapter": "chat", "hops": [{ "edge": "Messages", "from": "", "to": "Message", "alias": "m", "judged": "arrival" }] });
        let read: movement_parser::listen_plan::ListenPlan = serde_json::from_value(plan.clone()).unwrap();
        assert_eq!(identify(&plan.to_string()), (OK, json!({ "identity": read.identity() })));
        let (status, answer) = identify(r#"{"movement":"f"}"#);
        assert_eq!(status, ERROR);
        assert!(answer["error"]["message"].as_str().unwrap().starts_with("listen_identity's input is not a plan: "), "{answer}");
    }

    #[test]
    fn the_misfits_of_a_landing_are_the_lines_listen_fire_says_and_an_input_that_does_not_read_is_refused() {
        let misfits = |text: &str| {
            let (ptr, len) = input(text);
            let (mut out_ptr, mut out_len) = (0usize, 0usize);
            let status = unsafe { landing_misfits(ptr, len, &mut out_ptr, &mut out_len) };
            unsafe { dealloc(ptr, len) };
            (status, output(out_ptr, out_len))
        };
        let source = "node Payment {\n  amount: <number>\n}\n";
        let asking = |landing: Json| json!({ "source": source, "node": "Payment", "landing": landing }).to_string();
        assert_eq!(misfits(&asking(json!({ "amount": 1 }))), (OK, json!({ "node": "Payment", "misfits": [] })));
        assert_eq!(misfits(&asking(json!({ "amount": "1" }))), (OK, json!({ "node": "Payment", "misfits": ["`amount` is text, not a number"] })));
        let (status, answer) = misfits(r#"{"source":""}"#);
        assert_eq!(status, ERROR);
        assert!(
            answer["error"]["message"].as_str().unwrap().starts_with("landing_misfits's input is not a source, a node and a landing, or a declared node and a landing: "),
            "{answer}"
        );
        let (status, answer) = misfits(&json!({ "source": source, "node": "Refund", "landing": {} }).to_string());
        assert_eq!((status, answer), (ERROR, json!({ "error": { "message": "landing_misfits: the source declares no node Refund" } })));
    }

    #[test]
    fn a_declared_node_is_read_once_and_checks_each_landing_as_its_source_does() {
        let call = |export: unsafe extern "C" fn(*const u8, u32, *mut usize, *mut usize) -> u32, text: &str| {
            let (ptr, len) = input(text);
            let (mut out_ptr, mut out_len) = (0usize, 0usize);
            let status = unsafe { export(ptr, len, &mut out_ptr, &mut out_len) };
            unsafe { dealloc(ptr, len) };
            (status, output(out_ptr, out_len))
        };
        let source = "type Kind = <\"card\" | \"bank\">\n\nnode Payment {\n  amount: <number>\n  kind: <Kind>\n}\n";
        let (status, node) = call(landing_node, &json!({ "source": source, "node": "`Payment`" }).to_string());
        assert_eq!(status, OK, "{node}");
        for landing in [json!({ "amount": 1, "kind": "card" }), json!({ "amount": "1", "kind": "cash" }), json!([])] {
            let read = call(landing_misfits, &json!({ "declared": node["declared"], "landing": landing }).to_string());
            let written = call(landing_misfits, &json!({ "source": source, "node": "Payment", "landing": landing }).to_string());
            assert_eq!(read, written, "{landing}");
        }
        assert_eq!(call(landing_node, &json!({ "source": source, "node": "Refund" }).to_string()), (ERROR, json!({ "error": { "message": "landing_node: the source declares no node Refund" } })));
    }

    /// A node whose field is typed by a `type` that borrows a choice is read
    /// by the check's types a host hands with the source (`types`, the
    /// `resolvedType` stamps of the check's answer, as the embed keeps them
    /// at save); handed none, the read stops, saying to save it again.
    #[test]
    fn a_declared_node_is_read_by_the_check_s_types_its_host_hands_with_it() {
        let call = |export: unsafe extern "C" fn(*const u8, u32, *mut usize, *mut usize) -> u32, text: &str| {
            let (ptr, len) = input(text);
            let (mut out_ptr, mut out_len) = (0usize, 0usize);
            let status = unsafe { export(ptr, len, &mut out_ptr, &mut out_len) };
            unsafe { dealloc(ptr, len) };
            (status, output(out_ptr, out_len))
        };
        let source = format!("{}node Found {{\n  Stage: <S>\n}}\n", crate::written_types_tests::PRELUDE);
        let file = crate::program::parse(&source).unwrap();
        let options = movement_checker::CheckOptions { upgrading_from: None, limiting_function: None, zones: &crate::env_services::EnvZones };
        let answer = movement_checker::answer::check_answer(&file.program, &crate::written_types_tests::catalog(), options).to_json();
        let types: Vec<serde_json::Value> = answer["stamps"].as_array().unwrap().iter().filter(|stamp| stamp.get("resolvedType").is_some()).cloned().collect();
        let (status, node) = call(landing_node, &json!({ "source": source, "node": "Found", "types": types }).to_string());
        assert_eq!(status, OK, "{node}");
        let misfits = |landing: serde_json::Value| call(landing_misfits, &json!({ "declared": node["declared"], "landing": landing }).to_string());
        let pending = (OK, json!({ "node": "Found", "misfits": ["`Stage` is text, not one of \"Won\", \"Lost\""] }));
        assert_eq!(misfits(json!({ "Stage": "Pending" })), pending);
        assert_eq!(misfits(json!({ "Stage": "Won" })), (OK, json!({ "node": "Found", "misfits": [] })));
        assert_eq!(call(landing_misfits, &json!({ "source": source, "node": "Found", "types": types, "landing": { "Stage": "Pending" } }).to_string()), pending);
        let unsaved = "the field 'Stage' of 'Found' has a type only the check resolves, and the program was read without the check's types — save it again under this release so its types are kept";
        assert_eq!(call(landing_node, &json!({ "source": source, "node": "Found" }).to_string()), (ERROR, json!({ "error": { "message": format!("landing_node: {unsaved}") } })));
        let unfit = call(landing_node, &json!({ "source": source, "node": "Found", "types": [{ "path": "/statements/0", "resolvedType": null }] }).to_string());
        assert!(unfit.0 == ERROR && unfit.1["error"]["message"].as_str().unwrap().starts_with("landing_node: the types handed with the source do not fit it: "), "{unfit:?}");
    }

    #[test]
    fn waiting_fires_answers_over_the_wire_and_refuses_what_does_not_read() {
        let call = |text: &str| {
            let (ptr, len) = input(text);
            let (mut out_ptr, mut out_len) = (0usize, 0usize);
            let status = unsafe { waiting_fires(ptr, len, &mut out_ptr, &mut out_len) };
            unsafe { dealloc(ptr, len) };
            (status, output(out_ptr, out_len))
        };
        let catalog = json!({ "adapters": {}, "credentials": {}, "plugins": {} });
        assert_eq!(call(&json!({ "catalog": catalog, "runs": [] }).to_string()), (OK, json!({ "findings": [], "compared": 0, "unjudged": 0, "skipped": 0 })));
        let (status, refused) = call("{ not json");
        assert_eq!(status, ERROR);
        assert!(refused["error"]["message"].as_str().unwrap().starts_with("waiting_fires's input is not JSON"), "{refused}");
        let (status, refused) = call(&json!({ "runs": [] }).to_string());
        assert_eq!(status, ERROR, "{refused}");
    }

    #[test]
    fn the_language_query_answers_the_native_service() {
        use movement_language::{Pos, Range, Service};
        let catalog = r#"{"adapters":{"slack":{"constructionArgs":[],"canFire":true,"connectActions":[{"kind":"picker","label":"Connect a channel"}],"schemas":{"":{"positions":{"channel":{"properties":{"Name":"text"},"edges":{}}},"collections":{"Channels":{"target":"channel"}},"writableRoots":{}}}}},"credentials":{},"plugins":{}}"#;
        let source = "import { `@lf/slack` as slack } from adapters\nchat = connect slack\n\nfunction scan(c: <chat-[:channel]->>) {\n  name = UPPER(c.Name)\n  return name\n}\n";
        let service = Service::new(CatalogSnapshot::load(catalog).unwrap());
        let ask = |query: Json| {
            let (src, src_len) = input(source);
            let (cat, cat_len) = input(catalog);
            let query = query.to_string();
            let (q, q_len) = input(&query);
            let (mut out_ptr, mut out_len) = (0usize, 0usize);
            let status = unsafe { language_query(src, src_len, cat, cat_len, q, q_len, &mut out_ptr, &mut out_len) };
            unsafe { (dealloc(src, src_len), dealloc(cat, cat_len), dealloc(q, q_len)) };
            (status, output(out_ptr, out_len))
        };
        let at = |line: u32, character: u32| Pos { line, character };
        let pos = |p: Pos| json!({ "line": p.line, "character": p.character });

        let completed = at(4, 17);
        let (status, answer) = ask(json!({ "kind": "complete", "position": pos(completed) }));
        assert_eq!(status, OK);
        let labels: Vec<&str> = answer["items"].as_array().unwrap().iter().map(|i| i["label"].as_str().unwrap()).collect();
        let native: Vec<String> = service.complete(source, completed).into_iter().map(|i| i.label).collect();
        assert_eq!(labels, native);
        assert_eq!(answer["items"][0], json!({ "label": "Name", "kind": "field", "detail": "Name text" }));
        assert_eq!(answer["word"], json!({ "start": pos(completed), "end": pos(completed) }));

        let hovered = at(4, 4);
        let (status, answer) = ask(json!({ "kind": "hover", "position": pos(hovered) }));
        assert_eq!(status, OK);
        assert_eq!(answer["contents"], json!(service.hover(source, hovered).unwrap().contents));

        let defined = at(1, 17);
        let (status, answer) = ask(json!({ "kind": "definition", "position": pos(defined) }));
        assert_eq!(status, OK);
        let native = service.definition(source, defined).unwrap();
        assert_eq!(answer["file"], Json::Null);
        assert_eq!(answer["range"]["start"], pos(native.range.start));
        assert_eq!(answer["module"], json!({ "namespace": "adapters", "name": "slack" }));

        let range = Range { start: at(4, 9), end: at(4, 9) };
        let (status, answer) = ask(json!({ "kind": "codeActions", "position": pos(range.start), "range": { "start": pos(range.start), "end": pos(range.end) } }));
        assert_eq!(status, OK);
        let titles: Vec<&str> = answer.as_array().unwrap().iter().map(|a| a["title"].as_str().unwrap()).collect();
        let native: Vec<String> = service.code_actions(source, range).into_iter().map(|a| a.title).collect();
        assert!(!native.is_empty());
        assert_eq!(titles, native);

        let (status, answer) = ask(json!({ "kind": "hover", "position": pos(at(2, 0)) }));
        assert_eq!((status, answer), (OK, Json::Null));
        let (status, answer) = ask(json!({ "kind": "rename", "position": pos(hovered) }));
        assert_eq!(status, ERROR);
        assert!(answer["error"]["message"].as_str().unwrap().starts_with("the language query does not read"), "{answer}");
    }

    #[test]
    fn the_describing_query_answers_the_description_of_an_address() {
        let catalog = r#"{"adapters":{"slack":{"constructionArgs":[],"canFire":true,"schemas":{"":{"positions":{"channel":{"properties":{"Name":"text"},"edges":{}}},"collections":{"Channels":{"target":"channel"}},"writableRoots":{}}}}},"credentials":{},"plugins":{}}"#;
        let ask = |request: Json| {
            let (cat, cat_len) = input(catalog);
            let request = request.to_string();
            let (r, r_len) = input(&request);
            let (mut out_ptr, mut out_len) = (0usize, 0usize);
            let status = unsafe { describe_query(cat, cat_len, r, r_len, &mut out_ptr, &mut out_len) };
            unsafe { (dealloc(cat, cat_len), dealloc(r, r_len)) };
            (status, output(out_ptr, out_len))
        };
        let (status, answer) = ask(json!({ "address": "#slack-[:Channels]->" }));
        assert_eq!(status, OK, "{answer}");
        assert_eq!(answer["place"]["fields"]["shown"][0]["written"], "Name text");
        let (status, answer) = ask(json!({ "address": 1 }));
        assert_eq!(status, ERROR, "{answer}");
    }

    #[test]
    fn the_story_analysis_is_the_checker_s() {
        let catalog = r#"{"adapters":{"slack":{"constructionArgs":[],"canFire":true,"schemas":{"":{"positions":{"channel":{"properties":{"Name":"text"},"edges":{}}},"collections":{"Channels":{"target":"channel"}},"writableRoots":{}}}}},"credentials":{},"plugins":{}}"#;
        let ask = |source: &str, options: &str| {
            let (src, src_len) = input(source);
            let (cat, cat_len) = input(catalog);
            let (opt, opt_len) = input(options);
            let (mut out_ptr, mut out_len) = (0usize, 0usize);
            let status = unsafe { story_analysis(src, src_len, cat, cat_len, opt, opt_len, &mut out_ptr, &mut out_len) };
            unsafe { (dealloc(src, src_len), dealloc(cat, cat_len), dealloc(opt, opt_len)) };
            (status, output(out_ptr, out_len))
        };
        let source = "import { `@lf/slack` as slack } from adapters\nchat = connect slack\n\nfunction scan(c: <chat-[:channel]->>) {\n  name = Text.upper(c.Name)\n  return name\n}\n";
        let (status, answer) = ask(source, "{}");
        assert_eq!(status, OK);
        let options = movement_checker::CheckOptions { upgrading_from: None, limiting_function: None, zones: &crate::env_services::EnvZones };
        assert_eq!(answer, movement_checker::story::story_analysis_json(source, catalog, options));
        assert_eq!(answer["storyAnalysisVersion"], json!(movement_checker::story::STORY_ANALYSIS_VERSION));
        assert!(answer["nodes"].as_array().unwrap().iter().any(|n| n["kind"] == "instance" && n["name"] == "chat"), "{answer}");

        let (status, answer) = ask("function (", "{}");
        assert_eq!(status, ERROR);
        assert!(answer["error"]["message"].is_string(), "{answer}");
        let (status, answer) = ask(source, r#"{"languageVersion":"0.13.0"}"#);
        assert_eq!(status, ERROR, "the options are the check's: {answer}");
    }

    #[test]
    fn a_panic_surfaces_through_last_panic() {
        install_panic_hook();
        // Natively a panic unwinds (the release build aborts, trapping the
        // instance); either way the hook has recorded it first.
        let caught = std::panic::catch_unwind(|| start(r#"{"entry":"panic","message":"boom 7"}"#));
        assert!(caught.is_err());
        let (mut ptr, mut len) = (0usize, 0usize);
        unsafe { last_panic(&mut ptr, &mut len) };
        let text = std::str::from_utf8(unsafe { std::slice::from_raw_parts(ptr as *const u8, len) }).unwrap();
        assert!(text.starts_with("panicked at crates/movement-engine/src/lib.rs:"), "{text}");
        assert!(text.ends_with("boom 7"), "{text}");
        finish();
    }
}
