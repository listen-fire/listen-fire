//! The scripted host: one segment run to its end through the segment wire,
//! each answer handed in as the wire's JSON text. Every answer is fixed by
//! the request alone (the clock, the ids, a connection's instance, a fake
//! `crm` module's records), never by what was asked before it, so a run
//! paused anywhere is answered as the run that never paused. Only what a
//! host persists across segments (joins, branch exports) is kept, in
//! `Kept`, as a store would keep it. A program that is cancelled is
//! cancelled once the run has read a number of distinct fields, kept the
//! same way, so a pause that reads a field again moves nothing.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use movement_engine::env;
use movement_engine::executor::{PendingRequest, Step};
use movement_engine::js::Js;
use movement_engine::unique::get;
use serde_json::{Value as Json, json};
use sha2::{Digest, Sha256};

pub const NOW: &str = "2026-12-27T12:00:00.000Z";

/// Every host method the scripted host serves, the park sink's suspension
/// included, so a `suspendAt` address can park.
pub const SERVES: &[&str] = &[
    "segment.open", "segment.close", "park.sink.recordJoin", "park.sink.commitTimerPark", "park.sink.commitAwaitPark", "park.sink.commitLimitPause",
    "park.sink.decrementJoin", "park.sink.persistBranchExport", "park.sink.collectBranchExports", "park.sink.cancelSubtrees",
    "park.sink.commitSuspension", "park.wake", "park.waits.mark", "park.waits.open", "park.waits.arrivals", "park.waits.note",
    "park.bindings.record", "park.bindings.findBoundCounterpart", "park.bindings.delete",
    "control.cancel.cancelled", "control.cancel.cancelledNow", "clock.now", "ids.mint",
];

const STAGES: [&str; 3] = ["Open", "Won", "Lost"];

pub fn sha256(text: &str) -> String {
    Sha256::digest(text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

fn record(record_type: &str, id: &str, fields: Vec<(&str, Js)>) -> Js {
    let identity = env::object_of(vec![("kind", Js::str("stable")), ("recordId", Js::str(id)), ("data", env::object_of(fields))]);
    env::object_of(vec![("adapterType", Js::str("crm")), ("recordType", Js::str(record_type)), ("identity", identity)])
}

/// Twelve deals for the CRM's `Deals`; three of any other edge, stamped with its name.
fn related(adapter: &str, field: &str, from: &str) -> Vec<Js> {
    match (adapter, field) {
        ("crm", "Deals") => (0..12)
            .map(|i| {
                let amount = ((i * 37) % 100) as f64 + 5.0;
                let fields = vec![("Name", Js::str(format!("Deal {i}"))), ("Stage", Js::str(STAGES[i % 3])), ("Amount", Js::Number(amount)), ("Value", Js::Number((i % 4) as f64 + 1.0))];
                record("Deal", &format!("d{i}"), fields)
            })
            .collect(),
        ("crm", "Values") => [1.0, 2.0].iter().enumerate().map(|(k, amount)| record("Value", &format!("{from}v{k}"), vec![("Amount", Js::Number(*amount))])).collect(),
        (_, other) => (0..3)
            .map(|i| {
                let fields = vec![("Name", Js::str(format!("{other} {i}"))), ("Stage", Js::str(STAGES[i % 3])), ("Amount", Js::Number(i as f64 * 10.0)), ("Value", Js::Number(1.0))];
                record(other, &format!("{from}-{other}-{i}"), fields)
            })
            .collect(),
    }
}

/// What a host keeps across one run's segments.
#[derive(Default, Clone)]
pub struct Kept {
    exports: BTreeMap<String, Vec<(String, i64, Json)>>,
    joins: BTreeMap<String, i64>,
    /// The fields the run has read, `record.field`, kept only for a program that is cancelled.
    reads: BTreeSet<String>,
    /// The program's: cancel once the run has read this many distinct fields.
    cancel_after: Option<usize>,
}

impl Kept {
    pub fn new(cancel_after: Option<usize>) -> Kept {
        Kept { cancel_after, ..Kept::default() }
    }

    pub fn is_empty(&self) -> bool {
        self.exports.is_empty() && self.joins.is_empty() && self.reads.is_empty()
    }

    /// As a transcript keeps it, so another build's wake starts from the same store.
    pub fn to_json(&self) -> Json {
        json!({ "exports": self.exports, "joins": self.joins, "reads": self.reads })
    }

    pub fn from_json(kept: &Json, cancel_after: Option<usize>) -> Kept {
        Kept {
            exports: serde_json::from_value(kept["exports"].clone()).expect("a kept store's exports"),
            joins: serde_json::from_value(kept["joins"].clone()).expect("a kept store's joins"),
            reads: serde_json::from_value(kept.get("reads").cloned().unwrap_or(json!([]))).expect("a kept store's reads"),
            cancel_after,
        }
    }
}

/// One segment, run to its end.
pub struct Driven {
    /// What the segment finished with, or what stopped it (`begin`, `start`, `answer`, `stuck`).
    pub done: Json,
    /// Every request the host saw, in the order it saw them.
    pub requests: Vec<Json>,
    /// Each park the segment committed: its sink method and arguments.
    pub parks: Vec<(String, Json)>,
}

const MAX_ANSWERS: usize = 200_000;

pub fn drive(input: &Json, kept: &mut Kept) -> Driven {
    let mut requests = Vec::new();
    let mut parks = Vec::new();
    let mut positions: BTreeMap<u64, Js> = BTreeMap::new();
    let finish = |done: Json, requests: Vec<Json>, parks: Vec<(String, Json)>| Driven { done, requests, parks };
    let mut segment = match movement_engine::begin(&input.to_string()) {
        Ok(segment) => segment,
        Err(e) => return finish(json!({ "begin": format!("{e:?}") }), requests, parks),
    };
    let mut step = match segment.start() {
        Ok(step) => step,
        Err(e) => return finish(json!({ "start": format!("{e:?}") }), requests, parks),
    };
    let mut outstanding = VecDeque::<PendingRequest>::new();
    for _ in 0..MAX_ANSWERS {
        match step {
            Step::Done(done) => return finish(done, requests, parks),
            Step::Pending(pending) => {
                outstanding.extend(pending);
                let Some(request) = outstanding.pop_front() else { return finish(json!({ "stuck": true }), requests, parks) };
                requests.push(json!({ "f": request.family, "m": request.method, "id": request.id, "a": request.args }));
                let answer = match serve(&request, kept, &mut parks, &mut positions) {
                    Ok(answer) => answer,
                    Err(e) => return finish(json!({ "serve": e }), requests, parks),
                };
                let answer = movement_engine::read_answer(&answer.to_string()).expect("the scripted host answers on the wire");
                step = match segment.answer(request.id, answer) {
                    Ok(step) => step,
                    Err(e) => return finish(json!({ "answer": format!("{e:?}") }), requests, parks),
                };
            }
        }
    }
    finish(json!({ "steps": "too many" }), requests, parks)
}

fn serve(request: &PendingRequest, kept: &mut Kept, parks: &mut Vec<(String, Json)>, positions: &mut BTreeMap<u64, Js>) -> Result<Json, String> {
    let a = &request.args;
    let text = |k: &str| a[k].as_str().unwrap_or_default().to_string();
    Ok(match (request.family, request.method.as_str()) {
        ("check", "program") => json!({ "value": { "diagnostics": [], "stamps": [] } }),
        ("control.cancel", _) => json!({ "value": kept.cancel_after.is_some_and(|n| kept.reads.len() >= n) }),
        ("trace", _) | ("segment", _) => json!({}),
        ("clock", "now") => json!({ "value": { "nowIso": NOW } }),
        ("ids", "mint") => json!({ "value": "id-1" }),
        ("llm.transforms", "invoke") => {
            let answer = json!({ "text": "page", "cost": [{ "source": "service:test.fetch", "microdollars": 1_000_000 }] });
            json!({ "value": env::encode_plain(&env::js_of_json(&answer)) })
        }
        ("park.sink", method) => match method {
            "commitTimerPark" | "commitAwaitPark" | "commitSuspension" | "commitLimitPause" => {
                parks.push((method.to_string(), a.clone()));
                json!({})
            }
            "recordJoin" => {
                kept.joins.insert(text("frameAddress"), a["parkedChildren"].as_i64().unwrap_or(0));
                json!({})
            }
            "decrementJoin" => {
                let left = kept.joins.entry(text("frameAddress")).or_insert(1);
                *left -= 1;
                json!({ "value": { "closed": *left <= 0 } })
            }
            "persistBranchExport" => {
                let rows = kept.exports.entry(text("frameAddress")).or_default();
                let branch = text("branchAddress");
                rows.retain(|(b, _, _)| *b != branch);
                rows.push((branch, a["branchIndex"].as_i64().unwrap_or(0), a.get("exports").cloned().unwrap_or(Json::Null)));
                json!({})
            }
            "collectBranchExports" => {
                let mut rows = kept.exports.get(&text("frameAddress")).cloned().unwrap_or_default();
                rows.sort_by_key(|(_, i, _)| *i);
                let rows: Vec<Json> = rows.into_iter().map(|(b, i, e)| json!(["o", [["branchAddress", b], ["branchIndex", i], ["exports", e]]])).collect();
                json!({ "value": ["l", rows] })
            }
            _ => json!({}),
        },
        ("park.bindings", _) | ("park.waits", _) | ("park", _) => json!({}),
        ("adapters", "resolve") => {
            let adapter = a["adapterType"].as_str().unwrap_or("crm").to_string();
            // Named by what it resolves, not by how many came before it.
            let instance = format!("{adapter}:{}", &sha256(&a.to_string())[..12]);
            json!({ "value": {
                "instance": instance, "adapterType": adapter, "supportedTriggers": ["webhook"],
                "capabilities": { "traversal": { "incoming": false, "edgeProperties": false }, "resources": false },
                "methods": ["listEntryPoints", "describe", "resolveEntity", "getFieldValue", "getRelated", "createRecord", "updateRecord", "deleteRecord"] } })
        }
        ("adapters", "call") => {
            let handle = a["positionRef"].as_u64().unwrap_or(0);
            if let Some(position) = a.get("position") {
                positions.insert(handle, env::decode(position)?);
            }
            let position = positions.get(&handle).cloned().unwrap_or(Js::Null);
            let args = env::decode(&a["args"]).unwrap_or(Js::Null);
            let field = get(&args, "fieldId").to_js_string();
            let instance = a["instance"].as_str().unwrap_or_default();
            let adapter = instance.split(':').next().filter(|s| !s.is_empty()).unwrap_or("crm");
            let result = match a["method"].as_str().unwrap_or_default() {
                "getRelated" => {
                    let from = if matches!(position, Js::Null) { "root".to_string() } else { get(&get(&position, "identity"), "recordId").to_js_string() };
                    Js::array(related(adapter, &field, &from).into_iter().map(|p| env::object_of(vec![("position", p)])).collect())
                }
                "getFieldValue" => {
                    if kept.cancel_after.is_some() {
                        kept.reads.insert(format!("{}.{field}", get(&get(&position, "identity"), "recordId").to_js_string()));
                    }
                    if matches!(position, Js::Null) { Js::Null } else { get(&get(&get(&position, "identity"), "data"), &field) }
                }
                _ => Js::Null,
            };
            json!({ "value": { "result": env::encode_plain(&result) } })
        }
        _ => json!({}),
    })
}
