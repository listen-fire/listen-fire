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

use crate::world::{self, World};

pub const NOW: &str = "2026-12-27T12:00:00.000Z";

/// Every host method the scripted host serves, the park sink's suspension
/// included, so a `suspendAt` address can park.
pub const SERVES: &[&str] = &[
    "segment.open", "segment.close", "park.sink.recordJoin", "park.sink.commitTimerPark", "park.sink.commitAwaitPark", "park.sink.commitLimitPause",
    "park.sink.decrementJoin", "park.sink.persistBranchExport", "park.sink.collectBranchExports", "park.sink.cancelSubtrees",
    "park.sink.commitSuspension", "park.wake", "park.waits.mark", "park.waits.open", "park.waits.arrivals", "park.waits.note",
    "park.bindings.record", "park.bindings.findBoundCounterpart", "park.bindings.delete",
    "control.cancel.cancelled", "control.cancel.cancelledNow", "clock.now", "ids.mint",
    "llm.transforms.invoke", "llm.transforms.answer", "llm.extractCall.call", "llm.arbitrateEntities", "files.resolveFileText", "files.render", "locks.acquire", "locks.release",
];

const STAGES: [&str; 3] = ["Open", "Won", "Lost"];

pub fn sha256(text: &str) -> String {
    Sha256::digest(text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

fn record(record_type: &str, id: &str, fields: Vec<(&str, Js)>) -> Js {
    record_of("crm", record_type, id, env::object_of(fields))
}

fn record_of(adapter: &str, record_type: &str, id: &str, data: Js) -> Js {
    let identity = env::object_of(vec![("kind", Js::str("stable")), ("recordId", Js::str(id)), ("data", data)]);
    env::object_of(vec![("adapterType", Js::str(adapter)), ("recordType", Js::str(record_type)), ("identity", identity)])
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
    /// For each request, how many answers the host had given when the
    /// engine sent it: the requests one step sends were all sent before
    /// any of them was answered. Not part of the output a transcript hashes.
    pub sent_after: Vec<usize>,
}

const MAX_ANSWERS: usize = 200_000;

pub fn drive(input: &Json, kept: &mut Kept) -> Driven {
    let mut driven = Driven { done: Json::Null, requests: Vec::new(), parks: Vec::new(), sent_after: Vec::new() };
    let mut positions: BTreeMap<u64, Js> = BTreeMap::new();
    let finish = |done: Json, driven: Driven| Driven { done, ..driven };
    let mut segment = match movement_engine::begin(&input.to_string()) {
        Ok(segment) => segment,
        Err(e) => return finish(json!({ "begin": format!("{e:?}") }), driven),
    };
    let mut step = match segment.start() {
        Ok(step) => step,
        Err(e) => return finish(json!({ "start": format!("{e:?}") }), driven),
    };
    let world = World::of(input);
    let mut outstanding = VecDeque::<(PendingRequest, usize)>::new();
    for answered in 0..MAX_ANSWERS {
        match step {
            Step::Done(done) => return finish(done, driven),
            Step::Pending(pending) => {
                outstanding.extend(pending.into_iter().map(|request| (request, answered)));
                let Some((request, sent_after)) = outstanding.pop_front() else { return finish(json!({ "stuck": true }), driven) };
                driven.requests.push(json!({ "f": request.family, "m": request.method, "id": request.id, "a": request.args }));
                driven.sent_after.push(sent_after);
                let answer = match serve(&request, kept, &mut driven.parks, &mut positions, &world) {
                    Ok(answer) => answer,
                    Err(e) => return finish(json!({ "serve": e }), driven),
                };
                let answer = movement_engine::read_answer(&answer.to_string()).expect("the scripted host answers on the wire");
                step = match segment.answer(request.id, answer) {
                    Ok(step) => step,
                    Err(e) => return finish(json!({ "answer": format!("{e:?}") }), driven),
                };
            }
        }
    }
    finish(json!({ "steps": "too many" }), driven)
}

fn serve(request: &PendingRequest, kept: &mut Kept, parks: &mut Vec<(String, Json)>, positions: &mut BTreeMap<u64, Js>, world: &World) -> Result<Json, String> {
    let a = &request.args;
    let text = |k: &str| a[k].as_str().unwrap_or_default().to_string();
    Ok(match (request.family, request.method.as_str()) {
        ("check", "program") => json!({ "value": { "diagnostics": [], "stamps": [] } }),
        ("control.cancel", _) => json!({ "value": kept.cancel_after.is_some_and(|n| kept.reads.len() >= n) }),
        ("trace", _) | ("segment", _) => json!({}),
        ("clock", "now") => json!({ "value": { "nowIso": NOW } }),
        ("ids", "mint") => json!({ "value": "id-1" }),
        ("llm.transforms", "invoke") => {
            let plugin = world.plugin(&text("plugin"));
            let mut answer = plugin_answer(plugin);
            if plugin.is_none_or(|p| p["priced"].as_bool().unwrap_or(true)) {
                answer["cost"] = json!([{ "source": "service:test.fetch", "microdollars": 1_000_000 }]);
            }
            json!({ "value": env::encode_plain(&env::js_of_json(&answer)) })
        }
        ("llm.transforms", "answer") => json!({ "value": plugin_answer(world.plugin(&text("plugin")))["data"]["value"].clone() }),
        ("llm.extractCall", "call") => {
            let answer = json!({ "parsedJson": extraction_answer(a) });
            json!({ "value": env::encode_plain(&env::js_of_json(&answer)) })
        }
        ("llm", "arbitrateEntities") => json!({ "value": { "index": null } }),
        ("locks", "acquire") => json!({ "value": { "token": "lock-1" } }),
        ("files", "resolveFileText") => json!({ "value": env::encode_plain(&env::js_of_json(&json!({ "text": "file text" }))) }),
        ("files", "render") => json!({ "value": env::encode_plain(&env::js_of_json(&json!({ "text": "rendered" }))) }),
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
        ("park.waits", "mark") => json!({ "value": { "mark": 0 } }),
        // The wait is named by what it waits on, so the arrivals request can say which landing fits.
        ("park.waits", "open") => json!({ "value": { "waitId": format!("{}|{}|{}", text("adapterType"), text("edge"), &sha256(&a.to_string())[..8]) } }),
        ("park.waits", "arrivals") => {
            let arrivals = if world.woken { arrivals_of(&text("waitId"), world) } else { Vec::new() };
            json!({ "value": env::encode_plain(&env::js_of_json(&json!({ "arrivals": arrivals }))) })
        }
        ("park.waits", "note") => json!({ "value": { "counts": true } }),
        ("park.bindings", _) | ("park.waits", _) | ("park", _) => json!({}),
        ("adapters", "resolve") => {
            let adapter = a["adapterType"].as_str().unwrap_or("crm").to_string();
            let credential = a["credentialsId"].as_str().unwrap_or_default();
            // Named by what it resolves, not by how many came before it; the
            // credential rides in the name so a call finds the connection's schema.
            let instance = format!("{adapter}:{credential}:{}", &sha256(&a.to_string())[..12]);
            json!({ "value": {
                "instance": instance, "adapterType": adapter, "supportedTriggers": ["webhook"],
                "capabilities": { "traversal": { "incoming": false, "edgeProperties": false }, "resources": false },
                "methods": ["listEntryPoints", "describe", "resolveEntity", "getFieldValue", "getRelated", "createRecord", "updateRecord", "deleteRecord", "linkRecords", "unlinkRecords", "awaitKeys"] } })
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
            let mut named = instance.split(':');
            let adapter = named.next().filter(|s| !s.is_empty()).unwrap_or("crm");
            let schema = world.schema(adapter, named.next().unwrap_or_default());
            let from_type = match get(&position, "recordType") {
                Js::String(record_type) => Some(record_type.to_string()),
                _ => None,
            };
            let method = a["method"].as_str().unwrap_or_default();
            let sent = env::json_of_js(&args);
            let result = match method {
                "getRelated" => {
                    let from = if matches!(position, Js::Null) { "root".to_string() } else { get(&get(&position, "identity"), "recordId").to_js_string() };
                    let found = match (adapter, schema) {
                        (adapter, Some(schema)) if adapter != "crm" => {
                            let target = world.edge_target(schema, from_type.as_deref(), &field).unwrap_or("Record");
                            (0..world.count(schema, from_type.as_deref(), &field)).map(|i| record_of(adapter, target, &format!("{from}-{target}-{i}"), env::js_of_json(&world.data(Some(schema), target, i)))).collect()
                        }
                        _ => related(adapter, &field, &from),
                    };
                    Js::array(found.into_iter().map(|p| env::object_of(vec![("position", p)])).collect())
                }
                "getFieldValue" => {
                    if kept.cancel_after.is_some() {
                        kept.reads.insert(format!("{}.{field}", get(&get(&position, "identity"), "recordId").to_js_string()));
                    }
                    let held = if matches!(position, Js::Null) { Js::Null } else { get(&get(&get(&position, "identity"), "data"), &field) };
                    let declared = schema.zip(from_type.as_deref()).and_then(|(schema, record_type)| world.properties(schema, record_type).into_iter().find(|(name, _)| *name == field));
                    match (&held, declared) {
                        (Js::Undefined | Js::Null, Some((name, ty))) => env::js_of_json(&world::fill(ty, name, 0)),
                        _ => held,
                    }
                }
                "describe" => {
                    let record_type = sent["typeId"].as_str().or_else(|| sent["recordType"].as_str()).unwrap_or_default();
                    let fields = schema.map(|schema| world.writable(schema, record_type)).unwrap_or_default();
                    let fields: Vec<Json> = fields.iter().map(|(name, ty)| json!({ "fieldId": name, "displayName": name, "kind": world::kind_of(ty), "writable": true, "required": false })).collect();
                    env::js_of_json(&json!({ "typeId": record_type, "displayName": record_type, "fields": fields, "references": [] }))
                }
                "createRecord" | "updateRecord" => {
                    let record_type = sent["recordType"].as_str().unwrap_or_default();
                    // A handle built from the request alone.
                    let made = format!("made-{}", &sha256(&format!("{method}{sent}"))[..10]);
                    let id = sent["externalId"].as_str().map_or(made, String::from);
                    env::js_of_json(&json!({ "adapterType": adapter, "externalId": id, "recordType": record_type, "data": sent.get("fields").cloned().unwrap_or(json!({})) }))
                }
                "resolveEntity" => env::js_of_json(&json!({ "candidates": [] })),
                "linkRecords" => env::js_of_json(&json!({ "created": true })),
                "unlinkRecords" => env::js_of_json(&json!({ "removed": true })),
                "deleteRecord" => env::js_of_json(&json!({})),
                "awaitKeys" => {
                    let heads = sent["heads"].as_array().cloned().unwrap_or_default();
                    env::js_of_json(&Json::Array(heads.iter().map(|head| json!({ "key": format!("key-{}", head["recordId"].as_str().unwrap_or_default()) })).collect()))
                }
                _ => Js::Null,
            };
            json!({ "value": { "result": env::encode_plain(&result) } })
        }
        _ => json!({}),
    })
}

/// What arrived on the wait a wake is for: one landing of the record the edge
/// lands on, its fields filled by rule.
fn arrivals_of(wait_id: &str, world: &World) -> Vec<Json> {
    let mut named = wait_id.split('|');
    let (adapter, edge) = (named.next().unwrap_or_default(), named.next().unwrap_or_default());
    let schema = world.schema(adapter, "");
    let record_type = schema.and_then(|schema| world.edge_target(schema, None, edge)).unwrap_or("Record");
    let landing = json!({ "recordId": "arrival-1", "recordType": record_type, "fields": world.data(schema, record_type, 0) });
    vec![json!({ "seq": 1, "identity": "arrival-1", "landing": landing })]
}

/// A plugin's answer, fitted to the output its catalog entry declares: a
/// value (its text and `data.value`), a record's fields, or a few records.
fn plugin_answer(plugin: Option<&Json>) -> Json {
    let output = plugin.map(|p| &p["output"]).filter(|o| o.is_object());
    let fields = |output: &Json| -> Json {
        let declared = output["fields"].as_object().cloned().unwrap_or_default();
        Json::Object(declared.iter().map(|(name, ty)| (name.clone(), world::fill(ty, name, 0))).collect())
    };
    match output.and_then(|o| o["kind"].as_str()) {
        Some("value") => {
            let value = world::fill(&output.map_or(json!("text"), |o| o["type"].clone()), "value", 0);
            match &value {
                Json::String(text) => json!({ "text": text, "data": { "value": value } }),
                _ => json!({ "data": { "value": value } }),
            }
        }
        Some("record") => json!({ "data": fields(output.unwrap_or(&Json::Null)) }),
        Some("records") => {
            let one = fields(output.unwrap_or(&Json::Null));
            json!({ "records": [one.clone(), one] })
        }
        _ => json!({ "text": "page", "data": { "value": "page" } }),
    }
}

/// An extraction's reply, as a model would give it for the shape the prompt's
/// last block asks for: every field filled from its stated type, each with
/// evidence, nested nodes as an array of one record.
fn extraction_answer(args: &Json) -> Json {
    let prompt = args["blocks"].as_array().and_then(|blocks| blocks.last()).and_then(|block| block["text"].as_str()).unwrap_or_default();
    let one = prompt.contains("the one record, as the object under `record`");
    // Each node of the guide: its indent, its name, its fields as (name, stated type).
    let mut nodes: Vec<(usize, String, Vec<(String, String)>)> = Vec::new();
    for line in prompt.lines().skip_while(|l| *l != "## What to extract").take_while(|l| *l != "## How to answer") {
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        if let Some(rest) = trimmed.strip_prefix("**") {
            nodes.push((indent, rest.split("**").next().unwrap_or_default().to_string(), Vec::new()));
        } else if let Some(rest) = trimmed.strip_prefix("- `") {
            let name = rest.split('`').next().unwrap_or_default().to_string();
            let stated = rest.split_once("` (").map(|(_, tail)| tail.split(')').next().unwrap_or_default().to_string()).unwrap_or_default();
            if let Some(node) = nodes.last_mut() {
                node.2.push((name, stated));
            }
        }
    }
    fn stated_value(stated: &str) -> Json {
        let first_option = |tail: &str| tail.split('|').next().unwrap_or_default().trim().to_string();
        if let Some(of) = stated.strip_prefix("list of ") {
            json!([stated_value(of)])
        } else if let Some(options) = stated.strip_prefix("enum: ") {
            json!(first_option(options))
        } else if let Some((_, options)) = stated.split_once("known values: ") {
            json!(first_option(options))
        } else {
            match stated {
                "number" => json!(1),
                "boolean" => json!(true),
                "date" | "datetime" => json!("2026-12-10T12:00:00.000Z"),
                s if s.starts_with("a record") || s.starts_with("a set of") || s == "json" => json!({}),
                _ => json!("a value"),
            }
        }
    }
    fn build(nodes: &[(usize, String, Vec<(String, String)>)], at: usize) -> Json {
        let (indent, _, fields) = &nodes[at];
        let mut record = serde_json::Map::new();
        for (name, stated) in fields {
            record.insert(name.clone(), json!({ "value": stated_value(stated), "evidence": { "item": 1, "quote": "a value" } }));
        }
        for (child, (child_indent, name, _)) in nodes.iter().enumerate().skip(at + 1).take_while(|(_, (i, _, _))| i > indent) {
            if *child_indent == indent + 2 {
                record.insert(name.clone(), json!([build(nodes, child)]));
            }
        }
        Json::Object(record)
    }
    if nodes.is_empty() {
        return if one { json!({ "record": null }) } else { json!({ "records": [] }) };
    }
    let record = build(&nodes, 0);
    if one { json!({ "record": record }) } else { json!({ "records": [record] }) }
}
