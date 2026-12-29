//! The requests a segment makes of its host, one builder per host call, named
//! after the `EngineHost` groups (lf-platform's apps/api/src/services/movement_engine/
//! host.ts, docs/contracts/host-families.md). A builder is the only place a request's
//! shape is written: the executor carries `{family, method, args}` without
//! reading them, and the TypeScript shim routes on the same pair, so a shape
//! change touches a builder and its route and nothing between.

use std::rc::Rc;

use serde::Serialize;
use serde_json::{Value as Json, json};

/// The `EngineHost` families a request can address (docs/contracts/host-families.md;
/// host.ts `HOST_FAMILIES`), spelled as the manifest spells them, plus the
/// ones that are this engine's own and never reach an `EngineHost`: `Check`
/// (the TypeScript checker, until the checker is Rust), and in test builds only `Echo` (the protocol's own probe, served by no
/// host).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Adapters,
    Llm,
    LlmExtractCall,
    LlmTransforms,
    ParkSink,
    Park,
    ParkWaits,
    ParkSources,
    ControlCancel,
    Locks,
    Trace,
    Clock,
    Files,
    Ids,
    Runs,
    Check,
    Log,
    #[cfg(test)]
    Echo,
}

const FAMILIES: &[Family] = &[
    Family::Adapters,
    Family::Llm,
    Family::LlmExtractCall,
    Family::LlmTransforms,
    Family::ParkSink,
    Family::Park,
    Family::ParkWaits,
    Family::ParkSources,
    Family::ControlCancel,
    Family::Locks,
    Family::Trace,
    Family::Clock,
    Family::Files,
    Family::Ids,
    Family::Runs,
    Family::Check,
    Family::Log,
    #[cfg(test)]
    Family::Echo,
];

impl Family {
    pub fn as_str(self) -> &'static str {
        match self {
            Family::Adapters => "adapters",
            Family::Llm => "llm",
            Family::LlmExtractCall => "llm.extractCall",
            Family::LlmTransforms => "llm.transforms",
            Family::ParkSink => "park.sink",
            Family::Park => "park",
            Family::ParkWaits => "park.waits",
            Family::ParkSources => "park.sources",
            Family::ControlCancel => "control.cancel",
            Family::Locks => "locks",
            Family::Trace => "trace",
            Family::Clock => "clock",
            Family::Files => "files",
            Family::Ids => "ids",
            Family::Runs => "runs",
            Family::Check => "check",
            Family::Log => "log",
            #[cfg(test)]
            Family::Echo => "echo",
        }
    }

    pub fn parse(name: &str) -> Option<Family> {
        FAMILIES.iter().copied().find(|family| family.as_str() == name)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub family: Family,
    pub method: String,
    pub args: Json,
}

impl Request {
    /// A request the host keeps nothing of: a read, a check, a clock, the
    /// cancel gate. Everything else (a write, a lock, a priced call, an id,
    /// a park, the trace, a log line) is an effect.
    pub fn is_read(&self) -> bool {
        match self.family {
            Family::Check | Family::Clock | Family::ControlCancel => true,
            Family::ParkWaits => matches!(self.method.as_str(), "mark" | "arrivals"),
            Family::ParkSources => self.method == "load",
            Family::ParkSink => self.method == "collectBranchExports",
            Family::Adapters if self.method == "resolve" => true,
            Family::Adapters => matches!(
                self.args.get("method").and_then(Json::as_str),
                Some(
                    "listEntryPoints"
                        | "describe"
                        | "edgesFrom"
                        | "resolveEntity"
                        | "getFieldValue"
                        | "getRelated"
                        | "iterateRelatedPage"
                        | "listEventTypes"
                        | "awaitKeys"
                        | "readRecord"
                        | "translateFilter"
                        | "getDedupRules"
                        | "describeOpaqueId"
                )
            ),
            _ => false,
        }
    }
}

/// An adapter instance as `adapters.resolve` answered it: its opaque id,
/// meaningful only within the segment, and the methods it implements (an
/// optional member such as `readRecord` is asked of this list, never of the
/// host).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instance {
    pub id: String,
    pub methods: Rc<Vec<String>>,
}

impl Instance {
    pub fn has(&self, method: &str) -> bool {
        self.methods.iter().any(|m| m == method)
    }
}

/// `adapters.resolve`'s request, as docs/contracts/host-families.md writes it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolveAdapter {
    /// The instance's slug.
    pub adapter_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credentials_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub construction_args: Option<std::collections::BTreeMap<String, String>>,
    pub role: Role,
    /// A target whose writes are rehearsed: the host captures them into its
    /// write sink and never makes them.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub dry_run: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Source,
    Target,
}

/// Every request but `check`'s and `builtins`' names the segment it is made
/// in: the id the run host's `segment.open` answered, handed to this engine
/// in its input.
fn in_segment(segment: &str, mut args: Json) -> Json {
    if let Some(object) = args.as_object_mut() {
        object.insert("segmentId".into(), json!(segment));
    }
    args
}

pub mod adapters {
    use super::*;

    /// Answered with the instance as data (crate::host::instance_of).
    pub fn resolve(segment: &str, input: &ResolveAdapter) -> Request {
        let args = serde_json::to_value(input).expect("a ResolveAdapter is always JSON");
        Request { family: Family::Adapters, method: "resolve".into(), args: in_segment(segment, args) }
    }

    /// One call into an instance: the method and its one argument object
    /// (the adapter protocol's `params`), answered `{result}` or `{error:
    /// {kind, message, name?, detail?}}`. `args` and `result` cross on the
    /// eval wire (crate::env, `wire: true`): key order, `undefined` and the
    /// numbers JSON cannot say cross as the JavaScript has them, so the host
    /// is handed exactly what the TypeScript engine hands it.
    pub fn call(segment: &str, instance: &Instance, method: &str, args: Json) -> Request {
        Request {
            family: Family::Adapters,
            method: "call".into(),
            args: in_segment(segment, json!({ "instance": instance.id, "method": method, "args": args, "wire": true })),
        }
    }

    /// A call whose argument object leads with a `position`, sent by handle:
    /// `positionRef` names a position the segment registered with its host,
    /// and `position` (on the eval wire) registers it, on the first call that
    /// names it. `args` is the rest of the argument object; the host's
    /// adapter receives `{position, ...args}` (the shim, rust_host.ts, keeps
    /// the segment's positions). A read re-sends a handle, not the record.
    pub fn call_at(segment: &str, instance: &Instance, method: &str, position: PositionArg, args: Json) -> Request {
        let mut request = call(segment, instance, method, args);
        request.args["positionRef"] = json!(position.reference);
        if let Some(value) = position.value {
            request.args["position"] = value;
        }
        request
    }

    /// A position by handle: its number in the segment, and the position
    /// itself the first time it is named.
    pub struct PositionArg {
        pub reference: u32,
        pub value: Option<Json>,
    }
}

pub mod llm {
    use super::*;

    /// The identity judge over a write's candidates (`arbitrateEntities`), a
    /// priced call: the run's `budget` goes in, values on the eval wire;
    /// answered `{index: number | null, judgeUnavailable?, cost?}` or a
    /// budget refusal `{error: {kind: "budget", message}, cost?}`.
    pub fn arbitrate_entities(segment: &str, arbitration: Arbitration, budget: Json) -> Request {
        let Arbitration { asserted, candidates, record_type, constraints, language_version } = arbitration;
        Request {
            family: Family::Llm,
            method: "arbitrateEntities".into(),
            args: in_segment(
                segment,
                json!({
                    "asserted": asserted,
                    "candidates": candidates,
                    "recordType": record_type,
                    "constraints": constraints,
                    "languageVersion": language_version,
                    "budget": budget,
                }),
            ),
        }
    }

    /// The extraction call's model call (`llm.extractCall.call`), a priced
    /// call: its prompt as blocks, the last the shape; answered on the eval
    /// wire with `{parsedJson, rawText?, usage?, cost?}`, or a budget
    /// refusal. Its members in the order run_context.ts hands them on.
    pub(crate) fn extract_call(segment: &str, system: &str, blocks: Vec<Json>, label: &str, settings: &crate::extract::run::CallSettings, budget: Json) -> Request {
        let mut args = serde_json::Map::new();
        args.insert("system".into(), json!(system));
        args.insert("blocks".into(), Json::Array(blocks));
        args.insert("label".into(), json!(label));
        args.insert("model".into(), json!(settings.model));
        if let Some(effort) = &settings.effort {
            args.insert("effort".into(), json!(effort));
        }
        if let Some(max_tokens) = settings.max_tokens {
            args.insert("maxTokens".into(), json!(max_tokens));
        }
        args.insert("segmentId".into(), json!(segment));
        args.insert("budget".into(), budget);
        args.insert("wire".into(), json!(true));
        Request { family: Family::LlmExtractCall, method: "call".into(), args: Json::Object(args) }
    }

    /// A plugin invocation (`llm.transforms.invoke`), a priced call: the
    /// plugin as registered, its arguments and the entity's fields so far on
    /// the eval wire; answered on the wire with `{text?, data?, records?,
    /// outcome?, cost?}`, or a budget refusal.
    pub fn transforms_invoke(segment: &str, plugin: &str, config: Json, extracted_context: Json, budget: Json) -> Request {
        Request {
            family: Family::LlmTransforms,
            method: "invoke".into(),
            args: in_segment(
                segment,
                json!({ "plugin": plugin, "config": config, "extractedContext": extracted_context, "budget": budget, "wire": true }),
            ),
        }
    }

    /// A pure plugin's answer for `args` (`llm.transforms.answer`), which
    /// the host may keep as it keeps the answers a listen's filter asks:
    /// `{value}`, or `{unreachable}` naming why the host could not ask it.
    /// The arguments are plain JSON, by position, as the listen judge asks.
    pub fn transforms_answer(segment: &str, plugin: &str, args: Json) -> Request {
        Request { family: Family::LlmTransforms, method: "answer".into(), args: in_segment(segment, json!({ "plugin": plugin, "args": args })) }
    }

    /// What the judge is asked.
    pub struct Arbitration<'a> {
        pub asserted: Json,
        pub candidates: Json,
        pub record_type: &'a str,
        pub constraints: Json,
        pub language_version: &'a str,
    }
}

pub mod locks {
    use super::*;

    /// The segment's cross-run write locks, taken by name (sorted, each
    /// once): answered `{token}` once held.
    pub fn acquire(segment: &str, names: &[String]) -> Request {
        Request { family: Family::Locks, method: "acquire".into(), args: in_segment(segment, json!({ "names": names })) }
    }

    /// What one earlier `acquire` took, given back by its token.
    pub fn release(segment: &str, token: &str) -> Request {
        Request { family: Family::Locks, method: "release".into(), args: in_segment(segment, json!({ "token": token })) }
    }
}

pub mod park {
    use super::*;

    /// A timer park (`sleep`): the leaf's address, its `ParkedScopeState`
    /// (on the eval wire, so its objects keep their key order, `wire:
    /// true`), and when to wake it, an ISO 8601 instant.
    pub fn commit_timer_park(segment: &str, address: &str, state: Json, wake_at: &str) -> Request {
        Request {
            family: Family::ParkSink,
            method: "commitTimerPark".into(),
            args: in_segment(segment, json!({ "address": address, "state": state, "wakeAt": wake_at, "wire": true })),
        }
    }

    /// An engine-initiated suspension (`suspendFlow`): the leaf's address and
    /// its suspended `ParkedScopeState`, on the eval wire. Asked only of a
    /// host that serves it (`SegmentInput::serves`).
    pub fn commit_suspension(segment: &str, address: &str, state: Json) -> Request {
        Request {
            family: Family::ParkSink,
            method: "commitSuspension".into(),
            args: in_segment(segment, json!({ "address": address, "state": state, "wire": true })),
        }
    }

    /// An await park on a wait (crate::waits): the leaf's state (on the
    /// eval wire) and the wait whose arrivals wake it.
    pub fn commit_await_park(segment: &str, address: &str, state: Json, wait_id: &str) -> Request {
        Request {
            family: Family::ParkSink,
            method: "commitAwaitPark".into(),
            args: in_segment(segment, json!({ "address": address, "state": state, "waitId": wait_id, "wire": true })),
        }
    }

    /// A join frame's pending count: how many of its children parked.
    pub fn record_join(segment: &str, frame_address: &str, parked_children: usize) -> Request {
        Request {
            family: Family::ParkSink,
            method: "recordJoin".into(),
            args: in_segment(segment, json!({ "frameAddress": frame_address, "parkedChildren": parked_children })),
        }
    }

    /// A finished branch's exports at its join frame (on the eval wire: the
    /// descriptors keep their key order).
    pub fn persist_branch_export(segment: &str, frame_address: &str, branch_address: &str, branch_index: i64, exports: Json) -> Request {
        Request {
            family: Family::ParkSink,
            method: "persistBranchExport".into(),
            args: in_segment(
                segment,
                json!({ "frameAddress": frame_address, "branchAddress": branch_address, "branchIndex": branch_index, "exports": exports, "wire": true }),
            ),
        }
    }

    /// A resumed branch completed: its decrement of the frame, answered
    /// `{closed}`.
    pub fn decrement_join(segment: &str, frame_address: &str, branch_address: &str, leaf_address: &str) -> Request {
        Request {
            family: Family::ParkSink,
            method: "decrementJoin".into(),
            args: in_segment(segment, json!({ "frameAddress": frame_address, "branchAddress": branch_address, "leafAddress": leaf_address })),
        }
    }

    /// Every branch's exports at a frame, by branch index, answered on the
    /// eval wire.
    pub fn collect_branch_exports(segment: &str, frame_address: &str) -> Request {
        Request {
            family: Family::ParkSink,
            method: "collectBranchExports".into(),
            args: in_segment(segment, json!({ "frameAddress": frame_address, "wire": true })),
        }
    }

    /// Every park at or below each prefix withdrawn (the race cascade).
    pub fn cancel_subtrees(segment: &str, subtree_addresses: &[String], exclude_leaf: Option<&str>) -> Request {
        let mut args = json!({ "subtreeAddresses": subtree_addresses });
        if let Some(leaf) = exclude_leaf {
            args["excludeLeaf"] = json!(leaf);
        }
        Request { family: Family::ParkSink, method: "cancelSubtrees".into(), args: in_segment(segment, args) }
    }

    /// "Resume the run parked on this wait" (`park.wake`): asked when an
    /// arrival that counts was logged while the run was parking.
    pub fn wake(segment: &str, wait_id: &str) -> Request {
        Request { family: Family::Park, method: "wake".into(), args: in_segment(segment, json!({ "waitId": wait_id })) }
    }

    /// The arrival log's mark now (`park.waits.mark`), answered `{mark}`:
    /// every arrival logged after it is above it. Taken before a record
    /// enters the run, so what arrives while it enters still counts.
    pub fn wait_mark(segment: &str) -> Request {
        Request { family: Family::ParkWaits, method: "mark".into(), args: in_segment(segment, json!({})) }
    }

    /// A wait opened on `edge` of the record the adapter keys `key`,
    /// reading the arrivals logged after `since`; answered `{waitId}`. A run
    /// that already waits there keeps that wait and its mark. `key` None:
    /// the adapter said the record is gone (`gone: true`), so nothing can
    /// arrive on the wait, and a park on it is stranded.
    pub fn open_wait(segment: &str, adapter_type: &str, edge: &str, key: Option<&str>, record_id: &str, since: i64) -> Request {
        let args = match key {
            Some(key) => json!({ "adapterType": adapter_type, "edge": edge, "key": key, "recordId": record_id, "since": since }),
            None => json!({ "adapterType": adapter_type, "edge": edge, "gone": true, "recordId": record_id, "since": since }),
        };
        Request { family: Family::ParkWaits, method: "open".into(), args: in_segment(segment, args) }
    }

    /// What a wait has yet to judge, in log order, answered on the eval wire
    /// `{arrivals: [{seq, identity, version?, landing}]}`.
    pub fn wait_arrivals(segment: &str, wait_id: &str) -> Request {
        Request { family: Family::ParkWaits, method: "arrivals".into(), args: in_segment(segment, json!({ "waitId": wait_id, "wire": true })) }
    }

    /// The wait judged an arrival: answered `{counts}`, whether it counts
    /// (it matched, and its record did not match last time).
    pub fn note_arrival(segment: &str, wait_id: &str, identity: &str, version: Option<&str>, matched: bool) -> Request {
        let mut args = json!({ "waitId": wait_id, "identity": identity, "matched": matched });
        if let Some(version) = version {
            args["version"] = json!(version);
        }
        Request { family: Family::ParkWaits, method: "note".into(), args: in_segment(segment, args) }
    }

    /// A library's text kept once, by its content (`park.sources`): a
    /// park names it by the hash this answers (`{hash}`) where it would
    /// carry the text.
    pub fn save_source(segment: &str, source: &str) -> Request {
        Request { family: Family::ParkSources, method: "save".into(), args: in_segment(segment, json!({ "source": source })) }
    }

    /// The text a park named by its hash, answered `{source}`.
    pub fn load_source(segment: &str, hash: &str) -> Request {
        Request { family: Family::ParkSources, method: "load".into(), args: in_segment(segment, json!({ "hash": hash })) }
    }

    /// The run is pausing at its cost cap: what it spent against the cap.
    /// Asked only of a host that serves it and can suspend.
    pub fn commit_limit_pause(segment: &str, cap: &crate::ledger::CapExceeded) -> Request {
        Request {
            family: Family::ParkSink,
            method: "commitLimitPause".into(),
            args: in_segment(
                segment,
                json!({ "limit": "cost", "capMicrodollars": cap.cap_microdollars, "spentMicrodollars": cap.spent_microdollars }),
            ),
        }
    }
}

pub mod control {
    use super::*;

    /// The cancel gate at a statement boundary: answered true once a cancel
    /// is requested.
    pub fn cancelled(segment: &str) -> Request {
        Request { family: Family::ControlCancel, method: "cancelled".into(), args: in_segment(segment, json!({})) }
    }

    /// The run's last cancel check, undebounced.
    pub fn cancelled_now(segment: &str) -> Request {
        Request { family: Family::ControlCancel, method: "cancelledNow".into(), args: in_segment(segment, json!({})) }
    }
}

pub mod trace {
    use super::*;

    /// Entries appended to the run's trace as they land. `closing` marks the
    /// hand-over as the segment ends (the shim's own marker, never the
    /// host's): its failure is logged, not the run's.
    pub fn append(segment: &str, entries: &[crate::recording::Traced], closing: bool) -> Request {
        // On the eval wire, so each entry's members keep the TypeScript's
        // order (serde's maps sort them).
        let mut list = crate::env::PlainList::with_capacity(entries.len());
        for traced in entries {
            traced.write_onto(&mut list);
        }
        // Moved into the arguments: `json!` would write the whole list out
        // again only to free the first.
        let mut args = serde_json::Map::new();
        args.insert("entries".into(), list.finish());
        args.insert("wire".into(), Json::Bool(true));
        if closing {
            args.insert("closing".into(), Json::Bool(true));
        }
        Request { family: Family::Trace, method: "append".into(), args: in_segment(segment, Json::Object(args)) }
    }
}

pub mod clock {
    use super::*;

    /// The host's instant now, answered `{nowIso}`: the engine reads no
    /// clock of its own.
    pub fn now(segment: &str) -> Request {
        Request { family: Family::Clock, method: "now".into(), args: in_segment(segment, json!({})) }
    }

    /// The instant a `clock.now` answer names, in milliseconds since the
    /// epoch; `None` for an answer that names none.
    pub fn instant_of(answer: Option<&Json>) -> Option<f64> {
        // A `toISOString` text names its offset: no zone reads it.
        crate::js_date::parse(answer?.get("nowIso")?.as_str()?)
    }
}

pub mod files {
    use super::*;

    /// A source file's text (`files.resolveFileText`), a priced call: the
    /// descriptor on the eval wire; answered on the wire with `{text,
    /// rawTextId?}` or `{unreadable, detail?}`, and `cost?`, or a budget
    /// refusal.
    pub fn resolve_file_text(segment: &str, file: Json, budget: Json) -> Request {
        Request {
            family: Family::Files,
            method: "resolveFileText".into(),
            args: in_segment(segment, json!({ "file": file, "budget": budget, "wire": true })),
        }
    }

    /// `FILE(content, type)`'s artifact (`files.render`): answered with its
    /// descriptor on the eval wire.
    pub fn render(segment: &str, content: &str, kind: &str) -> Request {
        Request { family: Family::Files, method: "render".into(), args: in_segment(segment, json!({ "content": content, "type": kind })) }
    }
}

pub mod ids {
    use super::*;

    /// `count` fresh ids (`ids.mint`, `count` ≥ 1), answered as that many
    /// distinct texts: the engine mints none of its own.
    pub fn mint(segment: &str, count: usize) -> Request {
        Request { family: Family::Ids, method: "mint".into(), args: in_segment(segment, json!({ "count": count })) }
    }
}

pub mod runs {
    use super::*;

    /// The function a fire names, in the file that declares it.
    pub struct Callee<'a> {
        /// That file as an import names it, None for the run's own root file.
        pub file: Option<&'a str>,
        /// The name it declares there, never an importer's alias.
        pub function: &'a str,
        /// Reached through an import of the file the fire is written in, so
        /// only an exported function may be started. A library's fire of its
        /// own neighbour names that library as `file` and is not imported,
        /// which `file` alone cannot tell.
        pub imported: bool,
    }

    /// A new run of a top level function, started by the host on the
    /// current text of the file that declares it (`fire`); the run asking
    /// does not wait for it. `args` one saved descriptor per parameter, in
    /// declared order, on the eval wire as a park state is, handed back as
    /// the new run's `args` untouched; `key` the fire's address, the same
    /// each time the same statement fires in the same place. Asked only of a
    /// host that serves it, and answered as `fire_answer` reads.
    pub fn fire(segment: &str, callee: &Callee, args: Vec<Json>, key: &str) -> Request {
        let Callee { file, function, imported } = callee;
        Request {
            family: Family::Runs,
            method: "fire".into(),
            args: in_segment(segment, json!({ "file": file, "function": function, "imported": imported, "args": args, "key": key })),
        }
    }

    /// What a host answered a fire.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum Fired {
        /// The run it started.
        Started(String),
        /// It started none, and says why.
        Refused { refusal: Refusal, message: String },
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Refusal {
        /// The run has started as many runs as its host lets one start.
        Cap,
        /// The function is not there to start: gone, or no longer exported.
        Missing,
        /// The arguments do not fit the function as its file reads now.
        Misfit,
    }

    impl Refusal {
        fn parse(word: &str) -> Option<Refusal> {
            match word {
                "cap" => Some(Refusal::Cap),
                "missing" => Some(Refusal::Missing),
                "misfit" => Some(Refusal::Misfit),
                _ => None,
            }
        }
    }

    /// `{run}` or `{refused: "cap" | "missing" | "misfit", message}`; None
    /// for anything else.
    pub fn fire_answer(answer: Option<&Json>) -> Option<Fired> {
        let answer = answer?.as_object()?;
        match (answer.get("run"), answer.get("refused"), answer.get("message")) {
            (Some(Json::String(run)), None, None) if answer.len() == 1 => Some(Fired::Started(run.clone())),
            (None, Some(Json::String(refused)), Some(Json::String(message))) if answer.len() == 2 => {
                Some(Fired::Refused { refusal: Refusal::parse(refused)?, message: message.clone() })
            }
            _ => None,
        }
    }
}

pub mod log {
    use super::*;

    /// Lines on the platform's log (`logger.info` / `logger.warn`), each
    /// `{level, message, fields}`, the run they belong to added by the
    /// shim: what the TypeScript engine logs, sent as a statement ends so a
    /// line costs no yield inside a fan.
    pub fn write(lines: Vec<Json>) -> Request {
        Request { family: Family::Log, method: "write".into(), args: json!({ "lines": lines }) }
    }
}

pub mod check {
    use super::*;

    /// The pinned source checked against the run's snapshot (the host's,
    /// which the segment was handed too): answered
    /// `{diagnostics, link?, stamps}` (crate::program reads it). A program
    /// that fails its check never gets an answer: the host ends the run with
    /// MOVENG_CHECK, as the TypeScript engine does before it runs anything.
    /// The host checks it under its own release: the run's pin was held to
    /// the rule before the run began.
    pub fn program(source: &str) -> Request {
        Request { family: Family::Check, method: "program".into(), args: json!({ "source": source }) }
    }

    /// `x IS <Decl>` of a record a system describes: does `schema`'s
    /// `record_type` carry everything the file's declaration declares, by
    /// the checker's assignability (`surfaceMisfit`)? Answered `{fits}`, or
    /// `{undescribed: true}` when the schema enumerates nothing there.
    /// `file`: the library the declaration is written in (the snapshot's
    /// file by its path), absent for the root's `source`. `path`: the
    /// declared edges from the declaration's root to the node the record is
    /// compared with (a record a synthesised node's edge holds); empty, the
    /// root, and the request carries none.
    pub fn compatible(source: &str, file: Option<&str>, declaration: &str, schema: Json, record_type: &str, path: &[String]) -> Request {
        let mut args = json!({ "source": source, "declaration": declaration, "schema": schema, "recordType": record_type });
        if let Some(file) = file {
            args["file"] = json!(file);
        }
        if !path.is_empty() {
            args["path"] = json!(path);
        }
        Request { family: Family::Check, method: "compatible".into(), args }
    }
}

/// The instance a `resolve` answer describes.
pub fn instance_of(answer: &Json) -> Option<Instance> {
    let id = answer.get("instance").and_then(Json::as_str)?.to_string();
    let methods = answer
        .get("methods")
        .and_then(Json::as_array)?
        .iter()
        .map(|m| m.as_str().map(String::from))
        .collect::<Option<Vec<_>>>()?;
    Some(Instance { id, methods: Rc::new(methods) })
}

/// An `adapters.call` answer read: the result (still on the eval wire), or
/// the host's error as data.
pub enum CallAnswer {
    Result(Option<Json>),
    Error(Json),
}

/// `{result} | {error}`, either with the `cost` lines the module answered
/// it with (what a paid service it reached spent), charged to the run.
pub fn call_answer(answer: Option<Json>) -> Result<(CallAnswer, Option<Json>), String> {
    let Some(Json::Object(mut envelope)) = answer else {
        return Err("an adapters.call answer is {result} or {error}".into());
    };
    let cost = envelope.remove("cost");
    match (envelope.remove("result"), envelope.remove("error")) {
        (result, None) if envelope.is_empty() => Ok((CallAnswer::Result(result), cost)),
        (None, Some(error)) if error.get("message").is_some_and(Json::is_string) => Ok((CallAnswer::Error(error), cost)),
        _ => Err("an adapters.call answer is {result} or {error: {kind, message}}, and cost?".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::js::Js;
    use crate::recording::{Place, RecordedValue, Recording, Traced};
    use crate::trace::TraceEntry;

    /// The entries as every entry was written before a gate went straight
    /// onto the wire: each built as its object, the list written out whole.
    fn as_objects(entries: &[Traced]) -> Json {
        crate::env::encode_plain(&Js::array(entries.iter().map(Traced::to_js).collect()))
    }

    fn gate(reads: Option<Vec<(&str, RecordedValue)>>, placed: bool) -> Traced {
        let reads = reads.map(|reads| reads.into_iter().map(|(name, read)| (std::rc::Rc::from(name), read)).collect());
        let place = placed.then(|| Place { file: "sha256:ab".into(), line: 3, col: 7 });
        Traced { entry: TraceEntry::Gate { outcome: placed, reads }, address: placed.then(|| "s1.b0.s2".into()), place }
    }

    fn nested(levels: usize) -> Js {
        (0..levels).fold(Js::Number(1.5), |inner, _| Js::array(vec![inner]))
    }

    #[test]
    fn a_gate_on_the_wire_is_the_entry_its_object_was() {
        let short = Recording { max_text_chars: 3, max_list_items: 1, ..Recording::values() };
        let value = crate::env::js_of_json(&json!({ "Name": "a long name", "Stage": [1, 2, 3], "Amount": -0.0, "Owner": null }));
        let entries = vec![
            gate(None, false),
            gate(None, true),
            gate(Some(vec![("x", RecordedValue::of(&Js::Number(71.0), &Recording::values()))]), true),
            gate(
                Some(vec![
                    ("deal", RecordedValue::of(&value, &short)),
                    ("gone", RecordedValue::of(&Js::Undefined, &short)),
                    ("f", RecordedValue::unrecorded("a function")),
                ]),
                true,
            ),
            Traced { entry: TraceEntry::Warning { code: "W".into(), message: Some("m".into()) }, address: Some("s0".into()), place: None },
        ];
        assert_eq!(trace::append("g1", &entries, false).args["entries"], as_objects(&entries));
    }

    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn a_gate_read_too_deep_for_the_wire_keeps_the_list_from_crossing_as_before() {
        // Comparing and letting go of JSON this deep is serde_json's
        // recursion, which needs more stack than a test thread has.
        let checked = std::thread::Builder::new()
            .stack_size(256 << 20)
            .spawn(|| {
                // A read's value sits four levels under the list: around the
                // level past which the list crosses as too deep.
                for levels in [crate::env::MAX_WIRE_NESTING - 5, crate::env::MAX_WIRE_NESTING - 4, crate::env::MAX_WIRE_NESTING - 3] {
                    let read = RecordedValue::of(&nested(levels), &Recording::values());
                    let entries = vec![gate(None, false), gate(Some(vec![("deep", read)]), true)];
                    let written = trace::append("g1", &entries, false).args["entries"].clone();
                    assert_eq!(written, as_objects(&entries), "{levels} levels");
                    assert_eq!(written == json!(["x", "too deep"]), levels > crate::env::MAX_WIRE_NESTING - 4, "{levels} levels");
                }
            })
            .expect("a thread starts")
            .join();
        assert!(checked.is_ok());
    }

    #[test]
    fn builders_write_the_shapes_the_host_contract_names() {
        let resolve = adapters::resolve(
            "g1",
            &ResolveAdapter { adapter_type: "attio".into(), credentials_id: None, construction_args: None, role: Role::Target, dry_run: false },
        );
        assert_eq!((resolve.family.as_str(), resolve.method.as_str()), ("adapters", "resolve"));
        assert_eq!(resolve.args, json!({ "segmentId": "g1", "adapterType": "attio", "role": "target" }));
        let instance = instance_of(&json!({ "instance": "i3", "methods": ["readRecord"] })).unwrap();
        assert!(instance.has("readRecord") && !instance.has("linkRecords"));
        let call = adapters::call("g1", &instance, "readRecord", json!({ "recordId": "r1" }));
        assert_eq!(
            call.args,
            json!({ "segmentId": "g1", "instance": "i3", "method": "readRecord", "args": { "recordId": "r1" }, "wire": true })
        );
        assert_eq!(locks::acquire("g1", &["a".into()]).args, json!({ "segmentId": "g1", "names": ["a"] }));
        assert_eq!(locks::release("g1", "t1").args, json!({ "segmentId": "g1", "token": "t1" }));
        let cancel = control::cancelled("g1");
        assert_eq!((cancel.family.as_str(), cancel.args.clone()), ("control.cancel", json!({ "segmentId": "g1" })));
        assert_eq!(park::commit_timer_park("g1", "s0", json!(null), "2026-01-01T00:00:00.000Z").family.as_str(), "park.sink");
        let now = clock::now("g1");
        assert_eq!((now.family.as_str(), now.method.as_str(), now.args.clone()), ("clock", "now", json!({ "segmentId": "g1" })));
        assert_eq!(clock::instant_of(Some(&json!({ "nowIso": "2026-01-01T00:00:01.000Z" }))), Some(1_767_225_601_000.0));
        assert_eq!(clock::instant_of(Some(&json!({ "nowIso": "soon" }))), None);
        assert_eq!(clock::instant_of(Some(&json!({ "now": "2026-01-01T00:00:01.000Z" }))), None);
        let fire = runs::fire("g1", &runs::Callee { file: None, function: "Decide", imported: false }, vec![json!(["o", []])], "s1.i0.s0");
        assert_eq!((fire.family.as_str(), fire.method.as_str()), ("runs", "fire"));
        assert_eq!(fire.args, json!({ "segmentId": "g1", "file": null, "function": "Decide", "imported": false, "args": [["o", []]], "key": "s1.i0.s0" }));
        assert!(!fire.is_read());
        let check = check::program("src");
        assert_eq!((check.family.as_str(), check.method.as_str()), ("check", "program"));
        assert_eq!(check.args, json!({ "source": "src" }));
    }

    #[test]
    fn an_adapter_call_answers_a_result_or_an_error() {
        assert!(matches!(call_answer(Some(json!({ "result": 1 }))), Ok((CallAnswer::Result(Some(_)), None))));
        assert!(matches!(call_answer(Some(json!({}))), Ok((CallAnswer::Result(None), None))));
        assert!(matches!(call_answer(Some(json!({ "error": { "kind": "adapter_error", "message": "m" } }))), Ok((CallAnswer::Error(_), None))));
        let cost = json!([{ "source": "adapter:brightdata", "microdollars": 3 }]);
        assert!(matches!(call_answer(Some(json!({ "result": 1, "cost": cost }))), Ok((CallAnswer::Result(Some(_)), Some(c))) if c == cost));
        assert!(call_answer(Some(json!({ "result": 1, "other": 2 }))).is_err());
        assert!(call_answer(Some(json!({ "error": {} }))).is_err());
        assert!(call_answer(None).is_err());
    }

    #[test]
    fn a_fire_answers_the_run_it_started_or_why_it_started_none() {
        use runs::{Fired, Refusal, fire_answer};
        assert_eq!(fire_answer(Some(&json!({ "run": "r2" }))), Some(Fired::Started("r2".into())));
        for (word, refusal) in [("cap", Refusal::Cap), ("missing", Refusal::Missing), ("misfit", Refusal::Misfit)] {
            assert_eq!(fire_answer(Some(&json!({ "refused": word, "message": "m" }))), Some(Fired::Refused { refusal, message: "m".into() }));
        }
        for malformed in [json!({ "refused": "later", "message": "m" }), json!({ "refused": "cap" }), json!({ "run": 2 }), json!({ "run": "r2", "message": "m" }), json!(null)] {
            assert_eq!(fire_answer(Some(&malformed)), None, "{malformed}");
        }
        assert_eq!(fire_answer(None), None);
    }

    #[test]
    fn every_family_parses_back_from_its_name() {
        for name in ["adapters", "llm", "llm.extractCall", "llm.transforms", "park.sink", "park.waits", "control.cancel", "locks", "trace", "clock", "files", "ids", "runs", "check", "log", "echo"] {
            assert_eq!(Family::parse(name).map(Family::as_str), Some(name));
        }
        assert_eq!(Family::parse("nope"), None);
    }
}
