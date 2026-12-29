//! A segment of a run, executed whole: run.ts's `runMovement` for the
//! programs this engine admits (crate::admit says which). The same steps in
//! the same order, every one the TypeScript takes through its host taken
//! here as a host request:
//!
//! 1. the pinned source parsed and admitted (crate::admit, before any
//!    request), then checked (`check.program`, program.rs);
//! 2. `prepareMovement`: the file scope (imports, instances from the
//!    snapshot's `instantiate`), the movement picked, the source adapter
//!    resolved (`adapters.resolve`), the event seeded (`seedEventPosition`);
//! 3. `interpretBody` over the movement's statements, the cancel gate asked
//!    as crate::cancel_gate says (`control.cancelled`): `x = <expr>`, `if`/`else`, `return`,
//!    writes (crate::write), node and graph literals (crate::node), calls of
//!    the program's movements (crate::call), body constructions, `sleep` (a
//!    park: crate::park) — or, resuming, the parked leaf's continuation;
//! 4. the last cancel check (`control.cancelledNow`) and the result: the
//!    writes, and where the run parked.
//!
//! An expression is evaluated by `eval::Evaluator`, one walk per
//! expression. What it cannot answer itself — a field of the event, read
//! through the source adapter; a built-in reading this engine hands back — it
//! asks, and awaits the answer where it asked, so the host sees the
//! TypeScript's calls in the TypeScript's order, short-circuits included.
//!
//! `done` is one of:
//!
//! - `{result: {movementName, writes, parked?, parkedAddress?, cancelled?,
//!   returned?, returnedUnwritable?}}` (`returned`: what the movement
//!   returned, for a host that records it);
//! - `{failed: {error, result}}`: the body failed (`MovementRunFailed`,
//!   which carries what the run did before it);
//! - `{thrown: error}`: it failed before the body ran;
//! - `{refused: reason}`: the pin is one this release does not read (the compatibility
//!   rule), before any host request;
//! - `{declined: reason}`: before anything the host can see happened, the
//!   run's input or the check's answer did not read.
//!
//! The shim fails the run on either; nothing runs it elsewhere.
//!
//! `error` is `{class: "MovementEngineError", code, message}`, `{class:
//! "Error" | "RangeError", message}`, `{class: "RunCostCapExceeded",
//! capMicrodollars, spentMicrodollars}` (a run that met its cap where it
//! cannot suspend), or `{hostError: ref}`: the very error a host call failed
//! with, which the shim holds and rethrows.
//!
//! A run that meets its cost cap where it can suspend pauses instead
//! (crate::park): its `done` is a parked result, as a timer park's is.

use movement_checker::families::listens::{spell_param_type, spell_value_type};
use std::cell::RefCell;
use std::rc::Rc;

use movement_parser::ast::{self, ExprSlot, MovementDeclaration, ParamTypeRef, RValue, Statement};
use movement_parser::catalog::helpers::{credential_arg_of, unwrap_credential_arg};
use movement_parser::catalog::snapshot::Args;
use movement_parser::catalog::types::CatalogSnapshot;
use movement_parser::lowering::condition::MovementCondition;
use movement_parser::lowering::expression::{AggregationFunction, Expression};
use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{Value as Json, json};

use crate::bindings::{Binding, Declared, InstanceBinding, MovementRef, Position, Scope, ShapeBinding};
use crate::write::{TargetAdapter, WriteEnd, WriteRecord};
use crate::env::{self, Trail, ValueBinding};
use crate::eval::{Ask, ErrorClass, EvalError, Evaluated, Evaluating, Evaluator, Prov, Reader};
use crate::executor::{Host, HostError};
use crate::host::{self, Instance, ResolveAdapter, Role};
use crate::js::{self, Js, JsObject};
use crate::prepared::{PreparedSlot, PreparedStatement, Within};
use crate::program::{self, Checked, DeclaredShape, DeclaringFile};
use crate::stdlib::Surroundings;
use crate::recording::{Recorder, Recording, Traced};
use crate::trace::{FlowTrace, TraceEntry};
use crate::{env_services, js_date};

/// The slot a `return` binds its value into (run.ts `RETURN_SLOT`): a name
/// the grammar cannot spell.
pub(crate) const RETURN_SLOT: &str = "#return";

/// What the shim sends (rust_engine.ts `segmentInput`).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SegmentInput {
    pub source: String,
    /// The pin the run is under, written out by the shim: a release's
    /// version, held to this release's by the rule (movement_parser::version).
    pub language_version: String,
    #[serde(default)]
    pub movement_name: Option<String>,
    /// The trigger event, on the eval wire (its payload's key order is the
    /// JavaScript's). Null for a run started from `args`.
    pub event: Json,
    /// A run a `fire` started, rather than an event: the arguments its
    /// function's parameters bind, in their declared order, each the
    /// descriptor a park writes of a value (docs/contracts/park-state.md),
    /// on the eval wire as a park state is. The runner has judged them to
    /// fit the function as its file reads now (crate::fire). Passed on
    /// every entry of the run, as `event` is: a resume prepares its entry
    /// as the first segment did.
    #[serde(default)]
    pub args: Option<Vec<Json>>,
    /// The segment the run host opened for this entry (`segment.open`):
    /// every host request names it.
    pub segment_id: String,
    /// The credential ids the run's imports name, by credential name
    /// (`RunMovementInput.credentialIds`).
    #[serde(default)]
    pub credential_ids: std::collections::BTreeMap<String, String>,
    /// The run's spend account as this segment starts (crate::ledger).
    #[serde(default)]
    pub spend: crate::ledger::Spend,
    /// The run's pinned instant (`firedAt`, else when the run began).
    pub now: String,
    /// The run's seed (crate::random): a whole number from 0 to 2^53 - 1,
    /// made by the host for each run and kept with it, or one the host was
    /// given. A parked state's seed wins over it, so a resume draws from the
    /// seed the run began with. Absent: the run cannot draw.
    #[serde(default)]
    pub seed: Option<f64>,
    /// Kept as text: the catalog's maps are ordered.
    pub catalog: Box<RawValue>,
    /// A rehearsal: every write captured by the host, not committed, and a
    /// `sleep` fast-forwarded.
    #[serde(default)]
    pub dry_run: bool,
    /// Answer `check.program` with the Rust checker (crates/movement-checker)
    /// instead of asking the host: its diagnostics, stamps and import link
    /// (movement_checker::answer). The host turns it on for every segment
    /// it runs on this engine (rust_engine.ts); off, the host's checker
    /// answers.
    #[serde(default)]
    pub native_check: bool,
    /// With `native_check`: the `models` the run's snapshot itself lists
    /// (null: none), which the check holds a written model to, as the
    /// host's checker does. The catalog's own `models` is the run's list
    /// (`runChatModels`), which a run holds a model to as it calls; a
    /// snapshot listing none leaves the model unchecked until then. Absent:
    /// the catalog's.
    #[serde(default, deserialize_with = "present")]
    pub snapshot_models: Option<Json>,
    /// With `native_check`: the host keeps the check's answer as a cache
    /// (crate::check_cache). Absent: the stretch checks and reports nothing
    /// of it, as before.
    #[serde(default)]
    pub check_cache: Option<crate::check_cache::CheckCache>,
    /// Resume a parked run from its state (crate::park), rather than run it.
    #[serde(default)]
    pub resume: Option<crate::park::ResumeInput>,
    /// The arrival log's mark where the delivery that started the run was
    /// kept: the trigger's record entered there, so its waits read what
    /// arrived after it (crate::waits). Absent: the record enters when the
    /// run starts.
    #[serde(default)]
    pub trigger_mark: Option<i64>,
    /// With `resume`: settle a race a batch resume deferred
    /// (`settleRaceFrame`), any completed branch's state as `resume.state`.
    #[serde(default)]
    pub settle: Option<RaceSettlement>,
    /// The run is paused at its cost cap, and this segment was woken for one
    /// of its flows: the flow suspends before its next statement
    /// (`RunMovementInput.limitPaused`).
    #[serde(default)]
    pub limit_paused: bool,
    /// Where to suspend, by address, once each (`RunMovementInput.suspendAt`):
    /// a statement's address suspends the flow just before it. An address
    /// before a call (`… .c k`) suspends before its statement's k-th call.
    #[serde(default)]
    pub suspend_at: Vec<String>,
    /// Every host method the run's host serves, by path
    /// (`park.sink.commitTimerPark`): the optional ones it serves are what
    /// the engine may ask, as the TypeScript engine asks its host object.
    pub serves: Vec<String>,
    /// How much of one source file's text an extraction prompt takes
    /// (extraction.ts `maxFileChars`, a deployment's `EXTRACTION_FILE_CHARS`):
    /// the shim reads it, so the engine reads no environment. The number as
    /// the deployment wrote it, a fraction included (positive and finite).
    #[serde(default = "default_file_chars")]
    pub extraction_file_chars: f64,
    /// How many named calls deep one run may nest
    /// (call_depth.ts `maxCallDepth`, a deployment's
    /// `MOVEMENT_MAX_CALL_DEPTH`): the shim reads it, so the engine reads no
    /// environment.
    #[serde(default = "default_call_depth")]
    pub max_call_depth: usize,
    /// What this deployment buys for each extraction tier (ai_tiers.ts
    /// `EXTRACTION_TIERS`, parsed): a tier's model and effort, each over the
    /// built-in row it names. The shim reads it, so the engine reads no
    /// environment. Absent: the built-in table.
    #[serde(default)]
    pub extraction_tiers: std::collections::BTreeMap<String, crate::extract::TierAssignment>,
    /// What this segment may consume (crate::limits), the deployment's
    /// `MOVEMENT_MAX_*` knobs: the shim reads them, so the engine reads no
    /// environment. Absent: the defaults.
    #[serde(default)]
    pub limits: crate::limits::Limits,
    /// The host records what the movement returned: a segment in which the
    /// movement's body returns carries the value in its result (`returned`).
    /// Off for a host that reads no such member.
    #[serde(default)]
    pub records_returned: bool,
    /// The deepest the asker takes the returned value: a map or list nested
    /// past it is not written, and the result says why in
    /// `returnedUnwritable` (returned_depth.ts `maxReturnedDepth`, a
    /// deployment's `MOVEMENT_MAX_RETURNED_DEPTH`): the shim reads it,
    /// so the engine reads no environment. Absent: the engine's own limit
    /// (`env::MAX_WIRE_NESTING`).
    #[serde(default)]
    pub max_returned_depth: Option<usize>,
    /// What the host asks the trace to record (crate::recording). Absent:
    /// the trace as it was before recording existed.
    #[serde(default)]
    pub recording: Option<Recording>,
    /// Whether anything can cancel the run; false means `control.cancel` is
    /// never asked (each ask is a round trip). The shim reads it,
    /// so the engine reads no environment. Absent: true.
    #[serde(default = "cancellable_by_default")]
    pub cancellable: bool,
    /// Most statements between two asks of `control.cancel` (crate::cancel_gate), 1 or more.
    /// The shim reads it, so the engine reads no environment. Absent: 256.
    #[serde(default = "check_every_by_default")]
    pub cancel_check_every: u32,
    /// When the trace reaches the host (crate::trace::HandOver): `held`, or
    /// `eachStatement` for a host that shows it while the run goes. Another
    /// value is refused. Absent: held.
    #[serde(default)]
    pub trace_hand_over: Option<String>,
    /// Held, the most entries kept before they are handed over anyway, 1 or
    /// more. Absent: 256.
    #[serde(default = "most_held_by_default")]
    pub max_held_trace_entries: usize,
}

fn most_held_by_default() -> usize {
    crate::trace::DEFAULT_MOST_HELD
}

fn cancellable_by_default() -> bool {
    true
}

fn check_every_by_default() -> u32 {
    crate::cancel_gate::DEFAULT_CHECK_EVERY
}

/// A field that is there, null included (serde reads a null `Option` as
/// absent).
fn present<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<Json>, D::Error> {
    Json::deserialize(deserializer).map(Some)
}

/// A deferred race to settle (`settleRaceFrame`).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RaceSettlement {
    pub frame_address: String,
}

/// call_depth.ts `DEFAULT_MAX_CALL_DEPTH`.
fn default_call_depth() -> usize {
    32
}

fn default_file_chars() -> f64 {
    50_000.0
}

fn too_deep_message(levels: usize) -> String {
    format!("a value nested more than {levels} levels deep can not be handed to the host")
}

fn too_large_message(max_result_bytes: usize) -> String {
    format!("a value that makes the result larger than its limit of {max_result_bytes} bytes can not be handed to the host")
}

/// The segment entry: the run, and its `done`.
pub async fn segment(host: Host, input: SegmentInput) -> Json {
    let ledger = crate::ledger::Ledger::new(&input.spend);
    let (outcome, check_report) = run(&host, &input, &ledger).await;
    let mut done = match outcome {
        // Moved in, never through `json!`, which writes the result out again
        // (crate::env, `tagged`).
        Ok(result) => member("result", result),
        Err(Stop::Declined(reason)) => return json!({ "declined": reason }),
        Err(Stop::Thrown(failure)) => json!({ "thrown": failure.to_json() }),
        Err(Stop::Failed(failure, result)) => {
            let mut failed = member("result", result);
            failed["error"] = failure.to_json();
            member("failed", failed)
        }
        Err(Stop::Cancelled | Stop::Parked(_) | Stop::EndedQuietly) => {
            unreachable!("a cancel, a park or a quiet end ends the body, and the run returns its result")
        }
    };
    // Measured with its result, before its cost lines: those are the
    // host's account, which a refused result still owes.
    let mut bytes = done.to_string().len();
    // A run never fails by what it returned: past the limit with it, the
    // value is left out and the result says why. It is measured again
    // without the value and without the reason, which is not counted: a
    // result that fits without the value completes, however long the reason.
    if bytes > input.limits.max_result_bytes {
        if let Some(result) = done.get_mut("result").and_then(Json::as_object_mut) {
            if result.remove("returned").is_some() {
                bytes = done.to_string().len();
                if let Some(result) = done.get_mut("result").and_then(Json::as_object_mut) {
                    result.insert("returnedUnwritable".into(), json!(too_large_message(input.limits.max_result_bytes)));
                }
            }
        }
    }
    if bytes > input.limits.max_result_bytes {
        done = json!({ "thrown": crate::limits::LimitExceeded::result(bytes, input.limits.max_result_bytes).to_json() });
    }
    // What this segment's priced calls spent, by source, for the run host's
    // account (the run's figures are the run host's to report).
    let cost = ledger.cost_lines();
    if !cost.is_empty() {
        done["cost"] = json!(cost);
    }
    if let Some(report) = check_report {
        report.report_on(&mut done);
    }
    done
}

/// `{ key: value }`.
fn member(key: &str, value: Json) -> Json {
    let mut object = serde_json::Map::new();
    object.insert(key.to_string(), value);
    Json::Object(object)
}

/// The extraction keyword, which this engine runs on no
/// version: the checker refuses it (MOV_EXTRACT_KEYWORD_RETIRED).
fn legacy_extraction() -> Failure {
    Failure::unsupported(
        "the extraction keyword ('x = extract from […] { … }')",
        "legacy_extraction: this engine does not run it on any version; it is written 'extract(content, Shape)'",
    )
}

/// `lazy` (`x = lazy W`, `return lazy W`, a node entry `k: lazy W`), which
/// 0.14 retired for a closure: the checker refuses it (MOV_LAZY_RETIRED), and
/// a program that reaches here unchecked fails by its name.
pub(crate) fn lazy_retired() -> Stop {
    Stop::Thrown(Failure::engine("MOVENG_RUNTIME", "'lazy' is retired in 0.14; replace it with a closure (`x = () => W`, read as `x()`) — the checker should have caught this".into()))
}

/// What a request the cancel gate stopped fails with, wherever it was made.
/// The run ends cancelled whatever catches it (crate::cancel_gate), so it
/// is never the run's failure.
fn cancelled_before_request() -> Failure {
    Failure::engine("MOVENG_RUNTIME", "the run was cancelled before this request left it".into())
}

/// How a run stops early.
pub(crate) enum Stop {
    /// Before any host-visible effect, the run's input turned out to be
    /// one this engine cannot read.
    Declined(String),
    Thrown(Failure),
    /// The body failed; the result so far rides with it.
    Failed(Failure, Json),
    /// The cancel gate said so at a statement boundary (`RunCancelledSignal`).
    Cancelled,
    /// The flow parked at this address (`RunParked`): its state is durable.
    Parked(String),
    /// A match found nothing (`ScopeEndedQuietly`): the enclosing scope ends
    /// with nothing thrown — a block's iteration skips, a call's body
    /// returns nothing, a combinator's arm settles null, the movement's body
    /// stops and the run completes. A collection member that ends so stops
    /// its op.
    EndedQuietly,
}

pub(crate) const UNDECLARED_REFUSAL: &str = "MOVENG_WRITE_REFUSAL_UNDECLARED";

#[derive(Debug, Clone)]
pub(crate) enum Failure {
    Engine { class: ErrorClass, message: String },
    Host(HostError),
    /// The run met its cost cap (`RunCostCapExceeded`): the statement
    /// suspends where it can, and fails the run where it cannot.
    CapExceeded(crate::ledger::CapExceeded),
    /// A call would nest deeper than the limit (`CallDepthExceeded`): the
    /// run's movement, each call it is inside, then the refused one.
    CallDepth { limit: usize, chain: Vec<String> },
    /// The segment met one of its host's limits (crate::limits).
    Limit(crate::limits::LimitExceeded),
    /// The system refused the write of a record with a kind it names
    /// (crate::write::Refusal). A write with a handler hands it there;
    /// anywhere else it is the host failure it wraps, so a run that does
    /// not handle it fails exactly as one before refusals did.
    Refused(Box<crate::write::Refusal>),
    /// A refusal of a kind its record type does not declare, met by a write
    /// with a handler: the run fails by name. It keeps the refusal, so the
    /// host that answered the call can say the write was not applied.
    Undeclared(Box<crate::write::Refusal>),
}

impl Failure {
    pub(crate) fn engine(code: &'static str, message: String) -> Failure {
        Failure::Engine { class: ErrorClass::Engine(code), message }
    }

    /// A host answer that is not the shape the host contract gives it: the
    /// run ends coded MOVENG_RUNTIME, naming the host call and what was wrong,
    /// never as the JavaScript TypeError reading it would have thrown.
    pub(crate) fn host_answer(call: &str, wanted: &str, got: &Js) -> Failure {
        let got = match got {
            Js::Undefined => "nothing".to_string(),
            Js::Null => "null".to_string(),
            other => format!("{} ({})", other.type_of(), crate::js::json_stringify(other, 0).chars().take(80).collect::<String>()),
        };
        Failure::engine("MOVENG_RUNTIME", format!("the host's {call} answered something malformed: expected {wanted}, got {got}"))
    }

    /// `unsupported(construct, detail?)`: an empty detail is none.
    pub(crate) fn unsupported(construct: &str, detail: &str) -> Failure {
        Failure::engine("MOVENG_UNSUPPORTED", unsupported_message(construct, detail))
    }

    /// This engine's refusal, mid-run, of what the TypeScript engine reads
    /// on through (`ErrorClass::Unreproduced`): `unsupported`'s message.
    pub(crate) fn unreproduced(construct: &str, detail: &str) -> Failure {
        Failure::Engine { class: ErrorClass::Unreproduced, message: unsupported_message(construct, detail) }
    }

    /// The failure as an evaluation carries it out of a read it awaited.
    pub(crate) fn into_eval(self) -> EvalError {
        match self {
            Failure::Engine { class, message } => EvalError::Thrown { class, message },
            Failure::Host(error) => EvalError::Host(error),
            Failure::Refused(refusal) => EvalError::Host(refusal.host),
            Failure::Undeclared(refusal) => EvalError::Thrown { class: ErrorClass::Engine(UNDECLARED_REFUSAL), message: refusal.undeclared_message() },
            Failure::CapExceeded(cap) => EvalError::CapExceeded(cap),
            Failure::CallDepth { limit, chain } => EvalError::CallDepth { limit, chain },
            Failure::Limit(limit) => EvalError::Limit(limit),
        }
    }

    /// What an evaluation failed with; a reading this engine hands back
    /// fails the run as an engine refusal (`unreproduced` says what it was).
    pub(crate) fn of_eval(error: EvalError, unreproduced: &str) -> Failure {
        match error {
            EvalError::Thrown { class, message } => Failure::Engine { class, message },
            EvalError::Host(error) => Failure::Host(error),
            EvalError::CapExceeded(cap) => Failure::CapExceeded(cap),
            EvalError::Limit(limit) => Failure::Limit(limit),
            EvalError::CallDepth { limit, chain } => Failure::CallDepth { limit, chain },
            EvalError::Fallback(reason) => Failure::unreproduced(&format!("this reading ({reason})"), unreproduced),
        }
    }

    pub(crate) fn to_json(&self) -> Json {
        match self {
            Failure::Engine { class: ErrorClass::Engine(code), message } => {
                json!({ "class": "MovementEngineError", "code": code, "message": message })
            }
            Failure::Engine { class: ErrorClass::Unreproduced, message } => {
                json!({ "class": "MovementEngineError", "code": "MOVENG_UNSUPPORTED", "message": message })
            }
            Failure::Engine { class: ErrorClass::Error, message } => json!({ "class": "Error", "message": message }),
            Failure::Engine { class: ErrorClass::RangeError, message } => json!({ "class": "RangeError", "message": message }),
            Failure::Engine { class: ErrorClass::TypeError, message } => json!({ "class": "TypeError", "message": message }),
            Failure::Host(error) => json!({ "hostError": error.detail.get("ref").cloned().unwrap_or(Json::Null) }),
            Failure::Refused(refusal) => json!({ "hostError": refusal.host.detail.get("ref").cloned().unwrap_or(Json::Null) }),
            Failure::Undeclared(refusal) => {
                let mut error = json!({ "class": "MovementEngineError", "code": UNDECLARED_REFUSAL, "message": refusal.undeclared_message() });
                if let Some(call) = refusal.host.detail.get("ref") {
                    error["refusedBy"] = call.clone();
                }
                error
            }
            Failure::CapExceeded(cap) => cap.to_json(),
            Failure::CallDepth { limit, chain } => json!({ "class": "CallDepthExceeded", "limit": limit, "chain": chain }),
            Failure::Limit(limit) => limit.to_json(),
        }
    }
}

/// A failure's code (its class where it has none) and its message, as the
/// trace names it.
pub(crate) fn failure_parts(failure: &Failure) -> (String, String) {
    let json = failure.to_json();
    let text = |key: &str| json.get(key).and_then(Json::as_str).map(str::to_string);
    let code = text("code").or_else(|| text("class")).unwrap_or_else(|| "MOVENG_HOST".to_string());
    let message = match failure {
        Failure::Host(error) => error.message().to_string(),
        Failure::Refused(refusal) => refusal.host.message().to_string(),
        Failure::Undeclared(refusal) => refusal.undeclared_message(),
        _ => text("message").unwrap_or_default(),
    };
    (code, message)
}

/// `unsupported`'s message (expression.ts): an empty detail is none.
pub(crate) fn unsupported_message(construct: &str, detail: &str) -> String {
    let detail = if detail.is_empty() { String::new() } else { format!(" ({detail})") };
    format!("{construct} is not supported by the movement engine yet{detail}")
}

/// An `if` arm's condition and its AST path, where the check stamps the
/// keys of its `IS` tests.
pub(crate) struct ConditionAt<'s> {
    pub(crate) slot: &'s ExprSlot,
    pub(crate) path: &'s str,
}

/// A body's outcome (`BodyOutcome`): it ran to its end, or a `return` ended it.
pub(crate) enum Flow {
    FellThrough,
    Returned,
}

/// The event's source: its adapter (the handle the host resolved), the
/// position the event seeded, and what the surface-read wrapper (kg.ts
/// `surfaceReadAdapter`) needs to name it.
pub(crate) struct Source {
    pub(crate) instance: Instance,
    /// The live adapter's own `adapterType`.
    pub(crate) adapter_type: String,
    pub(crate) instance_name: String,
    pub(crate) position: Position,
    /// The seeded position as the read wrapper stamps it for a read: one
    /// object, so every read of the event names it by one handle.
    pub(crate) surface: Js,
    /// The source as a graph a block head walks (crate::traverse).
    pub(crate) read: Rc<crate::traverse::Read>,
}

pub use crate::address::Address;

/// An adapter resolution one flow started, which every flow asking the
/// same resolution awaits (run.ts `resolutions`).
pub(crate) type Resolution = Rc<crate::flow::Shared<Result<Option<Json>, Failure>>>;

pub(crate) struct Run<'a> {
    pub(crate) host: &'a Host,
    pub(crate) input: &'a SegmentInput,
    pub(crate) ledger: &'a crate::ledger::Ledger,
    pub(crate) event: Js,
    pub(crate) now_ms: f64,
    /// The run's seed, and whether the run has drawn from it.
    pub(crate) draws: crate::random::Draws,
    /// When the segment next asks whether the run was cancelled.
    pub(crate) cancel: crate::cancel_gate::CancelGate,
    /// When the trace reaches the host.
    pub(crate) hand_over: crate::trace::HandOver,
    /// Held, what the statements since the last hand-over would have handed
    /// over, in order.
    pub(crate) held_trace: RefCell<Vec<crate::recording::Traced>>,
    /// The held trace on its way to the host: a request another flow makes
    /// meanwhile waits for its answer.
    pub(crate) handing: RefCell<Option<Rc<crate::flow::Shared<Result<(), Failure>>>>>,
    pub(crate) catalog: CatalogSnapshot,
    pub(crate) checked: Checked,
    /// Aliased imports: local name → the catalog's name.
    pub(crate) import_originals: RefCell<Vec<(String, String)>>,
    pub(crate) source: RefCell<Option<Rc<Source>>>,
    /// The instance the event came from (`sourceInstance`).
    pub(crate) source_instance: RefCell<Option<Rc<InstanceBinding>>>,
    /// Every provenance origin the run has met, by id (the trails hold ids),
    /// as the TypeScript's `ProvenanceOrigin` objects.
    pub(crate) origins: RefCell<Vec<Origin>>,
    /// The fields a `field_miss` was traced for, by instance: once each.
    pub(crate) misses: RefCell<Vec<(String, String)>>,
    /// The run's own flow's trace, not yet handed to the host.
    pub(crate) trace: FlowTrace,
    /// What the host asked the trace to record, and what it has spent.
    pub(crate) recorder: Recorder,
    /// The statement a thrown failure was traced at, so the statements it
    /// leaves on its way out trace it no more.
    pub(crate) placed_failure: RefCell<Option<String>>,
    pub(crate) movement_name: RefCell<String>,
    /// The writes, in program order (`MovementRunResult.writes`).
    pub(crate) writes: RefCell<Vec<Rc<WriteRecord>>>,
    /// The target adapters resolved, by instance identity.
    pub(crate) targets: RefCell<Vec<(String, Rc<TargetAdapter>)>>,
    /// What every write tells its adapter about where it came from.
    pub(crate) mutation_context: RefCell<Js>,
    /// The run is paused at a limit: the flow suspends at its next statement
    /// boundary. From the input, or set as the run meets its cap; never
    /// cleared within a segment (run.ts `limitPaused`).
    pub(crate) limit_paused: std::cell::Cell<bool>,
    /// How many function bodies a walk's WHERE or ORDER BY is running now
    /// (crate::call `function_in_expression`): inside one, nothing parks,
    /// as no statement holds the place to come back to.
    pub(crate) in_expression_call: std::cell::Cell<usize>,
    /// How many wait WHEREs are judging an arrival now (crate::awaits
    /// `arrival_matches`). A plugin there is asked as it always was: a
    /// wait judges arrivals again on each wake, so its calls are kept on
    /// no statement.
    pub(crate) judging_arrival: std::cell::Cell<usize>,
    /// The `suspendAt` addresses not yet suspended at.
    pub(crate) pending_suspensions: RefCell<Vec<String>>,
    /// The graphs block heads read through, resolved as sources, by
    /// instance identity (`sourceAdapterCache`).
    pub(crate) source_reads: RefCell<Vec<(String, Rc<crate::traverse::Read>)>>,
    /// The positions registered with the host this segment (crate::host
    /// `call_at`), by handle number.
    pub(crate) positions: RefCell<crate::traverse::PositionTable>,
    /// What each block's body reads (crate::carried).
    pub(crate) body_reads: crate::carried::BodyReads,
    /// The extraction sites the writes' provenance cites, by site id, each
    /// summarised once (`ProvenanceSummariser.sites`): the result's
    /// `extractionSites`.
    pub(crate) extraction_sites: RefCell<Vec<(String, Js)>>,
    /// The reply digests the run's trace holds (`TraceSink`'s budget).
    pub(crate) reply_digests: std::cell::Cell<usize>,
    /// What the run's extraction calls share (`ExtractCallRunState`).
    pub(crate) extract_calls: crate::extract::call::CallState,
    /// The files whose bytes could not be fetched, warned of once each.
    pub(crate) unfetched_files: RefCell<Vec<String>>,
    /// Log lines not yet handed to the shim.
    pub(crate) log_lines: RefCell<Vec<Json>>,
    /// The file's scope, which a callee's scope forks from.
    pub(crate) file_scope: RefCell<Option<Rc<Scope>>>,
    /// Each linked library's own scope, built once per path the first time
    /// the run needs it (run.ts `libraryEnvs`): an imported movement's call
    /// forks from its library's, a library's words read it.
    pub(crate) library_scopes: RefCell<Vec<(String, Rc<Scope>)>>,
    /// The statements the running flow is inside, at every depth, innermost
    /// last (`statementSites`): each the site of the calls it makes.
    pub(crate) call_sites: RefCell<Vec<Rc<crate::flow::Site>>>,
    /// Where each expression slot is written, by its span (crate::nested
    /// `slot_path`): the program's, and a nested call's once it is read.
    pub(crate) slot_paths: RefCell<std::collections::BTreeMap<crate::program::DeclaringFile, crate::nested::SlotPaths>>,
    /// What each expression slot's place fixes, its parsed and lowered form
    /// included, prepared the first time it runs (crate::prepared): a
    /// function handed to `map` evaluates its body once per member.
    pub(crate) prepared: crate::prepared::Prepared,
    /// The body boundaries the running flow is inside (`boundaries`).
    pub(crate) boundaries: RefCell<Vec<crate::flow::Boundary>>,
    /// Where the running flow's next write falls in program order.
    pub(crate) write_order: RefCell<crate::flow::WriteOrder>,
    /// The effect locks the running flow holds, by name.
    pub(crate) held_locks: RefCell<Vec<(String, crate::flow::LockMode)>>,
    /// The running flow is one a `parallel`, a `race` or a collection op
    /// started: its trace waits to join the flow that started it.
    pub(crate) forked: std::cell::Cell<bool>,
    /// The run's own locks, by name (effect_locks.ts `gates`).
    pub(crate) gates: RefCell<Vec<(String, Rc<crate::flow::Gate>)>>,
    /// Each write's key in program order, as `writes` holds them.
    pub(crate) write_keys: RefCell<Vec<Vec<usize>>>,
    /// The race frames a batch resume completed a branch into, deferred for
    /// the host to settle once the batch is through (`deferredRaceFrames`).
    pub(crate) deferred_race_frames: RefCell<Vec<String>>,
    /// Each distinct resolution asked this segment, by its identity, as it
    /// resolves (run.ts `resolutions`): two flows asking at once share one
    /// request.
    pub(crate) resolutions: RefCell<Vec<(String, Resolution)>>,
    /// The movements running, the dispatched one first (`callStack`).
    /// A function's name is shared with its prepared entry, not copied per call.
    pub(crate) call_stack: RefCell<Vec<Rc<str>>>,
    /// How the segment came by its check's answer, for a host that keeps
    /// checks (crate::check_cache); taken as the segment ends.
    pub(crate) check_report: RefCell<Option<crate::check_cache::CheckReport>>,
    /// The segment's wire with its host: what the host sent, by id.
    pub(crate) wire: env::Wire,
    /// Each library's text as the host's source store keeps it
    /// (`park.sources`), by path: the hash a park names it by.
    pub(crate) stored_sources: RefCell<Vec<(String, String)>>,
    /// What the segment has consumed against its limits.
    pub(crate) meter: crate::limits::Meter,
    /// The trigger's record's waits, by edge (crate::waits): the run's own,
    /// parked beside its state.
    pub(crate) event_waits: RefCell<crate::waits::Waits>,
    /// The await a resume re-enters, by its address, and the values its
    /// WHERE captured when it was first reached (crate::awaits).
    pub(crate) reentered_await: RefCell<Option<(String, Vec<Js>)>>,
}

/// The run's outcome, and how it came by its check's answer when its host
/// keeps checks.
async fn run(host: &Host, input: &SegmentInput, ledger: &crate::ledger::Ledger) -> (Result<Json, Stop>, Option<crate::check_cache::CheckReport>) {
    if input.cancel_check_every == 0 {
        return (Err(Stop::Declined("cancel_check_every_zero".into())), None);
    }
    let run = match open(host, input, ledger).await {
        Ok(run) => run,
        Err(stop) => return (Err(stop), None),
    };
    let outcome = match run.execute().await {
        // A request met the cancel before the body could stop at a
        // boundary (as the run opened, or as it ended).
        Err(Stop::Thrown(_) | Stop::Failed(..)) if run.cancel.found() => Ok(run.result(true, None)),
        outcome => outcome,
    };
    // What the segment traced after its last statement's hand-over (a park,
    // a failure, a body that never ran). The TypeScript hands it over as its
    // segment closes, where a failure to is logged and never the run's
    // (run_context.ts `closeRunContext`); so it is not this run's either:
    // the shim logs it.
    let _ = run.hand_over_trace(true).await;
    (outcome, run.check_report.take())
}

/// The run of `input`, opened: its pin held to this release's, its program
/// parsed, checked and linked against its catalog, and its event read; no
/// statement has run.
pub(crate) async fn open<'a>(host: &'a Host, input: &'a SegmentInput, ledger: &'a crate::ledger::Ledger) -> Result<Run<'a>, Stop> {
    let hand_over = crate::trace::HandOver::asked(input.trace_hand_over.as_deref(), input.max_held_trace_entries).map_err(|refusal| Stop::Declined(refusal.into()))?;
    if let Some(refusal) = movement_parser::version::refusal(&input.language_version, movement_parser::version::LANGUAGE_VERSION) {
        return Err(Stop::Thrown(Failure::engine("MOVENG_LANGUAGE_VERSION", refusal)));
    }
    let root = match program::parse(&input.source) {
        Ok(root) => root,
        Err(refusal) if input.native_check => return Err(native_unparsed(&refusal)),
        Err(_) => return Err(unparsed(host, input).await),
    };
    // A parked state is the host's record of this engine's own park: one
    // it cannot read is a corrupt or foreign record, and the resume fails
    // naming why rather than reading it partway.
    if let Some(refusal) = input.resume.as_ref().and_then(|resume| crate::park::version_refusal(&resume.state)) {
        return Err(Stop::Thrown(Failure::engine("MOVENG_UNSUPPORTED", refusal)));
    }
    if let Some(reason) = input.resume.as_ref().and_then(|resume| crate::park::resume_refusal(&resume.state)) {
        return Err(Stop::Thrown(Failure::engine("MOVENG_UNSUPPORTED", format!("this run's parked state does not read ({reason})"))));
    }
    let mut catalog = CatalogSnapshot::load(input.catalog.get()).map_err(|_| Stop::Declined("catalog_does_not_load".into()))?;
    // A resumed run reads its libraries as its park pinned them, whatever
    // the team has saved since: the code it names is in that text.
    let stored_sources = match &input.resume {
        Some(resume) => pin_libraries(host, input, &resume.state, &mut catalog).await?,
        None => Vec::new(),
    };
    // The event crosses on the segment's wire: its objects are what the
    // host sent first.
    let wire = env::Wire::default();
    let event = wire.decode(&input.event).map_err(|_| Stop::Declined("event_does_not_read".into()))?;
    let Some(now_ms) = js_date::parse(&input.now) else {
        return Err(Stop::Declined("instant_does_not_read".into()));
    };
    let seed = match input.seed {
        None => None,
        Some(seed) => Some(crate::random::seed_of(seed).ok_or_else(|| Stop::Declined("seed_does_not_read".into()))?),
    };
    let draws = match &input.resume {
        Some(resume) => crate::park::draws_in(&resume.state, seed),
        None => crate::random::Draws::new(seed, false),
    };
    let mut forgiven = Vec::new();
    let (answer, check_report) = if input.native_check {
        let checked_against = checked_catalog(&catalog, &input.snapshot_models)?;
        checked_answer(input, &root.program, &checked_against, &mut forgiven)?
    } else {
        let answer = host
            .request(host::check::program(&input.source))
            .await
            .map_err(|e| Stop::Thrown(Failure::Host(e)))?
            .ok_or_else(|| Stop::Declined("check_answer_malformed".into()))?;
        let report = input.check_cache.as_ref().map(|_| crate::check_cache::CheckReport { made: crate::check_cache::CheckMade::Host, fresh: None });
        (std::borrow::Cow::Owned(answer), report)
    };
    // A package import binds its members (`web.fetchUrl`) as the imports of
    // the plugins they are; the check above read it as written.
    let mut root = root;
    movement_parser::catalog::packages::expand_package_imports(&mut root.program, &catalog.plugins);
    let mut checked = program::join_check(root, &answer).map_err(|_| Stop::Declined("check_answer_malformed".into()))?;
    drop(answer);
    for (file, _) in checked.files.values_mut() {
        movement_parser::catalog::packages::expand_package_imports(&mut file.program, &catalog.plugins);
    }
    // The state's code is read against the program it pinned: a reference
    // that resolves to nothing there is a state of another program, refused
    // before anything runs (not partway through the resume).
    if let Some(reason) = input.resume.as_ref().and_then(|resume| crate::park::resume_refusal_in(&resume.state, Some(&checked))) {
        return Err(Stop::Thrown(Failure::engine("MOVENG_UNSUPPORTED", format!("this run's parked state does not read ({reason})"))));
    }
    let carried = input.resume.as_ref().map_or(0, |resume| crate::park::recorded_value_bytes(&resume.state));
    let recorder = Recorder::new(input.recording.clone(), &checked, carried);
    Ok(Run {
        host,
        input,
        ledger,
        event: event.clone(),
        now_ms,
        draws,
        cancel: crate::cancel_gate::CancelGate::new(input.cancel_check_every),
        hand_over,
        held_trace: RefCell::default(),
        handing: RefCell::default(),
        catalog,
        checked,
        recorder,
        placed_failure: RefCell::default(),
        import_originals: RefCell::default(),
        source: RefCell::default(),
        source_instance: RefCell::default(),
        origins: RefCell::default(),
        misses: RefCell::default(),
        trace: FlowTrace::default(),
        movement_name: RefCell::default(),
        writes: RefCell::default(),
        targets: RefCell::default(),
        mutation_context: RefCell::new(mutation_context(&event, now_ms)),
        limit_paused: std::cell::Cell::new(input.limit_paused),
        in_expression_call: std::cell::Cell::new(0),
        judging_arrival: std::cell::Cell::new(0),
        pending_suspensions: RefCell::new(input.suspend_at.clone()),
        source_reads: RefCell::default(),
        positions: RefCell::default(),
        body_reads: Default::default(),
        extraction_sites: RefCell::default(),
        reply_digests: std::cell::Cell::new(0),
        extract_calls: Default::default(),
        unfetched_files: RefCell::default(),
        log_lines: RefCell::new(forgiven_note(&forgiven).into_iter().collect()),
        file_scope: RefCell::default(),
        library_scopes: RefCell::default(),
        call_sites: RefCell::default(),
        slot_paths: RefCell::default(),
        prepared: Default::default(),
        boundaries: RefCell::default(),
        write_order: RefCell::default(),
        held_locks: RefCell::default(),
        forked: std::cell::Cell::new(false),
        gates: RefCell::default(),
        write_keys: RefCell::default(),
        resolutions: RefCell::default(),
        deferred_race_frames: RefCell::default(),
        call_stack: RefCell::default(),
        check_report: RefCell::new(check_report),
        wire,
        stored_sources: RefCell::new(stored_sources),
        meter: Default::default(),
        event_waits: RefCell::default(),
        reentered_await: RefCell::default(),
    })
}

/// The libraries a parked state pinned (`libraries`), each its text or the
/// hash the host's source store keeps it by, set into the catalog in place
/// of the team's saved files; and the hashes it named, by path.
async fn pin_libraries(host: &Host, input: &SegmentInput, state: &Json, catalog: &mut CatalogSnapshot) -> Result<Vec<(String, String)>, Stop> {
    use crate::park::{at, items, text};
    let unreadable = |what: String| Stop::Thrown(Failure::engine("MOVENG_RUNTIME", format!("resume: the parked state's libraries do not read ({what})")));
    let state = env::decode(state).map_err(unreadable)?;
    let mut stored = Vec::new();
    for library in items(at(&state, "libraries")) {
        let path = text(at(&library, "path")).ok_or_else(|| unreadable("a library without its path".into()))?;
        let source = match (text(at(&library, "source")), text(at(&library, "hash"))) {
            (Some(source), _) => source.to_string(),
            (None, Some(hash)) => {
                let answer = host.request(host::park::load_source(&input.segment_id, hash)).await.map_err(|e| Stop::Thrown(Failure::Host(e)))?;
                let source = answer.as_ref().and_then(|a| a.get("source")).and_then(Json::as_str);
                let source = source.ok_or_else(|| unreadable(format!("the source store holds no text for \"{path}\" ({hash})")))?;
                stored.push((path.to_string(), hash.to_string()));
                source.to_string()
            }
            (None, None) => return Err(unreadable(format!("\"{path}\" has neither its text nor a hash"))),
        };
        catalog.files.get_or_insert_with(Default::default).0.insert(path.to_string(), movement_parser::catalog::types::SnapshotFile { source });
    }
    Ok(stored)
}

/// The check's answer for the stretch `input` opens, against `catalog` as
/// the check reads it: the kept one when the host keeps checks and the kept
/// key matches the key of this stretch (crate::check_cache), else the
/// engine's own check as with nothing kept. A resume is checked only where
/// its run can still go (crate::still_runs), unless its kept answer matches:
/// then the start's check of the whole text stands for it, and the code
/// ahead is not searched.
fn checked_answer<'i>(
    input: &'i SegmentInput,
    program: &ast::Program,
    catalog: &CatalogSnapshot,
    forgiven: &mut Vec<Json>,
) -> Result<(std::borrow::Cow<'i, Json>, Option<crate::check_cache::CheckReport>), Stop> {
    use crate::check_cache::{CheckMade, CheckReport, KeyBase, NotedZones};
    let zones = NotedZones::new(&crate::env_services::EnvZones);
    let base = input.check_cache.as_ref().map(|_| KeyBase::new(crate::check_cache::engine_build(), &input.source, &input.language_version, input.catalog.get(), catalog));
    let kept = input.check_cache.as_ref().and_then(|cache| cache.kept.as_ref());
    if let (Some(base), Some(kept)) = (&base, kept) {
        if base.matches(kept, &crate::env_services::EnvZones) {
            return Ok((std::borrow::Cow::Borrowed(&kept.answer), Some(CheckReport { made: CheckMade::Cached, fresh: None })));
        }
    }
    let check = match &input.resume {
        Some(resume) => resume_check(input.movement_name.as_deref(), &resume.state, program, catalog),
        None => ResumeCheck::Whole { unsaved: Vec::new() },
    };
    let (answer, reads) = movement_parser::catalog::snapshot::noting_schema_reads(|| native_check(program, catalog, &check, &zones, forgiven));
    let answer = answer?;
    let report = base.map(|base| match check {
        ResumeCheck::Whole { .. } => CheckReport { made: CheckMade::Whole, fresh: Some(base.entry(&reads, &zones.asked(), &answer)) },
        ResumeCheck::Relaxed(_) => CheckReport { made: CheckMade::StillAhead, fresh: None },
    });
    Ok((std::borrow::Cow::Owned(answer), report))
}

/// What a host asks for to fill its check cache without running anything
/// (`check_cache_entry`, crate::abi): the parts of a stretch's input the
/// check reads.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EntryRequest {
    source: String,
    language_version: String,
    catalog: Box<RawValue>,
    #[serde(default, deserialize_with = "present")]
    snapshot_models: Option<Json>,
    /// An entry the host kept for the same text: `{matches: true}`, and no
    /// check, when this request's key is the one it was made under, as a
    /// stretch handed it decides.
    #[serde(default)]
    kept: Option<crate::check_cache::KeptCheck>,
}

/// The entry a stretch of `request`'s text would hand back
/// (`{freshCheck}`), made by the check that stretch makes: a host keeps it
/// at save and hands it to the first run. `{refused: true}` for a text the
/// check refuses (the host's own check says why), `{matches: true}` for a
/// `kept` entry the key matches, or `{error}` for a request that does not
/// read.
pub fn check_cache_entry(request: &str) -> Json {
    let request: EntryRequest = match serde_json::from_str(request) {
        Ok(request) => request,
        Err(error) => return json!({ "error": format!("the request does not read: {error}") }),
    };
    if movement_parser::version::refusal(&request.language_version, movement_parser::version::LANGUAGE_VERSION).is_some() {
        return json!({ "refused": true });
    }
    let Ok(root) = program::parse(&request.source) else { return json!({ "refused": true }) };
    let Ok(catalog) = CatalogSnapshot::load(request.catalog.get()) else { return json!({ "error": "the catalog does not load" }) };
    let checked_against = match checked_catalog(&catalog, &request.snapshot_models) {
        Ok(checked) => checked,
        Err(_) => return json!({ "error": "the snapshot's models do not read" }),
    };
    let base = crate::check_cache::KeyBase::new(crate::check_cache::engine_build(), &request.source, &request.language_version, request.catalog.get(), &checked_against);
    if request.kept.as_ref().is_some_and(|kept| base.matches(kept, &crate::env_services::EnvZones)) {
        return json!({ "matches": true });
    }
    let zones = crate::check_cache::NotedZones::new(&crate::env_services::EnvZones);
    let (checked, reads) = movement_parser::catalog::snapshot::noting_schema_reads(|| native_check(&root.program, &checked_against, &ResumeCheck::Whole { unsaved: Vec::new() }, &zones, &mut Vec::new()));
    match checked {
        Ok(answer) => json!({ "freshCheck": base.entry(&reads, &zones.asked(), &answer) }),
        Err(_) => json!({ "refused": true }),
    }
}

/// The catalog a check reads: the stretch's, with the models its snapshot
/// itself lists when the host sent them and they differ
/// (`SegmentInput::snapshot_models`).
fn checked_catalog<'c>(catalog: &'c CatalogSnapshot, snapshot_models: &Option<Json>) -> Result<std::borrow::Cow<'c, CatalogSnapshot>, Stop> {
    let snapshot_models = match snapshot_models {
        None => None,
        Some(Json::Null) => Some(None),
        Some(models) => Some(Some(serde_json::from_value::<Vec<String>>(models.clone()).map_err(|_| Stop::Declined("snapshot_models_do_not_read".into()))?)),
    };
    Ok(match snapshot_models {
        Some(models) if models != catalog.models => std::borrow::Cow::Owned(CatalogSnapshot { models, ..catalog.clone() }),
        _ => std::borrow::Cow::Borrowed(catalog),
    })
}

/// How much of the text a run's check holds it to.
pub(crate) enum ResumeCheck {
    /// The whole text: a first start, or a resume that cannot be shown safe
    /// any other way. `unsaved`: the values the run holds, named by code it
    /// can still run, whose type the park could not save, which are why.
    Whole { unsaved: Vec<String> },
    /// Only what the run can still reach, with the types its held values
    /// were saved with.
    Relaxed(movement_checker::resume_view::ResumeView),
}

/// What a resume's check is told of the run (docs/contracts/park-state.md
/// `heldTypes`, `declared`): the code it has passed, the closures it still
/// holds there, and the type each held value was saved with. A state that
/// does not say every held value's type, or a held value with no saved type
/// that code ahead names, gets the whole text check.
pub(crate) fn resume_check(function: Option<&str>, state: &Json, root: &ast::Program, catalog: &CatalogSnapshot) -> ResumeCheck {
    let Ok(decoded) = env::decode(state) else { return ResumeCheck::Whole { unsaved: Vec::new() } };
    if !types_saved(&decoded) {
        return ResumeCheck::Whole { unsaved: Vec::new() };
    }
    let libraries = pinned_libraries(&decoded, catalog);
    let parked = crate::still_runs::Parked { function, state };
    let still = crate::still_runs::still_runs(root, &libraries, &parked);
    resume_view(&still, state)
}

/// Whether the park saved the type of every value it holds (`heldTypes: 1`).
pub(crate) fn types_saved(decoded: &Js) -> bool {
    matches!(crate::park::at(decoded, "heldTypes"), Some(Js::Number(n)) if *n == 1.0)
}

/// Each library the state names, as the checker parses it, so places agree
/// with its own. The text is the catalog's `files` entry under that path,
/// where a resume's `pin_libraries` has put the pinned one.
pub(crate) fn pinned_libraries(decoded: &Js, catalog: &CatalogSnapshot) -> crate::still_runs::Libraries {
    use crate::park::{at, items, text};
    let files = catalog.files.as_ref().map(|files| &files.0);
    items(at(decoded, "libraries"))
        .into_iter()
        .filter_map(|library| {
            let path = text(at(&library, "path"))?.to_string();
            let source = &files?.get(&path)?.source;
            let program = movement_parser::stmt::parse_program(&movement_parser::util::form::form_of_text(source), false).ok()?;
            Some((path, program))
        })
        .collect()
}

/// The decision rule from the held declarations on, given what the run can
/// still run (`resume_check` is this after reading the state and its
/// libraries).
pub(crate) fn resume_view(still: &crate::still_runs::StillRuns, state: &Json) -> ResumeCheck {
    use crate::still_runs::Place;
    use movement_checker::resume_view::{HeldDeclaration, ResumeView, TextPlace};
    let held = crate::park::held_declarations(state);
    let named = |name: &str| still.names.contains(name);
    let mut unsaved: Vec<String> = held.iter().filter(|h| matches!(saved_as(&h.written), Saved::Unsaved) && named(&h.name)).map(|h| h.name.clone()).collect();
    if !unsaved.is_empty() {
        unsaved.sort();
        unsaved.dedup();
        return ResumeCheck::Whole { unsaved };
    }
    // Every type each declaration was saved with: a value from an earlier
    // stretch beside one from this, or one per frame.
    type Key = (Option<String>, (u32, u32), String);
    let mut types: std::collections::BTreeMap<Key, Vec<Json>> = std::collections::BTreeMap::new();
    // Where each live value that code ahead names was declared: the line
    // that made it is never forgiven, since its type comes from that line.
    let mut made_live: Vec<(Option<String>, (u32, u32))> = Vec::new();
    for declaration in &held {
        let written = match saved_as(&declaration.written) {
            Saved::Field(field) => field,
            Saved::Live if named(&declaration.name) => {
                made_live.push((declaration.file.clone(), declaration.at));
                json!({ "live": true })
            }
            Saved::Live | Saved::Unsaved => continue,
        };
        let kept = types.entry((declaration.file.clone(), declaration.at, declaration.name.clone())).or_default();
        if !kept.contains(&written) {
            kept.push(written);
        }
    }
    // A guard: `still_runs` gives every past place an end today, but a place
    // an analysis ever returns without one holds everything after its start,
    // which checks more.
    let makes_live = |place: &Place| {
        let end = still.past_ends.get(place);
        made_live.iter().any(|(file, at)| *file == place.file && place.at <= *at && end.is_none_or(|end| at <= end))
    };
    let text_place = |place: &Place| TextPlace { file: place.file.clone(), at: [place.at.0 as usize, place.at.1 as usize] };
    ResumeCheck::Relaxed(ResumeView {
        held: types.into_iter().map(|((file, at, name), types)| HeldDeclaration { file, at: [at.0 as usize, at.1 as usize], name, types }).collect(),
        past: still.past.iter().filter(|place| !makes_live(place)).map(text_place).collect(),
        live: still.live_closures.iter().map(text_place).collect(),
    })
}

/// A held value's saved type, as a resume's check reads it.
enum Saved {
    Field(Json),
    Live,
    /// None saved, or one that does not read.
    Unsaved,
}

/// A field this release's checker cannot read back (one a newer release
/// wrote) counts as unsaved; read by the checker's own reader, so the two
/// cannot drift.
fn saved_as(written: &Option<Json>) -> Saved {
    match written {
        Some(field) if movement_checker::written_type::read_field(field).is_some() => Saved::Field(field.clone()),
        Some(written) if *written == json!({ "live": true }) => Saved::Live,
        _ => Saved::Unsaved,
    }
}

/// The Rust checker's answer to `check.program` (`SegmentInput::native_check`),
/// on the program as this engine parsed it, shaped as the host's
/// (rust_host.ts): `{diagnostics, stamps, link?}`. A program it refuses
/// ends as the host ends one (program_check.ts `checkPinned`): MOVENG_CHECK
/// listing the blocking diagnostics — errors only, and a retired write form
/// that still runs does not block. A pin this release does not read never
/// gets here: the run's entry refused it. On a resume, an error the check
/// marks past (in code the run has passed) does not block: it is noted in
/// `forgiven`.
fn native_check(program: &ast::Program, catalog: &CatalogSnapshot, check: &ResumeCheck, zones: &dyn movement_checker::host::ZoneLookup, forgiven: &mut Vec<Json>) -> Result<Json, Stop> {
    let options = movement_checker::CheckOptions { upgrading_from: None, limiting_function: None, zones };
    let resume = match check {
        ResumeCheck::Relaxed(view) => Some(view),
        ResumeCheck::Whole { .. } => None,
    };
    // Every binding's place and written type, which a park saves beside
    // each value the run holds.
    let asked = movement_checker::answer::Asked { bindings: true, resume, functions: false };
    let answer = movement_checker::answer::check_answer_with(program, catalog, options, asked);
    let (passed, blocking): (Vec<_>, Vec<_>) =
        answer.diagnostics.iter().filter(|d| d.is_error() && d.code != movement_checker::codes::WRITE_SHAPE_RETIRED).partition(|d| d.past);
    forgiven.extend(passed.iter().map(|d| {
        // A library's error: its line in that library (its span is the
        // root's import). One whose line there is not known names no file,
        // so the line it gives is read in the root.
        match (&d.file, d.file_line) {
            (Some(file), Some(line)) => json!({ "code": d.code, "line": line, "file": file }),
            _ => json!({ "code": d.code, "line": d.span.start.line }),
        }
    }));
    if !blocking.is_empty() {
        let mut lines: Vec<String> = blocking.iter().map(|d| format!("  {} (line {}): {}", d.code, d.span.start.line, d.message)).collect();
        if let ResumeCheck::Whole { unsaved } = check {
            lines.extend(unsaved.iter().map(|name| format!("  the whole text was checked, because the run holds `{name}` and its type could not be saved")));
        }
        return Err(Stop::Thrown(Failure::engine("MOVENG_CHECK", format!("the movement program failed checking:\n{}", lines.join("\n")))));
    }
    Ok(answer.to_json())
}

/// The platform log's line on a resume whose check forgave errors in code
/// the run has passed: how many, and each one's code and line.
fn forgiven_note(forgiven: &[Json]) -> Option<Json> {
    if forgiven.is_empty() {
        return None;
    }
    let message = format!("the resume's check forgave {} error(s) in code the run has passed", forgiven.len());
    Some(json!({ "level": "info", "message": message, "fields": { "forgiven": forgiven } }))
}

/// A source this engine's parser refuses, under the native check: the
/// check's MOVENG_PARSE, worded as the TypeScript's `MovementParseError`.
fn native_unparsed(refusal: &Json) -> Stop {
    let message = refusal.get("message").and_then(Json::as_str).unwrap_or("the source does not parse");
    let at = |key: &str| refusal.get("loc").and_then(|l| l.get(key)).and_then(Json::as_u64).unwrap_or(0);
    Stop::Thrown(Failure::engine("MOVENG_PARSE", format!("{message} (line {}, col {})", at("line"), at("col"))))
}

/// A source this engine's parser refuses: the check's to fail, as the
/// TypeScript engine's parse fails it (the shim ends the segment with the
/// check's own MOVENG_PARSE). A check that passes where the parser did not
/// is a grammar this engine lacks: declined, before anything the host sees.
async fn unparsed(host: &Host, input: &SegmentInput) -> Stop {
    match host.request(host::check::program(&input.source)).await {
        Ok(_) => Stop::Declined("source_does_not_parse".into()),
        Err(error) => Stop::Thrown(Failure::Host(error)),
    }
}

impl Run<'_> {
    /// The pin the run is under.
    pub(crate) fn language_version(&self) -> &str {
        &self.input.language_version
    }

    /// The segment every host request names.
    pub(crate) fn segment(&self) -> &str {
        &self.input.segment_id
    }

    /// Whether the host serves the method at `path`.
    pub(crate) fn serves(&self, path: &str) -> bool {
        self.input.serves.iter().any(|served| served == path)
    }

    /// The host's instant now (`clock.now`), in milliseconds.
    pub(crate) async fn clock_now(&self) -> Result<f64, Failure> {
        let answer = self.ask(host::clock::now(self.segment())).await?;
        host::clock::instant_of(answer.as_ref()).ok_or_else(|| {
            let shown = answer.map_or_else(|| "nothing".to_string(), |a| a.to_string());
            Failure::engine("MOVENG_RUNTIME", format!("clock.now answered {shown}, which is not {{ nowIso: <an ISO 8601 instant> }}"))
        })
    }


    /// The credential id the run was handed for `name`, if any.
    pub(crate) fn credential_id(&self, name: &str) -> Option<String> {
        self.input.credential_ids.get(name).cloned()
    }

    /// A park's `libraries`, each text the host's source store keeps
    /// (`park.sources.save`) named by its hash instead; a host without the
    /// store keeps the text in the state.
    pub(crate) async fn store_library_sources(&self, state: Js) -> Result<Js, Failure> {
        let Js::Object(object) = &state else { return Ok(state) };
        let Some(Js::Array(libraries)) = object.get("libraries") else { return Ok(state) };
        if !self.serves("park.sources.save") {
            return Ok(state);
        }
        let mut named = Vec::new();
        // Copied out: the list's borrow must not be held across a host ask.
        let libraries: Vec<Js> = libraries.items().to_vec();
        for library in &libraries {
            let (Some(path), Some(source)) = (crate::park::text(crate::park::at(library, "path")), crate::park::text(crate::park::at(library, "source"))) else {
                return Err(Failure::engine("MOVENG_RUNTIME", "park: a library without its path or text".into()));
            };
            let known = self.stored_sources.borrow().iter().find(|(p, _)| p == path).map(|(_, hash)| hash.clone());
            let hash = match known {
                Some(hash) => hash,
                None => {
                    let answer = self.ask(host::park::save_source(self.segment(), source)).await?;
                    let hash = answer.as_ref().and_then(|a| a.get("hash")).and_then(Json::as_str).map(String::from).ok_or_else(|| {
                        Failure::engine("MOVENG_RUNTIME", format!("park.sources.save answered {}, which is not {{ hash: <text> }}", answer.map_or_else(|| "nothing".into(), |a| a.to_string())))
                    })?;
                    self.stored_sources.borrow_mut().push((path.to_string(), hash.clone()));
                    hash
                }
            };
            named.push(env::object_of(vec![("path", Js::str(path)), ("hash", Js::str(hash))]));
        }
        let mut stored = JsObject::clone_of(object);
        stored.set("libraries".to_string(), Js::array(named));
        Ok(Js::object(stored))
    }

    /// Every library the run linked, by path, with its text as the run
    /// read it (the catalog's, or the text a resumed park pinned): what a
    /// park pins beside the code it names.
    pub(crate) fn library_sources(&self) -> Vec<(String, String)> {
        let files = self.catalog.files.as_ref();
        self.checked.files.keys().filter_map(|path| Some((path.clone(), files?.0.get(path)?.source.clone()))).collect()
    }

    /// `WriteLedger.append`: a write, link, unlink or delete on the firing
    /// record, numbered as it happens (later reads cite it by that number),
    /// its place in program order the running flow's next.
    /// A write record moved on in place (`refresh`): the run's ledger names
    /// the new one where it named the old.
    pub(crate) fn replace_write(&self, old: &Rc<WriteRecord>, new: Rc<WriteRecord>) {
        if let Some(slot) = self.writes.borrow_mut().iter_mut().find(|w| Rc::ptr_eq(w, old)) {
            *slot = new;
        }
    }

    pub(crate) fn append_write(&self, record: Rc<WriteRecord>) {
        let key = self.write_order.borrow_mut().key();
        self.writes.borrow_mut().push(record);
        self.write_keys.borrow_mut().push(key);
    }

    /// Each write's position in program order, by the number it was given
    /// as it happened; none while the two are the same (no concurrent flow
    /// made a write out of turn).
    fn write_positions(&self) -> Option<(Vec<usize>, Vec<usize>)> {
        let keys = self.write_keys.borrow();
        let mut order: Vec<usize> = (0..keys.len()).collect();
        order.sort_by(|a, b| crate::flow::compare_keys(&keys[*a], &keys[*b]));
        if order.iter().enumerate().all(|(position, index)| position == *index) {
            return None;
        }
        let mut renumbered = vec![0usize; keys.len()];
        for (position, index) in order.iter().enumerate() {
            renumbered[*index] = position;
        }
        Some((order, renumbered))
    }

    /// `WriteLedger.ordered`: the writes in program order — the writes of
    /// concurrent flows by branch, at the place of their fork — every
    /// citation of a write by number renumbered to match.
    fn ordered_writes(&self) -> Vec<Js> {
        let writes = self.writes.borrow();
        let Some((order, renumbered)) = self.write_positions() else { return writes.iter().map(|w| w.object.clone()).collect() };
        order.iter().map(|index| renumber_citations(&writes[*index].object, &renumbered)).collect()
    }

    /// The trace's `write` entries named their record by the number it was
    /// given as it happened; handed over, every flow that made a write
    /// has joined, so the ledger's order for the writes so far is final and
    /// the entries say the position the result will list each at.
    fn renumber_trace_writes(&self, entries: &mut [Traced]) {
        let Some((_, renumbered)) = self.write_positions() else { return };
        for traced in entries {
            if let TraceEntry::Write { index: Some(index), .. } = &mut traced.entry {
                *index = renumbered[*index];
            }
        }
    }

    /// `assembleResult`: the writes cross on the eval wire, as the records
    /// the TypeScript builds.
    fn result(&self, cancelled: bool, parked: Option<&str>) -> Json {
        let writes = self.ordered_writes();
        let mut result = json!({ "movementName": *self.movement_name.borrow(), "writes": self.wire.encode_result(&Js::array(writes)) });
        // Each extraction site the writes cite, once (`ProvenanceSummariser.sites`).
        let sites = self.extraction_sites.borrow();
        if !sites.is_empty() {
            let mut table = JsObject::new();
            for (id, summary) in sites.iter() {
                table.set(id.clone(), summary.clone());
            }
            result["extractionSites"] = self.wire.encode_result(&Js::object(table));
        }
        drop(sites);
        if let Some(address) = parked {
            result["parked"] = json!(true);
            result["parkedAddress"] = json!(address);
        }
        if cancelled {
            result["cancelled"] = json!(true);
        }
        let deferred = self.deferred_race_frames.borrow();
        if !deferred.is_empty() {
            result["deferredRaceFrames"] = json!(*deferred);
        }
        result
    }

    async fn execute(&self) -> Result<Json, Stop> {
        if let Some(header) = self.recorder.header() {
            self.record(header);
        }
        let (movement, declaration, scope) = self.prepare().await?;
        let path = format!("{declaration}/body");
        let ran = match &self.input.resume {
            None => {
                self.trace_fired(&movement, &scope);
                // A run started from arguments enters them as a call enters
                // its arguments, from the mark taken at its fire when the
                // host gives one (an arrival between the fire and this start
                // counts); a resume finds their waits in what it parked.
                let entered = match (&self.input.args, movement.params.first(), self.input.trigger_mark) {
                    (None, Some(param), _) => self.enter_trigger(&declaration, param, &scope).await,
                    (None, None, _) => Ok(()),
                    (Some(_), _, Some(since)) => self.enter_parameters(self.parameter_entries_since(&declaration, movement.params.len(), since), &movement.params, &scope).await,
                    (Some(_), _, None) => match self.parameter_entries(&declaration, movement.params.len()).await {
                        Ok(entries) => self.enter_parameters(entries, &movement.params, &scope).await,
                        Err(stop) => Err(stop),
                    },
                };
                match entered {
                    Ok(()) => self.body(&movement.body, &scope, &Address::default(), &path, 0).await.map(|flow| matches!(flow, Flow::Returned)),
                    Err(stop) => Err(stop),
                }
            }
            Some(resume) => {
                // The state as it was stored, keys in their stored order (on
                // the eval wire, as the event is).
                let state = env::decode(&resume.state).map_err(|e| Stop::Thrown(Failure::engine("MOVENG_RUNTIME", format!("the parked state does not read: {e}"))))?;
                let leaf = match &self.input.settle {
                    Some(settle) => crate::resume::Leaf::SettleRace { frame: settle.frame_address.clone() },
                    None => {
                        let answer = match (&resume.answer, resume.reenter) {
                            (Some(answer), false) => Some(crate::resume::rematerialise_answer(
                                self.wire.decode(answer).map_err(|e| Stop::Thrown(Failure::engine("MOVENG_RUNTIME", format!("the answer does not read: {e}"))))?,
                            )),
                            _ => None,
                        };
                        crate::resume::Leaf::Continue { answer, reenter: resume.reenter }
                    }
                };
                if let Some(failure) = crate::resume::unparsed_address(&state, &leaf) {
                    return Err(Stop::Thrown(failure));
                }
                self.resume_along(&movement, &scope, &path, &state, leaf).await
            }
        };
        let (cancelled, parked, returned) = match ran {
            Ok(returned) => (false, None, returned),
            // Find-on-missing at the top scope: the body simply stops, its
            // earlier writes stand, and the run completes.
            Err(Stop::EndedQuietly) => (false, None, false),
            Err(Stop::Cancelled) => (true, None, false),
            Err(Stop::Parked(address)) => (false, Some(address), false),
            Err(Stop::Thrown(failure)) => return Err(Stop::Failed(failure, self.result(false, None))),
            Err(other) => return Err(other),
        };
        // The last cancel check: a cancel stamped while the final statement
        // ran has no later boundary to be found at. A parked run's cancel is
        // the park sink's to settle.
        let cancelled = cancelled
            || (parked.is_none()
                && self.input.settle.is_none()
                && self.cancel_requested(host::control::cancelled_now(self.segment())).await.map_err(|f| Stop::Failed(f, self.result(false, None)))?);
        let mut result = self.result(cancelled, parked.as_deref());
        if returned && !cancelled && self.input.records_returned {
            self.add_returned(&mut result, &scope);
        }
        Ok(result)
    }

    /// What the movement's body returned into `scope`, as the host records
    /// it: every record in it read down to plain data, a file kept as the
    /// file. A value with no plain form (a function, one nested deeper than
    /// the host can be handed, or one larger than the result may be) says why
    /// instead: the run has completed, and what it returned is only ever
    /// recorded.
    fn add_returned(&self, result: &mut Json, scope: &Rc<Scope>) {
        let value = scope.resolve_own(RETURN_SLOT).unwrap_or_else(crate::combinator::null_slot);
        // Read no deeper than the asker takes it, so a value of any depth is
        // found too deep before any stack runs out under it.
        let levels = self.input.max_returned_depth.unwrap_or(crate::env::MAX_WIRE_NESTING).min(crate::env::MAX_WIRE_NESTING);
        // Nor past the result size limit, so a value that holds the same list
        // many times over is read no further than the limit's worth.
        let bytes = self.input.limits.max_result_bytes;
        match crate::record::plain_value_within(&crate::record::held(value), crate::record::Within { levels, bytes }) {
            Ok(crate::record::Plain::TooDeep) => result["returnedUnwritable"] = json!(too_deep_message(levels)),
            Ok(crate::record::Plain::TooLarge) => result["returnedUnwritable"] = json!(too_large_message(bytes)),
            Ok(crate::record::Plain::Value(plain)) => result["returned"] = self.wire.encode_result(&plain),
            Err(EvalError::Thrown { message, .. } | EvalError::Fallback(message)) => result["returnedUnwritable"] = json!(message),
            Err(_) => result["returnedUnwritable"] = json!("it has no plain form"),
        }
    }

    // ── prepareMovement ──

    /// The entry movement, the engine AST path of its declaration, and the
    /// scope its body runs in, its parameter bound to the trigger.
    async fn prepare(&self) -> Result<(MovementDeclaration, String, Rc<Scope>), Stop> {
        let root = Scope::of_file(DeclaringFile::Root);
        let statements = &self.checked.root.program.statements;
        let mut movements = Vec::new();
        for statement in statements {
            if let Statement::Movement(m) = statement {
                root.declare(m.name.clone(), Binding::Movement(Rc::new(MovementRef { name: m.name.clone(), file: DeclaringFile::Root })));
                movements.push(m);
            }
        }
        let (movement, written, index) = match entry_of(&movements, self.input.movement_name.as_deref()) {
            Some(movement) => {
                let index = statements
                    .iter()
                    .position(|s| matches!(s, Statement::Movement(m) if m.name == movement.name && m.span == movement.span))
                    .expect("the movement picked is one of the program's");
                (movement.clone(), DeclaringFile::Root, index)
            }
            None => self.imported_entry()?,
        };
        *self.movement_name.borrow_mut() = movement.name.clone();
        // The root's scope is the one a library's import of a name falls
        // back to only by name; it is set before the file statements run so
        // a library built meanwhile sees it.
        *self.file_scope.borrow_mut() = Some(root.clone());
        self.interpret_file(&DeclaringFile::Root, &root).await?;
        // An imported entry runs in its library's scope, as a call to it
        // does: its parameter's type names that file's connections.
        let file = match &written {
            DeclaringFile::Root => root.clone(),
            DeclaringFile::Library(path) => self.library_scope(path).await?,
        };
        let declaration = crate::program::in_file(&written, &format!("/statements/{index}"));
        if let Some(args) = &self.input.args {
            let movement_scope = self.bind_arguments(&movement, &file, args).await?;
            return Ok((movement, declaration, movement_scope));
        }
        if !crate::call::arity_fits(&movement.params, 1) {
            return Err(Stop::Thrown(Failure::engine(
                "MOVENG_RUNTIME",
                format!(
                    "'{}' takes {} parameters — a dispatched movement takes exactly one (the triggering event); multi-parameter movements run as callees",
                    movement.name,
                    movement.params.len()
                ),
            )));
        }
        let param = &movement.params[0];
        let one_of;
        let type_ref = match &param.type_ {
            None => {
                return Err(Stop::Thrown(Failure::engine(
                    "MOVENG_RUNTIME",
                    format!("'{}' has an untyped parameter — the checker should have caught this", movement.name),
                )));
            }
            Some(ParamTypeRef::Name(type_ref)) => type_ref,
            // One of several records (`<c-[:Memo]-> | c-[:Remark]->>`): what
            // arrives is one of them, and says which by its own record type,
            // so the entry is seeded on their connection with no type of its
            // own. Its members on different connections name no one source.
            // One of several declared nodes (`<Payment | Refund>`): the event
            // is the payload the listen states, held as a value, as for one.
            Some(ParamTypeRef::Union(union))
                if union.members.iter().all(|member| member.hops_raw.is_none() && matches!(file.resolve(&member.graph), Some(Binding::Shape(_)))) =>
            {
                &union.members[0]
            }
            Some(ParamTypeRef::Union(union)) => {
                let graph = &union.members[0].graph;
                if union.members.iter().any(|member| member.graph != *graph) {
                    return Err(Stop::Thrown(Failure::unsupported(
                        &format!("a movement parameter of one of several connections' records ('{}: <{}>')", param.name, spell_param_type(param.type_.as_ref().expect("matched"))),
                        "type the parameter by records of the one connection the listen is on",
                    )));
                }
                one_of = ast::TypeRef { graph: graph.clone(), position: None, hops_raw: Some(String::new()), field: None, nullable: None, span: union.span };
                &one_of
            }
            // The host named a callee as the entry: no check can see which
            // function a host will name, and a function taking a value is a
            // legal callee, so this is the host's request, not a gap the
            // checker left (as a function of two parameters is, above).
            Some(ParamTypeRef::Value(value)) => {
                return Err(Stop::Thrown(Failure::engine(
                    "MOVENG_RUNTIME",
                    format!(
                        "'{}' takes a value ('{}: <{}>'), and a dispatched movement takes exactly one parameter, the triggering event; functions taking values run as callees",
                        movement.name,
                        param.name,
                        spell_value_type(value)
                    ),
                )));
            }
        };
        let source_instance = match file.resolve(&type_ref.graph) {
            Some(Binding::Instance(instance)) => instance,
            // A listen that declares what its events carry (`payload:
            // <Payment>`) fires a parameter typed by that node: the event is
            // its payload, held as a value is (as an extraction's is), and
            // not a position on any connection. The host has already checked
            // the payload fits the node. So is an arrival's landing a listen
            // states the type of (`-[:Requests]-><Payment>`): its fields.
            Some(Binding::Shape(_)) if type_ref.hops_raw.is_none() => {
                *self.file_scope.borrow_mut() = Some(file.clone());
                self.call_stack.borrow_mut().push(Rc::from(movement.name.as_str()));
                let movement_scope = file.child();
                let payload = match event_get(&self.event, "arrival") {
                    arrival @ Js::Object(_) => event_get(&event_get(&arrival, "landing"), "fields"),
                    _ => event_get(&self.event, "payload"),
                };
                let declared = Declared::at(movement_scope.written_in(), param.span.start);
                movement_scope.declare_at(param.name.clone(), Binding::Value(ValueBinding { value: payload, trail: Some(Trail::default()), many: false }), Some(declared));
                crate::call::declare_left_out(&movement.params, 1, &movement_scope);
                return Ok((movement, declaration, movement_scope));
            }
            _ => {
                return Err(Stop::Thrown(Failure::unsupported(
                &format!("a movement parameter typed against '{}'", type_ref.graph),
                    "type the parameter against a constructed adapter instance, or a node the listen declares as its payload",
                )));
            }
        };
        self.seed(&source_instance, type_ref).await.map_err(Stop::Thrown)?;
        if event_text(&self.event, "triggerType").as_deref() == Some("snapshot") {
            let mut context = self.mutation_context.borrow().clone();
            if let Js::Object(object) = &context {
                let mut object = JsObject::clone_of(object);
                let mut source = match object.get("source") {
                    Some(Js::Object(source)) => JsObject::clone_of(source),
                    _ => JsObject::new(),
                };
                source.set("type".into(), Js::str("structured_input"));
                source.set("adapterType".into(), Js::str(source_instance.adapter_slug.clone()));
                object.set("source".into(), Js::object(source));
                context = Js::object(object);
            }
            *self.mutation_context.borrow_mut() = context;
        }
        *self.source_instance.borrow_mut() = Some(source_instance.clone());
        *self.file_scope.borrow_mut() = Some(file.clone());
        self.call_stack.borrow_mut().push(Rc::from(movement.name.as_str()));
        let movement_scope = file.child();
        movement_scope.declare_at(param.name.clone(), self.trigger_binding(), Some(Declared::at(movement_scope.written_in(), param.span.start)));
        crate::call::declare_left_out(&movement.params, 1, &movement_scope);
        Ok((movement, declaration, movement_scope))
    }

    /// The scope a fired function's body runs in: each parameter bound to
    /// its argument, rehydrated as a resume rehydrates what a park held.
    async fn bind_arguments(&self, movement: &MovementDeclaration, file: &Rc<Scope>, args: &[Json]) -> Result<Rc<Scope>, Stop> {
        if !crate::call::arity_fits(&movement.params, args.len()) {
            return Err(Stop::Thrown(Failure::engine(
                "MOVENG_RUNTIME",
                format!("'{}' takes {} parameters, and the run was started with {} arguments", movement.name, crate::call::takes(&movement.params), args.len()),
            )));
        }
        *self.file_scope.borrow_mut() = Some(file.clone());
        self.call_stack.borrow_mut().push(Rc::from(movement.name.as_str()));
        let movement_scope = file.child();
        for (param, arg) in movement.params.iter().zip(args) {
            let descriptor = env::decode(arg)
                .map_err(|e| Stop::Thrown(Failure::engine("MOVENG_RUNTIME", format!("the argument for '{}' of '{}' does not read: {e}", param.name, movement.name))))?;
            if crate::park::text(crate::park::at(&descriptor, "kind")) == Some("event") {
                return Err(Stop::Thrown(Failure::engine(
                    "MOVENG_FIRE_MISFIT",
                    format!("the argument for '{}' of '{}' is the event, and a run started from arguments has none", param.name, movement.name),
                )));
            }
            let declared = Declared::at(movement_scope.written_in(), param.span.start);
            movement_scope.declare_at(param.name.clone(), self.rehydrate_foreign(&descriptor).await?, Some(declared));
        }
        crate::call::declare_left_out(&movement.params, args.len(), &movement_scope);
        Ok(movement_scope)
    }

    /// `interpretFileStatement` over a file's statements other than its
    /// movements, in source order, so a file-level value reads the ones
    /// before it: an import binds its names (a library's movement building
    /// that library's scope as the TypeScript's `declareFileImports` does), a
    /// construction binds an instance, a value binds a value, a closure binds
    /// a closure over the file's own scope; a call, or an
    /// extraction, block, write, match or link, has no event to run about and
    /// fails the run as the TypeScript's does; any other right-hand side
    /// binds nothing.
    pub(crate) fn interpret_file<'s>(&'s self, written: &'s DeclaringFile, file: &'s Rc<Scope>) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), Stop>> + 's>> {
        Box::pin(async move {
            let Some(program) = self.checked.file(written).map(|f| &f.program) else {
                return Err(Stop::Thrown(Failure::engine("MOVENG_RUNTIME", format!("the file {written:?} is not linked"))));
            };
            // The run host's units, connected before any statement; a file's
            // own binding of the name replaces one (`declareUnits`).
            for unit in movement_parser::version::RUN_HOST_UNITS {
                let schema = self.catalog.instantiate(unit, &Args::default()).cloned();
                let instance = InstanceBinding { name: unit.to_string(), adapter_slug: unit.to_string(), credential_name: None, construction_config: Vec::new(), schema };
                file.declare(unit.to_string(), Binding::Instance(Rc::new(instance)));
            }
            for (index, statement) in program.statements.iter().enumerate().filter(|(_, s)| !matches!(s, Statement::Movement(_))) {
                match statement {
                    Statement::Import(ast::ImportStatement { source: ast::ImportSource::File { path }, names, .. }) => {
                        self.declare_file_imports(names, path, written, file).await?;
                    }
                    Statement::Assign(assign) => match &assign.value {
                        RValue::Construct { construct } if self.file_callable(&construct.callee, file) => return Err(Stop::Thrown(file_level_call())),
                        RValue::Construct { .. } => self.file_statement(statement, file, written),
                        // A call there is a built-in's value, or a call with
                        // nothing to run about (`resolvedRValue`, then
                        // `fileLevelCall`) — whatever its callee is, a closure's
                        // or a name nothing binds.
                        RValue::Call { call } if !self.reads_as_builtin(call, file) => return Err(Stop::Thrown(file_level_call())),
                        RValue::Expr { .. } | RValue::Call { .. } => {
                            let expr = self.value_slot(&assign.value, file)?;
                            let bound = self.bind_slot(expr, file).await?;
                            file.declare_at(assign.name.clone(), Binding::Value(bound), Some(Declared::at(written.clone(), assign.span.start)));
                        }
                        RValue::Extract { .. } => return Err(Stop::Thrown(legacy_extraction())),
                        RValue::ExtractCall { .. } => {
                            return Err(Stop::Thrown(Failure::unsupported(
                                "file-level extract expressions",
                                "extraction runs inside a movement body, where the event is in scope",
                            )));
                        }
                        RValue::Block { .. } => return Err(Stop::Thrown(Failure::unsupported("file-level traversal blocks", "blocks run inside a movement body"))),
                        RValue::Write { .. } => return Err(Stop::Thrown(Failure::unsupported("file-level writes", "writes run inside a movement body"))),
                        RValue::Match { .. } => return Err(Stop::Thrown(Failure::unsupported("file-level matches", "a match runs inside a movement body"))),
                        RValue::Link { .. } => return Err(Stop::Thrown(Failure::unsupported("file-level links", "a link runs inside a movement body"))),
                        // In scope in the file's functions, holding the file's
                        // scope by reference (`file_closure_binding`).
                        RValue::Closure { closure } => {
                            let path = crate::program::in_file(written, &format!("/statements/{index}/value/closure"));
                            file.declare(assign.name.clone(), self.file_closure_binding(closure, &assign.name, file, &path));
                        }
                        _ => {}
                    },
                    other => self.file_statement(other, file, written),
                }
            }
            Ok(())
        })
    }

    /// `declareFileImports`: each name an `import { … } from "<file>"`
    /// binds, as the link resolved it — a shape as its declaration, a
    /// movement callable in its library's own scope.
    async fn declare_file_imports(&self, names: &[ast::ImportedName], path: &str, written: &DeclaringFile, file: &Rc<Scope>) -> Result<(), Stop> {
        for name in names {
            let local = name.alias.clone().unwrap_or_else(|| name.name.clone());
            let Some(import) = self.checked.imports_of(written).iter().find(|i| i.local == local) else {
                return Err(Stop::Thrown(Failure::engine("MOVENG_RUNTIME", format!("'{local}' did not resolve from \"{path}\" — the checker should have caught this"))));
            };
            let binding = if import.kind == "shape" {
                let declared = self.checked.declarations.of_file(written).and_then(|d| d.shapes.get(&local)).cloned();
                let declared = declared.ok_or_else(|| Stop::Thrown(Failure::engine("MOVENG_RUNTIME", format!("'{local}' did not resolve from \"{path}\" — the checker should have caught this"))))?;
                Binding::Shape(ShapeBinding::of(declared))
            } else {
                self.library_scope(&import.file).await?;
                Binding::Movement(Rc::new(MovementRef { name: import.name.clone(), file: DeclaringFile::Library(import.file.clone()) }))
            };
            file.declare(local, binding);
        }
        Ok(())
    }

    /// A library file's scope, built once per path (`libraryEnv`): its
    /// movements first, each callable in this scope, then its other
    /// statements in source order. The import aliases its constructions
    /// resolve are its own while it builds (`importOriginals` saved and
    /// restored around it).
    pub(crate) fn library_scope<'s>(&'s self, path: &'s str) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Rc<Scope>, Stop>> + 's>> {
        Box::pin(async move {
            if let Some((_, scope)) = self.library_scopes.borrow().iter().find(|(p, _)| p == path) {
                return Ok(scope.clone());
            }
            let written = DeclaringFile::Library(path.to_string());
            let file = Scope::of_file(written.clone());
            self.library_scopes.borrow_mut().push((path.to_string(), file.clone()));
            let Some(library) = self.checked.file(&written) else {
                return Err(Stop::Thrown(Failure::engine("MOVENG_RUNTIME", format!("the library \"{path}\" is not linked"))));
            };
            for statement in &library.program.statements {
                if let Statement::Movement(m) = statement {
                    file.declare(m.name.clone(), Binding::Movement(Rc::new(MovementRef { name: m.name.clone(), file: written.clone() })));
                }
            }
            let saved = self.import_originals.borrow().clone();
            let built = self.interpret_file(&written, &file).await;
            *self.import_originals.borrow_mut() = saved;
            built?;
            Ok(file)
        })
    }

    /// The scope a file's movements fork their calls from.
    pub(crate) fn scope_of_file(&self, file: &DeclaringFile) -> Option<Rc<Scope>> {
        match file {
            DeclaringFile::Root => self.file_scope.borrow().clone(),
            DeclaringFile::Library(path) => self.library_scopes.borrow().iter().find(|(p, _)| p == path).map(|(_, scope)| scope.clone()),
        }
    }

    /// The entry the root file does not declare: the movement its import
    /// of the name binds (`import { frog } from "lib/frog"`, or `{ frog as
    /// f }` fired as `f`), as the link resolved it, with its library and
    /// its place there; else MOVENG_NOT_FOUND.
    fn imported_entry(&self) -> Result<(MovementDeclaration, DeclaringFile, usize), Stop> {
        let wanted = self.input.movement_name.as_deref().filter(|w| !w.is_empty());
        let imports = self.checked.imports_of(&DeclaringFile::Root);
        let movement = |import: &&crate::program::Import| import.kind == "movement";
        let found = wanted.and_then(|wanted| {
            imports.iter().filter(movement).find(|i| i.local == wanted).or_else(|| {
                let folded = crate::js::to_lower_case(wanted);
                imports.iter().filter(movement).find(|i| crate::js::to_lower_case(&i.local) == folded)
            })
        });
        let declared = found.and_then(|import| {
            let written = DeclaringFile::Library(import.file.clone());
            let statements = &self.checked.file(&written)?.program.statements;
            statements.iter().enumerate().find_map(|(index, s)| match s {
                Statement::Movement(m) if m.name == import.name => Some((m.clone(), written.clone(), index)),
                _ => None,
            })
        });
        declared.ok_or_else(|| {
            let found = self.checked.root.program.statements.iter().filter(|s| matches!(s, Statement::Movement(_))).count();
            Stop::Thrown(Failure::engine(
                "MOVENG_NOT_FOUND",
                match wanted {
                    Some(name) => format!("no movement named '{name}' in this program"),
                    None => format!("expected exactly one movement declaration (found {found}) — pass movementName to pick one"),
                },
            ))
        })
    }

    /// `interpretFileStatement`, for what this engine runs at file scope
    /// with no effect (the checker refused the rest; `prepare` evaluates the
    /// file-level values).
    fn file_statement(&self, statement: &Statement, file: &Scope, written: &DeclaringFile) {
        match statement {
            Statement::Import(import) => {
                let plugins = matches!(&import.source, ast::ImportSource::Builtin { namespace } if namespace == "plugins");
                let credential = matches!(&import.source, ast::ImportSource::Builtin { namespace } if namespace == "credentials");
                for name in &import.names {
                    if let Some(alias) = &name.alias {
                        self.import_originals.borrow_mut().push((alias.clone(), name.name.clone()));
                    }
                    let binding = if plugins { Binding::Plugin(name.name.clone()) } else { Binding::Opaque { credential } };
                    file.declare(name.alias.clone().unwrap_or_else(|| name.name.clone()), binding);
                }
            }
            Statement::Shape(shape) => {
                file.declare(shape.name.clone(), Binding::Shape(ShapeBinding::of(DeclaredShape { declaration: shape.clone(), file: written.clone() })));
            }
            // `type Dl = <Deal>` of a declared node binds the node itself.
            Statement::Type(alias) => {
                if let Some(shape) = self.checked.declarations.of_file(written).and_then(|d| d.shapes.get(&alias.name)) {
                    file.declare(alias.name.clone(), Binding::Shape(ShapeBinding::of(shape.clone())));
                }
            }
            Statement::Assign(assign) => {
                if let RValue::Construct { construct } = &assign.value {
                    let instance = self.instance_binding(&assign.name, construct);
                    file.declare(assign.name.clone(), Binding::Instance(Rc::new(instance)));
                }
            }
            // A listen contributes nothing to a run.
            _ => {}
        }
    }

    /// `readCall`'s value reading: a callee the scope does not bind that the
    /// standard library answers.
    fn reads_as_builtin(&self, call: &ast::CallStatement, scope: &Scope) -> bool {
        scope.resolve(&call.callee).is_none()
            && !call.callee.contains('.')
            && crate::stdlib::is_flat_builtin(&call.callee)
    }

    /// Whether a file-level construction or call names a movement or a
    /// plugin (`resolveCallee` at file scope), which has no event to run
    /// about.
    fn file_callable(&self, callee: &str, file: &Scope) -> bool {
        matches!(file.resolve(callee), Some(Binding::Movement(_) | Binding::Plugin(_)))
    }

    fn original(&self, local: &str) -> String {
        self.import_originals
            .borrow()
            .iter()
            .find(|(alias, _)| alias == local)
            .map_or_else(|| local.to_string(), |(_, original)| original.clone())
    }

    /// `instanceBinding`: the construction's arguments as text, the
    /// credential's unwrapped, and the schema the snapshot instantiates.
    fn instance_binding(&self, name: &str, construct: &ast::ConstructionCall) -> InstanceBinding {
        instance_binding_of(&self.catalog, name, construct, &|local| self.original(local))
    }

    /// The source adapter resolved and the event seeded (`prepareMovement`'s
    /// instance branch).
    async fn seed(&self, instance: &Rc<InstanceBinding>, type_ref: &ast::TypeRef) -> Result<(), Failure> {
        let credentials_id = instance.credential_name.as_deref().and_then(|name| self.credential_id(name));
        let resolved = self
            .resolve_adapter(&ResolveAdapter {
                adapter_type: instance.adapter_slug.clone(),
                credentials_id,
                construction_args: None,
                role: Role::Source,
                dry_run: false,
            })
            .await?
            .unwrap_or(Json::Null);
        let handle = host::instance_of(&resolved).ok_or_else(|| Failure::engine("MOVENG_RUNTIME", format!("adapters.resolve answered {resolved}")))?;
        let adapter_type = resolved.get("adapterType").and_then(Json::as_str).unwrap_or(&instance.adapter_slug).to_string();
        let root_record_type = event_text(&self.event, "rootRecordType");
        let root_surface_type = match self.natural_root_type_name(&handle, root_record_type.as_deref()).await {
            Some(name) => Some(name),
            None if event_text(&self.event, "triggerType").as_deref() == Some("mutation") => type_ref.position.clone(),
            None => None,
        };
        let position = seed_event_position(&self.event, &instance.adapter_slug, root_surface_type)?;
        let surface = restamp(&position, position.record_type.clone().or_else(|| type_ref.position.clone()), &adapter_type).to_js();
        let read = Rc::new(crate::traverse::Read::of_resolved(&resolved, handle.clone(), instance.clone(), type_ref.position.clone()));
        *self.source.borrow_mut() = Some(Rc::new(Source {
            instance: handle,
            adapter_type,
            instance_name: instance.name.clone(),
            position,
            surface,
            read,
        }));
        self.recorder.knows_event(self.event_record()?);
        Ok(())
    }

    /// What the dispatched movement's parameter binds: the event, or for a
    /// run an arrival fired (`trigger.arrival`, a listen on a traversal) its
    /// landing, bound as a wait binds what lands on its edge.
    fn trigger_binding(&self) -> Binding {
        let source = self.source.borrow().clone().expect("the trigger is seeded before its parameter is bound");
        match event_get(&self.event, "arrival") {
            arrival @ Js::Object(_) => {
                // A landing naming no record is read through the adapter itself, as a wait's is.
                let raw = Rc::new(crate::traverse::Read { raw: true, ..(*source.read).clone() });
                crate::awaits::landing_binding(&source.adapter_type, &event_get(&arrival, "landing"), &source.read, &raw)
            }
            _ => Binding::Event,
        }
    }

    /// `naturalRootTypeName`: the discriminated root's machine type id named
    /// as the adapter's entry points name it, falling back to the id.
    async fn natural_root_type_name(&self, handle: &Instance, root_record_type: Option<&str>) -> Option<String> {
        let root = root_record_type?;
        // A failed listing names the root by its id, as the TypeScript's
        // catch does.
        let Ok(listed) = self.call_adapter(handle, "listEntryPoints", Js::object(JsObject::new())).await else {
            return Some(root.to_string());
        };
        let entries = Some(listed);
        let named = match entries {
            Some(Js::Array(list)) => list.items().iter().find_map(|entry| {
                let Js::Object(entry) = entry else { return None };
                matches!(entry.get("typeId"), Some(Js::String(id)) if id == root).then(|| match entry.get("displayName") {
                    Some(Js::Undefined | Js::Null) | None => None,
                    Some(name) => Some(name.to_js_string()),
                })?
            }),
            _ => None,
        };
        Some(named.unwrap_or_else(|| root.to_string()))
    }

    // ── interpretBody ──

    /// `interpretBody` from statement `from`; `path` is the body's AST path.
    pub(crate) fn body<'s>(
        &'s self,
        statements: &'s [Statement],
        scope: &'s Rc<Scope>,
        address: &'s Address,
        path: &'s str,
        from: usize,
    ) -> crate::deep::Deep<'s, Result<Flow, Stop>> {
        self.body_from(statements, scope, address, path, from, Vec::new())
    }

    /// `interpretBody` entered at `from` (`BodyEntry`), that statement
    /// handing back the calls it had finished before a park (`replay`)
    /// instead of making them again.
    pub(crate) fn body_from<'s>(
        &'s self,
        statements: &'s [Statement],
        scope: &'s Rc<Scope>,
        address: &'s Address,
        path: &'s str,
        from: usize,
        replay: Vec<(usize, crate::flow::CallRecord)>,
    ) -> crate::deep::Deep<'s, Result<Flow, Stop>> {
        crate::deep::deep(async move {
            // A node declaration in a body names a shape for the whole body,
            // as the checker hoists it; a resume, which enters past the
            // statements that already ran, finds it again here, or keeps the
            // one its park rebuilt.
            for (index, statement) in statements.iter().enumerate() {
                if let Statement::Shape(shape) = statement
                    && scope.resolve_own(&shape.name).is_none()
                {
                    let declared = DeclaredShape { declaration: shape.clone(), file: scope.file_env() };
                    let binding = ShapeBinding { declared, local: true, declared_in: Some(Rc::downgrade(scope)), path: Some(format!("{path}/{index}")) };
                    scope.declare(shape.name.clone(), Binding::Shape(Rc::new(binding)));
                }
            }
            let mut replay = Some(replay);
            for (index, statement) in statements.iter().enumerate().skip(from) {
                let at = address.stmt(index);
                // The cancel gate at a statement boundary, when one is due
                // (crate::cancel_gate): never mid-statement.
                if self.cancel.statement_due() && self.cancel_requested(host::control::cancelled(self.segment())).await.map_err(Stop::Thrown)? {
                    return Err(Stop::Cancelled);
                }
                self.cancel.statement_runs();
                // The statement is the site of the calls it makes.
                let written = self.recorder.written(&scope.written_in(), Some(statement.span().start));
                let calls = crate::flow::Calls { replay: replay.take().unwrap_or_default(), ..crate::flow::Calls::default() };
                let site = crate::flow::Site::new(at.clone(), scope.clone(), calls, written);
                self.call_sites.borrow_mut().push(site);
                self.record(TraceEntry::Statement);
                let prepared = self.prepared.statement(statement, path, index);
                let ran = match self.statement_at(statement, scope, &at, &prepared).await {
                    // A request the statement made met the cancel: the run
                    // stops as it would at the boundary, with no failure.
                    Err(Stop::Thrown(_)) if self.cancel.found() => Err(Stop::Cancelled),
                    ran => ran,
                };
                if let Err(Stop::Thrown(failure)) = &ran {
                    self.trace_failure(&at, failure);
                }
                self.call_sites.borrow_mut().pop();
                let flow = ran?;
                // A flow a fork started keeps its trace until it joins.
                if !self.forked.get() {
                    self.publish_trace().await.map_err(Stop::Thrown)?;
                }
                if let Flow::Returned = flow {
                    return Ok(Flow::Returned);
                }
            }
            Ok(Flow::FellThrough)
        })
    }

    /// The run ended with its coded error while it still can be, where the
    /// engine's stack is too low to go on: a WASM engine's cannot grow, so what
    /// it holds can be short of the call depth limit.
    pub(crate) fn room_on_the_stack(&self) -> Result<(), Stop> {
        if !crate::deep::stack_is_low() {
            return Ok(());
        }
        Err(Stop::Thrown(Failure::Limit(crate::limits::LimitExceeded::stack_ran_out(self.input.max_call_depth, self.call_chain()))))
    }

    /// The call stack's names, the dispatched movement's first, as a failure names them.
    pub(crate) fn call_chain(&self) -> Vec<String> {
        self.call_stack.borrow().iter().map(|name| name.to_string()).collect()
    }

    /// One statement inside its site: a paused run (its cap met here or
    /// before this segment) stops each flow before it, and so does a
    /// `suspendAt` address; the host refusing a priced call once the run has
    /// spent its cap means this statement was about to spend, so the flow
    /// suspends just before it, its finished calls journalled.
    async fn statement_at(&self, statement: &Statement, scope: &Rc<Scope>, at: &Address, prepared: &PreparedStatement) -> Result<Flow, Stop> {
        self.room_on_the_stack()?;
        self.suspend_before(at, scope).await?;
        self.meter.step(&self.input.limits).map_err(|limit| Stop::Thrown(Failure::Limit(limit)))?;
        match self.statement(statement, scope, at, prepared).await {
            Err(Stop::Thrown(Failure::CapExceeded(cap))) => Err(Box::pin(self.suspend_at_limit(cap, at, scope)).await),
            other => other,
        }
    }

    /// An arm whose work is large (a write, a walk, a wait on the host) has
    /// it boxed where it is taken: held inline, the largest arm would size
    /// every statement's work, and every body's box with it, so each member
    /// of a `map` would copy a write's state it never makes.
    async fn statement(&self, statement: &Statement, scope: &Rc<Scope>, at: &Address, prepared: &PreparedStatement) -> Result<Flow, Stop> {
        let path: &str = &prepared.path;
        match statement {
            Statement::Assign(assign) => {
                // A write is its own entry (`assign`).
                let entry = match assign.value {
                    RValue::Write { .. } | RValue::Lazy { .. } => None,
                    _ => self.entry_stamped(prepared.stamp(&self.checked)).await?,
                };
                if let Flow::Returned = self.assign(&assign.name, &assign.value, scope, at, path).await? {
                    return Ok(Flow::Returned);
                }
                self.assigned(assign, scope);
                if let Some(bound) = entry.as_ref().and(scope.resolve(&assign.name)) {
                    Box::pin(self.enter(entry, &[bound])).await?;
                }
                Ok(Flow::FellThrough)
            }
            Statement::Write(statement) => {
                let write_path = format!("{path}/write");
                match Box::pin(self.write_handled(&statement.write, None, scope, &write_path)).await? {
                    WriteEnd::Wrote => Ok(Flow::FellThrough),
                    WriteEnd::Refused(refusal, handler) => Box::pin(self.refusal_handler(handler, &refusal, scope, at, &format!("{write_path}/refused/body"))).await,
                }
            }
            Statement::Match(statement) => {
                Box::pin(self.match_record(&statement.r#match, None, scope, crate::verbs::OnMiss::Absent)).await?;
                Ok(Flow::FellThrough)
            }
            Statement::Link(statement) => {
                Box::pin(self.link(&statement.link, None, scope)).await?;
                Ok(Flow::FellThrough)
            }
            Statement::Unlink(statement) => {
                Box::pin(self.unlink(statement, scope)).await?;
                Ok(Flow::FellThrough)
            }
            Statement::Delete(statement) => {
                Box::pin(self.delete(&statement.name, scope)).await?;
                Ok(Flow::FellThrough)
            }
            Statement::Refresh(statement) => {
                Box::pin(self.refresh(&statement.name, scope)).await?;
                Ok(Flow::FellThrough)
            }
            Statement::Await(statement) => {
                Box::pin(self.awaiting(&statement.r#await.source, None, scope, at, &format!("{path}/await/source"))).await?;
                Ok(Flow::FellThrough)
            }
            // Bare, the checker refuses it; still run, as the TypeScript runs it.
            Statement::Combinator(statement) => {
                Box::pin(self.combinator(&statement.combinator, None, scope, at, &format!("{path}/combinator"))).await?;
                Ok(Flow::FellThrough)
            }
            // `return <value>`: the same right-hand side, bound into a slot
            // the grammar cannot spell, and the body ends.
            Statement::Return(ret) => {
                // `(f) => f()`: the closure hands back
                // what the call returns — and, when it returns nothing,
                // nothing (`conciseCall`).
                if ret.concise
                    && let Some((call, call_path)) = self.concise_call(&ret.value, scope, prepared)
                {
                    return match self.call(&call, scope, at, &call_path).await? {
                        None => Ok(Flow::FellThrough),
                        Some(value) => {
                            scope.declare(RETURN_SLOT, value);
                            Ok(Flow::Returned)
                        }
                    };
                }
                self.assign(RETURN_SLOT, &ret.value, scope, at, path).await?;
                Ok(Flow::Returned)
            }
            Statement::Block(statement) => Box::pin(self.block(&statement.block, None, scope, at, path)).await,
            // `ERROR(message)`: the run fails with the author's words.
            Statement::Error(statement) => {
                let message = self.evaluate_slot(&statement.message, scope).await?.value;
                Err(Stop::Thrown(Failure::engine("MOVENG_ERROR", failure_message(&message))))
            }
            // A collection op run for its function's effects.
            Statement::Collection(statement) => {
                Box::pin(self.collection(&statement.collection, None, scope, at, crate::collection::OpOrigin::Written(format!("{path}/collection")))).await?;
                Ok(Flow::FellThrough)
            }
            Statement::Call(call) if let Some(reading) = self.call_reading(call, scope)? => {
                match reading {
                    crate::collection::Reading::Collection(op) => {
                        let origin = crate::collection::OpOrigin::Call { call: call.clone(), path: path.to_string() };
                        Box::pin(self.collection(&op, None, scope, at, origin)).await?;
                    }
                    crate::collection::Reading::Members(_) => {
                        return Err(Stop::Thrown(Failure::engine(
                            "MOVENG_RUNTIME",
                            format!("'{}(…)' reads a type's values and does nothing else — the checker should have caught this", call.callee),
                        )));
                    }
                }
                Ok(Flow::FellThrough)
            }
            // A plugin called for what it does: its value goes nowhere.
            Statement::Call(call) if self.calls_plugin(&call.callee, scope) => {
                Box::pin(self.plugin_call(&call.callee, &call.args, scope, at, path)).await?;
                Ok(Flow::FellThrough)
            }
            Statement::Call(call) => {
                self.call(call, scope, at, path).await?;
                Ok(Flow::FellThrough)
            }
            Statement::Fire(fire) => {
                Box::pin(self.fire(fire, scope, at, path)).await?;
                Ok(Flow::FellThrough)
            }
            Statement::If(statement) => {
                for (index, arm) in statement.arms.iter().enumerate() {
                    let condition = prepared.within(Within::ArmCondition(index));
                    let taken = self.condition(&ConditionAt { slot: &arm.condition, path: &condition }, scope).await?;
                    let reads = self.condition_reads(&arm.condition, scope);
                    self.trace_placed(TraceEntry::Gate { outcome: taken, reads }, arm.condition.span.start);
                    if taken {
                        return self.arm(&arm.body, scope, &at.branch(index), &prepared.within(Within::ArmBody(index))).await;
                    }
                }
                match &statement.else_arm {
                    Some(arm) => self.arm(&arm.body, scope, &at.branch(statement.arms.len()), &prepared.within(Within::ElseBody)).await,
                    None => Ok(Flow::FellThrough),
                }
            }
            // Hoisted when the body was entered (`body_from`).
            Statement::Shape(_) => Ok(Flow::FellThrough),
            _ => Err(Stop::Thrown(Failure::unreproduced(
                "this statement",
                "the Rust engine runs bindings, writes, matches, links, unlinks, deletes, blocks, `if`, `sleep` and `return`",
            ))),
        }
    }

    /// An assignment's name, once bound: declared at its place, and traced.
    pub(crate) fn assigned(&self, assign: &ast::AssignStatement, scope: &Rc<Scope>) {
        scope.mark_declared(&assign.name, Declared::at(scope.written_in(), assign.span.start));
        self.record_with(|recorder| TraceEntry::Assign { name: assign.name.clone(), value: recorder.admitted(scope.resolve(&assign.name).and_then(|bound| recorder.value(&bound))) });
    }

    /// A bound write whose refusal handler finished: its name holds absent,
    /// no trail, as a `match` that found nothing.
    pub(crate) fn bind_refused(name: &str, scope: &Scope) {
        scope.declare(name, Binding::Value(ValueBinding { value: Js::Null, trail: None, many: false }));
    }

    /// `declareAssign`: `name = <right-hand side>`, `return` binding into
    /// the slot the grammar cannot spell. `path` is the statement's.
    /// `Returned` only where a write's refusal handler returned. A large
    /// arm's work is boxed where it is taken, as `statement` boxes its own.
    pub(crate) async fn assign(&self, name: &str, value: &RValue, scope: &Rc<Scope>, at: &Address, path: &str) -> Result<Flow, Stop> {
        match value {
            RValue::Write { write } => {
                // The record enters just before the write: an arrival the
                // write causes is logged after the mark.
                let write_path = format!("{path}/value/write");
                let entry = self.entry_at(&write_path).await?;
                match Box::pin(self.write_handled(write, Some(name), scope, &write_path)).await? {
                    WriteEnd::Wrote => {
                        if let Some(bound) = entry.as_ref().and(scope.resolve(name)) {
                            Box::pin(self.enter(entry, &[bound])).await?;
                        }
                    }
                    // No record entered: the name holds absent once the
                    // handler finishes.
                    WriteEnd::Refused(refusal, handler) => {
                        if let Flow::Returned = Box::pin(self.refusal_handler(handler, &refusal, scope, at, &format!("{write_path}/refused/body"))).await? {
                            return Ok(Flow::Returned);
                        }
                        Run::bind_refused(name, scope);
                    }
                }
            }
            RValue::Match { r#match } => {
                Box::pin(self.match_record(r#match, Some(name), scope, crate::verbs::OnMiss::Absent)).await?;
            }
            RValue::Link { link } => Box::pin(self.link(link, Some(name), scope)).await?,
            RValue::Block { block } => {
                Box::pin(self.block(block, Some(name), scope, at, &format!("{path}/value"))).await?;
            }
            RValue::Node { node } => {
                let built = self.synthesise_node(node, scope, &format!("{path}/value/node")).await?;
                scope.declare(name, Binding::Node(built));
            }
            // The checker refuses it: no checked program reaches here.
            RValue::Extract { .. } => return Err(Stop::Thrown(legacy_extraction())),
            // A call like any other: re-running its statement takes the
            // value it already extracted instead of paying for it again.
            RValue::ExtractCall { extract_call } => {
                let event = self.begin_call_event().await?;
                let extracted = match &event.replayed {
                    Some(replayed) => replayed.value.clone(),
                    None => {
                        let value = Box::pin(self.extract_call(extract_call, scope)).await?;
                        self.finish_call(&event, Some(&value));
                        Some(value)
                    }
                };
                scope.declare(name, self.call_value("extract", extracted)?);
            }
            RValue::Collection { collection } => {
                Box::pin(self.collection(collection, Some(name), scope, at, crate::collection::OpOrigin::Written(format!("{path}/value/collection")))).await?;
            }
            RValue::Members { members } => self.members(members, Some(name), scope)?,
            RValue::Call { call } if let Some(reading) = self.call_reading(call, scope)? => match reading {
                crate::collection::Reading::Collection(op) => {
                    let origin = crate::collection::OpOrigin::Call { call: call.clone(), path: format!("{path}/value/call") };
                    Box::pin(self.collection(&op, Some(name), scope, at, origin)).await?;
                }
                crate::collection::Reading::Members(members) => self.members(&members, Some(name), scope)?,
            },
            // A plugin's name in a construction's spelling is its call
            // (`constructionAsCall`).
            RValue::Construct { construct } if self.calls_plugin(&construct.callee, scope) => {
                let args: Vec<ast::CallArg> = construct.args.iter().map(|a| ast::CallArg::Expr { name: Some(a.name.clone()), expr: a.value.clone() }).collect();
                let bound = Box::pin(self.plugin_call(&construct.callee, &args, scope, at, &format!("{path}/value/construct"))).await?;
                scope.declare(name, bound);
            }
            RValue::Call { call } if self.calls_plugin(&call.callee, scope) => {
                let bound = Box::pin(self.plugin_call(&call.callee, &call.args, scope, at, &format!("{path}/value/call"))).await?;
                scope.declare(name, bound);
            }
            // A function's name in a construction's spelling is a call too.
            RValue::Construct { construct } if self.calls_function(&construct.callee, scope) => {
                let call = ast::CallStatement {
                    callee: construct.callee.clone(),
                    args: construct.args.iter().map(|a| ast::CallArg::Expr { name: Some(a.name.clone()), expr: a.value.clone() }).collect(),
                    expression: None,
                    span: construct.span,
                };
                let value = self.call(&call, scope, at, &format!("{path}/value/construct")).await?;
                scope.declare(name, self.call_value(&call.callee, value)?);
            }
            RValue::Call { call } if self.calls_function(&call.callee, scope) => {
                let value = self.call(call, scope, at, &format!("{path}/value/call")).await?;
                scope.declare(name, self.call_value(&call.callee, value)?);
            }
            // An instance constructed in a body, as at file scope.
            RValue::Construct { construct } => {
                let instance = self.instance_binding(name, construct);
                scope.declare(name, Binding::Instance(Rc::new(instance)));
            }
            RValue::Lazy { .. } => return Err(lazy_retired()),
            RValue::Await { r#await } => Box::pin(self.awaiting(&r#await.source, Some(name), scope, at, &format!("{path}/value/await/source"))).await?,
            RValue::Combinator { combinator } => Box::pin(self.combinator(combinator, Some(name), scope, at, &format!("{path}/value/combinator"))).await?,
            RValue::Closure { closure } => {
                let bound = self.closure_binding(closure, Some(name), scope, &format!("{path}/value/closure"));
                scope.declare(name, bound);
            }
            RValue::Callback { .. } => {
                return Err(Stop::Thrown(Failure::engine("MOVENG_RUNTIME", "'callback(…)' is retired — the checker should have caught this".into())));
            }
            _ => {
                let slot = self.value_slot(value, scope)?;
                let bound = self.bind_slot_binding(slot, scope).await?;
                scope.declare(name, bound);
            }
        }
        Ok(Flow::FellThrough)
    }

    /// `conciseCall`: a concise body's call, when its callee is a function
    /// (a movement, a plugin or a closure), with its AST path; `None` for a
    /// construction or a built-in, which the ordinary `return` evaluates.
    fn concise_call<'v>(&self, value: &'v RValue, scope: &Scope, prepared: &PreparedStatement) -> Option<(std::borrow::Cow<'v, ast::CallStatement>, Rc<str>)> {
        let (call, call_path) = match value {
            RValue::Call { call } => (std::borrow::Cow::Borrowed(call), prepared.within(Within::ValueCall)),
            RValue::Construct { construct } => (
                std::borrow::Cow::Owned(ast::CallStatement {
                    callee: construct.callee.clone(),
                    args: construct.args.iter().map(|a| ast::CallArg::Expr { name: Some(a.name.clone()), expr: a.value.clone() }).collect(),
                    expression: None,
                    span: construct.span,
                }),
                prepared.within(Within::ValueConstruct),
            ),
            _ => return None,
        };
        let callable = matches!(scope.resolve(&call.callee), Some(Binding::Movement(_) | Binding::Plugin(_) | Binding::Closure(_)));
        callable.then_some((call, call_path))
    }

    /// `readCallIn`'s reading of a call of a collection op or `MEMBERS` (a
    /// built-in, when the program binds no such name).
    fn call_reading(&self, call: &ast::CallStatement, scope: &Scope) -> Result<Option<crate::collection::Reading>, Stop> {
        let binds = scope.resolve(&call.callee).is_some();
        crate::collection::reading(call, binds)
            .map_err(|refusal| Stop::Thrown(Failure::engine("MOVENG_RUNTIME", format!("{refusal} — the checker should have caught this"))))
    }

    /// An `if` arm, in a scope of its own; a `return` in it returns from the
    /// body the `if` is in, its value landing in that body's scope too.
    async fn arm(&self, body: &[Statement], scope: &Rc<Scope>, at: &Address, path: &str) -> Result<Flow, Stop> {
        self.arm_in(body, scope, scope.child(), at, path).await
    }

    /// A write's refusal handler, run as an `if` arm is (its one branch,
    /// `b0`, of the write's statement at `at`), its name bound to what the
    /// system said.
    async fn refusal_handler(&self, handler: &ast::RefusalHandler, refusal: &crate::write::Refusal, scope: &Rc<Scope>, at: &Address, path: &str) -> Result<Flow, Stop> {
        let inner = scope.child();
        let why = Binding::Value(ValueBinding { value: refusal.why(), trail: Some(Trail::default()), many: false });
        inner.declare_at(handler.name.clone(), why, Some(Declared::at(inner.written_in(), handler.name_span.start)));
        self.arm_in(&handler.body, scope, inner, &at.branch(0), path).await
    }

    /// `body` run in `inner`, a scope inside `scope`: a `return` in it is
    /// `scope`'s.
    async fn arm_in(&self, body: &[Statement], scope: &Rc<Scope>, inner: Rc<Scope>, at: &Address, path: &str) -> Result<Flow, Stop> {
        let flow = self.body(body, &inner, at, path, 0).await?;
        if let Flow::Returned = flow
            && let Some(value) = inner.resolve_own(RETURN_SLOT)
        {
            scope.declare(RETURN_SLOT, value);
        }
        Ok(flow)
    }

    /// The expression a right-hand side reads as: itself, or a bound call
    /// to a built-in (`n = UPPER(x)`), which is the
    /// expression it is (`resolvedRValue`). The shim admits no other call.
    fn value_slot<'v>(&self, value: &'v RValue, scope: &Scope) -> Result<&'v ExprSlot, Stop> {
        match value {
            RValue::Expr { expr } => Ok(expr),
            RValue::Call { call } if scope.resolve(&call.callee).is_none() => call
                .expression
                .as_ref()
                .ok_or_else(|| Stop::Thrown(Failure::unreproduced(&format!("the call '{}'", call.callee), "a built-in's call reads as its expression"))),
            _ => Err(Stop::Thrown(Failure::unreproduced("this right-hand side", "the Rust engine runs `name = <expression>`"))),
        }
    }

    /// `bindSlotValue`: a bare name of a record (the event, a handle, a
    /// landing, a node, an extraction's) is a second name for it
    /// (`aliasedNodeBinding`); `FIRST`/`LAST`/`ONLY` of a bare walk is the
    /// record it picks (`selectedPositionBinding`); anything else, the value
    /// it evaluates to.
    pub(crate) async fn bind_slot_binding(&self, slot: &ExprSlot, scope: &Rc<Scope>) -> Result<Binding, Stop> {
        // The pages a walk here reads belong to no block.
        self.bind_slot_binding_counting(slot, scope, &std::cell::Cell::new(0)).await
    }

    /// `bind_slot_binding`, adding to `pages` each page a `FIRST`/`LAST`/`ONLY`
    /// walk in it reads: a block's head counts those of its root expression.
    pub(crate) async fn bind_slot_binding_counting(&self, slot: &ExprSlot, scope: &Rc<Scope>, pages: &std::cell::Cell<usize>) -> Result<Binding, Stop> {
        let prepared = self.prepared.slot(slot);
        // Staged first, as `bindSlotValue` stages before `evaluateSlot`.
        if let Some((staged, scratch)) = self.staged(slot, &prepared, scope).await? {
            return Box::pin(self.bind_slot_binding_counting(&staged, &scratch, pages)).await;
        }
        let expr = prepared.lowered().map_err(Stop::Thrown)?;
        if let Expression::Property { property_type_id: name, field_only: false } | Expression::AliasRef { name } = &*expr
            && let Some(binding) = scope.resolve(name)
            && self.aliases(&binding)
        {
            return Ok(binding);
        }
        if let Some(selected) = self.selected_record(&expr, slot, scope, pages).await.map_err(Stop::Thrown)? {
            return Ok(selected);
        }
        let bound = self.bind_evaluated(&expr, &prepared, scope).await?;
        Ok(crate::record::bind_value(bound.value, bound.trail, bound.many))
    }

    /// `aliasedNodeBinding`'s kinds: a bare name of one is a second name for
    /// the binding itself (a shape's); of any other, the
    /// value it reads as.
    fn aliases(&self, binding: &Binding) -> bool {
        match binding {
            Binding::Event
            | Binding::Handle(_)
            | Binding::Extracted { .. }
            | Binding::Landed(_)
            | Binding::Node(_)
            | Binding::Positions(_)
            | Binding::Tuple(_)
            | Binding::Closure(_)
            | Binding::ShapePosition(_)
            | Binding::Resource(_)
            | Binding::Shape(_) => true,
            Binding::Value(_) | Binding::Instance(_) | Binding::Movement(_) | Binding::Plugin(_) | Binding::Opaque { .. } => false,
        }
    }

    /// `bindSlotValue` for what this engine binds: the value the slot
    /// evaluates to, with its trail.
    async fn bind_slot(&self, slot: &ExprSlot, scope: &Rc<Scope>) -> Result<ValueBinding, Stop> {
        // A file-level value holding a call never gets here: the checker
        // refuses it (MOV_FILE_VALUE_RUNS), so nothing stages a nested call.
        let prepared = self.prepared.slot(slot);
        let expr = prepared.lowered().map_err(Stop::Thrown)?;
        self.bind_evaluated(&expr, &prepared, scope).await
    }

    async fn bind_evaluated(&self, expr: &Expression, prepared: &PreparedSlot, scope: &Rc<Scope>) -> Result<ValueBinding, Stop> {
        let evaluated = self.evaluate(expr, scope, prepared).await?;
        // `binding.provenance ?? NO_PROVENANCE`: a bound value always has a trail.
        let trail = match evaluated.prov {
            Prov::Binding(name) => Some(scope.value_of(&name).and_then(|b| b.trail).unwrap_or_default()),
            Prov::Built(trail) => Some(trail),
        };
        Ok(ValueBinding { value: evaluated.value, trail, many: binds_many_values(expr, scope) })
    }

    /// `selectedPositionBinding`: `FIRST`/`LAST`/`ONLY` of a bare walk of one
    /// hop, walked as a block head walks it; the record picked, or a null
    /// value when there is none.
    async fn selected_record(&self, expr: &Expression, slot: &ExprSlot, scope: &Rc<Scope>, pages: &std::cell::Cell<usize>) -> Result<Option<Binding>, Failure> {
        let Expression::Aggregate { fn_: pick @ (AggregationFunction::First | AggregationFunction::Last | AggregationFunction::Only), expression, .. } = expr else {
            return Ok(None);
        };
        if !crate::eval::is_records_walk(expression) {
            return Ok(None);
        }
        let Expression::Traverse { alias_root: Some(root), steps, .. } = expression.as_ref() else { return Ok(None) };
        // `-[:@old]->` is no system's edge: the evaluator answers it from the
        // handle, and the record it selects binds as itself.
        if matches!(scope.resolve(root), Some(Binding::Handle(_))) && crate::reading::starts_with_old_edge(steps) {
            return Ok(None);
        }
        // A root `graphReadFor` resolves no graph for (a node the run built,
        // a value): the fold of the walk, evaluated.
        let graph = match scope.resolve(root) {
            Some(Binding::Event | Binding::Landed(_) | Binding::Instance(_)) => true,
            // A handle that bound no record has no graph to read.
            Some(Binding::Handle(handle)) => !matches!(handle.record().get("externalId"), Js::Undefined),
            _ => false,
        };
        if !graph {
            return Ok(None);
        }
        // Boxed: every slot bound passes through here, and few walk.
        let landings = Box::pin(self.selection_landings(root, steps, scope, slot, pages)).await?;
        if *pick == AggregationFunction::Only && landings.len() > 1 {
            return Err(Failure::engine(
                "MOVENG_RUNTIME",
                format!("ONLY({}) says there is exactly one, and there are {}. Narrow it until there is.", js::trim(&slot.raw), landings.len()),
            ));
        }
        let picked = if *pick == AggregationFunction::Last { landings.last() } else { landings.first() };
        Ok(Some(match picked {
            // What a selection binds carries the record and its graph, not
            // the walked edge's properties.
            Some(landed) => Binding::Landed(Rc::new(landed.same_record())),
            None => Binding::Value(ValueBinding { value: Js::Null, trail: Some(Trail::default()), many: false }),
        }))
    }

    /// `evaluateCondition`: the condition's conjuncts, each an expression's
    /// truthiness.
    pub(crate) async fn condition(&self, at: &ConditionAt<'_>, scope: &Rc<Scope>) -> Result<bool, Stop> {
        let prepared = self.prepared.slot(at.slot);
        // Staged first, as `evaluateCondition` stages it.
        if let Some(held) = self.staged_condition(at, &prepared, scope).await? {
            return Ok(held);
        }
        let condition = prepared.condition().map_err(Stop::Thrown)?;
        self.parsed_condition(&condition, scope, at, &prepared).await
    }

    fn parsed_condition<'s>(
        &'s self,
        condition: &'s MovementCondition,
        scope: &'s Rc<Scope>,
        at: &'s ConditionAt<'s>,
        prepared: &'s PreparedSlot,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<bool, Stop>> + 's>> {
        Box::pin(async move {
            match condition {
                MovementCondition::And { conjuncts } => {
                    for conjunct in conjuncts {
                        if !self.parsed_condition(conjunct, scope, at, prepared).await? {
                            return Ok(false);
                        }
                    }
                    Ok(true)
                }
                MovementCondition::Expr { expr } => Ok(self.evaluate(expr, scope, prepared).await?.value.truthy()),
                MovementCondition::IsTest { subject_raw, type_ } => {
                    let test = crate::is_test::TypeTest { subject_raw, type_, condition: at.path, span: &prepared.span };
                    self.is_test(&test, scope).await.map_err(Stop::Thrown)
                }
            }
        })
    }

    /// One expression, evaluated as one walk: each read it makes of the host
    /// is awaited where it is made, and the walk resumes there.
    pub(crate) async fn evaluate(&self, expr: &Expression, scope: &Rc<Scope>, prepared: &PreparedSlot) -> Result<Evaluated, Stop> {
        // Each literal the evaluation reads is an origin in the program text:
        // the slot's span.
        self.evaluate_in(expr, scope, Some(prepared.span.clone()), None).await
    }

    /// One walk, its literals' origins at `span`; scoped at `landed` (a
    /// hop's WHERE or ORDER BY key) when given.
    pub(crate) async fn evaluate_in(
        &self,
        expr: &Expression,
        scope: &Rc<Scope>,
        span: Option<Js>,
        landed: Option<Rc<crate::bindings::Landed>>,
    ) -> Result<Evaluated, Stop> {
        self.evaluate_scoped(expr, scope, span, landed.map(Scoped::Landed)).await
    }

    /// One walk, scoped at `subject` when given: a landed record, or an
    /// extracted entity (an `EXISTS` WHERE over an extraction's).
    pub(crate) async fn evaluate_scoped(&self, expr: &Expression, scope: &Rc<Scope>, span: Option<Js>, subject: Option<Scoped>) -> Result<Evaluated, Stop> {
        self.evaluate_with(expr, scope, span, subject, None).await
    }

    /// `evaluateMovementExpression` with `currentResource`: a `_resources`
    /// WHERE over one resource (`filterResources`).
    pub(crate) async fn evaluate_over_resource(&self, expr: &Expression, scope: &Rc<Scope>, span: Option<Js>, resource: &Js) -> Result<Evaluated, Stop> {
        let around = Surroundings { services: env_services::current(), now: Some(self.now_ms), limits: self.input.limits };
        let reader = Reading { run: self, scope, span, subject: None, field: None, resource: Some(resource) };
        Evaluator::in_run(scope.as_ref(), around, &reader).eval(expr).await.map_err(|error| {
            Stop::Thrown(Failure::of_eval(error, "the Rust engine does not reproduce it; run this movement on the TypeScript engine"))
        })
    }

    /// `evaluate_scoped`, as a write field's value when `field` names the
    /// functions that field advertises (`bindMovementFieldFunctions`).
    pub(crate) async fn evaluate_with(
        &self,
        expr: &Expression,
        scope: &Rc<Scope>,
        span: Option<Js>,
        subject: Option<Scoped>,
        field: Option<&crate::write::FieldFunctions>,
    ) -> Result<Evaluated, Stop> {
        let around = Surroundings { services: env_services::current(), now: Some(self.now_ms), limits: self.input.limits };
        let scoped = subject.is_some();
        let reader = Reading { run: self, scope, span: span.clone(), subject, field, resource: None };
        let evaluator = if scoped {
            Evaluator::scoped_in_run(scope.as_ref(), around, &reader)
        } else {
            Evaluator::in_run(scope.as_ref(), around, &reader)
        };
        evaluator.eval(expr).await.map_err(|error| {
            Stop::Thrown(Failure::of_eval(error, "the Rust engine does not reproduce it; run this movement on the TypeScript engine"))
        })
    }

    /// What an evaluation asked, answered by the host.
    async fn answer(&self, ask: Ask, scope: &Rc<Scope>, subject: Option<&Scoped>, span: Option<&Js>) -> Result<Result<Evaluated, EvalError>, Failure> {
        match ask {
            Ask::EventField { field } => self.event_field(&field).await.map(Ok),
            Ask::Bare { name, member } => match scope.resolve(&name) {
                Some(binding) => self.bare(&name, binding, member).map(Ok),
                None => Err(Failure::engine("MOVENG_RUNTIME", format!("'{name}' is not in scope — the checker should have caught this"))),
            },
            Ask::ScopedField { field, edge, field_only } => match subject.expect("a scoped read is asked only of a scoped evaluation") {
                Scoped::Landed(landed) => self.scoped_field(landed, &field, crate::traverse::ScopedRead { edge, field_only }, scope).await.map(Ok),
                // Only a walked hop's record carries inline edge properties.
                // Over an in-memory edge (an extracted child, a node literal's
                // landing) an alias read is that record's own field, and a
                // bare name is the variable it names, as everywhere else.
                Scoped::Emission(_) | Scoped::Binding(_) if edge && !field_only => match scope.resolve(&field) {
                    Some(Binding::Value(value)) => {
                        Ok(Ok(Evaluated { value: value.value, prov: Prov::Built(value.trail.unwrap_or_default()) }))
                    }
                    _ => Ok(Err(EvalError::engine(
                        "MOVENG_UNSUPPORTED",
                        "edge-property reads outside a traversal WHERE is not supported by the movement engine yet (edge properties exist only on a walked hop)".into(),
                    ))),
                },
                Scoped::Emission(emission) => Ok(crate::write::emission_field(emission, &field)),
                Scoped::Binding(binding) => self.read_binding_field(binding, &field, "the scoped position").map(Ok),
            },
            Ask::Traverse { expr } => {
                let span = span.cloned().unwrap_or(Js::Undefined);
                let Expression::Traverse { alias_root: Some(root), .. } = &expr else { unreachable!("the evaluator asks for rooted traversals only") };
                let binding = scope
                    .resolve(root)
                    .ok_or_else(|| Failure::engine("MOVENG_RUNTIME", format!("'{root}' is not in scope — the checker should have caught this")))?;
                self.read_from(&expr, root, binding, scope, &span).await.map(Ok)
            }
            Ask::From { name, held, expr } => {
                let span = span.cloned().unwrap_or(Js::Undefined);
                self.read_from(&expr, &name, held, scope, &span).await.map(Ok)
            }
            Ask::ScopedAt { expr, subject } => self.scoped_at_record(&expr, &subject, scope, span.cloned()).await.map(Ok),
            // `case 'exists'` scoped: the landed record as a source position
            // with no read of its own (so walked through the run's source,
            // `cursor.read ?? ctx.source`), the extracted entity, or the
            // record a run-built node's edge holds (a node, a handle), walked
            // as a rooted EXISTS walks it.
            Ask::ScopedExists { expr } => {
                let Expression::Exists { steps, where_ } = &expr else { unreachable!("the evaluator asks for EXISTS only") };
                let subject = match subject.expect("a scoped read is asked only of a scoped evaluation") {
                    // A run started from arguments has no source: the walk
                    // goes through the graph the record was landed in.
                    Scoped::Landed(landed) => {
                        let read = self.source.borrow().as_ref().map_or_else(|| landed.read.clone(), |source| source.read.clone());
                        let mut record = landed.same_record();
                        record.read = read;
                        Binding::Landed(Rc::new(record))
                    }
                    Scoped::Emission(emission) => Binding::Extracted { emission: emission.clone(), root: false, id: crate::bindings::Identity::new() },
                    Scoped::Binding(binding) => binding.clone(),
                };
                let span = span.cloned().unwrap_or(Js::Undefined);
                let found = self.exists(steps, where_.as_deref(), vec![subject], scope, &span).await?;
                Ok(Ok(Evaluated { value: Js::Bool(found), prov: Prov::Built(Trail::default()) }))
            }
            Ask::Within { left, right } => {
                let now = self.clock_now().await?;
                let value = Js::Bool(crate::filter::within(&left, &right, now));
                Ok(Ok(Evaluated { value, prov: Prov::Built(Trail::default()) }))
            }
            Ask::RenderFile { content, kind } => {
                let request = host::files::render(self.segment(), &content, &kind);
                let answer = self.ask(request).await?.unwrap_or(Json::Null);
                let value = self.wire.decode(&answer).map_err(|e| Failure::engine("MOVENG_RUNTIME", e))?;
                Ok(Ok(Evaluated { value, prov: Prov::Built(Trail::default()) }))
            }
            Ask::ReadFile { file } => self.read_file(&file).await.map(Ok),
            // Asked only of a write field's evaluation, which answers it.
            Ask::FieldFunction { id, .. } => Err(Failure::engine("MOVENG_RUNTIME", format!("{id}() was asked of no write field"))),
            Ask::PluginCall { written, args } => {
                let written = crate::call::called_name(scope, &written);
                // At a walk's record the call is kept on the walk's
                // statement (`judging_arrival` says why a wait's is not).
                let value = match subject.is_some() && self.judging_arrival.get() == 0 {
                    true => self.plugin_in_expression(&written, args, scope).await?,
                    false => self.expression_call(&written, args, scope).await?,
                };
                Ok(Ok(Evaluated { value, prov: Prov::Built(Trail::default()) }))
            }
            Ask::Call { written, args } => {
                let written = crate::call::called_name(scope, &written);
                let value = self.function_in_expression(&written, &args, scope, crate::call::Scoping { subject, span }).await?;
                Ok(Ok(Evaluated { value, prov: Prov::Built(Trail::default()) }))
            }
        }
    }

    /// `READ(file)`'s host half: the text (its `file` origin minted, the
    /// trace's entry written), or undefined for a file with none.
    async fn read_file(&self, file: &Js) -> Result<Evaluated, Failure> {
        let answer = self.resolve_file_text(file).await?;
        let mut named = crate::trace::Members::default();
        for key in ["name", "contentType"] {
            let value = event_get(file, key);
            if !matches!(value, Js::Undefined) {
                named.set(key, value);
            }
        }
        if let Js::String(why) = event_get(&answer, "unreadable") {
            let mut entry = named;
            entry.set("unreadable", Js::String(why));
            let detail = event_get(&answer, "detail");
            if !matches!(detail, Js::Undefined) {
                entry.set("detail", detail);
            }
            self.trace(TraceEntry::Read(entry));
            return Ok(Evaluated { value: Js::Undefined, prov: Prov::Built(Trail::default()) });
        }
        let text = event_get(&answer, "text");
        let mut entry = named.clone();
        entry.set("chars", Js::Number(js::len_chars(&text.to_js_string()) as f64));
        self.trace(TraceEntry::Read(entry));
        let mut origin = vec![("kind", Js::str("file"))];
        let raw_text_id = event_get(&answer, "rawTextId");
        if !matches!(raw_text_id, Js::Undefined) {
            origin.push(("rawTextId", raw_text_id));
        }
        if let Some(handle) = crate::extract::file_handle(file) {
            origin.push(("handle", Js::str(handle)));
        }
        for key in ["name", "contentType"] {
            let value = event_get(file, key);
            if !matches!(value, Js::Undefined) {
                origin.push((key, value));
            }
        }
        let id = self.mint_origin(env::object_of(origin));
        Ok(Evaluated { value: text, prov: Prov::Built(Trail { origins: vec![id], direct: Some(id) }) })
    }

    /// `readSourcePositionField` on the event: the source adapter's
    /// `getFieldValue` through the surface-read wrapper, a `field_miss`
    /// traced for a field a raw payload does not carry, and the read's
    /// `source_field` origin.
    async fn event_field(&self, field: &str) -> Result<Evaluated, Failure> {
        let source = self.source.borrow().clone().expect("the event is seeded before the body runs");
        let seed = &source.position;
        // A file is what the catalog declares one (the read wrapper's
        // `filesAtType`, which the host applies): any other field's answer is
        // data, whatever its keys.
        let declared = crate::file::declared_field_type(source.read.graph.schema.as_ref(), crate::traverse::record_type(&source.surface).as_deref(), field)?;
        let value = self.field_value_at(&source.instance, &source.surface, field, declared).await?;
        if value.is_nullish() && !seed.is_stable() {
            self.trace_miss_in(&source.instance_name, &seed.data, field);
        }
        let value = crate::traverse::as_declared(source.read.graph.schema.as_ref(), declared, value);
        // In the TypeScript's key order (`readSourcePositionField`).
        let mut entries = vec![
            ("kind", Js::str("source_field")),
            ("instance", Js::str(source.instance_name.clone())),
            ("adapterType", Js::str(source.adapter_type.clone())),
        ];
        if seed.is_stable() {
            if let Some(record_type) = &seed.record_type {
                entries.push(("recordType", Js::str(record_type.clone())));
            }
            entries.push(("externalId", seed.record_id.clone().map_or(Js::Null, Js::str)));
        }
        entries.push(("field", Js::str(field)));
        let origin = env::object_of(entries);
        let id = self.mint_origin(origin);
        Ok(Evaluated { value, prov: Prov::Built(Trail { origins: vec![id], direct: Some(id) }) })
    }

    /// One more origin in the run's table; its id.
    pub(crate) fn mint_origin(&self, origin: Js) -> u32 {
        self.push_origin(Origin::Made(origin))
    }

    fn push_origin(&self, origin: Origin) -> u32 {
        let mut origins = self.origins.borrow_mut();
        origins.push(origin);
        origins.len() as u32 - 1
    }

    /// The id of an origin the run holds as this very object, minted the
    /// first time: one origin reached twice is one origin, as the
    /// TypeScript's are.
    pub(crate) fn intern_origin(&self, origin: Js) -> u32 {
        // A literal's origin nothing has read yet has no object anyone holds.
        let known = self.origins.borrow().iter().position(|o| match (o.built(), &origin) {
            (Some(Js::Object(a)), Js::Object(b)) => Rc::ptr_eq(a, b),
            _ => false,
        });
        match known {
            Some(id) => id as u32,
            None => self.mint_origin(origin),
        }
    }

    /// The origin `id` names, as the TypeScript's object.
    pub(crate) fn origin(&self, id: u32) -> Js {
        self.origins.borrow_mut().get_mut(id as usize).map_or(Js::Null, |origin| origin.object(&self.recorder))
    }

    /// An origin as the firing record carries it (`ProvenanceSummariser`):
    /// an extraction's site interned into the result's `extractionSites`.
    pub(crate) fn summarised_origin(&self, id: u32) -> Js {
        self.summarised(&self.origin(id))
    }

    /// `summariseOrigin`: an extraction's site by its id, its details (and
    /// its data sources, summarised) kept once in `extractionSites`, the
    /// first site of an id the one kept.
    pub(crate) fn summarised(&self, origin: &Js) -> Js {
        let get = |key: &str| crate::unique::get(origin, key);
        if !matches!(get("kind"), Js::String(kind) if kind == "extraction") {
            return summarise(origin);
        }
        let site = get("site");
        let site_id = crate::unique::get(&site, "siteId").to_js_string();
        let known = self.extraction_sites.borrow().iter().any(|(id, _)| *id == site_id);
        if !known {
            // The slot is reserved before the data sources are summarised.
            self.extraction_sites.borrow_mut().push((site_id.clone(), Js::Null));
            let sources: Vec<Js> = match crate::unique::get(&site, "dataSources") {
                Js::Array(list) => list.items().iter().map(|o| self.summarised(o)).collect(),
                _ => Vec::new(),
            };
            let summary = env::object_of(vec![
                ("node", crate::unique::get(&site, "node")),
                ("description", crate::unique::get(&site, "description")),
                ("stage", crate::unique::get(&site, "stage")),
                ("dataSources", Js::array(sources)),
            ]);
            if let Some(slot) = self.extraction_sites.borrow_mut().iter_mut().find(|(id, _)| *id == site_id) {
                slot.1 = summary;
            }
        }
        let mut entries = vec![("kind", Js::str("extraction")), ("site", Js::str(site_id))];
        for key in ["field", "description", "quote", "item"] {
            if !matches!(get(key), Js::Undefined) {
                entries.push((key, get(key)));
            }
        }
        env::object_of(entries)
    }

    /// `interpretSleep`: a rehearsal fast-forwards; a real run parks the flow
    /// on a timer, its scope chain serialized, and stops here.
    pub(crate) async fn sleep(&self, duration: &ast::DurationLiteral, at: &Address, scope: &Rc<Scope>, presence: Option<&str>) -> Result<(), Stop> {
        if self.input.dry_run {
            return Ok(());
        }
        let address = at.encode();
        if !self.serves("park.sink.commitTimerPark") {
            return Err(Stop::Thrown(Failure::engine(
                "MOVENG_RUNTIME",
                format!("sleep reached at '{address}' with no park sink — the run cannot suspend on a timer without the durable trigger-run substrate"),
            )));
        }
        let state = crate::park::parked_state(self, &address, presence, scope).await.map_err(Stop::Thrown)?;
        // When to wake: the host's clock plus the sleep, its clock asked
        // before the duration is read, as the TypeScript engine asks it.
        let now = self.clock_now().await.map_err(Stop::Thrown)?;
        let ms = crate::park::duration_ms(&duration.raw).ok_or_else(|| {
            Stop::Thrown(Failure::Engine {
                class: ErrorClass::Error,
                message: format!("invalid duration literal '{}' — use unit-suffixed literals like 4h, 2d, 90m, 1h30m", duration.raw),
            })
        })?;
        let wake_at = js_date::to_iso_string(now + ms);
        let request = host::park::commit_timer_park(self.segment(), &address, self.encode(&state).map_err(Stop::Thrown)?, &wake_at);
        self.ask(request).await.map_err(Stop::Thrown)?;
        self.trace_park();
        Err(Stop::Parked(address))
    }

    /// A `field_miss` for `field` read null off a raw payload `data` that
    /// does not carry it, once per instance and field.
    pub(crate) fn trace_miss_in(&self, instance_name: &str, data: &Js, field: &str) {
        let keys: Vec<String> = match data {
            Js::Object(object) => object.entries().iter().map(|(k, _)| k.clone()).collect(),
            Js::Array(list) => (0..list.items().len()).map(|i| i.to_string()).collect(),
            _ => return,
        };
        // `field in data`: its own keys (a list's indices and `length`).
        let carried = keys.iter().any(|k| k == field) || (matches!(data, Js::Array(_)) && field == "length");
        let seen = self.misses.borrow().iter().any(|(b, f)| b == instance_name && f == field);
        if carried || seen {
            return;
        }
        self.misses.borrow_mut().push((instance_name.to_string(), field.to_string()));
        let available = keys.into_iter().take(30).collect();
        self.trace(TraceEntry::FieldMiss { binding: instance_name.to_string(), field: field.to_string(), available: Some(available) });
    }

    // ── Host calls ──

    /// An entry on the run's trace, handed to the host when its statement
    /// ends: placed at the running statement where the recording option
    /// asks, stripped of its data below the values level.
    pub(crate) fn trace(&self, entry: TraceEntry) {
        self.trace.push(self.traced(entry, None));
    }

    /// An entry placed at `at`, in the running statement's file, rather than
    /// at the statement's start (a gate at its condition).
    pub(crate) fn trace_placed(&self, entry: TraceEntry, at: movement_parser::ast::Loc) {
        self.trace.push(self.traced(entry, Some(at)));
    }

    /// The statement parks the run. A host that asked to record places is
    /// told the run waited; any other reads the `gate` the trace has always
    /// carried at a park, which no condition produced.
    pub(crate) fn trace_park(&self) {
        if self.recorder.adds_kinds() {
            self.record(TraceEntry::Parked);
        } else {
            self.trace(TraceEntry::Gate { outcome: false, reads: None });
        }
    }

    /// An entry of a kind recording adds: traced only at `places` and
    /// `values`, and only within the iterations a fan-out records.
    pub(crate) fn record(&self, entry: TraceEntry) {
        self.record_with(|_| entry);
    }

    /// `record` of an entry built only where it is traced: its values are
    /// read (and, at `values`, spent) for no entry that is dropped.
    pub(crate) fn record_with(&self, build: impl FnOnce(&Recorder) -> TraceEntry) {
        if !self.placed_here() {
            return;
        }
        let entry = build(&self.recorder);
        self.trace.push(self.traced(entry, None));
    }

    /// An entry of a scope opened below the running statement (a block's
    /// iteration, at `address`), at `values` only: addressed there, at the
    /// statement's place, and dropped where that scope is past the
    /// iterations a fan-out records. Below `values` it adds nothing, so a
    /// `places` host reads the trace it always read.
    pub(crate) fn record_within(&self, address: &Address, build: impl FnOnce(&Recorder) -> TraceEntry) {
        if !self.recorder.adds_values() {
            return;
        }
        self.record_at(address, build);
    }

    /// `record_within` from `places` on: an entry that carries no value.
    pub(crate) fn record_at(&self, address: &Address, build: impl FnOnce(&Recorder) -> TraceEntry) {
        if !self.recorder.places(address) {
            return;
        }
        let entry = build(&self.recorder);
        let place = self.call_sites.borrow().last().and_then(|site| site.written.place.clone());
        self.trace.push(Traced { entry, address: Some(Rc::from(address.encode())), place });
    }

    /// The function the listen fired, entered as a call is: no statement
    /// calls it, so this is the one entry that names what it was handed. Its
    /// frame is the run's own body. At `values` only: below it the entry
    /// would carry nothing a `places` host lacks.
    fn trace_fired(&self, movement: &MovementDeclaration, scope: &Rc<Scope>) {
        if !self.recorder.adds_values() {
            return;
        }
        let args: Vec<(String, Binding)> = movement.params.iter().filter_map(|param| Some((param.name.clone(), scope.resolve_own(&param.name)?))).collect();
        self.record_with(|recorder| TraceEntry::Call { callee: movement.name.clone(), frame: Address::default().encode(), args: recorder.args(&args) });
    }

    /// A `failure` entry where a thrown failure first leaves a statement
    /// (`at`, still running): the statements it leaves on its way out, each
    /// a prefix of `at`, trace it no more.
    pub(crate) fn trace_failure(&self, at: &Address, failure: &Failure) {
        if !self.recorder.adds_kinds() {
            return;
        }
        let address = at.encode();
        let already = self.placed_failure.borrow().as_ref().is_some_and(|placed| *placed == address || placed.starts_with(&format!("{address}.")));
        if already {
            return;
        }
        *self.placed_failure.borrow_mut() = Some(address);
        let (code, message) = failure_parts(failure);
        self.record_with(|recorder| TraceEntry::Failure { code, message: recorder.admitted(recorder.plain(&Js::str(message))) });
    }

    /// Whether the running statement is placed on the trace: at `places`
    /// and `values`, within the iterations a fan-out records.
    pub(crate) fn placed_here(&self) -> bool {
        match self.call_sites.borrow().last() {
            Some(site) => self.recorder.places(&site.address),
            None => self.recorder.adds_kinds(),
        }
    }

    /// Whether the running statement is inside the iterations a fan-out
    /// records, at any recording option: an entry traced where no option
    /// asks for it keeps to the cap the same as one that does.
    pub(crate) fn within_recorded_iterations(&self) -> bool {
        match self.call_sites.borrow().last() {
            Some(site) => self.recorder.within_iteration_cap(&site.address),
            None => true,
        }
    }

    /// The recorder, where the running statement's entries carry values.
    pub(crate) fn values_here(&self) -> Option<&Recorder> {
        (self.recorder.adds_values() && self.placed_here()).then_some(&self.recorder)
    }

    /// What a condition read, where its gate records values: each name its
    /// text reads that holds data, in the order first read, with its value.
    pub(crate) fn condition_reads(&self, slot: &ExprSlot, scope: &Rc<Scope>) -> Option<Vec<(Rc<str>, crate::recording::RecordedValue)>> {
        let recorder = self.values_here()?;
        let names = self.prepared.slot(slot).names_read()?;
        let mut reads: Vec<(Rc<str>, crate::recording::RecordedValue)> = Vec::new();
        for name in names.iter() {
            if reads.iter().any(|(read, _)| read == name) {
                continue;
            }
            let Some(bound) = scope.resolve(name) else { continue };
            if matches!(bound, Binding::Movement(_) | Binding::Closure(_) | Binding::Plugin(_) | Binding::Instance(_) | Binding::Opaque { .. } | Binding::Shape(_)) {
                continue;
            }
            if let Some(value) = recorder.value(&bound) {
                reads.push((name.clone(), value));
            }
        }
        recorder.admit(&reads.iter().map(|(_, value)| value).collect::<Vec<_>>()).then_some(reads)
    }

    /// `entry` as the running statement traces it: its address and place
    /// where the recording option asks for them, its data stripped below the
    /// values level.
    pub(crate) fn traced(&self, entry: TraceEntry, at: Option<movement_parser::ast::Loc>) -> Traced {
        let entry = if self.recorder.strips() { entry.without_data() } else { entry };
        let sites = self.call_sites.borrow();
        let Some(site) = sites.last().filter(|site| self.recorder.places(&site.address)) else {
            return Traced { entry, address: None, place: None };
        };
        // The site's file is the one its scope is written in.
        let place = match at {
            Some(at) => site.written.file.as_ref().map(|file| crate::recording::Place { file: Rc::clone(file), line: at.line, col: at.col }),
            None => site.written.place.clone(),
        };
        Traced { entry, address: Some(site.address_text()), place }
    }

    /// The run's flow's buffered entries, in one `trace.append`, or held
    /// with what earlier statements held; nothing asked when there are none.
    async fn publish_trace(&self) -> Result<(), Failure> {
        self.hand_over_trace(false).await
    }

    /// `closing`: the hand-over as the segment ends, whose failure is the
    /// shim's to log and never the run's. It carries what was held too.
    pub(crate) async fn hand_over_trace(&self, closing: bool) -> Result<(), Failure> {
        let lines = std::mem::take(&mut *self.log_lines.borrow_mut());
        if !lines.is_empty() {
            // A line the shim could not write is not the run's failure.
            let _ = self.ask(host::log::write(lines)).await;
        }
        // A statement that traced only recording's own kinds asks nothing:
        // they go with the next hand-over, as many as there were before.
        if !closing && !self.trace.urgent() {
            return Ok(());
        }
        if closing && let Some(left_out) = self.recorder.closing() {
            self.trace.push(Traced { entry: left_out, address: None, place: None });
        }
        let mut entries = self.trace.take();
        self.renumber_trace_writes(&mut entries);
        match self.hand_over {
            crate::trace::HandOver::Held { most } if !closing => {
                if entries.is_empty() {
                    return Ok(());
                }
                // The cancel gate is told of this statement's hand-over as
                // if it were made, so it asks before exactly the requests it
                // asks before when each statement's goes alone.
                self.cancel.exchanged();
                let held = {
                    let mut held = self.held_trace.borrow_mut();
                    // Taken whole when nothing waits, so a statement's
                    // entries are never copied on their way.
                    if held.is_empty() {
                        *held = entries;
                    } else {
                        held.extend(entries);
                    }
                    held.len()
                };
                if held >= most { self.hand_over_held().await } else { Ok(()) }
            }
            crate::trace::HandOver::Held { .. } | crate::trace::HandOver::EachStatement => {
                let mut all = std::mem::take(&mut *self.held_trace.borrow_mut());
                if all.is_empty() {
                    all = entries;
                } else {
                    all.extend(entries);
                }
                if all.is_empty() {
                    return Ok(());
                }
                self.ask(host::trace::append(self.segment(), &all, closing)).await.map(|_| ())
            }
        }
    }

    /// The held entries in one `trace.append`, awaited; a request another
    /// flow makes meanwhile waits for the same answer, so nothing the run
    /// asks after the entries reaches the host before them. It passes the
    /// cancel gate by and leaves it as it was (the hand-over it stands for
    /// was counted where its statement ended).
    pub(crate) async fn hand_over_held(&self) -> Result<(), Failure> {
        loop {
            let handing = self.handing.borrow().clone();
            if let Some(handing) = handing {
                handing.wait().await?;
                continue;
            }
            let entries = std::mem::take(&mut *self.held_trace.borrow_mut());
            if entries.is_empty() {
                return Ok(());
            }
            let shared = Rc::new(crate::flow::Shared::default());
            *self.handing.borrow_mut() = Some(shared.clone());
            let answer = self.host.request(host::trace::append(self.segment(), &entries, false)).await.map(|_| ()).map_err(Failure::Host);
            *self.handing.borrow_mut() = None;
            shared.settle(answer.clone());
            return answer;
        }
    }

    /// A line on the platform's log where the TypeScript engine writes one,
    /// kept until the statement's trace is handed over.
    pub(crate) fn log(&self, level: &str, message: &str, fields: serde_json::Map<String, Json>) {
        self.log_lines.borrow_mut().push(json!({ "level": level, "message": message, "fields": fields }));
    }

    /// A log line the host names the run's team on, after `after` (where the
    /// TypeScript engine's line has it): the engine holds no team, so it
    /// says only where the host's goes.
    pub(crate) fn log_with_team(&self, level: &str, message: &str, fields: serde_json::Map<String, Json>, after: &str) {
        self.log_lines.borrow_mut().push(json!({ "level": level, "message": message, "fields": fields, "teamAfter": after }));
    }

    /// `adapters.resolve`, one request per distinct resolution per segment
    /// (`resolutionKey`: what it asks for, the construction args in any key
    /// order): a flow asking what another is already asking awaits its
    /// answer. A resolution that failed is not remembered.
    pub(crate) async fn resolve_adapter(&self, resolution: &ResolveAdapter) -> Result<Option<Json>, Failure> {
        let key = serde_json::to_string(&(
            &resolution.adapter_type,
            &resolution.credentials_id,
            &resolution.construction_args,
            resolution.role,
            resolution.dry_run,
        ))
        .expect("a resolution is JSON");
        let pending = self.resolutions.borrow().iter().find(|(k, _)| *k == key).map(|(_, shared)| shared.clone());
        if let Some(shared) = pending {
            return shared.wait().await;
        }
        let shared = Rc::new(crate::flow::Shared::default());
        self.resolutions.borrow_mut().push((key.clone(), shared.clone()));
        let answer = self.ask(host::adapters::resolve(self.segment(), resolution)).await;
        if answer.is_err() {
            self.resolutions.borrow_mut().retain(|(k, held)| !(*k == key && Rc::ptr_eq(held, &shared)));
        }
        shared.settle(answer.clone());
        answer
    }

    pub(crate) async fn ask(&self, request: host::Request) -> Result<Option<Json>, Failure> {
        // Before the cancel gate, which then asks before what it asked
        // before when each statement's trace went alone.
        if !matches!(request.family, host::Family::Trace) {
            self.hand_over_held().await?;
        }
        let gated =self.input.cancellable && crate::cancel_gate::leaves_the_run(&request);
        if gated && self.cancel.request_due() && self.cancel_requested(host::control::cancelled(self.segment())).await? {
            return Err(cancelled_before_request());
        }
        self.cancel.exchanged();
        let answer = self.host.request(request).await.map_err(Failure::Host);
        self.cancel.exchanged();
        answer
    }

    /// `value` for a host request. A record is never a host request's value:
    /// one that reaches here (a known gap in the checker) fails the run
    /// before the request.
    pub(crate) fn encode(&self, value: &Js) -> Result<Json, Failure> {
        self.wire.encode(value).map_err(|crate::env::HeldRecord(kind)| {
            if kind == crate::env::TOO_DEEP {
                return Failure::engine("MOVENG_RUNTIME", too_deep_message(crate::env::MAX_WIRE_NESTING));
            }
            Failure::unreproduced(
                &format!("handing a record held as a value ({}) to the host", crate::record::describe_kind(&kind)),
                "a record reaches a host call only read down to its fields",
            )
        })
    }

    /// The cancel gate's `request`: false, unasked, for a run nothing can
    /// cancel (`SegmentInput.cancellable`); true, unasked, once an ask of
    /// this segment has answered yes.
    pub(crate) async fn cancel_requested(&self, request: host::Request) -> Result<bool, Failure> {
        if !self.input.cancellable {
            return Ok(false);
        }
        if self.cancel.found() {
            return Ok(true);
        }
        let cancelled = self.host.request(request).await.map_err(Failure::Host)?.is_some_and(|v| v.as_bool() == Some(true));
        self.cancel.answered(cancelled);
        Ok(cancelled)
    }
}


/// A write record with every citation of a write by number the ledger
/// holds renumbered (`WriteLedger.cite`): the record's own `origin`, and the
/// summarised origins (`{kind: 'write', write}`) its provenance cites.
fn renumber_citations(record: &Js, renumbered: &[usize]) -> Js {
    fn renumbered_as(value: &Js, renumbered: &[usize]) -> Js {
        match value {
            Js::Number(n) if *n >= 0.0 && n.fract() == 0.0 && (*n as usize) < renumbered.len() => Js::Number(renumbered[*n as usize] as f64),
            other => other.clone(),
        }
    }
    fn citation(origin: &Js, key: &str, renumbered: &[usize]) -> Js {
        let Js::Object(object) = origin else { return origin.clone() };
        if !matches!(object.get("kind"), Some(Js::String(kind)) if kind == "write") {
            return origin.clone();
        }
        let mut copy = JsObject::new();
        for (k, v) in object.entries() {
            copy.set(k.clone(), if k == key { renumbered_as(v, renumbered) } else { v.clone() });
        }
        Js::object(copy)
    }
    fn provenance(value: &Js, renumbered: &[usize]) -> Js {
        match value {
            Js::Object(object) if matches!(object.get("kind"), Some(Js::String(kind)) if kind == "write") => citation(value, "write", renumbered),
            Js::Object(object) => {
                let mut copy = JsObject::new();
                for (k, v) in object.entries() {
                    copy.set(k.clone(), provenance(v, renumbered));
                }
                Js::object(copy)
            }
            Js::Array(list) => Js::array(list.items().iter().map(|v| provenance(v, renumbered)).collect()),
            other => other.clone(),
        }
    }
    let Js::Object(object) = record else { return record.clone() };
    let mut copy = JsObject::new();
    for (k, v) in object.entries() {
        let value = match k.as_str() {
            "origin" => citation(v, "writeIndex", renumbered),
            "provenance" => provenance(v, renumbered),
            _ => v.clone(),
        };
        copy.set(k.clone(), value);
    }
    Js::object(copy)
}

/// `bindsManyValues`: a walk read for a field, or a second name for one.
fn binds_many_values(expr: &Expression, scope: &Scope) -> bool {
    match expr {
        Expression::Traverse { steps, expression, .. } if !steps.is_empty() => match expression.as_ref() {
            Expression::Property { property_type_id, .. } => property_type_id != movement_parser::lowering::POSITION_SENTINEL,
            Expression::EdgeProperty { .. } => true,
            _ => false,
        },
        Expression::Property { property_type_id: name, field_only: false } | Expression::AliasRef { name } => scope.value_of(name).is_some_and(|b| b.many),
        _ => false,
    }
}

/// One evaluation's reads, answered by its run in the scope it reads.
struct Reading<'r, 'h> {
    run: &'r Run<'h>,
    scope: &'r Rc<Scope>,
    /// Where the evaluation's literals are written (`literalSpan`).
    span: Option<Js>,
    /// What a position-scoped evaluation reads.
    subject: Option<Scoped>,
    /// The functions the write field this is the value of advertises.
    field: Option<&'r crate::write::FieldFunctions>,
    /// The resource a `_resources` WHERE is evaluated over
    /// (`currentResource`).
    resource: Option<&'r Js>,
}

/// What a position-scoped evaluation's bare names read (`PositionScope`).
#[derive(Clone)]
pub(crate) enum Scoped {
    Landed(Rc<crate::bindings::Landed>),
    Emission(Rc<crate::extract::emission::Emission>),
    /// Any other record a run-built node's edge holds (`{kind: 'binding'}`):
    /// a node, a handle.
    Binding(Binding),
}

impl Reader for Reading<'_, '_> {
    fn ask(&self, ask: Ask) -> Evaluating<'_> {
        Box::pin(async move {
            if let (Ask::FieldFunction { id, args }, Some(field)) = (&ask, self.field) {
                let value = self.run.field_function(field, id, args).await.map_err(Failure::into_eval)??;
                return Ok(Evaluated { value, prov: Prov::Built(Trail::default()) });
            }
            self.run.answer(ask, self.scope, self.subject.as_ref(), self.span.as_ref()).await.map_err(Failure::into_eval)?
        })
    }

    fn field_function(&self, id: &str) -> bool {
        self.field.is_some_and(|field| field.has(id))
    }

    fn plugin(&self, id: &str) -> bool {
        matches!(crate::call::called(self.scope, id), Some(Binding::Plugin(_)))
    }

    fn function(&self, id: &str) -> bool {
        matches!(crate::call::called(self.scope, id), Some(Binding::Movement(_)))
    }

    fn step(&self) -> Result<(), EvalError> {
        self.run.meter.step(&self.run.input.limits).map_err(EvalError::Limit)
    }

    fn admit(&self, value: &Js) -> Result<(), EvalError> {
        crate::limits::admit(value, &self.run.input.limits).map_err(EvalError::Limit)
    }

    fn trace(&self, entry: TraceEntry) {
        self.run.trace(entry);
    }

    fn draw(&self) -> Option<(&crate::random::Draws, crate::random::Place)> {
        let place = match self.run.call_sites.borrow().last() {
            Some(site) => site.next_draw(),
            None => self.run.draws.unplaced(),
        };
        Some((&self.run.draws, place))
    }

    fn resource_field(&self, field: &str) -> Option<Evaluated> {
        Some(match self.resource {
            Some(resource) => self.run.resource_field(resource, field),
            None => Evaluated { value: Js::Null, prov: Prov::Built(Trail::default()) },
        })
    }

    fn literal(&self) -> u32 {
        let origin = match &self.span {
            None => Origin::Literal { span: None, file: None },
            Some(Js::Object(span)) => Origin::Literal { span: Some(span.clone()), file: self.run.recorder.file_number(&self.scope.written_in()) },
            Some(span) => Origin::Made(literal_origin(Some(span.clone()), self.run.recorder.file_name(&self.scope.written_in()))),
        };
        self.run.push_origin(origin)
    }

    fn meta(&self, key: &str) -> u32 {
        self.run.mint_origin(env::object_of(vec![("kind", Js::str("meta")), ("key", Js::str(key))]))
    }
}

/// One origin in the run's table. A literal's object is built the first time
/// something reads it (a write's record, a park, a trace entry): most
/// literals feed values nothing ever cites, and building the object was most
/// of what a literal cost. Its id is still given when the literal is
/// evaluated, so every id, and the order origins are listed in, is as before.
/// A literal not yet read holds no more than a built origin does, so the
/// table is no larger for it.
pub(crate) enum Origin {
    Made(Js),
    /// What a literal's object will cite: its slot's span, and its file (by
    /// its number among the run's files) where the recording names files.
    Literal { span: Option<Rc<JsObject>>, file: Option<u32> },
}

const _: () = assert!(std::mem::size_of::<Origin>() == std::mem::size_of::<Js>());

impl Origin {
    /// The origin as the TypeScript's object, built in place the first time,
    /// so every later reader holds the same object.
    fn object(&mut self, recorder: &Recorder) -> Js {
        match self {
            Origin::Made(object) => object.clone(),
            Origin::Literal { span, file } => {
                let object = literal_origin(span.take().map(Js::Object), file.and_then(|number| recorder.numbered_file_name(number)));
                *self = Origin::Made(object.clone());
                object
            }
        }
    }

    /// The object, where it is built: a literal's nothing has read is none
    /// anyone could hold.
    fn built(&self) -> Option<&Js> {
        match self {
            Origin::Made(object) => Some(object),
            Origin::Literal { .. } => None,
        }
    }
}

/// `{kind: 'literal', span?, file?}`: the file only beside a span.
fn literal_origin(span: Option<Js>, file: Option<Rc<str>>) -> Js {
    let mut origin = vec![("kind", Js::str("literal"))];
    if let Some(span) = span {
        origin.push(("span", span));
        if let Some(file) = file {
            origin.push(("file", Js::str(&*file)));
        }
    }
    env::object_of(origin)
}

impl Scope {
    fn value_of(&self, name: &str) -> Option<ValueBinding> {
        crate::eval::Names::value(self, name)
    }
}

/// A construction as the system it connects (`instanceBinding`), its names
/// read through `original` (an import's alias to what it imports): its
/// adapter, its credential, the rest of its arguments as text, and the
/// schema the snapshot instantiates.
pub(crate) fn instance_binding_of(catalog: &CatalogSnapshot, name: &str, construct: &ast::ConstructionCall, original: &dyn Fn(&str) -> String) -> InstanceBinding {
    // The name as written or imported: a package name resolves to the
    // adapter installed from it, `#name` to the project's own module.
    let written = original(&construct.callee);
    let adapter_slug = catalog.adapter_connected(&written, construct.own).map_or_else(|| written.clone(), str::to_string);
    let credential_arg = catalog.adapter(&adapter_slug).and_then(credential_arg_of).map_or_else(|| "credentials".to_string(), |a| a.name.clone());
    let mut args = Args::default();
    let mut construction_config = Vec::new();
    for arg in &construct.args {
        let raw = js::trim(&arg.value.raw).to_string();
        if arg.name == credential_arg {
            args.0.insert(arg.name.clone(), original(&unwrap_credential_arg(&raw).unwrap_or_else(|| raw.clone())));
        } else {
            args.0.insert(arg.name.clone(), raw.clone());
            construction_config.push((arg.name.clone(), raw));
        }
    }
    let credential_name = construct.args.iter().find(|a| a.name == credential_arg).and_then(|a| unwrap_credential_arg(js::trim(&a.value.raw))).map(|c| original(&c));
    InstanceBinding { name: name.to_string(), schema: catalog.instantiate(&adapter_slug, &args).cloned(), adapter_slug, credential_name, construction_config }
}

/// The movement a segment runs (`selectMovement`): the one named, exactly
/// or else in any letter case (the fired name is a function's), else the
/// file's only movement. `None` when none is picked, and the run throws
/// MOVENG_NOT_FOUND after the check.
fn entry_of<'m>(movements: &[&'m ast::MovementDeclaration], wanted: Option<&str>) -> Option<&'m ast::MovementDeclaration> {
    match wanted.filter(|w| !w.is_empty()) {
        Some(wanted) => movements.iter().find(|m| m.name == wanted).or_else(|| {
            let folded = crate::js::to_lower_case(wanted);
            movements.iter().find(|m| crate::js::to_lower_case(&m.name) == folded)
        }),
        None if movements.len() == 1 => movements.first(),
        None => None,
    }
    .copied()
}

/// A slot parsed and lowered (`expressionOfSlot` / `conditionOfSlot`); a
/// refusal is the checker's miss.
pub(crate) fn lowered<T, E: std::fmt::Debug>(
    raw: &str,
    lower: impl FnOnce(&movement_parser::tree::MExpr) -> Result<T, E>,
    what: &str,
) -> Result<T, Failure> {
    let invalid = |message: String| {
        Failure::engine("MOVENG_RUNTIME", format!("invalid {what} (the checker should have caught this): {message}"))
    };
    let tree = movement_parser::expr::parse_expression(raw).map_err(|e| invalid(format!("{e:?}")))?;
    lower(&tree).map_err(|e| invalid(format!("{e:?}")))
}

/// The interpreter's `mutationContext`: where the run's writes came from.
fn mutation_context(event: &Js, now_ms: f64) -> Js {
    let mut source = JsObject::new();
    source.set("type".into(), Js::str("structured_input"));
    source.set("adapterType".into(), event_get(event, "adapterType"));
    source.set("pipelineInputId".into(), event_get(event, "pipelineInputId"));
    let mut context = JsObject::new();
    context.set("source".into(), Js::object(source));
    let occurred = match event_get(event, "occurredAt") {
        Js::Undefined | Js::Null => Js::str(js_date::to_iso_string(now_ms)),
        other => other,
    };
    context.set("occurredAt".into(), occurred);
    Js::object(context)
}

/// `ProvenanceSummariser.summariseOrigin` for the origins this engine meets:
/// an earlier write by its index, `AI()` by its prompt, the rest as they are.
pub(crate) fn summarise(origin: &Js) -> Js {
    let get = |key: &str| crate::unique::get(origin, key);
    match get("kind") {
        Js::String(kind) if kind == "write" => {
            let mut entries = vec![("kind", Js::str("write")), ("write", get("writeIndex"))];
            for key in ["externalId", "field"] {
                if !matches!(get(key), Js::Undefined) {
                    entries.push((key, get(key)));
                }
            }
            env::object_of(entries)
        }
        Js::String(kind) if kind == "ai" => env::object_of(vec![("kind", Js::str("ai")), ("prompt", get("prompt"))]),
        _ => match origin {
            Js::Object(object) => Js::object(JsObject::clone_of(object)),
            other => other.clone(),
        },
    }
}

// ── The event seed (run.ts) ─────────────────────────────────────────────────

fn event_text(event: &Js, key: &str) -> Option<String> {
    match event_get(event, key) {
        Js::String(text) => Some(text.into_string()),
        _ => None,
    }
}

/// `fileLevelCall`: a call written at file scope, which has no event to be
/// about.
fn file_level_call() -> Failure {
    Failure::unsupported("file-level calls", "a call runs inside a movement body, where the event is in scope")
}

fn event_get(value: &Js, key: &str) -> Js {
    match value {
        Js::Object(object) => object.get(key).cloned().unwrap_or(Js::Undefined),
        Js::File(file) => file.display.get(key).cloned().unwrap_or(Js::Undefined),
        _ => Js::Undefined,
    }
}

/// `seedEventPosition`.
fn seed_event_position(event: &Js, source_adapter_slug: &str, surface_type: Option<String>) -> Result<Position, Failure> {
    let adapter_type = event_text(event, "adapterType").unwrap_or_default();
    let payload = event_get(event, "payload");
    let external_id = match event_get(&event_get(event, "externalRecordRef"), "externalId") {
        Js::Undefined => None,
        id => Some(id),
    };
    match event_text(event, "triggerType").as_deref() {
        Some("webhook" | "poll") => {
            let root_record_type = event_text(event, "rootRecordType").filter(|t| !t.is_empty());
            if let (Some(root), Some(id)) = (&root_record_type, external_id.as_ref().filter(|id| id.truthy())) {
                return Ok(Position::stable(&adapter_type, Some(surface_type.unwrap_or_else(|| root.clone())), id.to_js_string(), payload));
            }
            Ok(Position::unstable(&adapter_type, surface_type.or_else(|| event_text(event, "rootRecordType")), payload))
        }
        // A listen on a traversal fired by an arrival: the record that landed.
        Some("arrival") => {
            let landing = event_get(&event_get(event, "arrival"), "landing");
            let record_type = match event_get(&landing, "recordType") {
                Js::String(record_type) => Some(record_type.into_string()),
                _ => surface_type,
            };
            match event_get(&landing, "recordId") {
                Js::String(id) if !id.is_empty() => Ok(Position::stable(&adapter_type, record_type, id.into_string(), event_get(&landing, "fields"))),
                _ => Ok(Position::unstable(&adapter_type, record_type, event_get(&landing, "fields"))),
            }
        }
        Some("snapshot") => Ok(Position::unstable(source_adapter_slug, Some("meta".into()), Js::Undefined)),
        Some("mutation") => match event_get(event, "recordId") {
            id if id.truthy() => Ok(Position::stable(source_adapter_slug, surface_type, id.to_js_string(), Js::Undefined)),
            _ => Err(Failure::engine(
                "MOVENG_RUNTIME",
                "a mutation event carries no recordId — nothing to seed the changed record from".into(),
            )),
        },
        other => Err(Failure::unsupported(
            &format!("'{}' trigger events", other.unwrap_or("undefined")),
            "the movement engine seeds webhook, poll, arrival, snapshot, and mutation events",
        )),
    }
}

/// The surface-read wrapper's restamp: the position under its natural type,
/// so the adapter resolves the natural field name against it.
fn restamp(position: &Position, natural: Option<String>, adapter_type: &str) -> Position {
    match natural {
        Some(natural) if Some(&natural) != position.record_type.as_ref() => match &position.record_id {
            Some(id) => Position::stable(adapter_type, Some(natural), id.clone(), position.data.clone()),
            None => Position::unstable(adapter_type, Some(natural), position.data.clone()),
        },
        _ => position.clone(),
    }
}


/// `fail(message)`'s words, as the run fails with them: a text as written,
/// nothing as nothing, anything else as JavaScript writes it.
pub(crate) fn failure_message(message: &Js) -> String {
    match message {
        Js::String(text) => text.clone().into_string(),
        other if other.is_nullish() => String::new(),
        other => other.to_js_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::executor::{PendingRequest, Step};

    const CATALOG: &str = r#"{"adapters":{"email":{"constructionArgs":[],"schemas":{"":{"positions":{"message":{"properties":{"subject":"text","text":"text"},"edges":{}}},"collections":{},"writableRoots":{}}}}},"credentials":{},"plugins":{}}"#;

    /// A segment driven to its end, each request answered by `serve`; the
    /// requests in the order they came.
    fn drive(source: &str, payload: Json, serve: impl Fn(&PendingRequest) -> Json) -> (Json, Vec<PendingRequest>) {
        drive_serving(source, payload, &[], serve)
    }

    /// A segment's input, its event an email webhook with `payload`.
    fn segment_input(source: &str, payload: Json, serves: &[&str]) -> Json {
        json!({
            "entry": "segment", "source": source, "languageVersion": movement_parser::version::LANGUAGE_VERSION, "segmentId": "g1", "serves": serves,
            "now": "2026-03-12T12:00:00.000Z",
            "event": env::encode_plain(&env::decode(&json!(["o", [
                ["pipelineInputId", "p"], ["adapterType", "email"], ["triggerType", "webhook"], ["payload", payload],
            ]])).unwrap()),
            "catalog": serde_json::from_str::<Json>(CATALOG).unwrap(),
        })
    }

    /// `drive`, for a host that serves the optional methods `serves`.
    fn drive_serving(source: &str, payload: Json, serves: &[&str], serve: impl Fn(&PendingRequest) -> Json) -> (Json, Vec<PendingRequest>) {
        drive_input(segment_input(source, payload, serves), serve)
    }

    /// A segment of `input` driven to its end.
    fn drive_input(input: Json, serve: impl Fn(&PendingRequest) -> Json) -> (Json, Vec<PendingRequest>) {
        let mut segment = crate::begin(&input.to_string()).unwrap();
        let mut seen = Vec::new();
        let mut step = segment.start().unwrap();
        // Requests in flight together (a combinator's arms) are answered in
        // the order they were made.
        let mut outstanding = std::collections::VecDeque::new();
        loop {
            crate::assert_written_as_through_value(&step);
            match step {
                Step::Done(done) => return (done, seen),
                Step::Pending(pending) => {
                    outstanding.extend(pending);
                    let request = outstanding.pop_front().expect("a request to answer");
                    let answer = crate::read_answer(&serve(&request).to_string()).unwrap();
                    seen.push(request.clone());
                    step = segment.answer(request.id, answer).unwrap();
                }
            }
        }
    }

    /// The host of a plain run: the check passes, the gate never closes, a
    /// field reads the payload's value.
    fn plain_host(payload: Json) -> impl Fn(&PendingRequest) -> Json {
        move |request| match (request.family, request.method.as_str()) {
            ("check", "program") => json!({ "value": { "diagnostics": [], "stamps": [] } }),
            ("adapters", "resolve") => json!({ "value": { "instance": "i1", "adapterType": "email", "methods": [] } }),
            ("control.cancel", _) => json!({ "value": false }),
            ("trace", "append") => json!({}),
            ("adapters", "call") => {
                let read = env::decode(&request.args["args"]).unwrap();
                let Js::Object(read) = read else { panic!("a read") };
                let Some(Js::String(field)) = read.get("fieldId") else { panic!("a field") };
                match payload.get(field.as_str()) {
                    Some(value) => json!({ "value": { "result": value } }),
                    None => json!({ "value": {} }),
                }
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    /// A run an arrival fired binds its parameter to the landing: one naming
    /// no record is read through the adapter itself (the raw read), as a
    /// wait's is; one naming its record through the source's graph.
    #[test]
    fn a_fired_landing_naming_no_record_is_read_through_the_adapter_itself() {
        let raw_of = |landing: Js| {
            with_bare_run("function m(c: <crm-[:Company]->>) {\n  x = 1\n}", |run| {
                let read = Rc::new(crate::traverse::Read {
                    instance: host::Instance { id: "i1".into(), methods: Rc::new(Vec::new()) },
                    adapter_type: "acme_crm".into(),
                    graph: Rc::new(InstanceBinding { name: "crm".into(), adapter_slug: "acme_crm".into(), credential_name: None, construction_config: Vec::new(), schema: None }),
                    start_surface_type: None,
                    incoming: false,
                    edge_properties: false,
                    streams: false,
                    raw: false,
                });
                *run.source.borrow_mut() = Some(Rc::new(Source {
                    instance: read.instance.clone(),
                    adapter_type: "acme_crm".into(),
                    instance_name: "crm".into(),
                    position: Position::unstable("acme_crm", None, Js::Undefined),
                    surface: Js::Undefined,
                    read,
                }));
                run.event = env::object_of(vec![("triggerType", Js::str("arrival")), ("arrival", env::object_of(vec![("edge", Js::str("Company")), ("landing", landing)]))]);
                match run.trigger_binding() {
                    Binding::Landed(landed) => landed.read.raw,
                    _ => panic!("an arrival binds its landing"),
                }
            })
        };
        let fields = || env::object_of(vec![("id", Js::str("company-9")), ("Name", Js::str("Kestrel"))]);
        assert!(raw_of(env::object_of(vec![("recordType", Js::str("Company")), ("fields", fields())])), "no recordId: the adapter itself");
        assert!(!raw_of(env::object_of(vec![("recordId", Js::str("company-9")), ("recordType", Js::str("Company")), ("fields", fields())])), "a recordId: the source's graph");
    }

    /// The pinned instant with no offset is UTC, whatever zone the host
    /// names (the run reads no zone of its own): 00:30 on 15 July is
    /// the 15th.
    #[test]
    fn the_pinned_instant_with_no_offset_is_utc() {
        let source = "import { email } from adapters\ninbox = email()\nmovement m(msg: <inbox-[:message]->>) {\n  day = DATE.TODAY(\"UTC\")\n  if day == \"2026-07-15\" {\n    s = msg.`subject`\n  }\n}";
        let mut input = segment_input(source, json!(["o", [["subject", "Hi"]]]), &[]);
        input["now"] = json!("2026-07-15T00:30");
        let (done, seen) = drive_input(input, plain_host(json!({ "subject": "Hi" })));
        assert!(done.get("result").is_some(), "{done}");
        assert!(seen.iter().any(|r| r.family == "adapters" && r.method == "call"));
    }

    /// A host answer that is not the shape its contract gives ends the run
    /// coded MOVENG_RUNTIME, naming the host call and what was wrong, never
    /// as the JavaScript TypeError that reading it would have thrown.
    #[test]
    fn a_malformed_host_answer_ends_the_run_coded_and_names_the_call() {
        let source = "import { email } from adapters\nimport { findFiles } from plugins\ninbox = connect email\nfunction m(msg: <inbox-[:message]->>) {\n  found = findFiles(\"x\")\n  n = COUNT(found)\n}";
        let run = |answer: Json| {
            let mut catalog = serde_json::from_str::<Json>(CATALOG).unwrap();
            catalog["plugins"] = json!({ "find_files": {
                "args": ["q"], "requiredArgs": ["q"], "priced": true, "output": { "kind": "records", "fields": { "url": "text" } },
            } });
            let mut input = segment_input(source, json!(["o", []]), &[]);
            input["catalog"] = catalog;
            let host = |request: &PendingRequest| match (request.family, request.method.as_str()) {
                ("llm.transforms", "invoke") => json!({ "value": wire(answer.clone()) }),
                ("clock", "now") => json!({ "value": { "nowIso": "2026-10-07T12:00:00.000Z" } }),
                _ => plain_host(json!({}))(request),
            };
            drive_input(input, host).0
        };
        let ended = |done: &Json| (done["failed"]["error"]["code"].clone(), done["failed"]["error"]["message"].as_str().unwrap_or_default().to_string());
        for (answer, wanted) in [
            (json!({ "records": { "url": "u" } }), "expected `records` as a list or absent, got object ({\"url\":\"u\"})"),
            (json!({ "records": [{ "url": "u" }, null] }), "expected every entry of `records` as an object, got null"),
            (json!({ "records": ["ab"] }), "expected every entry of `records` as an object, got string (\"ab\")"),
            (json!({ "text": 5 }), "expected `text` as text or absent, got number (5)"),
            (json!({ "data": [1] }), "expected `data` as an object or absent, got object ([1])"),
            (json!(5), "expected an object with text, data, records and outcome members, got number (5)"),
        ] {
            let done = run(answer.clone());
            let (code, message) = ended(&done);
            assert_eq!(code, json!("MOVENG_RUNTIME"), "{answer}: {done}");
            assert_eq!(message, format!("the host's llm.transforms.invoke answered something malformed: {wanted}"), "{answer}");
        }
        assert!(run(json!({ "records": [{ "url": "u" }] })).get("result").is_some());
    }

    /// A segment pinned to a release this one does not read throws
    /// MOVENG_LANGUAGE_VERSION naming the pin and the remedy, before anything
    /// is asked.
    #[test]
    fn a_run_pinned_to_a_version_this_release_does_not_read_is_refused_by_name_and_asks_nothing() {
        let source = "import { email } from adapters\ninbox = email()\nmovement m(msg: <inbox-[:message]->>) {\n  s = 1\n}";
        for pin in ["0.11.0", "99.0.0", "banana"] {
            let mut input = segment_input(source, json!(["o", []]), &[]);
            input["languageVersion"] = json!(pin);
            let (done, seen) = drive_input(input, plain_host(json!({})));
            let refusal = movement_parser::version::refusal(pin, movement_parser::version::LANGUAGE_VERSION).unwrap();
            assert_eq!(done["thrown"]["code"], json!("MOVENG_LANGUAGE_VERSION"), "{pin}: {done}");
            assert!(done["thrown"]["message"].as_str().unwrap().ends_with(&refusal), "{pin}: {done}");
            assert!(seen.is_empty(), "{pin}: {seen:?}");
        }
    }

    /// With `nativeCheck` the Rust checker answers `check.program`: the host
    /// is never asked, a clean program runs, and one it refuses ends with
    /// MOVENG_CHECK before any request at all.
    #[test]
    fn a_native_check_answers_in_place_of_the_host() {
        let source = "import { email } from adapters\ninbox = connect email\nfunction m(msg: <inbox-[:message]->>) {\n  s = msg.`subject`\n}";
        let mut input = segment_input(source, json!(["o", [["subject", "Hi"]]]), &[]);
        input["nativeCheck"] = json!(true);
        let (done, seen) = drive_input(input.clone(), plain_host(json!({ "subject": "Hi" })));
        assert!(done.get("result").is_some(), "{done}");
        assert!(seen.iter().all(|r| r.family != "check"), "{seen:?}");
        input["source"] = json!(source.replace("msg.`subject`", "nowhere"));
        let (done, seen) = drive_input(input.clone(), plain_host(json!({ "subject": "Hi" })));
        assert!(seen.is_empty(), "{seen:?}");
        assert!(done.to_string().contains("MOVENG_CHECK") && done.to_string().contains("MOV_NAME_UNRESOLVED"), "{done}");
        // A source the parser refuses ends at the check too, with its parse
        // error, and the host is asked nothing.
        input["source"] = json!(source.replace("function m(", "function m(("));
        let (done, seen) = drive_input(input, plain_host(json!({ "subject": "Hi" })));
        assert!(seen.is_empty(), "{seen:?}");
        assert!(done.to_string().contains("MOVENG_PARSE") && done.to_string().contains("(line 3, col"), "{done}");
    }

    /// A null test of a credential reads it, and is refused as every other
    /// read of one is, with the TypeScript engine's error
    /// (`presenceCompare` there); another import is still present by being
    /// bound. The checker refuses the program first; this is the engine's own
    /// line behind it.
    #[test]
    fn a_null_test_of_a_credential_is_refused_not_answered() {
        for test in ["acme == null", "acme != null"] {
            let source = format!("import {{ email }} from adapters\nimport {{ acme }} from credentials\ninbox = email()\nmovement m(msg: <inbox-[:message]->>) {{\n  if {test} {{ return 1 }}\n  return 2\n}}");
            let (done, _) = drive_input(segment_input(&source, json!(["o", []]), &[]), plain_host(json!({})));
            let error = if done.get("thrown").is_some() { &done["thrown"] } else { &done["failed"]["error"] };
            assert_eq!(error["code"], json!("MOVENG_UNSUPPORTED"), "{test}: {done}");
            assert_eq!(error["message"], json!("reading 'acme' (an import) as a bare value is not supported by the movement engine yet"), "{test}: {done}");
        }
        let source = "import { email, attio } from adapters\ninbox = email()\nmovement m(msg: <inbox-[:message]->>) {\n  if attio != null {\n    ERROR(\"present\")\n  }\n}";
        let (done, _) = drive_input(segment_input(source, json!(["o", []]), &[]), plain_host(json!({})));
        let message = done["thrown"]["message"].as_str().or_else(|| done["failed"]["error"]["message"].as_str()).unwrap_or_default();
        assert!(message.contains("present"), "{done}");
    }

    /// A credential import parks as any import does, as the TypeScript
    /// engine writes it: its mark is re-derived on resume from the re-parsed
    /// import, never stored.
    #[test]
    fn a_credential_import_parks_as_any_import_does() {
        let source = "import { email } from adapters\nimport { acme } from credentials\ninbox = email()\nmovement m(msg: <inbox-[:message]->>) {\n  await sleep(1h)\n}";
        let host = plain_host(json!({}));
        let (done, seen) = drive_serving(source, json!(["o", []]), &["park.sink.commitTimerPark"], |request| {
            match (request.family, request.method.as_str()) {
                ("clock", "now") => json!({ "value": { "nowIso": "2026-10-07T12:00:00.000Z" } }),
                ("park.sink", "commitTimerPark") => json!({}),
                _ => host(request),
            }
        });
        assert!(done.get("result").is_some(), "{done}");
        let park = seen.iter().find(|r| r.method == "commitTimerPark").expect("the sleep parked");
        let state = env::json_of_js(&env::decode(&park.args["state"]).unwrap());
        let file = &state["scopeChain"][0]["bindings"];
        assert_eq!(file["acme"], json!({ "kind": "opaque", "what": "import", "name": "acme" }));
        assert_eq!(file["email"], json!({ "kind": "opaque", "what": "import", "name": "email" }));
    }

    const SLEEPS: &str = "import { email } from adapters\ninbox = email()\nmovement m(msg: <inbox-[:message]->>) {\n  await sleep(1h)\n}";

    /// The engine reads no clock: a sleep asks the host's `clock.now` and
    /// wakes at its answer plus the sleep.
    #[test]
    fn a_sleep_wakes_at_the_host_clocks_answer_plus_the_sleep() {
        let host = plain_host(json!({}));
        let (done, seen) = drive_serving(SLEEPS, json!(["o", []]), &["park.sink.commitTimerPark"], |request| {
            match (request.family, request.method.as_str()) {
                ("clock", "now") => json!({ "value": { "nowIso": "2026-10-07T12:00:00.000Z" } }),
                ("park.sink", "commitTimerPark") => json!({}),
                _ => host(request),
            }
        });
        assert!(done.get("result").is_some(), "{done}");
        // The cancel gate aside, which is asked before each of them.
        let seen: Vec<&PendingRequest> = seen.iter().filter(|r| r.family != "control.cancel").collect();
        let calls: Vec<String> = seen.iter().map(|r| format!("{}.{}", r.family, r.method)).collect();
        let clock = calls.iter().position(|c| c == "clock.now").expect("the clock was asked");
        assert_eq!(calls[clock + 1], "park.sink.commitTimerPark");
        assert_eq!(seen[clock].args, json!({ "segmentId": "g1" }));
        assert_eq!(seen[clock + 1].args["wakeAt"], json!("2026-10-07T13:00:00.000Z"));
    }

    /// A clock answer that names no instant fails the run, as the TypeScript
    /// engine's read of it does.
    #[test]
    fn a_clock_answer_naming_no_instant_fails_the_run() {
        let host = plain_host(json!({}));
        let (done, _) = drive_serving(SLEEPS, json!(["o", []]), &["park.sink.commitTimerPark"], |request| {
            match (request.family, request.method.as_str()) {
                ("clock", "now") => json!({ "value": { "now": "2026-10-07T12:00:00.000Z" } }),
                _ => host(request),
            }
        });
        let message = done["thrown"]["message"].as_str().or_else(|| done["failed"]["error"]["message"].as_str()).unwrap_or_default();
        assert!(message.contains("clock.now answered") && message.contains("nowIso"), "{done}");
    }

    /// A host that serves no timer park is asked neither its clock nor a
    /// park: the sleep fails the run first, as the TypeScript engine's does.
    #[test]
    fn a_sleep_on_a_host_with_no_timer_park_asks_nothing_and_fails() {
        let (done, seen) = drive(SLEEPS, json!(["o", []]), plain_host(json!({})));
        assert!(!seen.iter().any(|r| r.family == "clock" || r.family == "park.sink"));
        let message = done["thrown"]["message"].as_str().or_else(|| done["failed"]["error"]["message"].as_str()).unwrap_or_default();
        assert!(message.contains("with no park sink"), "{done}");
    }

    #[test]
    fn a_run_reads_binds_and_branches_through_its_host() {
        let source = "import { email } from adapters\ninbox = email()\nmovement m(msg: <inbox-[:message]->>) {\n  s = msg.`subject`\n  if s == \"Hi\" {\n    t = \"${s}!\"\n    return t\n  }\n  u = msg.`text`\n}";
        let payload = json!({ "subject": "Hi" });
        // A host that asks for the trace after each statement, as the
        // TypeScript publishes it (crate::trace_hand_over_tests holds it).
        let mut input = segment_input(source, json!(["o", [["subject", "Hi"]]]), &[]);
        input["traceHandOver"] = json!("eachStatement");
        let (done, seen) = drive_input(input, plain_host(payload));
        assert_eq!(done, json!({ "result": { "movementName": "m", "writes": ["l", []] } }));
        let calls: Vec<String> = seen.iter().map(|r| format!("{}.{}", r.family, r.method)).collect();
        assert_eq!(
            calls,
            // The cancel gate before each request that leaves the run, and
            // once more as it ends (crate::cancel_gate).
            [
                "check.program", "control.cancel.cancelled", "adapters.resolve", "control.cancel.cancelled", "adapters.call",
                "trace.append", "control.cancel.cancelledNow",
            ]
        );
        // The `if`'s gate is handed over after the arm's first statement, as
        // the TypeScript publishes after every statement at any depth.
        assert_eq!(appended(&seen[5]), json!([{ "kind": "gate", "outcome": true }]));
        // Every request the host serves names the segment.
        assert!(seen.iter().filter(|r| r.family != "check").all(|r| r.args["segmentId"] == json!("g1")));
        // The source adapter reads the payload under the parameter's
        // declared position.
        // (Its data is the event's own object, named by the id it was sent with.)
        assert!(seen[4].args["position"].to_string().contains(r#"["recordType","message"]"#), "{}", seen[4].args["position"]);
    }

    /// A run nothing can cancel asks no cancel gate, and runs as one that
    /// is asked and answered no: the same result, the same other requests.
    #[test]
    fn a_run_nothing_can_cancel_asks_no_cancel_gate() {
        let source = "import { email } from adapters\ninbox = email()\nmovement m(msg: <inbox-[:message]->>) {\n  s = msg.`subject`\n  if s == \"Hi\" {\n    t = \"${s}!\"\n    return t\n  }\n  u = msg.`text`\n}";
        let payload = json!(["o", [["subject", "Hi"]]]);
        let (asked, asked_seen) = drive(source, payload.clone(), plain_host(json!({ "subject": "Hi" })));
        let mut input = segment_input(source, payload, &[]);
        input["cancellable"] = json!(false);
        let (unasked, unasked_seen) = drive_input(input, plain_host(json!({ "subject": "Hi" })));
        assert_eq!(unasked, asked);
        let calls = |seen: &[PendingRequest]| -> Vec<String> { seen.iter().map(|r| format!("{}.{}", r.family, r.method)).collect() };
        assert_eq!(calls(&unasked_seen), ["check.program", "adapters.resolve", "adapters.call", "trace.append"]);
        assert_eq!(calls(&unasked_seen), calls(&asked_seen).into_iter().filter(|c| !c.starts_with("control.cancel")).collect::<Vec<_>>());
    }

    /// A movement whose parameter is typed by a node the program declares
    /// (a listen's `payload: <Payment>`) holds the event's payload as that
    /// value: its fields read straight off it, with no adapter asked.
    #[test]
    fn a_parameter_typed_by_a_declared_node_holds_the_payload() {
        let source = "node Payment {\n  id: <text>\n  amount: <number>\n}\nfunction m(e: <Payment>) {\n  return { id: e.id, more: e.amount + 1 }\n}";
        let mut input = segment_input(source, json!(["o", [["id", "pay_1"], ["amount", 1200.0]]]), &[]);
        input["recordsReturned"] = json!(true);
        let (done, seen) = drive_input(input, plain_host(json!({})));
        assert_eq!(done["result"]["returned"], json!(["o", [["id", "pay_1"], ["more", 1201.0]]]), "{done}");
        assert!(seen.iter().all(|r| r.family != "adapters"), "no adapter is asked: {:?}", seen.iter().map(|r| (r.family, r.method.clone())).collect::<Vec<_>>());
    }

    /// A run a `fire` started has no event: its function's parameters are
    /// bound to the arguments, in order, each rehydrated from the descriptor
    /// a park writes of it. Without arguments, a function of two parameters
    /// is still no entry.
    #[test]
    fn a_run_started_from_arguments_binds_them_in_order() {
        let source = "function Decide(a: <text>, b: <number>) {\n  return { a: a, b: b + 1 }\n}";
        let saved = |value: Js| with_bare_run("", |run| env::encode_plain(&crate::park::serialize_alone(run, &Binding::Value(ValueBinding { value, trail: None, many: false })).unwrap()));
        let mut input = segment_input(source, json!(null), &[]);
        input["event"] = Json::Null;
        input["movementName"] = json!("Decide");
        input["recordsReturned"] = json!(true);
        let (unfired, _) = drive_input(input.clone(), plain_host(json!({})));
        assert!(unfired.to_string().contains("a dispatched movement takes exactly one"), "{unfired}");
        input["args"] = json!([saved(Js::str("x")), saved(Js::Number(2.0))]);
        let (done, seen) = drive_input(input, plain_host(json!({})));
        assert_eq!(done["result"]["returned"], json!(["o", [["a", "x"], ["b", 3.0]]]), "{done}");
        assert!(seen.iter().all(|r| r.family != "adapters"), "no adapter is asked");
        let mut none = segment_input("function Tick() {\n  return 1\n}", json!(null), &[]);
        none["event"] = Json::Null;
        none["movementName"] = json!("Tick");
        none["recordsReturned"] = json!(true);
        none["args"] = json!([]);
        assert_eq!(drive_input(none, plain_host(json!({}))).0["result"]["returned"], json!(1.0));
    }

    /// A host that records what the movement returned gets it in the
    /// result, a `return` in an `if` arm included; a body that falls through
    /// returned nothing, and a host that does not record it never sees it.
    #[test]
    fn a_host_that_records_the_returned_value_gets_it_in_the_result() {
        let source = "import { email } from adapters\ninbox = email()\nmovement m(msg: <inbox-[:message]->>) {\n  s = msg.`subject`\n  if s == \"Hi\" {\n    return { said: \"${s}!\", n: [1, 2] }\n  }\n}";
        let recording = |subject: &str| {
            let mut input = segment_input(source, json!(["o", [["subject", subject]]]), &[]);
            input["recordsReturned"] = json!(true);
            drive_input(input, plain_host(json!({ "subject": subject }))).0
        };
        assert_eq!(recording("Hi")["result"]["returned"], json!(["o", [["said", "Hi!"], ["n", ["l", [1.0, 2.0]]]]]));
        assert!(recording("Bye")["result"].get("returned").is_none());
        let (unrecorded, _) = drive(source, json!(["o", [["subject", "Hi"]]]), plain_host(json!({ "subject": "Hi" })));
        assert_eq!(unrecorded, json!({ "result": { "movementName": "m", "writes": ["l", []] } }));
    }

    /// A returned value nested past what the host can be handed is reported
    /// with the reason and the run completes; one nested exactly that deep is
    /// returned whole. The depth counts maps, lists and a mix of both.
    #[test]
    fn a_returned_value_nested_past_the_limit_is_unwritable_and_the_run_completes() {
        let returning = |levels: usize, wrap: &str| {
            let items: Vec<&str> = (0..levels).map(|n| if n % 2 == 0 { "0" } else { "1" }).collect();
            let source = format!("function Deep() {{\n  x = reduce([{}], (acc, i) => {{ return {wrap} }}, [])\n  return x\n}}", items.join(","));
            let mut input = segment_input(&source, json!(null), &[]);
            input["event"] = Json::Null;
            input["movementName"] = json!("Deep");
            input["recordsReturned"] = json!(true);
            input["args"] = json!([]);
            drive_input(input, plain_host(json!({}))).0
        };
        // The seed is an empty list, so `levels` wraps leave it inside that
        // many lists and maps.
        let depth = |mut wire: &Json| {
            let mut levels = 0;
            while let Some(inner) = wire.get(1).and_then(|members| members.get(0)) {
                wire = if wire[0] == "o" { &inner[1] } else { inner };
                levels += 1;
            }
            levels
        };
        // The room a host gives a step it writes out (lf's segment does the
        // same), which the harness's own writing of every step needs here.
        crate::deep::with_room(|| {
            for wrap in ["{ v: acc }", "[acc]", "i == 0 ? [acc] : { v: acc }"] {
                let at_limit = returning(env::MAX_WIRE_NESTING, wrap);
                assert!(at_limit["result"].get("returnedUnwritable").is_none(), "{wrap}: {}", at_limit["result"]["returnedUnwritable"]);
                assert_eq!(depth(&at_limit["result"]["returned"]), env::MAX_WIRE_NESTING, "{wrap}");
                let past = returning(env::MAX_WIRE_NESTING + 1, wrap);
                assert_eq!(past["result"]["movementName"], json!("Deep"), "{wrap}: the run completes");
                assert!(past["result"].get("returned").is_none(), "{wrap}");
                assert_eq!(past["result"]["returnedUnwritable"], json!(too_deep_message(env::MAX_WIRE_NESTING)), "{wrap}");
            }
        });
    }

    /// The asker says how deep it takes the returned value: whole at that
    /// depth, unwritable one past it with the asker's number in the reason.
    #[test]
    fn a_returned_value_is_held_to_the_depth_the_asker_names() {
        let returning = |levels: usize, asked: usize, wrap: &str| {
            let items: Vec<&str> = (0..levels).map(|n| if n % 2 == 0 { "0" } else { "1" }).collect();
            let source = format!("function Deep() {{\n  x = reduce([{}], (acc, i) => {{ return {wrap} }}, [])\n  return x\n}}", items.join(","));
            let mut input = segment_input(&source, json!(null), &[]);
            input["event"] = Json::Null;
            input["movementName"] = json!("Deep");
            input["recordsReturned"] = json!(true);
            input["maxReturnedDepth"] = json!(asked);
            input["args"] = json!([]);
            drive_input(input, plain_host(json!({}))).0
        };
        let depth = |mut wire: &Json| {
            let mut levels = 0;
            while let Some(inner) = wire.get(1).and_then(|members| members.get(0)) {
                wire = if wire[0] == "o" { &inner[1] } else { inner };
                levels += 1;
            }
            levels
        };
        crate::deep::with_room(|| {
            for wrap in ["{ v: acc }", "[acc]", "i == 0 ? [acc] : { v: acc }"] {
                let whole = returning(128, 128, wrap);
                assert!(whole["result"].get("returnedUnwritable").is_none(), "{wrap}: {}", whole["result"]["returnedUnwritable"]);
                assert_eq!(depth(&whole["result"]["returned"]), 128, "{wrap}");
                let past = returning(129, 128, wrap);
                assert_eq!(past["result"]["movementName"], json!("Deep"), "{wrap}: the run completes");
                assert!(past["result"].get("returned").is_none(), "{wrap}");
                assert_eq!(past["result"]["returnedUnwritable"], json!("a value nested more than 128 levels deep can not be handed to the host"), "{wrap}");
            }
        });
    }

    /// A function's run that asks for what it returned, under `limits`.
    fn returning_within(body: &str, limits: Json) -> Json {
        let mut input = segment_input(&format!("function Go() {{\n{body}\n}}"), json!(null), &[]);
        input["event"] = Json::Null;
        input["movementName"] = json!("Go");
        input["recordsReturned"] = json!(true);
        input["args"] = json!([]);
        input["limits"] = limits;
        drive_input(input, plain_host(json!({}))).0
    }

    /// A returned value is handed back whole while the result with it stays
    /// within the result size limit; past it, the run completes without it
    /// and says why, naming the limit, its other members as they were.
    #[test]
    fn a_returned_value_past_the_result_size_limit_is_unwritable_and_the_run_completes() {
        let members: Vec<String> = (0..20).map(|n| format!("\"{}\"", n.to_string().repeat(30))).collect();
        let body = format!("  return [{}]", members.join(", "));
        let within = |bytes: usize| returning_within(&body, json!({ "maxResultBytes": bytes }));
        let whole = returning_within(&body, json!({}));
        assert_eq!(whole["result"]["returned"][1].as_array().map(Vec::len), Some(20), "{whole}");
        // The smallest limit the result with its value fits in.
        let (mut low, mut high) = (1, 100_000);
        while low < high {
            let mid = (low + high) / 2;
            if within(mid)["result"].get("returned").is_some() { high = mid } else { low = mid + 1 }
        }
        let fits = low;
        assert_eq!(within(fits)["result"], whole["result"]);
        // One byte less: the value alone is under it, the result with it is not.
        let past = within(fits - 1);
        assert!(past["result"].get("returned").is_none(), "{past}");
        assert_eq!(past["result"]["returnedUnwritable"], json!(too_large_message(fits - 1)), "{past}");
        let mut rest = past["result"].clone();
        rest.as_object_mut().unwrap().remove("returnedUnwritable");
        let mut before = whole["result"].clone();
        before.as_object_mut().unwrap().remove("returned");
        assert_eq!(rest, before, "the run's other members are as they were");
        // Too large on its own: the reading stops there.
        let alone = within(400);
        assert_eq!(alone["result"]["returnedUnwritable"], json!(too_large_message(400)), "{alone}");
        assert_eq!(alone["result"]["movementName"], json!("Go"));
    }

    /// A plugin called with no arguments is refused as one called with too
    /// few is, the count a function's is: the plugin is never asked.
    #[test]
    fn a_plugin_call_with_no_arguments_is_refused_by_its_count() {
        let source = "import { `@lf/game` as game } from plugins\nfunction Go() {\n  up = game.stacksOf()\n}";
        let mut catalog = serde_json::from_str::<Json>(CATALOG).unwrap();
        catalog["plugins"] = json!({ "stacks_of": {
            "args": ["id", "def"], "requiredArgs": ["id", "def"], "priced": false, "package": "@lf/game",
            "argTypes": { "id": "text", "def": "text" }, "output": { "kind": "record", "fields": { "Stacks": "number" } },
        } });
        let mut input = segment_input(source, json!(null), &[]);
        input["event"] = Json::Null;
        input["movementName"] = json!("Go");
        input["args"] = json!([]);
        input["catalog"] = catalog;
        let asked = RefCell::new(0);
        let (done, _) = drive_input(input, |request| match (request.family, request.method.as_str()) {
            ("llm.transforms", "invoke") => {
                *asked.borrow_mut() += 1;
                json!({ "value": wire(json!({ "data": { "Stacks": 2 } })) })
            }
            ("clock", "now") => json!({ "value": { "nowIso": "2026-10-07T12:00:00.000Z" } }),
            _ => plain_host(json!({}))(request),
        });
        assert_eq!(*asked.borrow(), 0, "{done}");
        let message = done["failed"]["error"]["message"].as_str().unwrap_or_default();
        assert!(message.contains("takes 2 argument(s), got 0") && message.contains("the checker should have caught this"), "{done}");
    }

    /// The reason a value is not handed back is not counted against the
    /// limit: a result that fits without the value completes with it, even
    /// where the reason's own text is longer than the value it replaces.
    #[test]
    fn a_result_that_fits_without_the_returned_value_completes_whatever_the_reasons_length() {
        let within = |bytes: usize| returning_within("  return 1", json!({ "maxResultBytes": bytes }));
        let (mut low, mut high) = (1, 100_000);
        while low < high {
            let mid = (low + high) / 2;
            if within(mid)["result"].get("returned").is_some() { high = mid } else { low = mid + 1 }
        }
        // One byte under the limit the value fits: the result without it is
        // smaller than the reason is long.
        let past = within(low - 1);
        assert!(past.get("thrown").is_none(), "{past}");
        assert!(past["result"].get("returned").is_none(), "{past}");
        assert_eq!(past["result"]["returnedUnwritable"], json!(too_large_message(low - 1)), "{past}");
    }

    /// A value holding the same list twice at each of 40 levels is 2^40
    /// members written out: the reading stops at the result size limit, so
    /// the run completes at once with the reason.
    #[test]
    fn a_returned_value_that_shares_its_members_is_not_expanded() {
        let items = vec!["1"; 40].join(",");
        let body = format!("  x = reduce([{items}], (acc, i) => {{ return [acc, acc] }}, [1])\n  return x");
        let started = std::time::Instant::now();
        let done = returning_within(&body, json!({ "maxResultBytes": 100_000 }));
        assert!(started.elapsed() < std::time::Duration::from_secs(5), "{:?}", started.elapsed());
        assert!(done["result"].get("returned").is_none(), "{done}");
        assert_eq!(done["result"]["returnedUnwritable"], json!(too_large_message(100_000)), "{done}");
    }

    /// The event's position crosses once, registered by handle on its first
    /// read; every later read names the handle, and carries only the rest of
    /// its arguments.
    #[test]
    fn a_position_crosses_once_and_is_named_by_handle_after() {
        let source = "import { email } from adapters\ninbox = email()\nmovement m(msg: <inbox-[:message]->>) {\n  s = \"${msg.`subject`} ${msg.`text`}\"\n}";
        let payload = json!({ "subject": "Hi", "text": "there" });
        let (_, seen) = drive(source, json!(["o", [["subject", "Hi"], ["text", "there"]]]), plain_host(payload));
        let reads: Vec<&PendingRequest> = seen.iter().filter(|r| r.args.get("method") == Some(&json!("getFieldValue"))).collect();
        assert_eq!(reads.len(), 2);
        assert_eq!((reads[0].args["positionRef"].clone(), reads[1].args["positionRef"].clone()), (json!(0), json!(0)));
        assert!(reads[0].args.get("position").is_some());
        assert!(reads[1].args.get("position").is_none(), "a handle already registered is not re-sent");
        let Js::Object(read) = env::decode(&reads[1].args["args"]).unwrap() else { panic!("a read") };
        assert_eq!(read.entries().iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), ["fieldId"]);
    }

    /// A field is read off a parenthesised value as off a name holding it:
    /// `(c ? a : b).id`, and `?.` where the value may be none.
    #[test]
    fn a_field_is_read_off_a_parenthesised_value() {
        let source = "node Payment {\n  id: <text>\n  amount: <number>\n}\nfunction m(e: <Payment>) {\n  fallback = { id: \"none\", amount: 0 }\n  big = (e.amount > 1000 ? e : fallback).id\n  small = (e.amount > 5000 ? e : fallback).id\n  none = (null ?? fallback)?.amount\n  return { big: big, small: small, none: none, filled: (e ?? fallback)?.id }\n}";
        let mut input = segment_input(source, json!(["o", [["id", "pay_1"], ["amount", 1200.0]]]), &[]);
        input["recordsReturned"] = json!(true);
        let (done, _) = drive_input(input, plain_host(json!({})));
        assert_eq!(done["result"]["returned"], json!(["o", [["big", "pay_1"], ["small", "none"], ["none", 0.0], ["filled", "pay_1"]]]), "{done}");
    }

    /// A streamed landing is not restamped as it lands; the stamp a field
    /// read gives it is made once, so the record crosses once however many of
    /// its fields are read.
    #[test]
    fn a_streamed_landing_crosses_once_however_many_fields_are_read() {
        let source = "import { email } from adapters\ninbox = email()\nmovement m(msg: <inbox-[:message]->>) {\n  msg-[a:attachments]-> {\n    s = \"${a.`name`} ${a.`subject`}\"\n  }\n}";
        let landing = json!(["o", [["adapterType", "email"], ["recordType", null], ["identity", ["o", [["kind", "unstable"], ["data", ["o", [["name", "a"]]]]]]]]]);
        let (done, seen) = drive(source, json!(["o", []]), move |request| match (request.family, request.method.as_str()) {
            ("check", "program") => json!({ "value": { "diagnostics": [], "stamps": [] } }),
            ("adapters", "resolve") => json!({ "value": { "instance": "i1", "adapterType": "email", "methods": ["iterateRelated"] } }),
            ("control.cancel", _) => json!({ "value": false }),
            ("trace", "append") => json!({}),
            ("adapters", "call") if request.args["method"] == json!("iterateRelatedPage") => {
                json!({ "value": { "result": ["o", [["items", ["l", [["o", [["position", landing.clone()]]]]]]]] } })
            }
            ("adapters", "call") => json!({ "value": { "result": "x" } }),
            other => panic!("unexpected {other:?}"),
        });
        assert!(done.get("result").is_some(), "{done}");
        let reads: Vec<&PendingRequest> = seen.iter().filter(|r| r.args.get("method") == Some(&json!("getFieldValue"))).collect();
        assert_eq!(reads.len(), 2);
        assert_eq!(reads[0].args["positionRef"], reads[1].args["positionRef"]);
        assert!(reads[0].args.get("position").is_some());
        assert!(reads[1].args.get("position").is_none(), "the landing's stamp is registered once");
        // Stamped with the parameter's declared type, its inline data kept.
        assert!(reads[0].args["position"].to_string().contains(r#"["recordType","message"]"#), "{}", reads[0].args["position"]);
    }

    /// A field value a landing came with reads as the same JSON answered
    /// by `getFieldValue` reads, the call not made; one that may be a file
    /// (a list or a map, where no type says otherwise) is still asked, as is
    /// a field that did not come.
    #[test]
    fn a_value_a_landing_came_with_reads_as_its_field_read_answers() {
        let source = "import { email } from adapters\ninbox = email()\nmovement m(msg: <inbox-[:message]->>) {\n  r = msg-[a:attachments]-> {\n    return [a.`name`, a.`size`, a.`gone`, a.`tags`, a.`kind`]\n  }\n  return r\n}";
        let landing = json!(["o", [["adapterType", "email"], ["recordType", null], ["identity", ["o", [["kind", "unstable"], ["data", ["o", []]]]]]]]);
        let values = [("name", json!("a.pdf")), ("size", json!(3.5)), ("gone", json!(null)), ("tags", json!(["l", ["x"]])), ("kind", json!("pdf"))];
        let run = |carried: &'static [&'static str]| {
            let mut input = segment_input(source, json!(["o", []]), &[]);
            input["recordsReturned"] = json!(true);
            let landing = landing.clone();
            let values = values.clone();
            drive_input(input, move |request: &PendingRequest| match (request.family, request.method.as_str()) {
                ("check", "program") => json!({ "value": { "diagnostics": [], "stamps": [] } }),
                ("adapters", "resolve") => json!({ "value": { "instance": "i1", "adapterType": "email", "methods": ["iterateRelated"] } }),
                ("control.cancel", _) => json!({ "value": false }),
                ("trace", "append") => json!({}),
                ("adapters", "call") if request.args["method"] == json!("iterateRelatedPage") => {
                    let fields: Vec<Json> = values.iter().filter(|(name, _)| carried.contains(name)).map(|(name, value)| json!([name, value])).collect();
                    let item = json!(["o", [["position", landing.clone()], ["fields", ["o", fields]]]]);
                    json!({ "value": { "result": ["o", [["items", ["l", [item]]]]] } })
                }
                ("adapters", "call") => {
                    let Js::Object(args) = env::decode(&request.args["args"]).unwrap() else { panic!("a read") };
                    let field = args.get("fieldId").unwrap().to_js_string();
                    json!({ "value": { "result": values.iter().find(|(name, _)| *name == field).unwrap().1 } })
                }
                other => panic!("unexpected {other:?}"),
            })
        };
        let reads = |seen: &[PendingRequest]| -> Vec<String> {
            seen.iter()
                .filter(|r| r.args.get("method") == Some(&json!("getFieldValue")))
                .map(|r| match env::decode(&r.args["args"]).unwrap() {
                    Js::Object(args) => args.get("fieldId").unwrap().to_js_string(),
                    _ => panic!("a read"),
                })
                .collect()
        };
        let (asked, asked_seen) = run(&[]);
        let (sent, sent_seen) = run(&["name", "size", "gone", "tags"]);
        assert_eq!(asked["result"]["returned"], json!(["l", [["l", ["a.pdf", 3.5, null, ["l", ["x"]], "pdf"]]]]), "{asked}");
        assert_eq!(sent["result"]["returned"], asked["result"]["returned"], "{sent}");
        assert_eq!(reads(&asked_seen), ["name", "size", "gone", "tags", "kind"]);
        assert_eq!(reads(&sent_seen), ["tags", "kind"], "a list may be a file the host makes; `kind` did not come");
    }

    /// A refresh replaces the position data a value came with, so a read
    /// after it is asked for; one before it is not.
    #[test]
    fn after_a_refresh_a_field_that_came_with_the_record_is_asked_for() {
        let source = "import { email } from adapters\ninbox = email()\nmovement m(msg: <inbox-[:message]->>) {\n  r = msg-[a:attachments]-> {\n    before = a.`name`\n    refresh a\n    return [before, a.`name`]\n  }\n  return r\n}";
        let landing = json!(["o", [["adapterType", "email"], ["recordType", "attachment"], ["identity", ["o", [["kind", "stable"], ["recordId", "a1"], ["data", ["o", []]]]]]]]);
        let mut input = segment_input(source, json!(["o", []]), &[]);
        input["recordsReturned"] = json!(true);
        let (done, seen) = drive_input(input, move |request: &PendingRequest| match (request.family, request.method.as_str()) {
            ("check", "program") => json!({ "value": { "diagnostics": [], "stamps": [] } }),
            ("adapters", "resolve") => json!({ "value": { "instance": "i1", "adapterType": "email", "methods": ["iterateRelated"] } }),
            ("control.cancel", _) => json!({ "value": false }),
            ("trace", "append") => json!({}),
            ("adapters", "call") if request.args["method"] == json!("iterateRelatedPage") => {
                let item = json!(["o", [["position", landing.clone()], ["fields", ["o", [["name", "came.pdf"]]]]]]);
                json!({ "value": { "result": ["o", [["items", ["l", [item]]]]] } })
            }
            ("adapters", "call") if request.args["method"] == json!("getFieldValue") => json!({ "value": { "result": "asked.pdf" } }),
            other => panic!("unexpected {other:?}"),
        });
        assert_eq!(done["result"]["returned"], json!(["l", [["l", ["came.pdf", "asked.pdf"]]]]), "{done}");
        let reads = seen.iter().filter(|r| r.args.get("method") == Some(&json!("getFieldValue"))).count();
        assert_eq!(reads, 1, "only the read after the refresh is asked for");
    }

    /// A segment past one of its host's limits ends with the limit's code.
    fn limited(body: &str, limits: Json) -> Json {
        let source = format!("import {{ email }} from adapters\ninbox = email()\nmovement m(msg: <inbox-[:message]->>) {{\n{body}\n}}");
        let mut input = segment_input(&source, json!(["o", []]), &[]);
        input["limits"] = limits;
        drive_input(input, plain_host(json!({}))).0
    }

    #[test]
    fn a_segment_past_a_limit_ends_with_its_code() {
        let body = "  a = \"xxxx\"\n  b = \"${a}${a}\"\n  c = [a, b]";
        assert!(limited(body, json!({})).get("result").is_some());
        let code = |done: Json| done["failed"]["error"]["code"].as_str().map(str::to_string).unwrap_or_else(|| done.to_string());
        assert_eq!(code(limited(body, json!({ "maxSteps": 3 }))), "MOVENG_LIMIT_STEPS");
        assert_eq!(code(limited(body, json!({ "maxTextBytes": 6 }))), "MOVENG_LIMIT_TEXT_SIZE");
        assert_eq!(code(limited(body, json!({ "maxCollectionItems": 1 }))), "MOVENG_LIMIT_COLLECTION_SIZE");
        let done = limited(body, json!({ "maxResultBytes": 10 }));
        assert_eq!(done["thrown"]["code"], json!("MOVENG_LIMIT_RESULT_SIZE"), "{done}");
    }

    /// An ordinary failure an `onError` would forgive is never reported in
    /// place of a limit met beside it, so the limit is never forgiven.
    #[test]
    fn a_limit_met_in_one_arm_outranks_an_earlier_arms_forgivable_failure() {
        let body = "  a = \"xxxx\"\n  r = map([1], (n) => {\n    both = all(() => {\n      fail(\"boom\")\n    }, () => {\n      return \"${a}${a}\"\n    })\n    return both\n  }, { onError: \"ignore\" })";
        assert!(limited(body, json!({})).get("result").is_some(), "{}", limited(body, json!({})));
        let done = limited(body, json!({ "maxTextBytes": 6 }));
        assert_eq!(done["failed"]["error"]["code"], json!("MOVENG_LIMIT_TEXT_SIZE"), "{done}");
    }

    #[test]
    fn a_failed_read_fails_the_run_with_the_hosts_own_error() {
        let source = "import { email } from adapters\ninbox = email()\nmovement m(msg: <inbox-[:message]->>) {\n  s = msg.`subject`\n}";
        let payload = json!({});
        let host = plain_host(payload);
        let (done, _) = drive(source, json!(["o", []]), move |request| match (request.family, request.method.as_str()) {
            ("adapters", "call") => json!({ "value": { "error": { "kind": "adapter_error", "message": "down", "ref": 4 } } }),
            _ => host(request),
        });
        assert_eq!(done, json!({ "failed": { "error": { "hostError": 4 }, "result": { "movementName": "m", "writes": ["l", []] } } }));
    }

    /// The file scope as `prepareMovement` builds it: an import of a plugin
    /// binds the plugin, a declared shape its name, a `type` nothing, and a
    /// value what it evaluates to, in source order, a body reading it; a park
    /// writes each as the TypeScript engine does.
    #[test]
    fn file_level_declarations_bind_and_park_as_the_typescript_engine_writes_them() {
        let source = "import { email } from adapters\nimport { fetch_url as fetch } from plugins\ninbox = email()\ntype Stage = <\"a\" | \"b\">\nrules = \"route\"\nnode Lead {\n  name: <text> \"its name ${rules}\"\n}\ntag = \"${UPPER(rules)}!\"\nmovement m(msg: <inbox-[:message]->>) {\n  label = \"${tag} ${rules}\"\n  await sleep(1h)\n}";
        let host = plain_host(json!({}));
        let (done, seen) = drive_serving(source, json!(["o", []]), &["park.sink.commitTimerPark"], |request| {
            match (request.family, request.method.as_str()) {
                ("clock", "now") => json!({ "value": { "nowIso": "2026-10-07T12:00:00.000Z" } }),
                ("park.sink", "commitTimerPark") => json!({}),
                _ => host(request),
            }
        });
        assert!(done.get("result").is_some(), "{done}");
        let park = seen.iter().find(|r| r.method == "commitTimerPark").expect("the sleep parked");
        let decoded = env::decode(&park.args["state"]).unwrap();
        let state = env::json_of_js(&decoded);
        let file = &state["scopeChain"][0]["bindings"];
        // In the order declared (the JSON above sorts its keys).
        let Some(Js::Array(chain)) = (match &decoded { Js::Object(o) => o.get("scopeChain"), _ => None }) else { panic!("a chain") };
        let first = chain.items()[0].clone();
        let Some(Js::Object(bindings)) = (match &first { Js::Object(o) => o.get("bindings"), _ => None }) else { panic!("bindings") };
        let kinds: Vec<(&str, String)> = bindings.entries().iter().map(|(name, b)| (name.as_str(), env::json_of_js(b)["kind"].as_str().unwrap_or_default().to_string())).collect();
        let kinds: Vec<(&str, &str)> = kinds.iter().map(|(n, k)| (*n, k.as_str())).collect();
        assert_eq!(
            kinds,
            // The run host's units come first: the file scope holds them before any statement.
            [("m", "movement"), ("cron", "instance"), ("manual", "instance"), ("system", "instance"), ("email", "opaque"), ("fetch", "opaque"), ("inbox", "instance"), ("rules", "value"), ("Lead", "shape"), ("tag", "value")]
        );
        // A plugin by its registered name, whatever name holds it.
        assert_eq!(file["fetch"], json!({ "kind": "opaque", "what": "a plugin", "name": "fetch", "plugin": "fetch_url" }));
        assert_eq!(file["Lead"], json!({ "kind": "shape", "name": "Lead" }));
        assert_eq!(file["tag"]["value"], json!("ROUTE!"));
        assert_eq!(state["scopeChain"][1]["bindings"]["label"]["value"], json!("ROUTE! route"));
        // Its own park resumes here: the file scope's shape is the program's.
        assert_eq!(crate::park::resume_refusal(&park.args["state"]), None);
    }

    /// An extraction call whose written `model` meets a run input that carries
    /// no `models` list (an embedder that sends none): the checker held the
    /// model to nothing, so the call is made with it and the host answers.
    #[test]
    fn an_extraction_call_with_a_model_and_no_model_list_asks_the_host_with_it() {
        let source = "import { email } from adapters\ninbox = email()\nnode Company: \"each company named in this message\" {\n  name: <text> \"the company's name\"\n}\nmovement m(msg: <inbox-[:message]->>) {\n  found = extract([msg.`text`], Company, { model: 'claude-opus-5' })\n}";
        let host = plain_host(json!({ "text": "Acme raised." }));
        let (done, seen) = drive(source, json!(["o", [["text", "Acme raised."]]]), |request| match (request.family, request.method.as_str()) {
            ("ids", "mint") => json!({ "value": ["id-1"] }),
            ("clock", "now") => json!({ "value": { "nowIso": "2026-10-09T12:00:00.000Z" } }),
            ("llm.extractCall", _) => json!({ "error": { "message": "the host knows no model 'claude-opus-5'" } }),
            _ => host(request),
        });
        let asked = seen.iter().find(|r| r.family == "llm.extractCall").expect("the model is asked");
        assert_eq!(asked.args["model"], json!("claude-opus-5"));
        assert_ne!(done["failed"]["error"]["code"], json!("MOVENG_UNSUPPORTED"), "{done}");
    }

    /// The extraction keyword fails by name where it is met: this engine
    /// runs it on no version.
    #[test]
    fn the_extraction_keyword_fails_by_name() {
        let source = "import { email } from adapters\ninbox = email()\nmovement m(msg: <inbox-[:message]->>) {\n  deals = extract from [msg.`text`] {\n    digest: \"a summary\"\n  }\n}";
        let host = plain_host(json!({ "text": "Acme raised." }));
        let (done, seen) = drive(source, json!(["o", [["text", "Acme raised."]]]), host);
        assert_eq!(done["failed"]["error"]["code"], json!("MOVENG_UNSUPPORTED"), "{done}");
        assert!(done["failed"]["error"]["message"].as_str().unwrap().contains("legacy_extraction"), "{done}");
        assert!(seen.iter().all(|r| !r.family.starts_with("llm")), "{seen:?}");
    }

    /// What a `trace.append` handed over, its entries off the eval wire.
    fn appended(request: &PendingRequest) -> Json {
        assert_eq!(request.args["wire"], json!(true));
        env::json_of_js(&env::decode(&request.args["entries"]).unwrap())
    }

    /// A plain JSON value on the eval wire.
    fn wire(value: Json) -> Json {
        env::encode_plain(&env::js_of_json(&value))
    }

    #[test]
    fn a_parked_state_it_does_not_read_fails_the_resume_by_name() {
        let source = "import { email } from adapters\ninbox = email()\nmovement m(msg: <inbox-[:message]->>) {\n  await sleep(1h)\n  s = 1\n}";
        let scope = |binding: Json| json!([{ "bindings": { "x": binding } }]);
        for (state, reason) in [
            (json!({ "version": 3, "address": "s0", "suspended": false }), "resume_state_suspended"),
            // Version 1 names its code by its tree: the TypeScript engine's,
            // for the older language, which this engine never resumes.
            (json!({ "version": 1, "address": "s0" }), "resume_state_version"),
            (json!({ "version": 3, "address": "s0", "scopeChain": scope(json!({ "kind": "blockMeta", "edges": [] })) }), "resume_state_kind:blockMeta"),
            // A park written while a record already gone kept no wait id
            // (`{ gone: true }`, before stranded waits): every wait is an id now.
            (json!({ "version": 3, "address": "s0", "eventWaits": { "Comments": { "gone": true } } }), "resume_state_does_not_read"),
        ] {
            let input = json!({
                "entry": "segment", "source": source, "languageVersion": movement_parser::version::LANGUAGE_VERSION, "segmentId": "g1", "serves": [],
                "now": "2026-03-12T12:00:00.000Z", "event": wire(json!({})), "catalog": serde_json::from_str::<Json>(CATALOG).unwrap(),
                "resume": { "state": wire(state) },
            });
            let mut segment = crate::begin(&input.to_string()).unwrap();
            match segment.start().unwrap() {
                Step::Done(done) => assert_eq!(
                    done["thrown"],
                    json!({ "class": "MovementEngineError", "code": "MOVENG_UNSUPPORTED", "message": format!("this run's parked state does not read ({reason})") })
                ),
                Step::Pending(pending) => panic!("{reason}: asked {:?}", pending.iter().map(|r| r.method.clone()).collect::<Vec<_>>()),
            }
        }
        let resumable = json!({
            "version": 3, "address": "s2.b0.s0", "bindingName": null,
            "scopeChain": [{ "bindings": {
                "none": { "kind": "positions", "landings": [] },
                "v": { "kind": "value", "value": { "a": 1 }, "provenance": { "origins": [{ "kind": "literal" }] } },
                "e": { "kind": "event" },
                "g": { "kind": "nodePosition", "fields": {}, "fieldProvenance": {}, "edges": { "owner": { "kind": "landed", "landings": [{ "kind": "nodeRef", "id": 0 }] } } },
            } }],
        });
        assert_eq!(crate::park::resume_refusal(&wire(resumable.clone())), None);
        let mut waiting = resumable.clone();
        waiting["eventWaits"] = json!({ "Comments": "wait-1" });
        assert_eq!(crate::park::resume_refusal(&wire(waiting)), None);
        // A suspension's state, whose journal is empty: this engine keeps no
        // call's answer for a statement run again.
        let mut suspended = resumable;
        suspended["suspended"] = json!(true);
        suspended["journal"] = json!([]);
        assert_eq!(crate::park::resume_refusal(&wire(suspended)), None);
    }

    /// A parked state naming code the pinned program does not hold (another
    /// program's place, a library it never linked) is refused before the run
    /// starts, the same reason as a state that names none: it does not fail
    /// partway through the resume.
    #[test]
    fn a_parked_state_naming_code_the_program_lacks_is_refused_up_front() {
        let source = "import { email } from adapters\ninbox = connect email\nfunction m(msg: <inbox-[:message]->>) {\n  await sleep(1h)\n  s = 1\n}";
        let state = |binding: Json| json!({ "version": 3, "address": "s0", "bindingName": null, "scopeChain": [{ "bindings": {} }, { "bindings": { "x": binding } }] });
        for binding in [
            json!({ "kind": "closure", "closure": "/statements/40/value", "captured": {} }),
            // A place that holds a statement, but not a closure.
            json!({ "kind": "closure", "closure": "/statements/1", "captured": {} }),
            json!({ "kind": "localShape", "declaration": "/statements/0/body/0" }),
            json!({ "kind": "fileClosure", "name": "f", "file": "lib/gone" }),
        ] {
            let input = json!({
                "entry": "segment", "source": source, "languageVersion": movement_parser::version::LANGUAGE_VERSION, "segmentId": "g1", "serves": [],
                "now": "2026-03-12T12:00:00.000Z", "event": wire(json!({})), "catalog": serde_json::from_str::<Json>(CATALOG).unwrap(),
                "resume": { "state": wire(state(binding.clone())) }, "nativeCheck": true,
            });
            let mut segment = crate::begin(&input.to_string()).unwrap();
            match segment.start().unwrap() {
                Step::Done(done) => assert_eq!(
                    done["thrown"],
                    json!({ "class": "MovementEngineError", "code": "MOVENG_UNSUPPORTED", "message": "this run's parked state does not read (resume_state_code_does_not_read)" }),
                    "{binding}"
                ),
                Step::Pending(pending) => panic!("{binding}: asked {:?}", pending.iter().map(|r| r.method.clone()).collect::<Vec<_>>()),
            }
        }
    }

    /// A declared shape travels by name and is re-resolved from the program's
    /// file scope wherever the state holds it; one declared in a body travels
    /// as its declaration's place in the program.
    #[test]
    fn a_shape_is_resumed_by_name_or_by_its_declaration() {
        let state = |file: Json, body: Json| {
            json!({ "version": 3, "address": "s0", "bindingName": null, "scopeChain": [{ "bindings": file }, { "bindings": body }] })
        };
        let shape = json!({ "kind": "shape", "name": "Lead" });
        assert_eq!(crate::park::resume_refusal(&wire(state(json!({ "Lead": shape }), json!({})))), None);
        assert_eq!(crate::park::resume_refusal(&wire(state(json!({}), json!({ "Lead": shape })))), None);
        // A shape declared in a body is named by its place, and one named by
        // anything else is refused by name.
        let local = json!({ "kind": "localShape", "declaration": "/statements/0/body/0" });
        assert_eq!(crate::park::resume_refusal(&wire(state(json!({}), json!({ "Tag": local })))), None);
        let tree = json!({ "kind": "localShape", "declaration": { "kind": "shape", "name": "Tag" } });
        assert_eq!(crate::park::resume_refusal(&wire(state(json!({}), json!({ "Tag": tree })))), Some("resume_state_code_does_not_read".into()));
    }

    #[test]
    fn a_malformed_state_of_a_known_kind_fails_the_resume_loudly() {
        // Its kinds are all this engine's, so admission lets it by; the
        // handle carries no record, so rehydrating it fails the run rather
        // than resume it wrong.
        let source = "import { email } from adapters\ninbox = email()\nmovement m(msg: <inbox-[:message]->>) {\n  await sleep(1h)\n  s = 1\n}";
        let state = json!({ "version": 3, "address": "s0", "bindingName": null, "scopeChain": [
            { "bindings": {} },
            { "bindings": { "co": { "kind": "handle", "targetType": "company" } } },
        ] });
        assert_eq!(crate::park::resume_refusal(&wire(state.clone())), None);
        let input = json!({
            "entry": "segment", "source": source, "languageVersion": movement_parser::version::LANGUAGE_VERSION, "segmentId": "g1", "serves": [],
            "now": "2026-03-12T12:00:00.000Z", "event": wire(json!({ "adapterType": "email", "triggerType": "webhook", "payload": {} })),
            "catalog": serde_json::from_str::<Json>(CATALOG).unwrap(), "resume": { "state": wire(state) },
        });
        let host = plain_host(json!({}));
        let mut segment = crate::begin(&input.to_string()).unwrap();
        let mut step = segment.start().unwrap();
        let done = loop {
            match step {
                Step::Done(done) => break done,
                Step::Pending(pending) => {
                    let request = pending.into_iter().next().expect("one request at a time");
                    let answer = crate::read_answer(&host(&request).to_string()).unwrap();
                    step = segment.answer(request.id, answer).unwrap();
                }
            }
        };
        assert_eq!(done["failed"]["error"]["code"], json!("MOVENG_RUNTIME"), "{done}");
        assert_eq!(done["failed"]["error"]["message"], json!("the parked state holds a handle descriptor without its record"));
    }

    #[test]
    fn a_write_searches_creates_and_records_through_its_host() {
        let schema = |position: &str, collections: Json| {
            json!({ "constructionArgs": [], "schemas": { "": {
                "positions": { position: { "properties": { "subject": "text", "name": "text" }, "edges": {} } },
                "collections": collections, "writableRoots": {},
            } } })
        };
        let catalog = json!({
            "adapters": { "email": schema("message", json!({})), "attio": schema("company", json!({ "companies": { "target": "company" } })) },
            "credentials": {}, "plugins": {},
        });
        let source = "import { email, attio } from adapters\ninbox = email()\ncrm = attio()\nmovement m(msg: <inbox-[:message]->>) {\n  co = write crm-[:companies]-> {\n    unique by (`name`)\n    name: msg.`subject`\n  }\n}";
        let input = json!({
            "entry": "segment", "source": source, "languageVersion": movement_parser::version::LANGUAGE_VERSION, "segmentId": "g1", "serves": [],
            "now": "2026-03-12T12:00:00.000Z",
            "event": ["o", [["adapterType", "email"], ["triggerType", "webhook"], ["payload", ["o", [["subject", "Acme"]]]]]],
            "catalog": catalog,
        });
        let mut segment = crate::begin(&input.to_string()).unwrap();
        let mut seen = Vec::new();
        let mut step = segment.start().unwrap();
        let done = loop {
            match step {
                Step::Done(done) => break done,
                Step::Pending(pending) => {
                    let request = pending.into_iter().next().expect("one request at a time");
                    let method = request.args.get("method").and_then(Json::as_str).unwrap_or("").to_string();
                    let answer = match (request.family, request.method.as_str()) {
                        ("check", _) => json!({ "value": { "diagnostics": [], "stamps": [] } }),
                        ("adapters", "resolve") => json!({ "value": {
                            "instance": format!("i{}", seen.len() + 1), "adapterType": request.args["adapterType"], "methods": [],
                        } }),
                        ("adapters", "call") => json!({ "value": { "result": match method.as_str() {
                            "getFieldValue" => json!("Acme"),
                            "describe" => json!(null),
                            "resolveEntity" => json!(["o", [["candidates", ["l", []]]]]),
                            "createRecord" => json!(["o", [["externalId", "co-1"], ["data", ["o", []]]]]),
                            other => panic!("unexpected call {other}"),
                        } } }),
                        ("locks", "acquire") => json!({ "value": { "token": "k1" } }),
                        ("control.cancel", _) => json!({ "value": false }),
                        _ => json!({}),
                    };
                    seen.push(if method.is_empty() { format!("{}.{}", request.family, request.method) } else { method });
                    step = segment.answer(request.id, crate::read_answer(&answer.to_string()).unwrap()).unwrap();
                }
            }
        };
        assert_eq!(
            seen,
            // The cancel gate before each request that leaves the run, not
            // before a lock's release (crate::cancel_gate).
            [
                "check.program", "control.cancel.cancelled", "adapters.resolve", "control.cancel.cancelled", "adapters.resolve",
                "control.cancel.cancelled", "describe", "control.cancel.cancelled", "getFieldValue", "control.cancel.cancelled",
                "locks.acquire", "control.cancel.cancelled", "resolveEntity", "control.cancel.cancelled", "createRecord",
                "locks.release", "control.cancel.cancelledNow",
            ]
        );
        let writes = env::decode(&done["result"]["writes"]).unwrap();
        let Js::Array(writes) = writes else { panic!("a list of writes") };
        let record = crate::env::json_of_js(&writes.items()[0]);
        assert_eq!(record["externalId"], json!("co-1"));
        assert_eq!(record["bindingName"], json!("co"));
        assert_eq!(record["origin"], json!({ "kind": "write", "writeIndex": 0, "externalId": "co-1" }));
        assert_eq!(record["provenance"]["name"][0]["kind"], json!("source_field"));
    }

    /// A host whose sink keeps pauses (`commitLimitPause`) but cannot suspend
    /// (it serves no `commitSuspension`) is not paused at all (run.ts
    /// `canSuspend`): the run fails on its cap, asking its sink nothing.
    #[test]
    fn a_sink_that_keeps_pauses_but_cannot_suspend_fails_the_run_on_its_cap() {
        let schema = |position: &str, collections: Json, roots: Json| {
            json!({ "constructionArgs": [], "schemas": { "": {
                "positions": { position: { "properties": { "subject": "text", "name": "text" }, "edges": {} } },
                "collections": collections, "writableRoots": roots,
            } } })
        };
        let catalog = json!({
            "adapters": {
                "email": schema("message", json!({}), json!({})),
                "attio": schema("company", json!({ "companies": { "target": "company" } }), json!({
                    "company": { "fields": { "name": "text" }, "resultShape": { "externalId": "text", "name": "text" }, "fuzzyResolution": true },
                })),
            },
            "credentials": {}, "plugins": {},
        });
        let source = "import { email, attio } from adapters\ninbox = email()\ncrm = attio()\nmovement m(msg: <inbox-[:message]->>) {\n  co = write crm-[:companies]-> {\n    unique by (FUZZY `name`)\n    name: msg.`subject`\n  }\n}";
        let input = json!({
            "entry": "segment", "source": source, "languageVersion": movement_parser::version::LANGUAGE_VERSION, "segmentId": "g1", "serves": ["park.sink.commitLimitPause"],
            "now": "2026-03-12T12:00:00.000Z",
            "event": ["o", [["adapterType", "email"], ["triggerType", "webhook"], ["payload", ["o", [["subject", "Acme"]]]]]],
            "catalog": catalog,
            "spend": { "priorMicrodollars": 1200, "capBaselineMicrodollars": 0, "capMicrodollars": 1000 },
        });
        let mut segment = crate::begin(&input.to_string()).unwrap();
        let mut seen = Vec::new();
        let mut step = segment.start().unwrap();
        let candidate = |id: &str, name: &str| json!(["o", [["adapterType", "attio"], ["externalId", id], ["data", ["o", [["name", name]]]]]]);
        let done = loop {
            match step {
                Step::Done(done) => break done,
                Step::Pending(pending) => {
                    let request = pending.into_iter().next().expect("one request at a time");
                    let method = request.args.get("method").and_then(Json::as_str).unwrap_or("").to_string();
                    let answer = match (request.family, request.method.as_str()) {
                        ("check", _) => json!({ "value": { "diagnostics": [], "stamps": [] } }),
                        ("adapters", "resolve") => json!({ "value": {
                            "instance": format!("i{}", seen.len() + 1), "adapterType": request.args["adapterType"], "methods": [],
                        } }),
                        ("adapters", "call") => json!({ "value": { "result": match method.as_str() {
                            "getFieldValue" => json!("Acme"),
                            "describe" => json!(null),
                            "resolveEntity" => json!(["o", [["candidates", ["l", [candidate("co-1", "Acme Inc"), candidate("co-2", "Acme Labs")]]]]]),
                            other => panic!("unexpected call {other}"),
                        } } }),
                        ("llm", "arbitrateEntities") => json!({ "value": { "error": { "kind": "budget", "message": "spent" }, "cost": [] } }),
                        ("locks", "acquire") => json!({ "value": { "token": "k1" } }),
                        ("control.cancel", _) => json!({ "value": false }),
                        _ => json!({}),
                    };
                    seen.push(if method.is_empty() { format!("{}.{}", request.family, request.method) } else { method });
                    step = segment.answer(request.id, crate::read_answer(&answer.to_string()).unwrap()).unwrap();
                }
            }
        };
        assert!(!seen.iter().any(|s| s.starts_with("park.sink")), "{seen:?}");
        assert_eq!(done["failed"]["error"], json!({ "class": "RunCostCapExceeded", "capMicrodollars": 1000.0, "spentMicrodollars": 1200.0 }));
    }

    /// What an adapter call's module answered it spent is charged at once:
    /// the segment's next priced call already meets the cap it took the run to.
    #[test]
    fn an_adapter_calls_cost_counts_against_the_cap_within_the_segment() {
        let source = "import { email } from adapters\nimport { fetchUrl } from plugins\ninbox = connect email\nfunction m(msg: <inbox-[:message]->>) {\n  s = msg.`subject`\n  page = fetchUrl(s)\n}";
        let mut catalog = serde_json::from_str::<Json>(CATALOG).unwrap();
        catalog["plugins"] = json!({ "fetch_url": { "args": ["url"], "requiredArgs": ["url"], "priced": true, "output": { "kind": "value", "type": "text" } } });
        let mut input = segment_input(source, json!(["o", []]), &[]);
        input["catalog"] = catalog;
        input["spend"] = json!({ "priorMicrodollars": 0, "capBaselineMicrodollars": 0, "capMicrodollars": 1_000 });
        let fetched = RefCell::new(0);
        let (done, _) = drive_input(input, |request| match (request.family, request.method.as_str()) {
            ("adapters", "call") => json!({ "value": { "result": "Acme", "cost": [{ "source": "adapter:scraper", "microdollars": 1_500 }] } }),
            ("llm.transforms", "invoke") => {
                *fetched.borrow_mut() += 1;
                json!({ "value": wire(json!({ "text": "page" })) })
            }
            ("clock", "now") => json!({ "value": { "nowIso": "2026-10-07T12:00:00.000Z" } }),
            _ => plain_host(json!({}))(request),
        });
        assert_eq!(*fetched.borrow(), 0, "the priced call was refused: {done}");
        assert_eq!(done["failed"]["error"], json!({ "class": "RunCostCapExceeded", "capMicrodollars": 1000.0, "spentMicrodollars": 1500.0 }), "{done}");
        assert_eq!(done["cost"], json!([{ "source": "adapter:scraper", "microdollars": 1500.0 }]), "{done}");
    }

    /// Two extraction calls, one after the other in arms whose failure is
    /// forgiven, each answered by `answer`; the done, and how many calls
    /// reached the host.
    fn two_extractions(cap: Option<u64>, answer: Json) -> (Json, usize) {
        let source = "import { email } from adapters\ninbox = email()\nnode Company: \"each company named in this message\" {\n  name: <text> \"the company's name\"\n}\nmovement m(msg: <inbox-[:message]->>) {\n  both = all(() => {\n    a = extract([msg.`text`], Company)\n  }, () => {\n    b = extract([msg.`text`], Company)\n  }, { concurrency: 1, onError: \"ignore\" })\n}";
        let mut input = segment_input(source, json!(["o", [["text", "Acme raised."]]]), &[]);
        if let Some(cap) = cap {
            input["spend"] = json!({ "priorMicrodollars": 0, "capBaselineMicrodollars": 0, "capMicrodollars": cap });
        }
        let host = plain_host(json!({ "text": "Acme raised." }));
        let (done, seen) = drive_input(input, |request| match (request.family, request.method.as_str()) {
            ("ids", "mint") => json!({ "value": ["id-1"] }),
            ("clock", "now") => json!({ "value": { "nowIso": "2026-10-09T12:00:00.000Z" } }),
            ("llm.extractCall", _) => json!({ "value": wire(answer.clone()) }),
            _ => host(request),
        });
        (done, seen.iter().filter(|r| r.family == "llm.extractCall").count())
    }

    /// A model call the host answers failed, with what the vendor billed for
    /// it: the ledger holds the cost and the call fails with the host's
    /// error, as an adapter call's does; the cap counts the cost before the
    /// segment's next model call.
    #[test]
    fn a_failed_model_calls_cost_is_charged_and_counts_against_the_cap_within_the_segment() {
        let failed = json!({ "error": { "message": "cut short", "ref": 3 }, "cost": [{ "source": "acme/small", "microdollars": 1_500 }] });
        let source = "import { email } from adapters\ninbox = email()\nnode Company: \"each company named in this message\" {\n  name: <text> \"the company's name\"\n}\nmovement m(msg: <inbox-[:message]->>) {\n  found = extract([msg.`text`], Company)\n}";
        let host = plain_host(json!({ "text": "Acme raised." }));
        let (done, _) = drive(source, json!(["o", [["text", "Acme raised."]]]), |request| match (request.family, request.method.as_str()) {
            ("ids", "mint") => json!({ "value": ["id-1"] }),
            ("clock", "now") => json!({ "value": { "nowIso": "2026-10-09T12:00:00.000Z" } }),
            ("llm.extractCall", _) => json!({ "value": wire(failed.clone()) }),
            _ => host(request),
        });
        assert_eq!(done["failed"]["error"], json!({ "hostError": 3 }), "{done}");
        assert_eq!(done["cost"], json!([{ "source": "acme/small", "microdollars": 1500.0 }]), "{done}");

        let (done, asked) = two_extractions(Some(1_000), failed.clone());
        assert_eq!(asked, 1, "the second call was refused before the host was asked: {done}");
        assert_eq!(done["failed"]["error"], json!({ "class": "RunCostCapExceeded", "capMicrodollars": 1000.0, "spentMicrodollars": 1500.0 }), "{done}");
        // With no cap, the forgiven failure lets the second call be made.
        let (done, asked) = two_extractions(None, failed);
        assert_eq!(asked, 2, "{done}");
        assert_eq!(done["cost"], json!([{ "source": "acme/small", "microdollars": 3000.0 }]), "{done}");
    }

    /// A failed model call answered with no cost charges nothing; a budget
    /// refusal's cost is charged and meets the cap as before.
    #[test]
    fn a_failed_model_call_with_no_cost_charges_nothing_and_a_budget_refusal_is_unchanged() {
        let (done, asked) = two_extractions(Some(1_000), json!({ "error": { "message": "cut short", "ref": 3 } }));
        assert_eq!(asked, 2, "{done}");
        assert!(done.get("cost").is_none(), "{done}");
        let refused = json!({ "error": { "kind": "budget", "message": "spent" }, "cost": [{ "source": "acme/small", "microdollars": 1_500 }] });
        let (done, asked) = two_extractions(Some(1_000), refused);
        assert_eq!(asked, 1, "{done}");
        assert_eq!(done["failed"]["error"], json!({ "class": "RunCostCapExceeded", "capMicrodollars": 1000.0, "spentMicrodollars": 1500.0 }), "{done}");
        assert_eq!(done["cost"], json!([{ "source": "acme/small", "microdollars": 1500.0 }]), "{done}");
    }

    /// A priced plugin call the host answers failed, with what its module
    /// billed: the ledger holds the cost, the call fails with the host's
    /// error, and the segment's next priced plugin call meets the cap.
    #[test]
    fn a_failed_plugin_calls_cost_is_charged_and_counts_against_the_cap_within_the_segment() {
        let run = |cap: Option<u64>, on_error: &str| {
            let source = format!("import {{ email }} from adapters\nimport {{ fetchUrl }} from plugins\ninbox = connect email\nfunction m(msg: <inbox-[:message]->>) {{\n  s = msg.`subject`\n  both = all(() => {{\n    return fetchUrl(s)\n  }}, () => {{\n    return fetchUrl(s)\n  }}, {{ concurrency: 1, onError: \"{on_error}\" }})\n}}");
            let mut catalog = serde_json::from_str::<Json>(CATALOG).unwrap();
            catalog["plugins"] = json!({ "fetch_url": { "args": ["url"], "requiredArgs": ["url"], "priced": true, "output": { "kind": "value", "type": "text" } } });
            let mut input = segment_input(&source, json!(["o", []]), &[]);
            input["catalog"] = catalog;
            if let Some(cap) = cap {
                input["spend"] = json!({ "priorMicrodollars": 0, "capBaselineMicrodollars": 0, "capMicrodollars": cap });
            }
            let invoked = RefCell::new(0);
            let (done, _) = drive_input(input, |request| match (request.family, request.method.as_str()) {
                ("adapters", "call") => json!({ "value": { "result": "Acme" } }),
                ("llm.transforms", "invoke") => {
                    *invoked.borrow_mut() += 1;
                    json!({ "value": wire(json!({ "error": { "message": "the page could not be read", "ref": 2 }, "cost": [{ "source": "adapter:scraper", "microdollars": 1_500 }] })) })
                }
                ("clock", "now") => json!({ "value": { "nowIso": "2026-10-07T12:00:00.000Z" } }),
                _ => plain_host(json!({}))(request),
            });
            (done, invoked.into_inner())
        };
        let (done, invoked) = run(None, "error");
        assert_eq!(invoked, 1, "{done}");
        assert_eq!(done["failed"]["error"], json!({ "hostError": 2 }), "{done}");
        assert_eq!(done["cost"], json!([{ "source": "adapter:scraper", "microdollars": 1500.0 }]), "{done}");
        let (done, invoked) = run(Some(1_000), "ignore");
        assert_eq!(invoked, 1, "the second call was refused before the host was asked: {done}");
        assert_eq!(done["failed"]["error"], json!({ "class": "RunCostCapExceeded", "capMicrodollars": 1000.0, "spentMicrodollars": 1500.0 }), "{done}");
        let (done, invoked) = run(None, "ignore");
        assert_eq!(invoked, 2, "{done}");
        assert_eq!(done["cost"], json!([{ "source": "adapter:scraper", "microdollars": 3000.0 }]), "{done}");
        assert!(done.get("failed").is_none(), "both failures were forgiven: {done}");
    }

    /// The Rust tool answers every failed plugin call with its cost lines, none when nothing was billed:
    /// `{error, cost: []}` fails the call with the host's error, once, and charges nothing.
    #[test]
    fn a_failed_plugin_call_answered_with_no_cost_lines_fails_with_the_hosts_error_and_charges_nothing() {
        let source = "import { email } from adapters\nimport { fetchUrl } from plugins\ninbox = connect email\nfunction m(msg: <inbox-[:message]->>) {\n  s = msg.`subject`\n  page = fetchUrl(s)\n}";
        let mut catalog = serde_json::from_str::<Json>(CATALOG).unwrap();
        catalog["plugins"] = json!({ "fetch_url": { "args": ["url"], "requiredArgs": ["url"], "priced": true, "output": { "kind": "value", "type": "text" } } });
        let mut input = segment_input(source, json!(["o", []]), &[]);
        input["catalog"] = catalog;
        let invoked = RefCell::new(0);
        let (done, _) = drive_input(input, |request| match (request.family, request.method.as_str()) {
            ("adapters", "call") => json!({ "value": { "result": "Acme" } }),
            ("llm.transforms", "invoke") => {
                *invoked.borrow_mut() += 1;
                json!({ "value": wire(json!({ "error": { "message": "the page could not be read", "ref": 0 }, "cost": [] })) })
            }
            ("clock", "now") => json!({ "value": { "nowIso": "2026-10-07T12:00:00.000Z" } }),
            _ => plain_host(json!({}))(request),
        });
        assert_eq!(invoked.into_inner(), 1, "{done}");
        assert_eq!(done["failed"]["error"], json!({ "hostError": 0 }), "{done}");
        assert!(done.get("cost").is_none_or(|cost| cost == &json!([])), "nothing was charged: {done}");
    }

    /// A segment that reads a Company's name and writes a Company, its host
    /// answering the write's `createRecord` with `created` and serving the
    /// pauses a cap makes; the done, and the `adapters.call` requests it saw.
    fn budgeted_write(spend: Option<Json>, created: Json) -> (Json, Vec<PendingRequest>) {
        let schema = |position: &str, collections: Json| {
            json!({ "constructionArgs": [], "schemas": { "": {
                "positions": { position: { "properties": { "subject": "text", "name": "text" }, "edges": {} } },
                "collections": collections, "writableRoots": {},
            } } })
        };
        let catalog = json!({
            "adapters": { "email": schema("message", json!({})), "attio": schema("company", json!({ "companies": { "target": "company" } })) },
            "credentials": {}, "plugins": {},
        });
        let source = "import { email, attio } from adapters\ninbox = email()\ncrm = attio()\nmovement m(msg: <inbox-[:message]->>) {\n  co = write crm-[:companies]-> {\n    unique by (`name`)\n    name: msg.`subject`\n  }\n}";
        let mut input = json!({
            "entry": "segment", "source": source, "languageVersion": movement_parser::version::LANGUAGE_VERSION, "segmentId": "g1",
            "serves": ["park.sink.commitSuspension", "park.sink.commitLimitPause"],
            "now": "2026-03-12T12:00:00.000Z",
            "event": ["o", [["adapterType", "email"], ["triggerType", "webhook"], ["payload", ["o", [["subject", "Acme"]]]]]],
            "catalog": catalog,
        });
        if let Some(spend) = spend {
            input["spend"] = spend;
        }
        let (done, seen) = drive_input(input, |request| match (request.family, request.method.as_str()) {
            ("check", _) => json!({ "value": { "diagnostics": [], "stamps": [] } }),
            ("adapters", "resolve") => json!({ "value": { "instance": "i1", "adapterType": request.args["adapterType"], "methods": [] } }),
            ("adapters", "call") => match request.args["method"].as_str().unwrap_or("") {
                "getFieldValue" => json!({ "value": { "result": "Acme" } }),
                "describe" => json!({ "value": { "result": null } }),
                "resolveEntity" => json!({ "value": { "result": ["o", [["candidates", ["l", []]]]] } }),
                "createRecord" => json!({ "value": created }),
                other => panic!("unexpected call {other}"),
            },
            ("locks", "acquire") => json!({ "value": { "token": "k1" } }),
            ("control.cancel", _) => json!({ "value": false }),
            _ => json!({}),
        });
        let calls = seen.into_iter().filter(|r| r.family == "adapters" && r.method == "call").collect();
        (done, calls)
    }

    fn created_record() -> Json {
        json!({ "result": ["o", [["externalId", "co-1"], ["data", ["o", []]]]] })
    }

    #[test]
    fn adapter_call_budget_rides_every_adapter_call() {
        let capped = json!({ "priorMicrodollars": 200, "capBaselineMicrodollars": 0, "capMicrodollars": 1000 });
        let (done, calls) = budgeted_write(Some(capped), created_record());
        assert!(done.get("failed").is_none(), "{done}");
        assert!(calls.len() >= 2, "a read and a write were asked: {}", calls.len());
        for call in &calls {
            assert_eq!(call.args["budget"], json!({ "remainingMicrodollars": 800.0 }), "{:?}", call.args);
        }
        let (_, calls) = budgeted_write(None, created_record());
        for call in &calls {
            assert_eq!(call.args["budget"], json!({ "remainingMicrodollars": null }), "{:?}", call.args);
        }
    }

    #[test]
    fn adapter_call_budget_refusal_under_a_cap_parks_the_run() {
        let capped = json!({ "priorMicrodollars": 200, "capBaselineMicrodollars": 0, "capMicrodollars": 1000 });
        let refused = json!({ "error": { "kind": "budget", "message": "spent", "ref": 4 }, "cost": [{ "source": "adapter:fake/model", "microdollars": 5 }] });
        let (done, _) = budgeted_write(Some(capped), refused);
        assert_eq!(done["result"]["parked"], json!(true), "{done}");
        assert_eq!(done["cost"], json!([{ "source": "adapter:fake/model", "microdollars": 5.0 }]), "{done}");
    }

    #[test]
    fn adapter_call_budget_refusal_with_no_cap_fails_the_statement() {
        let refused = json!({ "error": { "kind": "budget", "message": "spent", "ref": 4 } });
        let (done, _) = budgeted_write(None, refused);
        // The failure carries the host's own error, by the ref it came with.
        assert_eq!(done["failed"]["error"], json!({ "hostError": 4 }), "{done}");
        assert_ne!(done["result"]["parked"], json!(true), "{done}");
    }

    #[test]
    fn adapter_call_budget_an_adapter_error_is_still_a_host_failure() {
        let capped = json!({ "priorMicrodollars": 200, "capBaselineMicrodollars": 0, "capMicrodollars": 1000 });
        let failed = json!({ "error": { "kind": "adapter_error", "message": "x", "ref": 5 } });
        let (done, _) = budgeted_write(Some(capped), failed);
        assert_eq!(done["failed"]["error"], json!({ "hostError": 5 }), "{done}");
        assert_ne!(done["result"]["parked"], json!(true), "{done}");
    }

    /// A plugin call to the right of a test runs only when the test lets the
    /// engine reach it (`&&`, `||`, a conditional, an `if`'s condition), as
    /// the checker reads it: with the value absent, the plugin is never
    /// asked; with it present, it is asked once. With no test before it the
    /// call runs whatever the payload holds, with the absent value filled first.
    #[test]
    fn a_plugin_call_right_of_a_test_runs_only_when_the_test_lets_it() {
        let run = |body: &str, payload: Json| {
            let source = format!(
                "import {{ email }} from adapters\nimport {{ `@lf/game` as game }} from plugins\ninbox = connect email\nfunction m(msg: <inbox-[:message]->>) {{\n  who = msg.`sender`\n  boss = msg.`owner`\n{body}\n}}"
            );
            let mut catalog = serde_json::from_str::<Json>(CATALOG).unwrap();
            catalog["adapters"]["email"]["schemas"][""]["positions"]["message"]["properties"]["sender"] = json!({ "kind": "maybeAbsent", "of": "text" });
            catalog["adapters"]["email"]["schemas"][""]["positions"]["message"]["properties"]["owner"] =
                json!({ "kind": "maybeAbsent", "of": { "kind": "record", "position": { "kind": "position", "position": "message" } } });
            catalog["plugins"] = json!({ "stacks_of": {
                "args": ["id", "def"], "requiredArgs": ["id", "def"], "priced": false, "package": "@lf/game",
                "argTypes": { "id": "text", "def": "text" }, "output": { "kind": "record", "fields": { "Stacks": "number" } },
            } });
            let mut input = segment_input(&source, json!(["o", []]), &[]);
            input["catalog"] = catalog;
            input["nativeCheck"] = json!(true);
            let asked = RefCell::new(Vec::<Json>::new());
            let (done, _) = drive_input(input, |request| match (request.family, request.method.as_str()) {
                ("llm.transforms", "invoke") => {
                    asked.borrow_mut().push(env::json_of_js(&env::decode(&request.args["config"]).unwrap())["id"].clone());
                    json!({ "value": wire(json!({ "data": { "Stacks": 2 } })) })
                }
                ("clock", "now") => json!({ "value": { "nowIso": "2026-10-07T12:00:00.000Z" } }),
                _ => plain_host(payload.clone())(request),
            });
            assert!(done.get("failed").is_none() && done.get("thrown").is_none(), "{body}: {done}");
            asked.into_inner()
        };
        let absent = json!({ "subject": "Hi" });
        let present = json!({ "subject": "Hi", "sender": "u1" });
        for body in [
            "  up = exists(who) && game.stacksOf(who, \"def:a\").Stacks > 0",
            "  up = who != null ? game.stacksOf(who, \"def:a\").Stacks > 0 : false",
            "  up = !exists(who) || game.stacksOf(who, \"def:a\").Stacks > 0",
            "  if (exists(who) && game.stacksOf(who, \"def:a\").Stacks > 0) { up = true }",
            "  if (who != null) { up = game.stacksOf(who, \"def:a\").Stacks > 0 }",
        ] {
            assert_eq!(run(body, absent.clone()), Vec::<Json>::new(), "{body}");
            assert_eq!(run(body, present.clone()), vec![json!("u1")], "{body}");
        }
        // With no test before it, the call runs whatever the payload holds:
        // the value it is handed is filled first, as a function's argument
        // that may be absent is.
        assert_eq!(run("  up = game.stacksOf(boss?.`subject` ?? \"none\", \"def:a\").Stacks > 0", absent), vec![json!("none")]);
    }

    /// A run that meets its cost cap pauses before the statement that would
    /// spend, and its resume, with the usage reset, runs that statement and
    /// the rest: the call before the pause is not made again.
    #[test]
    fn a_run_paused_at_its_cost_cap_resumes_at_the_statement_that_would_spend() {
        let source = "import { email } from adapters\nimport { fetchUrl } from plugins\ninbox = connect email\nfunction m(msg: <inbox-[:message]->>) {\n  page = fetchUrl(\"a\")\n  more = fetchUrl(\"b\")\n}";
        let input = |spend: Json, resume: Option<Json>| {
            let mut catalog = serde_json::from_str::<Json>(CATALOG).unwrap();
            catalog["plugins"] = json!({ "fetch_url": {
                "args": ["url"], "requiredArgs": ["url"], "priced": true, "output": { "kind": "value", "type": "text" },
            } });
            let mut input = segment_input(source, json!(["o", []]), &["park.sink.commitSuspension", "park.sink.commitLimitPause"]);
            input["catalog"] = catalog;
            input["spend"] = spend;
            if let Some(state) = resume {
                // The operator's resume re-enters the suspended statement
                // (resume_step.ts: anything but a slept timer re-enters).
                input["resume"] = json!({ "state": state, "reenter": true });
            }
            input
        };
        let fetched = RefCell::new(Vec::<String>::new());
        let parked = RefCell::new(None::<Json>);
        let paused = RefCell::new(None::<Json>);
        let host = |request: &PendingRequest| match (request.family, request.method.as_str()) {
            ("llm.transforms", "invoke") => {
                let config = env::json_of_js(&env::decode(&request.args["config"]).unwrap());
                let url = config["url"].as_str().unwrap().to_string();
                fetched.borrow_mut().push(url.clone());
                let answer = json!({ "text": format!("got-{url}"), "cost": [{ "source": "service:test.fetch", "microdollars": 1_000_000 }] });
                json!({ "value": wire(answer) })
            }
            ("clock", "now") => json!({ "value": { "nowIso": "2026-10-07T12:00:00.000Z" } }),
            ("park.sink", "commitLimitPause") => {
                *paused.borrow_mut() = Some(request.args.clone());
                json!({})
            }
            ("park.sink", "commitSuspension") => {
                *parked.borrow_mut() = Some(json!({ "address": request.args["address"], "state": request.args["state"] }));
                json!({})
            }
            _ => plain_host(json!({}))(request),
        };
        let cap = |prior: f64, baseline: f64| json!({ "priorMicrodollars": prior, "capBaselineMicrodollars": baseline, "capMicrodollars": 1_000_000.0 });

        let (done, _) = drive_input(input(cap(0.0, 0.0), None), host);
        assert_eq!(done["result"]["parked"], json!(true), "{done}");
        assert_eq!(*fetched.borrow(), ["a"]);
        let pause = paused.borrow().clone().expect("the pause is committed");
        assert_eq!((pause["limit"].clone(), pause["spentMicrodollars"].clone()), (json!("cost"), json!(1_000_000.0)));
        let park = parked.borrow_mut().take().expect("the run parks");
        assert_eq!(park["address"], json!("s1"));

        // The operator's resume resets the usage: the baseline moves to what
        // the run had spent.
        let (done, _) = drive_input(input(cap(1_000_000.0, 1_000_000.0), Some(park["state"].clone())), host);
        assert!(done.get("failed").is_none() && done.get("thrown").is_none(), "{done}");
        assert_ne!(done["result"]["parked"], json!(true), "{done}");
        assert_eq!(*fetched.borrow(), ["a", "b"]);
    }

    /// A segment whose check answers `check`, with a dated event field;
    /// the requests it made, and its `done`.
    fn dated_run(source: &str, check: Json) -> (Json, Vec<String>) {
        let schema = |properties: Json, collections: Json| {
            json!({ "constructionArgs": [], "schemas": { "": {
                "positions": { "message": { "properties": properties, "edges": {} } },
                "collections": collections, "writableRoots": {},
            } } })
        };
        let catalog = json!({
            "adapters": {
                "email": schema(json!({ "subject": "text", "when": "datetime" }), json!({})),
                "attio": schema(json!({ "name": "text" }), json!({ "companies": { "target": "message" } })),
            },
            "credentials": {}, "plugins": {},
        });
        let input = json!({
            "entry": "segment", "source": source, "languageVersion": movement_parser::version::LANGUAGE_VERSION, "segmentId": "g1", "serves": [],
            "now": "2026-03-12T12:00:00.000Z",
            "event": ["o", [["adapterType", "email"], ["triggerType", "webhook"], ["payload", ["o", []]]]],
            "catalog": catalog,
        });
        let mut segment = crate::begin(&input.to_string()).unwrap();
        let mut seen = Vec::new();
        let mut step = segment.start().unwrap();
        loop {
            crate::assert_written_as_through_value(&step);
            match step {
                Step::Done(done) => return (done, seen),
                Step::Pending(pending) => {
                    let request = pending.into_iter().next().expect("one request at a time");
                    // What the run asks past its check, the cancel gate aside.
                    if request.family != "control.cancel" {
                        seen.push(format!("{}.{}", request.family, request.method));
                    }
                    let answer = match request.family {
                        "check" => json!({ "value": check }),
                        _ => json!({}),
                    };
                    step = segment.answer(request.id, crate::read_answer(&answer.to_string()).unwrap()).unwrap();
                }
            }
        }
    }

    /// A date-typed event field runs (Henry's ruling, PLAN-08A group F′):
    /// the host hands the engine its ISO text, never a `Date`, so nothing
    /// is declined after the check.
    #[test]
    fn a_dated_read_runs_past_the_check() {
        let source = "import { email, attio } from adapters\ninbox = email()\ncrm = attio()\nmovement m(msg: <inbox-[:message]->>) {\n  write crm-[:companies]-> { name: msg.`when` }\n}";
        let (_, seen) = dated_run(source, json!({ "diagnostics": [], "stamps": [] }));
        assert_eq!(seen[1], "adapters.resolve");
        let source = "import { email, attio } from adapters\ninbox = email()\ncrm = attio()\nmovement m(msg: <inbox-[:message]->>) {\n  write crm-[:companies]-> { ...msg }\n}";
        let stamp = json!({ "diagnostics": [], "stamps": [{ "path": "/statements/3/body/0/write/spreads/0", "spreadFields": ["subject", "when"] }] });
        let (_, seen) = dated_run(source, stamp);
        assert_eq!(seen[1], "adapters.resolve");
    }

    /// A graph's record spread whose copy plan walks edges runs on (chunk
    /// 7A Task 2): its walk is the node plane's.
    #[test]
    fn a_graph_copy_that_walks_edges_runs_past_the_check() {
        let source = "import { email, attio } from adapters\ninbox = email()\ncrm = attio()\nmovement m(msg: <inbox-[:message]->>) {\n  co = write crm-[:companies]-> { name: msg.`subject` }\n  g = graph { ...co }\n}";
        let copy = |edges: Json| json!({ "diagnostics": [], "stamps": [{ "path": "/statements/3/body/1/value/node/spreads/0", "copy": { "fields": ["name"], "edges": edges } }] });
        for edges in [json!({ "notes": { "fields": [], "edges": {} } }), json!({})] {
            let (_, seen) = dated_run(source, copy(edges));
            assert_eq!(seen[1], "adapters.resolve");
        }
    }
}

/// A run of `source` with no event, its check clean and its catalog empty,
/// handed to `body` before anything is seeded: what a test of one of its
/// steps starts from.
#[cfg(test)]
pub(crate) fn with_bare_run<T>(source: &str, body: impl FnOnce(&mut Run<'_>) -> T) -> T {
    let input: SegmentInput = serde_json::from_value(serde_json::json!({
        "source": source, "languageVersion": movement_parser::version::LANGUAGE_VERSION, "event": null,
        "segmentId": "g1", "serves": [], "now": "2026-03-12T12:00:00.000Z",
        "catalog": { "adapters": {}, "credentials": {}, "plugins": {} },
    }))
    .unwrap();
    let ledger = crate::ledger::Ledger::new(&input.spend);
    let host = crate::executor::Host::default();
    let root = crate::program::parse(&input.source).unwrap();
    let checked = crate::program::join_check(root, &serde_json::json!({ "diagnostics": [], "stamps": [] })).unwrap();
    let mut run = Run {
        host: &host,
        input: &input,
        ledger: &ledger,
        event: Js::Undefined,
        now_ms: 0.0,
        draws: crate::random::Draws::default(),
        cancel: crate::cancel_gate::CancelGate::new(input.cancel_check_every),
        hand_over: crate::trace::HandOver::Held { most: crate::trace::DEFAULT_MOST_HELD },
        held_trace: RefCell::default(),
        handing: RefCell::default(),
        catalog: movement_parser::catalog::types::CatalogSnapshot::load(input.catalog.get()).unwrap(),
        recorder: Recorder::new(None, &checked, 0),
        placed_failure: RefCell::default(),
        checked,
        import_originals: RefCell::default(),
        source: RefCell::default(),
        source_instance: RefCell::default(),
        origins: RefCell::default(),
        misses: RefCell::default(),
        trace: crate::trace::FlowTrace::default(),
        movement_name: RefCell::default(),
        writes: RefCell::default(),
        targets: RefCell::default(),
        mutation_context: RefCell::new(Js::Undefined),
        limit_paused: std::cell::Cell::new(false),
        in_expression_call: std::cell::Cell::new(0),
        judging_arrival: std::cell::Cell::new(0),
        pending_suspensions: RefCell::default(),
        source_reads: RefCell::default(),
        positions: RefCell::default(),
        body_reads: Default::default(),
        extraction_sites: RefCell::default(),
        reply_digests: std::cell::Cell::new(0),
        extract_calls: Default::default(),
        unfetched_files: RefCell::default(),
        log_lines: RefCell::default(),
        file_scope: RefCell::default(),
        library_scopes: RefCell::default(),
        call_sites: RefCell::default(),
        slot_paths: RefCell::default(),
        prepared: Default::default(),
        boundaries: RefCell::default(),
        write_order: RefCell::default(),
        held_locks: RefCell::default(),
        forked: std::cell::Cell::new(false),
        gates: RefCell::default(),
        write_keys: RefCell::default(),
        resolutions: RefCell::default(),
        deferred_race_frames: RefCell::default(),
        call_stack: RefCell::default(),
        check_report: RefCell::default(),
        wire: crate::env::Wire::default(),
        stored_sources: RefCell::default(),
        meter: Default::default(),
        event_waits: RefCell::default(),
        reentered_await: RefCell::default(),
    };
    body(&mut run)
}
