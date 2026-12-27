//! One engine segment, driven natively: the Rust movement engine
//! (crates/movement-engine) linked into this binary, its requests served
//! from the local run host. A port of the TypeScript host's shim
//! (movement-engine `movement_engine/rust_engine.ts` drives the segment,
//! `rust_host.ts` routes each request), over the same JSON texts the WASM
//! boundary carries (`abi.rs`), so the engine sees exactly what it sees
//! there: the segment input, each answer as `{value}`, `{}` or `{error}`, and
//! each step out as the sorted JSON the artifact writes.
//!
//! Every request the engine issues is served concurrently; every answer
//! already settled is handed over before any request it leads to is served
//! (the TypeScript shim's settle queue).

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};

use serde_json::{Value as Json, json};

use crate::documents::Documents;
use crate::file_ref::{descriptor_of, field_type_of, files_at_type, owner_of, Owner};
use crate::json::{Js, Obj};
use crate::obj;
use crate::remote::{ADAPTER_METHODS, SegmentAdapters, WRITE_METHODS};
use crate::run_host::{cancel_subtrees, is_ancestor_or_self, save_source, settle_if_cancel_requested};
use crate::backend::RunHostStore;
use crate::store::{HeldJoin, HeldPark, HeldRace, ParkKind, RunSettle, SETTLE_RACE_WORK_KIND, SegmentCommit, StoreError};
use crate::store_wire::Wire as _;
use crate::waits::{Noted, OpenWait};
use crate::wire::{Hv, Wire, js_of_json, json_of_js};
use module_wire::envelope::{CREDENTIAL_REFUSED_CODE, WRITE_MAY_HAVE_APPLIED_CODE, WRITE_NOT_APPLIED_CODE};

/// The host methods this host serves, by path: the engine asks an optional
/// one only of a host that lists it. A cost-cap pause record (`commitLimitPause`) is not served: a run
/// that meets the cap is parked all the same, as a suspended run (`commitSuspension`).
const SERVES: &[&str] = &[
    "segment.open",
    "segment.close",
    "adapters.resolve",
    "adapters.call",
    "llm.extractCall.call",
    "llm.transforms.invoke",
    "llm.transforms.answer",
    "llm.arbitrateEntities",
    "park.sink.recordJoin",
    "park.sink.commitTimerPark",
    "park.sink.commitAwaitPark",
    "park.sink.decrementJoin",
    "park.sink.persistBranchExport",
    "park.sink.collectBranchExports",
    "park.sink.cancelSubtrees",
    "park.sink.commitSuspension",
    "park.wake",
    "park.waits.mark",
    "park.waits.open",
    "park.waits.arrivals",
    "park.waits.note",
    "park.sources.save",
    "park.sources.load",
    "park.bindings.record",
    "park.bindings.findBoundCounterpart",
    "park.bindings.delete",
    "control.cancel.cancelled",
    "control.cancel.cancelledNow",
    "files.resolveFileText",
    "files.render",
    "locks.acquire",
    "locks.release",
    "trace.append",
    "clock.now",
    "ids.mint",
];

/// A `fire`'s answer, in the order its files make necessary: an answer needing no run (a run the fire already
/// started, a refusal) comes before anything is fetched or stored, so a fire that already ran stores nothing;
/// otherwise `store` makes the arguments the fired run is to be handed, and only then is the run started.
async fn fire_answered(fires: &dyn FireRuns, request: &FireRequest<'_>, store: impl AsyncFnOnce() -> Result<Vec<Js>, crate::fire_files::Stop>, still_held: &dyn Fn() -> bool, stopped: &dyn Fn() -> bool) -> Result<FireAnswer, crate::fire_files::Stop> {
    if let Some(answer) = fires.answered_without_starting(request)? {
        return Ok(answer);
    }
    let args = store().await?;
    // Storing can take minutes: a stretch whose lease went meanwhile starts nothing.
    if !still_held() {
        return Err(crate::fire_files::Stop::LeaseLost);
    }
    // The fetches may have ended inside the grace a stopped segment gives what is in flight.
    if stopped() {
        return Err(crate::fire_files::Stop::SegmentStopped);
    }
    Ok(fires.fire(&FireRequest { args: &args, ..*request })?)
}

/// What a `fire` asks of the host (`runs.fire`, docs/contracts/host-families.md).
#[derive(Clone, Copy)]
pub struct FireRequest<'a> {
    /// The file that declares the function, as an import names it; None:
    /// the firing run's own file.
    pub file: Option<&'a str>,
    /// The function as its file declares it.
    pub function: &'a str,
    /// Reached through an import of the file the fire is written in, so it
    /// must be exported.
    pub imported: bool,
    /// One saved descriptor per parameter, in order, as a run keeps them:
    /// read off the firing segment's wire, so a file is its descriptor (as
    /// in a park state), never that segment's handle.
    pub args: &'a [Js],
    /// The statement's address in the firing run: the same each time the
    /// stretch that holds it runs again.
    pub key: &'a str,
}

/// How a `fire` is answered.
pub enum FireAnswer {
    /// The run it started, or one an earlier attempt of the same fire started.
    Started(String),
    /// No run is started; the message is for the author.
    Refused(FireRefused, String),
}

/// Why a `fire` starts no run (the answer's `refused`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FireRefused {
    Cap,
    Missing,
    Misfit,
}

impl FireRefused {
    fn word(self) -> &'static str {
        match self {
            FireRefused::Cap => "cap",
            FireRefused::Missing => "missing",
            FireRefused::Misfit => "misfit",
        }
    }
}

/// What starts the runs a segment's `fire`s ask for (crate::runs). A
/// segment without one does not serve `runs.fire`.
pub trait FireRuns {
    /// The answer a `fire` has before any run is started or file stored: the
    /// run an earlier attempt already started, or a refusal. None when a run
    /// is to start. An error fails the firing run with it.
    fn answered_without_starting(&self, request: &FireRequest<'_>) -> Result<Option<FireAnswer>, String>;

    /// The run `request` starts, or why none is started. An error fails the
    /// firing run with it.
    fn fire(&self, request: &FireRequest<'_>) -> Result<FireAnswer, String>;
}

/// The trace entry kinds the engine appends (`traceEntry`): today's, and
/// those a recording option adds (docs/contracts/run-trace.md).
const TRACE_KINDS: &[&str] = &[
    "gate",
    "warning",
    "block",
    "read",
    "ai",
    "extraction",
    "plugin",
    "chunks",
    "random",
    "field_miss",
    "recording",
    "statement",
    "assign",
    "call",
    "return",
    "write",
    "fired",
    "failure",
    "parked",
    "values_left_out",
];

/// What a segment is entered as (`Resumption`).
pub enum Entry {
    /// A fresh firing.
    Run,
    /// The parked leaf at `address` resumed: re-entered, or stepped past.
    Resume { address: String, state: Js, reenter: bool },
    /// A race a batch resume deferred, settled.
    Settle { state: Js, frame_address: String },
    /// No function runs: the hops of a listen's plan are walked off its
    /// connection, and the records they land on are read (`read_positions`),
    /// the walk stopping once its last hop lands on more than `limit`.
    Walk { connection: String, hops: Vec<movement_parser::listen_plan::PlanHop>, limit: Option<usize> },
}

/// What a segment runs: the run's facts and how it is entered.
pub struct SegmentInput<'a> {
    pub source: &'a str,
    pub language_version: &'a str,
    /// The function the segment runs; None for a walk, which runs none.
    pub movement_name: Option<&'a str>,
    /// The trigger event, as data.
    pub event: &'a Js,
    /// A run a `fire` started: its function's arguments, in order, each a
    /// saved descriptor as the run keeps it (its files their descriptors);
    /// written onto the eval wire for the engine's `args`. None for a run an
    /// event started.
    pub args: Option<&'a [Js]>,
    pub fired_at: &'a str,
    /// The run's seed, kept with it as its instant is (crate::runs); None
    /// for a run kept before runs had one, and for a walk, which draws nothing.
    pub seed: Option<u64>,
    pub catalog: &'a Js,
    pub dry_run: bool,
    /// The arrival log's mark the delivery that started the run carried: a
    /// fresh firing's trigger record entered there (crate::waits).
    pub trigger_mark: Option<i64>,
    pub entry: Entry,
    /// The run's cost cap in microdollars (lf.yaml's `maxRunCostUsd`); None: no cap.
    pub cost_cap_microdollars: Option<f64>,
    /// What the trace records (docs/contracts/run-trace.md); None: the
    /// trace as it was before recording existed.
    pub recording: Option<&'a Js>,
}

/// What a segment that ran came to.
pub struct Ran {
    pub writes: usize,
    /// Each write the segment made, as the run's history lists it (`write_summary`).
    pub write_records: Vec<Js>,
    pub parked_address: Option<String>,
    pub cancelled: bool,
    pub deferred_race_frames: Vec<String>,
    /// A rehearsal's captured writes.
    pub captured: Vec<Js>,
    /// What the movement returned, as the run's history keeps it
    /// (crate::returned), when its body returned in this segment.
    pub returned: Option<Js>,
}

/// Why a segment did not run to a result.
pub enum Ended {
    /// The run failed (`runFailureCause(error)`).
    Failed(RunFailure),
    /// A fenced write found the run's lease gone.
    LeaseLost,
}

/// What a run failed with: its message, and, when it failed on a write the
/// module said failed, whether that write was applied.
pub struct RunFailure {
    pub message: String,
    pub write: Option<WriteOutcome>,
    /// The refusal the failing write was met with, when its module sent one.
    pub refused: Option<WriteRefused>,
}

impl From<String> for RunFailure {
    fn from(message: String) -> RunFailure {
        RunFailure { message, write: None, refused: None }
    }
}

/// Whether a write that failed was applied, as its module said: a person
/// deciding whether running again is safe needs to know.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteOutcome {
    /// The vendor refused it or never received it: running again cannot apply it twice.
    NotApplied,
    /// It may have been applied: running again may apply it twice.
    MayHaveApplied,
}

impl WriteOutcome {
    /// The kind of a failed call, from its method and the module's error code.
    pub fn of(method: &str, code: Option<&str>) -> Option<WriteOutcome> {
        match code? {
            WRITE_NOT_APPLIED_CODE => Some(WriteOutcome::NotApplied),
            WRITE_MAY_HAVE_APPLIED_CODE => Some(WriteOutcome::MayHaveApplied),
            // The vendor refused the credential, so nothing was applied.
            CREDENTIAL_REFUSED_CODE | "unauthorized" if WRITE_METHODS.contains(&method) => Some(WriteOutcome::NotApplied),
            _ => None,
        }
    }

    /// The kind of a failed call: as the module's own code says, else, for a write that reached its
    /// module and ended without the module's answer, that it may have been applied.
    pub fn of_failed(method: &str, failed: &crate::remote::CallFailure) -> Option<WriteOutcome> {
        // A write the run's limit stopped: applied only if a request of it went out first.
        if let crate::remote::CallFailure::RequestLimit { sent, .. } = failed {
            let outcome = if *sent { WriteOutcome::MayHaveApplied } else { WriteOutcome::NotApplied };
            return WRITE_METHODS.contains(&method).then_some(outcome);
        }
        let unanswered_write = failed.unanswered() && WRITE_METHODS.contains(&method);
        WriteOutcome::of(method, failed.code()).or(unanswered_write.then_some(WriteOutcome::MayHaveApplied))
    }

    /// As a run's JSON spells it (`writeFailed`).
    pub fn json_name(self) -> &'static str {
        match self {
            WriteOutcome::NotApplied => "notApplied",
            WriteOutcome::MayHaveApplied => "mayHaveApplied",
        }
    }

    /// The kind a run's stored outcome names.
    pub fn from_json_name(name: &str) -> Option<WriteOutcome> {
        [WriteOutcome::NotApplied, WriteOutcome::MayHaveApplied].into_iter().find(|kind| kind.json_name() == name)
    }
}

/// The refusal a module met a write with, as a failed run reports it
/// (`writeRefused`): the kind it named, and the record type written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WriteRefused {
    pub kind: String,
    pub record_type: String,
}

/// What a failed call says of the write it was.
#[derive(Clone, Copy)]
pub struct FailedWrite<'a> {
    pub write: Option<WriteOutcome>,
    pub refusal_kind: Option<&'a str>,
    pub record_type: Option<&'a str>,
}

impl WriteRefused {
    pub fn js(&self) -> Js {
        Js::Obj(obj! { "kind" => Js::str(&self.kind), "recordType" => Js::str(&self.record_type) })
    }

    /// The refusal of a failed call, when the call created or updated a record
    /// (a refusal names a kind the record type declares; another call that
    /// carries a record type is not a write of one).
    pub fn of_call(method: &str, failed: FailedWrite) -> Option<WriteRefused> {
        match (method, failed) {
            ("createRecord" | "updateRecord", FailedWrite { write: Some(WriteOutcome::NotApplied), refusal_kind: Some(kind), record_type: Some(record_type) }) => {
                Some(WriteRefused { kind: kind.to_string(), record_type: record_type.to_string() })
            }
            _ => None,
        }
    }

    /// `writeRefused` as a settled outcome keeps it.
    pub fn of_outcome(outcome: &Js) -> Option<WriteRefused> {
        let refused = outcome.get("writeRefused")?;
        Some(WriteRefused { kind: refused.get("kind")?.as_str()?.to_string(), record_type: refused.get("recordType")?.as_str()?.to_string() })
    }
}

/// A host call that failed: what the engine is answered with, and what the
/// run fails with if the engine fails it.
struct HostFailure {
    message: String,
    name: Option<String>,
    lease_lost: bool,
    /// A failed write's outcome, as its module said it.
    write: Option<WriteOutcome>,
    refused: Option<WriteRefused>,
}

/// A fault in this host itself: the run fails, the engine is never answered.
struct Fault(String);

impl From<String> for Fault {
    fn from(message: String) -> Fault {
        Fault(message)
    }
}

/// What the host serves a segment from.
pub struct SegmentHost<'s> {
    pub segment_id: String,
    pub run_id: String,
    pub fence: Option<String>,
    pub store: &'s dyn RunHostStore,
    pub adapters: SegmentAdapters<'s>,
    pub documents: &'s Documents,
    wire: RefCell<Wire>,
    positions: RefCell<HashMap<i64, Hv>>,
    host_errors: RefCell<Vec<HostFailure>>,
    cancelled: Cell<bool>,
    lock_tokens: RefCell<HashMap<String, Vec<String>>>,
    next_lock: Cell<u64>,
    /// What the segment's priced calls spent, by cost source: the engine
    /// reports the same lines from its own ledger, and they must agree.
    spent: RefCell<BTreeMap<String, f64>>,
    /// What the model calls a judge asked cost when they ended after its answer (crate::llm_calls):
    /// the run's too, added at the segment's end, outside the engine's ledger.
    late: std::rc::Rc<crate::llm_calls::LateCharges>,
    /// The address each wait this segment parked on is parked at.
    parked_waits: RefCell<HashMap<String, String>>,
    /// A pure plugin's answer this segment asked could not be got: the
    /// waits it parks on are woken to judge again once its host may answer.
    host_unreachable: Cell<bool>,
    /// The leaf this segment resumed, when it resumed one: its notes are
    /// kept with the leaf's end (crate::waits::Noted::leaf).
    resumed_leaf: Option<String>,
    /// That leaf's state: a race its arm wins is owed from it.
    resumed_state: Option<Js>,
    /// The race this segment settles, when it settles one: no longer owed
    /// once its commit is kept.
    settling_race: Option<String>,
    /// The writes that move the run on, kept in one write at the end.
    held: RefCell<Held>,
    /// Its trace is kept with its run's; a read with no run row
    /// (`read_positions`) keeps none.
    keeps_trace: bool,
    fires: Option<&'s dyn FireRuns>,
    /// When `drive` stops the segment, and the limit that set it: a route that goes on past it
    /// (a `fire` storing its files) asks, so it starts nothing a stopped segment cannot own.
    stops_at: Cell<Option<(tokio::time::Instant, std::time::Duration)>>,
}

/// What a segment holds back until its end (`commit`): its parks, its
/// join counts, and (by its leaf) the end of the leaf it resumed. A segment
/// that dies before then has moved the run nowhere, so the leaf it resumed
/// is resumed again. A branch's exports, a join's decrement and a race's
/// withdrawn arms are written at once: the engine reads them back within
/// the segment, and a resume that runs the same way again writes them alike.
#[derive(Default)]
struct Held {
    /// Each frame's pending count, by frame address; the last recorded stands.
    joins: Vec<(String, i64)>,
    parks: Vec<Parked>,
}

/// A park held by the segment.
struct Parked {
    address: String,
    state: Js,
    kind: HeldKind,
}

/// What wakes a held park: crate::store::ParkKind, owned.
enum HeldKind {
    Timer { wake_at: String },
    Wait { wait_id: String },
    Limit,
}

impl Parked {
    fn held(&self) -> HeldPark<'_> {
        let kind = match &self.kind {
            HeldKind::Timer { wake_at } => ParkKind::Timer { wake_at },
            HeldKind::Wait { wait_id } => ParkKind::Wait { wait_id },
            HeldKind::Limit => ParkKind::Limit,
        };
        HeldPark { address: &self.address, state: &self.state, kind }
    }
}

impl<'s> SegmentHost<'s> {
    /// The run a file this host stores for the program is recorded under: a read with no run row stores for none.
    fn stores_for_run(&self) -> Option<&str> {
        self.keeps_trace.then_some(self.run_id.as_str())
    }

    pub fn new(input: SegmentHostParts<'s>) -> SegmentHost<'s> {
        SegmentHost {
            segment_id: input.segment_id,
            run_id: input.run_id,
            fence: input.fence,
            store: input.store,
            adapters: input.adapters,
            documents: input.documents,
            wire: RefCell::new(Wire::default()),
            positions: RefCell::new(HashMap::new()),
            host_errors: RefCell::new(Vec::new()),
            cancelled: Cell::new(false),
            stops_at: Cell::new(None),
            lock_tokens: RefCell::new(HashMap::new()),
            next_lock: Cell::new(0),
            spent: RefCell::new(BTreeMap::new()),
            late: std::rc::Rc::default(),
            parked_waits: RefCell::new(HashMap::new()),
            host_unreachable: Cell::new(false),
            resumed_leaf: input.resumed_leaf,
            resumed_state: input.resumed_state,
            settling_race: input.settling_race,
            held: RefCell::new(Held::default()),
            keeps_trace: input.keeps_trace,
            fires: input.fires,
        }
    }

    /// Hold a park until the segment's end.
    fn hold(&self, address: &str, state: Js, kind: HeldKind) {
        if let HeldKind::Wait { wait_id } = &kind {
            self.parked_waits.borrow_mut().insert(wait_id.clone(), address.to_string());
        }
        self.held.borrow_mut().parks.push(Parked { address: address.to_string(), state, kind });
    }

    /// Withdraw what the segment holds at or below each of `subtrees`, as
    /// `cancel_subtrees` withdraws what is kept, `exclude` spared.
    fn withdraw_held(&self, subtrees: &[String], exclude: Option<&str>) {
        let under = |address: &str| Some(address) != exclude && subtrees.iter().any(|prefix| is_ancestor_or_self(prefix, address));
        let mut held = self.held.borrow_mut();
        held.parks.retain(|park| !under(&park.address));
        held.joins.retain(|(frame, _)| !under(frame));
        self.parked_waits.borrow_mut().retain(|_, address| !under(address));
    }

    /// Whether the segment holds a park or a join: the run has somewhere
    /// left to go from it.
    pub fn holds_progress(&self) -> bool {
        let held = self.held.borrow();
        !held.parks.is_empty() || !held.joins.is_empty()
    }

    /// Let go of the parks and joins the segment holds: a segment that
    /// fails its run keeps none of them.
    pub fn discard_progress(&self) {
        *self.held.borrow_mut() = Held::default();
        self.parked_waits.borrow_mut().clear();
    }

    /// Charge a priced call's cost lines to the segment's account.
    fn charge(&self, cost: Option<&Js>) {
        add_cost(&mut self.spent.borrow_mut(), cost);
    }
}

/// `cost`'s lines added to `spent`, by source.
fn add_cost(spent: &mut BTreeMap<String, f64>, cost: Option<&Js>) {
    for line in cost.and_then(Js::as_array).into_iter().flatten() {
        if let (Some(source), Some(Js::Num(microdollars))) = (line.get("source").and_then(Js::as_str), line.get("microdollars")) {
            // A malformed line charges nothing, as an adapter's are dropped (crate::protocol).
            if let Some(Ok(microdollars)) = microdollars.as_f64().map(crate::remote_slots::cost_line_microdollars) {
                *spent.entry(source.to_string()).or_insert(0.0) += microdollars;
            }
        }
    }
}

pub struct SegmentHostParts<'s> {
    pub segment_id: String,
    pub run_id: String,
    pub fence: Option<String>,
    pub store: &'s dyn RunHostStore,
    pub adapters: SegmentAdapters<'s>,
    pub documents: &'s Documents,
    /// The leaf the segment resumes, when it resumes one, and its state.
    pub resumed_leaf: Option<String>,
    pub resumed_state: Option<Js>,
    /// The race the segment settles, when it settles one.
    pub settling_race: Option<String>,
    /// Its trace is kept under `run_id`: false for a read that has no run.
    pub keeps_trace: bool,
    /// What starts the runs its `fire`s ask for; None for a read that has no run.
    pub fires: Option<&'s dyn FireRuns>,
}

/// A number from the environment, positive and finite, else `default`.
fn knob(name: &str, default: f64) -> f64 {
    std::env::var(name).ok().and_then(|v| v.trim().parse::<f64>().ok()).filter(|n| n.is_finite() && *n > 0.0).unwrap_or(default)
}

/// The segment's input text (`segmentInput`).
fn input_text(host: &SegmentHost<'_>, input: &SegmentInput<'_>) -> Result<String, String> {
    let mut wire = host.wire.borrow_mut();
    let event = wire.write(&Hv::of_js(input.event));
    let mut segment = serde_json::Map::new();
    segment.insert("entry".into(), json!(if matches!(input.entry, Entry::Walk { .. }) { "walk" } else { "segment" }));
    if input.dry_run {
        segment.insert("dryRun".into(), json!(true));
    }
    let (state, reenter, settle) = match &input.entry {
        Entry::Run | Entry::Walk { .. } => (None, false, None),
        Entry::Resume { state, reenter, .. } => (Some(state), *reenter, None),
        Entry::Settle { state, frame_address } => (Some(state), false, Some(frame_address)),
    };
    if let Some(state) = state {
        // A parked state's files are made host-side, in the segment's file
        // table: the engine is handed their handles, never their descriptors.
        let mut state = Hv::of_js(state);
        crate::park_files::in_park_state(&mut wire, &mut state);
        let mut resume = serde_json::Map::new();
        resume.insert("state".into(), wire.write(&state));
        if reenter {
            resume.insert("reenter".into(), json!(true));
        }
        if matches!(input.entry, Entry::Resume { .. }) {
            resume.insert("deferRaceSettlement".into(), json!(true));
        }
        segment.insert("resume".into(), Json::Object(resume));
    }
    if let (Entry::Run, Some(mark)) = (&input.entry, input.trigger_mark) {
        segment.insert("triggerMark".into(), json!(mark));
    }
    if let Some(recording) = input.recording {
        segment.insert("recording".into(), json_of_js(recording));
    }
    if let Some(frame_address) = settle {
        segment.insert("settle".into(), json!({ "frameAddress": frame_address }));
    }
    if let Entry::Walk { connection, hops, limit } = &input.entry {
        segment.insert("connection".into(), json!(connection));
        segment.insert("hops".into(), serde_json::to_value(hops).map_err(|e| e.to_string())?);
        if let Some(limit) = limit {
            segment.insert("limit".into(), json!(limit));
        }
    }
    segment.insert("source".into(), json!(input.source));
    segment.insert("nativeCheck".into(), json!(true));
    segment.insert("checkCache".into(), crate::check_cache::handed(input.source, input.language_version));
    segment.insert("snapshotModels".into(), input.catalog.get("models").map(json_of_js).unwrap_or(Json::Null));
    segment.insert("languageVersion".into(), json!(input.language_version));
    if let Some(movement_name) = input.movement_name {
        segment.insert("movementName".into(), json!(movement_name));
    }
    segment.insert("event".into(), event);
    if let Some(args) = input.args {
        segment.insert("args".into(), Json::Array(crate::park_files::fire_args_on_wire(&mut wire, args)));
    }
    segment.insert("segmentId".into(), json!(host.segment_id));
    let credential_ids: serde_json::Map<String, Json> = input
        .catalog
        .get("credentials")
        .and_then(|c| match c {
            Js::Obj(map) => Some(map.keys().map(|name| (name.clone(), json!(name))).collect()),
            _ => None,
        })
        .unwrap_or_default();
    segment.insert("credentialIds".into(), Json::Object(credential_ids));
    // What the run spent before this segment, against its cap: the engine
    // refuses the priced call that would take it over.
    let prior = host.store.run_spent(&host.run_id).map_err(|e| e.to_string())?;
    let mut spend = json!({ "priorMicrodollars": prior, "capBaselineMicrodollars": 0 });
    if let Some(cap) = input.cost_cap_microdollars {
        spend["capMicrodollars"] = json!(cap);
    }
    segment.insert("spend".into(), spend);
    segment.insert("now".into(), json!(input.fired_at));
    if let Some(seed) = input.seed {
        segment.insert("seed".into(), json!(seed));
    }
    let mut serves = SERVES.to_vec();
    if host.fires.is_some() {
        serves.push("runs.fire");
    }
    segment.insert("serves".into(), json!(serves));
    segment.insert("recordsReturned".into(), json!(true));
    segment.insert("extractionFileChars".into(), json!(knob("EXTRACTION_FILE_CHARS", 50_000.0)));
    segment.insert("maxCallDepth".into(), json!(max_call_depth()?));
    segment.insert("limits".into(), segment_limits()?);
    segment.insert("extractionTiers".into(), json!({}));
    // The catalog last, as text: its maps are read in their own order.
    let mut catalog = match input.catalog {
        Js::Obj(map) => map.clone(),
        _ => return Err("the catalog snapshot is not an object".into()),
    };
    catalog.insert("models".into(), Js::strings(crate::models::run_chat_models(input.catalog)));
    let head = Json::Object(segment).to_string();
    Ok(format!("{},\"catalog\":{}}}", &head[..head.len() - 1], Js::Obj(catalog).to_json()))
}

/// Run one segment to its result. What it holds is kept only by its
/// `commit`, which its caller makes once it knows where the run stands.
pub async fn run_segment(host: &SegmentHost<'_>, input: SegmentInput<'_>) -> Result<Ran, Ended> {
    let text = input_text(host, &input).map_err(|message| Ended::Failed(message.into()))?;
    let wall_clock = segment_wall_clock().map_err(|message| Ended::Failed(message.into()))?;
    let done = drive(host, &text, wall_clock).await;
    if let Ok(done) = &done {
        crate::check_cache::keep(&host.run_id, input.source, input.language_version, done);
    }
    // What it spent is the run's whatever the segment came to: the money is gone. So are the requests it made:
    // the next segment of the run starts from the total.
    let spent: f64 = host.spent.borrow().values().sum::<f64>() + host.late.close() as f64;
    let requests = host.adapters.origin().run_requests().map_or(0, |requests| requests.made_here());
    add_run_totals(host.store, &host.run_id, RunTotals { spent, requests }).map_err(|message| Ended::Failed(message.into()))?;
    match done {
        Ok(done) => read_result(host, &done),
        Err(Fault(message)) => Err(Ended::Failed(message.into())),
    }
}

/// What one segment adds to its run's account.
struct RunTotals {
    spent: f64,
    requests: u64,
}

/// Each total is added whether or not the other's add failed; every failure is reported.
fn add_run_totals(store: &dyn RunHostStore, run_id: &str, totals: RunTotals) -> Result<(), String> {
    let spend = (totals.spent > 0.0).then(|| store.add_run_spend(run_id, totals.spent));
    let requests = (totals.requests > 0).then(|| store.add_run_requests(run_id, totals.requests));
    let failures: Vec<String> = [spend, requests].into_iter().flatten().filter_map(Result::err).map(|e| e.to_string()).collect();
    match failures.is_empty() {
        true => Ok(()),
        false => Err(failures.join("; ")),
    }
}

/// Walk a listen's hops (`Entry::Walk`), with no run row and nothing
/// committed: the records they land on, each its position (`{adapterType,
/// recordType, identity: {recordId, data}}`). A walk that fails says why
/// instead.
pub async fn read_positions(host: &SegmentHost<'_>, input: SegmentInput<'_>) -> Result<Walked, String> {
    let text = input_text(host, &input)?;
    let wall_clock = segment_wall_clock()?;
    let done = drive(host, &text, wall_clock).await.map_err(|Fault(message)| message)?;
    crate::check_cache::keep(&host.run_id, input.source, input.language_version, &done);
    if let Some(error) = done.get("thrown") {
        return Err(match failure_of(host, error) {
            Ended::Failed(failure) => failure.message,
            Ended::LeaseLost => "its lease was lost".to_string(),
        });
    }
    let undecoded = || format!("the Rust engine finished with {done}, which this host does not decode");
    let result = done.get("result").ok_or_else(undecoded)?;
    let positions = |level: &serde_json::Value| match host.wire.borrow_mut().read(level)?.js() {
        Js::Arr(positions) => Ok(positions),
        other => Err(format!("the walk answered {}, not the positions it landed on", other.to_json())),
    };
    let landed = positions(result.get("landed").ok_or_else(undecoded)?)?;
    let along = result.get("along").and_then(serde_json::Value::as_array).ok_or_else(undecoded)?.iter().map(positions).collect::<Result<_, _>>()?;
    Ok(Walked { landed, along })
}

/// What a walk with no run landed on (`read_positions`).
pub struct Walked {
    /// The positions its last hop landed on.
    pub landed: Vec<Js>,
    /// For each hop before its last, the positions that hop landed on.
    pub along: Vec<Vec<Js>>,
}

#[cfg(test)]
thread_local! {
    /// The next segment to reach its commit dies there, before it, as a
    /// process killed then would: nothing it held is written, and its
    /// drain leaves every row (a lost lease).
    pub(crate) static DIES_BEFORE_COMMIT: Cell<bool> = const { Cell::new(false) };
    /// The n-th segment from now to make its commit dies right after it
    /// (0: none): what the commit wrote stands, and nothing after it runs.
    pub(crate) static DIES_AFTER_COMMIT: Cell<u32> = const { Cell::new(0) };
    /// Armed, the next segment to reach its commit finds its run taken over
    /// just before it, as another process would take it: its lease released
    /// and claimed again under another token (kept here, for the test to
    /// release). The fenced commit then writes nothing.
    pub(crate) static TAKEN_OVER_BEFORE_COMMIT: RefCell<TakeOver> = const { RefCell::new(TakeOver::No) };
}

#[cfg(test)]
#[derive(Debug, PartialEq)]
pub(crate) enum TakeOver {
    No,
    Armed,
    /// The other process's lease token.
    Took(String),
}

#[cfg(test)]
fn take_over_if_armed(host: &SegmentHost<'_>) {
    TAKEN_OVER_BEFORE_COMMIT.with(|taken| {
        if *taken.borrow() != TakeOver::Armed {
            return;
        }
        let fence = host.fence.as_deref().expect("a segment that is taken over holds the run's lease");
        host.store.release_lease(&host.run_id, fence).unwrap();
        let theirs = host.store.claim_lease(&host.run_id, crate::run_host::RUN_LEASE_TTL_MS).unwrap().expect("the released lease is free");
        *taken.borrow_mut() = TakeOver::Took(theirs);
    });
}

/// The segment's held writes and where they leave the run (`settle`), kept
/// in one fenced write: its join counts, its parks, the end of the leaf it
/// resumed, the races its arm won and left to the run to settle
/// (`owed_races`, by frame), the race it settled, and the run's settle. In
/// that write the store queues a wake for each wait it parks whose arrivals
/// are unread: what arrived after the engine's last read, or what it read
/// without judging. A segment that holds nothing, resumed no leaf and
/// settled no race has only the settle to write.
pub fn commit(host: &SegmentHost<'_>, settle: Option<RunSettle<'_>>, owed_races: &[String]) -> Result<(), Ended> {
    #[cfg(test)]
    if DIES_BEFORE_COMMIT.with(|dies| dies.replace(false)) {
        return Err(Ended::LeaseLost);
    }
    #[cfg(test)]
    take_over_if_armed(host);
    write_commit(host, settle, owed_races)?;
    #[cfg(test)]
    if DIES_AFTER_COMMIT.with(|dies| dies.get() > 0 && dies.replace(dies.get() - 1) == 1) {
        return Err(Ended::LeaseLost);
    }
    Ok(())
}

fn write_commit(host: &SegmentHost<'_>, settle: Option<RunSettle<'_>>, owed_races: &[String]) -> Result<(), Ended> {
    let held = host.held.borrow();
    let resumed = host.resumed_leaf.as_deref();
    let settled_race = host.settling_race.as_deref();
    let store = host.store;
    let ended = |error: StoreError| match error {
        StoreError::LeaseLost { .. } => Ended::LeaseLost,
        other => Ended::Failed(other.to_string().into()),
    };
    let owed_races = match (&host.resumed_state, owed_races) {
        (_, []) => Vec::new(),
        (Some(state), owed) => owed.iter().map(|frame_address| HeldRace { frame_address, state }).collect(),
        (None, [frame, ..]) => return Err(Ended::Failed(format!("the race at {frame} was left to the run to settle by a segment that resumed no leaf to settle it from").into())),
    };
    if held.parks.is_empty() && held.joins.is_empty() && resumed.is_none() && settled_race.is_none() {
        return match settle {
            Some(RunSettle { status, outcome, at }) => store.settle_run(&host.run_id, status, outcome, at).map_err(ended),
            None => Ok(()),
        };
    }
    if let Some(leaf) = resumed
        && let Some(diverged) = replay_diverged(host, &held, leaf).map_err(ended)?
    {
        return Err(Ended::Failed(diverged.into()));
    }
    let team_id = store.tenant();
    let commit = SegmentCommit {
        run_id: &host.run_id,
        team_id,
        fence: host.fence.as_deref(),
        resumed,
        joins: held.joins.iter().map(|(frame_address, pending)| HeldJoin { frame_address, pending: *pending }).collect(),
        parks: held.parks.iter().map(Parked::held).collect(),
        settle,
        owed_races,
        settled_race,
    };
    let wakes = store.commit_segment(&commit).map_err(ended)?;
    for park in &held.parks {
        if let HeldKind::Timer { wake_at } = &park.kind {
            crate::wake::queued("resume_timer", Some(wake_at));
        }
    }
    for _ in &wakes {
        crate::wake::queued("wake_await", None);
    }
    // A wait whose arrival the host could not judge is judged again a retry
    // from now, as a listen's waiting arrivals are; until then it stays parked.
    if host.host_unreachable.get() {
        let due = crate::store::iso(i64::try_from(crate::listen_replay::retry_every().as_millis()).unwrap_or(i64::MAX));
        for park in &held.parks {
            let HeldKind::Wait { wait_id } = &park.kind else { continue };
            let payload = Js::Obj(obj! { "waitId" => Js::str(wait_id), "runId" => Js::str(&host.run_id), "address" => Js::str(&park.address) });
            store.enqueue("wake_await", &format!("wake_await:host:{wait_id}"), &payload, Some(&due), None).map_err(ended)?;
            crate::wake::queued("wake_await", Some(&due));
        }
    }
    if !commit.owed_races.is_empty() {
        crate::wake::queued(SETTLE_RACE_WORK_KIND, None);
    }
    if !held.parks.is_empty() {
        // Never break the park path: a cancel that fails to settle here
        // settles at the run's next entry.
        let _ = settle_if_cancel_requested(store, &host.run_id, None);
    }
    Ok(())
}

/// A segment that resumed `leaf` and parks inside a branch whose exports
/// are already kept: an earlier attempt at this leaf finished that branch
/// (its exports written, its join decremented) and died before its
/// commit, and this attempt went another way (an adapter read or a clock
/// answered differently). The branch's join already counted it finished,
/// so the park could never close it: the run fails, naming where.
fn replay_diverged(host: &SegmentHost<'_>, held: &Held, leaf: &str) -> Result<Option<String>, StoreError> {
    if held.parks.is_empty() {
        return Ok(None);
    }
    let (store, run_id) = (host.store, host.run_id.as_str());
    let mut frames = store.frames(run_id)?;
    frames.extend(held.joins.iter().map(|(frame, _)| frame.clone()));
    frames.sort_unstable();
    frames.dedup();
    for park in &held.parks {
        for frame in frames.iter().filter(|frame| **frame != park.address && is_ancestor_or_self(frame, &park.address)) {
            for row in store.collect_branch_exports(run_id, frame)? {
                if row.branch_index >= 0 && row.branch_address != *frame && is_ancestor_or_self(&row.branch_address, &park.address) {
                    return Ok(Some(format!(
                        "the run's replay diverged from its first attempt at {}: resuming the leaf at {leaf}, an earlier attempt finished the branch {} and stopped before keeping its progress, and this attempt parks inside that branch instead",
                        park.address, row.branch_address
                    )));
                }
            }
        }
    }
    Ok(None)
}

type Served<'a> = Pin<Box<dyn Future<Output = (u32, Result<Json, Fault>)> + 'a>>;

/// How long the calls in flight when a segment's wall clock runs out have to
/// finish before a read or a model call still waiting is dropped.
const PAST_DEADLINE_GRACE: std::time::Duration = std::time::Duration::from_secs(5);

/// One request being served.
struct Serving<'a> {
    served: Served<'a>,
    /// It changes an external system, so it is never dropped mid-flight.
    writes: bool,
}

/// The requests in flight, polled together.
struct InFlight<'a> {
    futures: Vec<Serving<'a>>,
}

/// Whether the engine's request is an adapter call that changes the external.
fn writes_externally(request: &Json) -> bool {
    request.get("family").and_then(Json::as_str) == Some("adapters")
        && request.get("method").and_then(Json::as_str) == Some("call")
        && request.get("args").and_then(|args| args.get("method")).and_then(Json::as_str).is_some_and(|method| WRITE_METHODS.contains(&method))
}

impl<'a> InFlight<'a> {
    fn push(&mut self, writes: bool, served: Served<'a>) {
        self.futures.push(Serving { served, writes });
    }

    fn poll_any(&mut self, cx: &mut Context<'_>) -> Poll<(u32, Result<Json, Fault>)> {
        for i in 0..self.futures.len() {
            if let Poll::Ready(settled) = self.futures[i].served.as_mut().poll(cx) {
                // Kept in the order the engine made them: a request is first
                // polled after every one made before it, and its first poll
                // reads what it registers (adapters_call's positions), so a
                // call naming a position never runs ahead of the one sending it.
                drop(self.futures.remove(i));
                return Poll::Ready(settled);
            }
        }
        Poll::Pending
    }

    /// Past the deadline: what is in flight gets `grace` to finish, its
    /// answers unread. Then a read or a model call still waiting is dropped
    /// (it may be the very wait that overran), and a write is still awaited,
    /// so none is cut off half-sent or its outcome lost mid-flight.
    async fn stop(&mut self, grace: std::time::Duration) {
        let until = tokio::time::Instant::now() + grace;
        while !self.futures.is_empty() {
            if tokio::time::timeout_at(until, self.next()).await.is_err() {
                break;
            }
        }
        self.futures.retain(|serving| serving.writes);
        while !self.futures.is_empty() {
            let _ = self.next().await;
        }
    }

    async fn next(&mut self) -> (u32, Result<Json, Fault>) {
        std::future::poll_fn(|cx| self.poll_any(cx)).await
    }

    /// One already settled, without waiting.
    fn ready(&mut self) -> Option<(u32, Result<Json, Fault>)> {
        let mut cx = Context::from_waker(std::task::Waker::noop());
        match self.poll_any(&mut cx) {
            Poll::Ready(settled) => Some(settled),
            Poll::Pending => None,
        }
    }
}

/// The engine's step, as the artifact writes it: sorted JSON, its texts
/// out of the engine's form.
fn step_json(step: Result<movement_engine::executor::Step, movement_engine::executor::ProtocolError>, call: &str) -> Result<Json, Fault> {
    let step = step.map_err(|e| Fault(format!("the Rust engine refused {call}: {}", e.0)))?;
    movement_engine::with_room(|| {
        let bytes = movement_parser::util::form::external_bytes(movement_parser::to_sorted_json(&step));
        drop(step);
        // The engine holds what crosses to MAX_WIRE_NESTING, so what it writes
        // is bounded; serde_json's own limit of 128 is about a third of that.
        let mut reader = serde_json::Deserializer::from_slice(&bytes);
        reader.disable_recursion_limit();
        let read = serde::Deserialize::deserialize(&mut reader).and_then(|json: Json| reader.end().map(|()| json));
        read.map_err(|e| Fault(format!("the Rust engine's {call} is not JSON: {e}")))
    })
}

fn engine_call<T>(call: &str, body: impl FnOnce() -> T) -> Result<T, Fault> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)).map_err(|panic| {
        let message = panic.downcast_ref::<String>().cloned().or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
        Fault(format!("the Rust engine panicked in {call}: {message}"))
    })
}

fn wall_clock_fault(wall_clock: std::time::Duration) -> Fault {
    Fault(format!(
        "MOVENG_LIMIT_WALL_CLOCK: this segment took longer than {} seconds. The segment was stopped so one movement cannot exhaust its host; raise {WALL_CLOCK_ENV_VAR} if it legitimately needs longer.",
        wall_clock.as_secs()
    ))
}

impl SegmentHost<'_> {
    /// The segment's wall clock has run out: reads still in flight (a `fire`'s store of its files is one) are dropped when the grace ends, and a write already sent is waited for.
    fn stopped(&self) -> bool {
        self.stops_at.get().is_some_and(|(deadline, _)| tokio::time::Instant::now() >= deadline)
    }
}

/// `driveEngine`: start the segment, serve every request it issues, answer
/// each as it settles.
async fn drive(host: &SegmentHost<'_>, input: &str, wall_clock: std::time::Duration) -> Result<Json, Fault> {
    let deadline = tokio::time::Instant::now() + wall_clock;
    host.stops_at.set(Some((deadline, wall_clock)));
    host.adapters.reads_end_at(deadline + PAST_DEADLINE_GRACE);
    let past_deadline = || wall_clock_fault(wall_clock);
    let mut segment = engine_call("start", || movement_engine::begin(input))?.map_err(|e| Fault(format!("the Rust engine refused start: {}", e.0)))?;
    let mut step = step_json(engine_call("start", || segment.start())?, "start")?;
    let mut in_flight = InFlight { futures: Vec::new() };
    let result = loop {
        if let Some(done) = step.get("done") {
            break Ok(done.clone());
        }
        let pending = step.get("pending").and_then(Json::as_array).cloned().ok_or_else(|| Fault("the Rust engine's step is neither pending nor done".into()))?;
        for request in pending {
            let id = request.get("id").and_then(Json::as_u64).ok_or_else(|| Fault("a request from the Rust engine has no id".into()))? as u32;
            in_flight.push(writes_externally(&request), Box::pin(async move { (id, serve(host, &request).await) }));
        }
        if in_flight.futures.is_empty() {
            break Err(Fault("the Rust engine is waiting with no request in flight".into()));
        }
        if tokio::time::Instant::now() >= deadline {
            in_flight.stop(PAST_DEADLINE_GRACE).await;
            break Err(past_deadline());
        }
        let Ok(first) = tokio::time::timeout_at(deadline, in_flight.next()).await else {
            in_flight.stop(PAST_DEADLINE_GRACE).await;
            break Err(past_deadline());
        };
        let mut settled = Some(first);
        let mut next_pending = Vec::new();
        let mut finished = None;
        while let Some((id, answer)) = settled.take() {
            let answer = match answer {
                Ok(answer) => answer,
                Err(fault) => {
                    finished = Some(Err(fault));
                    break;
                }
            };
            let stepped = movement_engine::read_answer(&answer.to_string())
                .map_err(|e| Fault(format!("an answer the engine cannot read: {}", e.0)))
                .and_then(|read| engine_call("answer", || segment.answer(id, read)))
                .and_then(|step| step_json(step, &format!("answer {id}")));
            let stepped = match stepped {
                Ok(stepped) => stepped,
                Err(fault) => {
                    finished = Some(Err(fault));
                    break;
                }
            };
            if stepped.get("done").is_some() {
                finished = Some(Ok(stepped));
                break;
            }
            next_pending.extend(stepped.get("pending").and_then(Json::as_array).cloned().unwrap_or_default());
            settled = in_flight.ready();
        }
        match finished {
            Some(Ok(done)) => step = done,
            Some(Err(fault)) => break Err(fault),
            None => step = json!({ "pending": next_pending }),
        }
    };
    // Every request still in flight settles first: no host call outlives
    // the segment it named.
    while !in_flight.futures.is_empty() {
        let _ = in_flight.next().await;
    }
    drop(segment);
    result
}

/// The segment's `done`: its result, or the error the run failed with.
fn read_result(host: &SegmentHost<'_>, done: &Json) -> Result<Ran, Ended> {
    if let Some(reason) = done.get("refused").or_else(|| done.get("declined")).and_then(Json::as_str) {
        return Err(Ended::Failed(format!("the Rust engine does not run this movement ({reason})").into()));
    }
    let mut reported: BTreeMap<String, f64> = BTreeMap::new();
    for line in done.get("cost").and_then(Json::as_array).into_iter().flatten() {
        let (Some(source), Some(microdollars)) = (line.get("source").and_then(Json::as_str), line.get("microdollars").and_then(Json::as_f64)) else {
            return Err(Ended::Failed(String::from("a Rust engine cost line is {source, microdollars}").into()));
        };
        *reported.entry(source.to_string()).or_insert(0.0) += microdollars;
    }
    if reported != *host.spent.borrow() {
        return Err(Ended::Failed(format!(
            "the Rust engine reports spending {reported:?}, but its host charged {:?}",
            host.spent.borrow()
        )
        .into()));
    }
    let failure = done.get("thrown").or_else(|| done.get("failed").and_then(|f| f.get("error")));
    if let Some(error) = failure {
        return Err(failure_of(host, error));
    }
    let Some(result) = done.get("result") else {
        return Err(Ended::Failed(format!("the Rust engine finished with {done}, which this host does not decode").into()));
    };
    let write_records = match result.get("writes") {
        None => Vec::new(),
        Some(wire) => match host.wire.borrow_mut().read(wire) {
            Ok(Hv::List(items)) => items.iter().map(write_summary).collect(),
            _ => return Err(Ended::Failed(String::from("the Rust engine result writes are write records").into())),
        },
    };
    let parked = result.get("parked") == Some(&json!(true));
    // Only ever recorded, so a value that does not read is recorded as
    // unwritable rather than failing a run that completed.
    let returned = match (result.get("returned"), result.get("returnedUnwritable")) {
        (Some(wire), _) => Some(match host.wire.borrow_mut().read(wire) {
            Ok(value) => crate::returned::recorded(&value),
            Err(message) => crate::returned::unwritable(&message),
        }),
        (None, Some(why)) => Some(crate::returned::unwritable(why.as_str().unwrap_or_default())),
        (None, None) => None,
    };
    Ok(Ran {
        returned,
        writes: write_records.len(),
        write_records,
        parked_address: parked.then(|| result.get("parkedAddress").and_then(Json::as_str).unwrap_or_default().to_string()),
        cancelled: result.get("cancelled") == Some(&json!(true)),
        deferred_race_frames: result
            .get("deferredRaceFrames")
            .and_then(Json::as_array)
            .map(|frames| frames.iter().filter_map(Json::as_str).map(str::to_string).collect())
            .unwrap_or_default(),
        captured: host.adapters.captured.borrow().clone(),
    })
}

/// The most JSON of one write's values a run's history keeps.
const WRITTEN_VALUES_BYTES: usize = 2 * 1024;

/// One of the engine's write records as a run's history lists it: its
/// target (adapter, record type, record id), what was done (`create`,
/// `update`, `attach`, `noop`, `delete`, `link`, `unlink` or `match`),
/// whether it reached the system, the values it set, and the engine's note
/// on it, if any.
fn write_summary(record: &Hv) -> Js {
    let record = match record {
        Hv::Record { descriptor, .. } => descriptor.as_ref(),
        other => other,
    };
    let text = |key: &str| record.get(key).and_then(Hv::as_str).map_or(Js::Null, Js::str);
    let action = record.get("kind").or_else(|| record.get("outcome")).and_then(Hv::as_str).map_or(Js::Null, Js::str);
    let mut summary = obj! {
        "adapter" => text("adapterType"),
        "recordType" => text("recordType"),
        "recordId" => record.get("externalId").map_or(Js::Null, Hv::js),
        "action" => action,
        "committed" => Js::Bool(matches!(record.get("committed"), Some(Hv::Bool(true)))),
        "values" => record.get("writtenValues").map_or(Js::Obj(Obj::new()), |values| crate::returned::written(values, WRITTEN_VALUES_BYTES)),
    };
    if let Some(link) = record.get("link") {
        summary.insert("link".into(), link.js());
    }
    // What the engine says of how the write was decided (a judge that could
    // not be asked, so the record was created rather than merged).
    if let Some(note) = record.get("note").and_then(Hv::as_str) {
        summary.insert("note".into(), Js::str(&crate::returned::written_text(note, WRITTEN_VALUES_BYTES)));
    }
    Js::Obj(summary)
}

/// The error a run failed with, as its message: a host call's own failure
/// by the `ref` its answer carried, else the engine's.
fn failure_of(host: &SegmentHost<'_>, error: &Json) -> Ended {
    if let Some(reference) = error.get("hostError") {
        let errors = host.host_errors.borrow();
        return match reference.as_u64().and_then(|r| errors.get(r as usize)) {
            Some(failure) if failure.lease_lost => Ended::LeaseLost,
            Some(failure) => Ended::Failed(RunFailure { message: failure.message.clone(), write: failure.write, refused: failure.refused.clone() }),
            None => Ended::Failed(format!("the Rust engine failed with a host error this host never answered ({reference})").into()),
        };
    }
    // A refusal the run failed by name for (a kind its record type does not
    // declare): the engine's message, and what the refused call said of the write.
    let refusing = error.get("refusedBy").and_then(Json::as_u64).and_then(|r| host.host_errors.borrow().get(r as usize).map(|failure| (failure.write, failure.refused.clone())));
    let (write, refused) = refusing.unwrap_or_default();
    Ended::Failed(RunFailure { message: thrown_message(error), write, refused })
}

/// The message of the error the TypeScript engine would have thrown
/// (`thrownBy`): a `MovementEngineError`'s is its code, then its message.
fn thrown_message(error: &Json) -> String {
    let message = error.get("message").and_then(Json::as_str).unwrap_or_default();
    match error.get("class").and_then(Json::as_str) {
        Some("MovementEngineError") => format!("{}: {message}", error.get("code").and_then(Json::as_str).unwrap_or("MOVENG_ERROR")),
        Some("CallDepthExceeded") => {
            let limit = error.get("limit").and_then(Json::as_u64).unwrap_or_default();
            let chain: Vec<&str> = error.get("chain").and_then(Json::as_array).map(|c| c.iter().filter_map(Json::as_str).collect()).unwrap_or_default();
            format!(
                "MOVENG_CALL_DEPTH: call depth limit reached: '{}' would nest {} calls deep, and the limit set by {CALL_DEPTH_ENV_VAR} is {limit}. The run was stopped in case a recursion never reaches the case that ends it. If this run legitimately needs to go deeper, raise {CALL_DEPTH_ENV_VAR} in the server's environment.",
                describe_chain(&chain),
                chain.len().saturating_sub(1)
            )
        }
        // The cap met where a run cannot be parked (a run parks at a cap through `commitSuspension`, which
        // this host serves, so this answer is the exception). The run parks without the platform's pause
        // record, which `commitLimitPause` would keep and this host does not serve.
        Some("RunCostCapExceeded") => {
            let dollars = |key: &str| error.get(key).and_then(Json::as_f64).map(|m| format!("${:.2}", m / 1_000_000.0)).unwrap_or_else(|| "?".into());
            format!(
                "Run cost cap reached: this run has spent {} on model calls and paid services, and lf.yaml's maxRunCostUsd is {}. The run was stopped before its next priced call in case something was looping. If this run legitimately needs more, raise maxRunCostUsd (or remove it for no cap).",
                dollars("spentMicrodollars"),
                dollars("capMicrodollars")
            )
        }
        _ => message.to_string(),
    }
}

/// `describeChain`: a long chain shortened to its two ends.
fn describe_chain(chain: &[&str]) -> String {
    if chain.len() <= 12 {
        return chain.join(" → ");
    }
    let omitted = chain.len() - 10;
    let mut parts: Vec<String> = chain[..4].iter().map(|s| s.to_string()).collect();
    parts.push(format!("… {omitted} more …"));
    parts.extend(chain[chain.len() - 6..].iter().map(|s| s.to_string()));
    parts.join(" → ")
}

const CALL_DEPTH_ENV_VAR: &str = "MOVEMENT_MAX_CALL_DEPTH";

/// `maxCallDepth`: the deployment's limit, or 32.
fn max_call_depth() -> Result<u64, String> {
    Ok(positive_whole(CALL_DEPTH_ENV_VAR, "how many calls deep one movement run may nest", 32)?.unwrap_or(32))
}

/// The deployment's limits for one segment (movement_engine::limits), each
/// from the environment as the call depth is; an unset one is the engine's
/// default.
const LIMIT_ENV_VARS: &[(&str, &str, &str, u64)] = &[
    ("MOVEMENT_MAX_STEPS", "maxSteps", "how many statements and expressions one segment may run", 10_000_000),
    ("MOVEMENT_MAX_TEXT_BYTES", "maxTextBytes", "how many bytes one text may hold", 16_777_216),
    ("MOVEMENT_MAX_COLLECTION_ITEMS", "maxCollectionItems", "how many members one list or map may hold", 1_000_000),
    ("MOVEMENT_MAX_RESULT_BYTES", "maxResultBytes", "how many bytes one segment's result may be", 67_108_864),
];

fn segment_limits() -> Result<Json, String> {
    let mut limits = serde_json::Map::new();
    for (var, key, what, example) in LIMIT_ENV_VARS {
        if let Some(n) = positive_whole(var, what, *example)? {
            limits.insert((*key).into(), json!(n));
        }
    }
    Ok(Json::Object(limits))
}

const WALL_CLOCK_ENV_VAR: &str = "MOVEMENT_MAX_SEGMENT_SECONDS";
pub(crate) const DEFAULT_WALL_CLOCK_SECONDS: u64 = 900;

/// How long one segment may take, waits on its host included. The engine
/// reads no clock, so this host keeps it; between two host requests the
/// engine's step budget bounds the work.
pub(crate) fn segment_wall_clock() -> Result<std::time::Duration, String> {
    let seconds = positive_whole(WALL_CLOCK_ENV_VAR, "how many seconds one segment may take", DEFAULT_WALL_CLOCK_SECONDS)?;
    Ok(std::time::Duration::from_secs(seconds.unwrap_or(DEFAULT_WALL_CLOCK_SECONDS)))
}

/// A deployment's positive whole number, None when unset; a value that is set
/// but is not one is refused, never read as no limit.
fn positive_whole(var: &str, what: &str, example: u64) -> Result<Option<u64>, String> {
    positive_whole_of(DeploymentNumber { var, raw: std::env::var(var).ok().as_deref(), what, example })
}

/// One number a deployment sets in its environment: the variable, its value if set, what it sets and
/// an example of it.
pub(crate) struct DeploymentNumber<'a> {
    pub var: &'a str,
    pub raw: Option<&'a str>,
    pub what: &'a str,
    pub example: u64,
}

/// `positive_whole` of a value already read.
pub(crate) fn positive_whole_of(number: DeploymentNumber<'_>) -> Result<Option<u64>, String> {
    let DeploymentNumber { var, raw, what, example } = number;
    let raw = raw.unwrap_or_default();
    if raw.trim().is_empty() {
        return Ok(None);
    }
    raw.trim().parse::<u64>().ok().filter(|n| *n > 0).map(Some).ok_or_else(|| {
        format!("{var}=\"{raw}\" is not a positive whole number. Set it to {what} (e.g. {var}={example}), or leave it unset for the default.")
    })
}

// ── Routes ──────────────────────────────────────────────────────────────────

type Answer = Result<Option<Json>, HostFailure>;

fn text<'a>(args: &'a Json, name: &str, label: &str) -> Result<&'a str, Fault> {
    args.get(name).and_then(Json::as_str).ok_or_else(|| Fault(format!("{label} {name} must be a string")))
}

/// `park.waits.open`'s record: its `key`, or `gone: true` for a record the
/// module said was already gone (None).
fn wait_key(args: &Json) -> Result<Option<&str>, Fault> {
    const LABEL: &str = "park.waits.open";
    match (args.get("key"), args.get("gone")) {
        (Some(Json::String(key)), None) => Ok(Some(key)),
        (None, Some(Json::Bool(true))) => Ok(None),
        _ => Err(Fault(format!("{LABEL} names its record's key, or gone: true for a record already gone"))),
    }
}

/// What the `runs.fire` route answers when the fire ends: the run, a refusal, or a failure (a lost lease is the run's own, named).
fn fire_route_answer(answered: Result<FireAnswer, crate::fire_files::Stop>, run_id: &str, wall_clock: Fault) -> Result<Option<Json>, HostFailure> {
    match answered {
        Ok(FireAnswer::Started(run)) => Ok(Some(json!({ "run": run }))),
        Ok(FireAnswer::Refused(refused, message)) => Ok(Some(json!({ "refused": refused.word(), "message": message }))),
        Err(crate::fire_files::Stop::Failed(message)) => Err(failure(message)),
        Err(crate::fire_files::Stop::LeaseLost) => Err(store_failure(StoreError::LeaseLost { run_id: run_id.to_string() })),
        Err(crate::fire_files::Stop::SegmentStopped) => Err(failure(wall_clock.0)),
    }
}

fn failure(message: impl Into<String>) -> HostFailure {
    HostFailure { message: message.into(), name: None, lease_lost: false, write: None, refused: None }
}

fn store_failure(error: StoreError) -> HostFailure {
    let lease_lost = matches!(error, StoreError::LeaseLost { .. });
    HostFailure { name: lease_lost.then(|| "RunLeaseLost".to_string()), message: error.to_string(), lease_lost, write: None, refused: None }
}

fn rules_failure(message: String) -> HostFailure {
    failure(message)
}

/// `serve`: one request, answered.
async fn serve(host: &SegmentHost<'_>, request: &Json) -> Result<Json, Fault> {
    let family = request.get("family").and_then(Json::as_str).unwrap_or_default();
    let method = request.get("method").and_then(Json::as_str).unwrap_or_default();
    let label = format!("{family}.{method}");
    let args = request.get("args").cloned().unwrap_or(Json::Null);
    if !args.is_object() {
        return Err(Fault(format!("{label}: args must be an object")));
    }
    if label != "log.write" && label != "check.program" && label != "check.compatible" && args.get("segmentId").and_then(Json::as_str) != Some(&host.segment_id) {
        return Err(Fault(format!("{label} named segment {}, not this engine's {}", args.get("segmentId").unwrap_or(&Json::Null), host.segment_id)));
    }
    let answered = route(host, &label, &args).await?;
    Ok(match answered {
        Ok(Some(value)) => json!({ "value": value }),
        Ok(None) => json!({}),
        Err(failure) => {
            let mut errors = host.host_errors.borrow_mut();
            errors.push(HostFailure { message: failure.message.clone(), name: failure.name.clone(), lease_lost: failure.lease_lost, write: failure.write, refused: failure.refused.clone() });
            let mut error = serde_json::Map::new();
            error.insert("message".into(), json!(failure.message));
            if let Some(name) = failure.name {
                error.insert("name".into(), json!(name));
            }
            error.insert("ref".into(), json!(errors.len() - 1));
            json!({ "error": error })
        }
    })
}

async fn route(host: &SegmentHost<'_>, label: &str, args: &Json) -> Result<Answer, Fault> {
    let store = host.store;
    let run_id = host.run_id.as_str();
    let fence = host.fence.as_deref();
    // A segment that resumed a leaf keeps its notes with that leaf's end.
    let resumed = host.resumed_leaf.as_deref();
    Ok(match label {
        "adapters.resolve" => {
            let role = args.get("role").and_then(Json::as_str);
            if role != Some("source") && role != Some("target") {
                return Err(Fault(format!("adapters.resolve role must be \"source\" or \"target\", not {}", args.get("role").unwrap_or(&Json::Null))));
            }
            // As the dict holds it: a lookup reads a slug as its text.
            let adapter_type = match args.get("adapterType") {
                Some(Json::String(s)) => s.clone(),
                Some(Json::Array(items)) => items.iter().map(|i| i.as_str().map(str::to_string).unwrap_or_else(|| i.to_string())).collect::<Vec<_>>().join(","),
                Some(other) => other.to_string(),
                None => "undefined".into(),
            };
            let construction_args = match args.get("constructionArgs").map(js_of_json) {
                Some(Js::Obj(map)) => Some(map),
                _ => None,
            };
            let dry_run = args.get("dryRun") == Some(&json!(true));
            match host.adapters.resolve(&adapter_type, args.get("credentialsId").and_then(Json::as_str), construction_args.as_ref(), dry_run) {
                Ok(resolved) => Ok(Some(json_of_js(&resolved))),
                Err(message) => Err(failure(message)),
            }
        }
        "adapters.call" => adapters_call(host, args).await?,
        "park.sink.commitTimerPark" => {
            let state = read_wire(host, args.get("state"))?.js();
            let address = text(args, "address", "park.sink.commitTimerPark")?;
            let wake_at = text(args, "wakeAt", "park.sink.commitTimerPark")?;
            host.hold(address, state, HeldKind::Timer { wake_at: wake_at.to_string() });
            Ok(None)
        }
        "park.sink.commitAwaitPark" => {
            const LABEL: &str = "park.sink.commitAwaitPark";
            let state = read_wire(host, args.get("state"))?.js();
            let address = text(args, "address", LABEL)?;
            let wait_id = text(args, "waitId", LABEL)?;
            host.hold(address, state, HeldKind::Wait { wait_id: wait_id.to_string() });
            Ok(None)
        }
        "park.sink.commitSuspension" => {
            let state = read_wire(host, args.get("state"))?.js();
            let address = text(args, "address", "park.sink.commitSuspension")?;
            host.hold(address, state, HeldKind::Limit);
            Ok(None)
        }
        "park.sink.recordJoin" => {
            let frame = text(args, "frameAddress", "park.sink.recordJoin")?;
            let pending = args.get("parkedChildren").and_then(Json::as_i64).ok_or_else(|| Fault("park.sink.recordJoin parkedChildren is a count".into()))?;
            let joins = &mut host.held.borrow_mut().joins;
            joins.retain(|(held, _)| held != frame);
            joins.push((frame.to_string(), pending));
            Ok(None)
        }
        "park.sink.decrementJoin" => {
            let frame = text(args, "frameAddress", "park.sink.decrementJoin")?;
            let branch = text(args, "branchAddress", "park.sink.decrementJoin")?;
            let leaf = text(args, "leafAddress", "park.sink.decrementJoin")?;
            store.decrement_join(run_id, frame, branch, leaf).map(|closed| Some(json!({ "closed": closed }))).map_err(store_failure)
        }
        "park.sink.persistBranchExport" => {
            let exports = read_wire(host, args.get("exports"))?.js();
            let frame = text(args, "frameAddress", "park.sink.persistBranchExport")?;
            let branch = text(args, "branchAddress", "park.sink.persistBranchExport")?;
            let index = args.get("branchIndex").and_then(Json::as_i64).ok_or_else(|| Fault("park.sink.persistBranchExport branchIndex is an integer".into()))?;
            store.persist_branch_export(run_id, frame, branch, index, &exports).map(|()| None).map_err(store_failure)
        }
        "park.sink.collectBranchExports" => {
            let frame = text(args, "frameAddress", "park.sink.collectBranchExports")?;
            match store.collect_branch_exports(run_id, frame) {
                Ok(rows) => {
                    let rows = Js::Arr(
                        rows.into_iter()
                            .map(|r| {
                                Js::Obj(obj! {
                                    "branchAddress" => Js::Str(r.branch_address),
                                    "branchIndex" => Js::Num(r.branch_index.into()),
                                    "exports" => r.exports,
                                })
                            })
                            .collect(),
                    );
                    // A branch's exports are parked state: its files the host's to make.
                    let mut wire = host.wire.borrow_mut();
                    let mut rows = Hv::of_js(&rows);
                    crate::park_files::in_branch_exports(&mut wire, &mut rows);
                    Ok(Some(wire.write(&rows)))
                }
                Err(error) => Err(store_failure(error)),
            }
        }
        "park.sink.cancelSubtrees" => {
            let subtrees: Vec<String> = args
                .get("subtreeAddresses")
                .and_then(Json::as_array)
                .and_then(|list| list.iter().map(|a| a.as_str().map(str::to_string)).collect())
                .ok_or_else(|| Fault("park.sink.cancelSubtrees subtreeAddresses are a list of texts".into()))?;
            let exclude = args.get("excludeLeaf").and_then(Json::as_str);
            host.withdraw_held(&subtrees, exclude);
            cancel_subtrees(store, run_id, &subtrees, exclude).map(|()| None).map_err(rules_failure)
        }
        "park.wake" => {
            // The segment's commit queues the wake: it reads, in its write,
            // what the engine saw arrive here, and what arrived since.
            let wait_id = text(args, "waitId", "park.wake")?;
            if !host.parked_waits.borrow().contains_key(wait_id) {
                return Err(Fault(format!("park.wake names the wait {wait_id}, which this segment parked nothing on")));
            }
            Ok(None)
        }
        "park.waits.mark" => store.arrival_mark().map(|mark| Some(json!({ "mark": mark }))).map_err(store_failure),
        "park.waits.open" => {
            const LABEL: &str = "park.waits.open";
            let since = args.get("since").and_then(Json::as_i64).ok_or_else(|| Fault(format!("{LABEL} since is an integer")))?;
            let wait = OpenWait {
                run_id,
                team_id: store.tenant(),
                adapter_type: text(args, "adapterType", LABEL)?,
                edge: text(args, "edge", LABEL)?,
                key: wait_key(args)?,
                record_id: args.get("recordId").and_then(Json::as_str),
                since,
            };
            store.open_wait(&wait).map(|id| Some(json!({ "waitId": id }))).map_err(store_failure)
        }
        "park.waits.arrivals" => {
            let wait_id = text(args, "waitId", "park.waits.arrivals")?;
            match store.wait_arrivals(wait_id) {
                Ok(read) => Ok(Some(host.wire.borrow().write(&Hv::of_js(&read.to_wire())))),
                Err(error) => Err(store_failure(error)),
            }
        }
        "park.waits.note" => {
            const LABEL: &str = "park.waits.note";
            let matched = args.get("matched").and_then(Json::as_bool).ok_or_else(|| Fault(format!("{LABEL} matched is a boolean")))?;
            // A resumed leaf's segment keeps its notes with its progress past
            // the leaf: one that dies leaves the arrivals to be read again.
            // Fenced: a segment that lost the run notes nothing.
            let noted = Noted { wait_id: text(args, "waitId", LABEL)?, identity: text(args, "identity", LABEL)?, version: args.get("version").and_then(Json::as_str), matched, leaf: resumed, fence };
            let counts = store.note_arrival(&noted);
            counts.map(|counts| Some(json!({ "counts": counts }))).map_err(store_failure)
        }
        "park.sources.save" => {
            let source = text(args, "source", "park.sources.save")?;
            save_source(store, store.tenant(), source).map(|hash| Some(json!({ "hash": hash }))).map_err(rules_failure)
        }
        "park.sources.load" => {
            let hash = text(args, "hash", "park.sources.load")?;
            match store.get_source(store.tenant(), hash) {
                Ok(Some(source)) => Ok(Some(json!({ "source": source }))),
                Ok(None) => Ok(Some(json!({}))),
                Err(error) => Err(store_failure(error)),
            }
        }
        "clock.now" => Ok(Some(json!({ "nowIso": crate::store::iso(0) }))),
        "control.cancel.cancelled" | "control.cancel.cancelledNow" => {
            if !host.cancelled.get() {
                host.cancelled.set(store.cancel_request(run_id).map_err(|e| Fault(e.to_string()))?.is_some());
            }
            Ok(Some(json!(host.cancelled.get())))
        }
        "trace.append" => {
            let entries = match read_wire(host, args.get("entries"))? {
                Hv::List(items) => items.iter().map(Hv::js).collect::<Vec<_>>(),
                _ => return Err(Fault("trace.append entries are a list".into())),
            };
            // The kinds the engine appends (crates/movement-engine/src/trace.rs),
            // each kept as the engine wrote it.
            for entry in &entries {
                let kind = entry.get("kind").and_then(Js::as_str).unwrap_or_default();
                if !TRACE_KINDS.contains(&kind) {
                    return Err(Fault(format!("the Rust engine appended a trace entry this host does not know: {kind}")));
                }
            }
            if !host.keeps_trace {
                return Ok(Ok(None));
            }
            store.append_trace(run_id, &host.segment_id, &entries).map(|()| None).map_err(store_failure)
        }
        "log.write" => {
            for line in args.get("lines").and_then(Json::as_array).into_iter().flatten() {
                let level = line.get("level").and_then(Json::as_str).unwrap_or("info");
                let message = line.get("message").and_then(Json::as_str).unwrap_or_default();
                eprintln!("{level}: {message} {}", line.get("fields").unwrap_or(&Json::Null));
            }
            Ok(None)
        }
        "ids.mint" => {
            let count = args.get("count").and_then(Json::as_u64).filter(|n| *n >= 1).ok_or_else(|| Fault("ids.mint count is a positive integer".into()))?;
            Ok(Some(json!((0..count).map(|_| uuid::Uuid::new_v4().to_string()).collect::<Vec<_>>())))
        }
        "locks.acquire" => {
            // One process steps one segment at a time, so a lock is held
            // by the asking segment as soon as it asks.
            let names: Vec<String> = args
                .get("names")
                .and_then(Json::as_array)
                .and_then(|list| list.iter().map(|n| n.as_str().map(str::to_string)).collect())
                .ok_or_else(|| Fault("locks.acquire names are a list of texts".into()))?;
            host.next_lock.set(host.next_lock.get() + 1);
            let token = format!("{}#{}", host.segment_id, host.next_lock.get());
            host.lock_tokens.borrow_mut().insert(token.clone(), names);
            Ok(Some(json!({ "token": token })))
        }
        "locks.release" => {
            let token = text(args, "token", "locks.release")?;
            match host.lock_tokens.borrow_mut().remove(token) {
                Some(_) => Ok(None),
                None => Err(failure(format!("write lock token '{token}' is not held: released twice, or never acquired"))),
            }
        }
        "files.render" => {
            let content = text(args, "content", "files.render")?;
            let kind = text(args, "type", "files.render")?;
            let (name, content_type) = match kind {
                "pdf" => ("movement-artifact.pdf", "application/pdf"),
                "text" => ("movement-artifact.txt", "text/plain"),
                _ => return Err(Fault("files.render type is \"pdf\" or \"text\"".into())),
            };
            if kind == "pdf" {
                // In this language a PDF is drawn by the `@lf/pdf` plugin; a kind
                // that only meets "pdf" at run time (`File.from(t, kind)`) lands here.
                return Ok(Err(failure("File.from(…, \"pdf\") draws no PDF in listen-fire: import the `@lf/pdf` plugin and call pdf.render(text) (``import { `@lf/pdf` as pdf } from plugins``)")));
            }
            let bytes = content.as_bytes();
            match host.documents.put_bytes(crate::documents::PutBytes { tenant: host.store.tenant(), name, content_type, run: host.stores_for_run(), bytes }) {
                Ok(descriptor) => {
                    let mut wire = host.wire.borrow_mut();
                    let file = wire.file(descriptor);
                    Ok(Some(wire.write(&file)))
                }
                Err(message) => Err(failure(message)),
            }
        }
        "files.resolveFileText" => {
            let file = match read_wire(host, args.get("file"))? {
                Hv::File { descriptor, .. } => descriptor,
                _ => return Err(Fault("files.resolveFileText file is a file the engine holds".into())),
            };
            let remaining = remaining_budget(args, "files.resolveFileText")?;
            match file_text(host, &file, remaining).await {
                Ok(answer) => {
                    host.charge(answer.get("cost"));
                    Ok(Some(host.wire.borrow().write(&Hv::of_js(&answer))))
                }
                Err(failed) => Err(failed),
            }
        }
        "llm.transforms.invoke" => invoke_plugin(host, args).await?,
        "llm.transforms.answer" => kept_answer(host, args).await?,
        "llm.extractCall.call" => {
            match crate::llm_calls::serve(label, args, Some(&host.run_id)).await {
                Ok(answer) => {
                    host.charge(answer.get("cost"));
                    Ok(Some(host.wire.borrow().write(&Hv::of_js(&answer))))
                }
                Err(crate::llm_calls::Failed::Fault(message)) => return Err(Fault(message)),
                Err(crate::llm_calls::Failed::Run { message, cost }) => Ok(Some(failed_priced_call(host, failure(message), cost))),
            }
        }
        // The engine asks with its values on the wire and reads the answer as
        // plain JSON, as every host answers it (movement_engine's
        // `host::llm::arbitrate_entities`, `embed::serve`); a judge module
        // is handed plain data (docs/contracts/judge-slot.md). Asking a
        // judge module, or declining, needs no model client, so a light
        // build serves it too.
        "llm.arbitrateEntities" => {
            let question = judge_question(&mut host.wire.borrow_mut(), args)?;
            let budget = remaining_budget(args, label)?;
            let question = js_of_json(&question);
            let judging = crate::remote_slots::Judging { question: &question, run_id: Some(&host.run_id), budget, late: Some(host.late.clone()) };
            let answer = crate::remote_slots::judged(judging).await;
            host.charge(answer.get("cost"));
            Ok(Some(json_of_js(&answer)))
        }
        "runs.fire" => {
            const LABEL: &str = "runs.fire";
            let Some(fires) = host.fires else { return Err(Fault(format!("{LABEL} was asked of a segment that does not serve it"))) };
            let file = match args.get("file") {
                None | Some(Json::Null) => None,
                Some(Json::String(file)) => Some(file.as_str()),
                Some(other) => return Err(Fault(format!("{LABEL} file is a text or null, not {other}"))),
            };
            let imported = args.get("imported").and_then(Json::as_bool).ok_or_else(|| Fault(format!("{LABEL} imported is true or false")))?;
            let fire_args = args.get("args").and_then(Json::as_array).ok_or_else(|| Fault(format!("{LABEL} args are a list")))?;
            let fire_args = fire_args.iter().map(|arg| read_wire(host, Some(arg)).map(|arg| arg.js())).collect::<Result<Vec<_>, _>>()?;
            let request = FireRequest { file, function: text(args, "function", LABEL)?, imported, args: &fire_args, key: text(args, "key", LABEL)? };
            // A segment with no fence holds no lease to lose. A failed renewal is not a lost lease, as in `renew_forever`.
            let still_held = || fence.is_none_or(|fence| host.store.renew_lease(run_id, fence, crate::run_host::RUN_LEASE_TTL_MS).unwrap_or(true));
            let stopped = || host.stopped();
            let storing = || crate::fire_files::Storing { limits: crate::fire_files::Limits::default(), still_held: &still_held, stopped: &stopped };
            let answered = fire_answered(fires, &request, async || crate::fire_files::stored_for_fire(&host.adapters, &fire_args, storing()).await, &still_held, &stopped).await;
            let limit = host.stops_at.get().map_or(std::time::Duration::ZERO, |(_, limit)| limit);
            fire_route_answer(answered, run_id, wall_clock_fault(limit))
        }
        // Families listen-fire does not serve yet: the run fails naming them.
        "park.bindings.record" | "park.bindings.findBoundCounterpart" | "park.bindings.delete" => {
            Err(failure(format!("{label}: listen-fire keeps no record bindings yet")))
        }
        _ => return Err(Fault(format!("the host has no route for {label}"))),
    })
}

/// The judge's question as a judge module reads it: the request with the
/// values the engine wrote on the wire (`asserted`, `candidates`,
/// `constraints`) as plain data.
fn judge_question(wire: &mut Wire, args: &Json) -> Result<Json, Fault> {
    let Json::Object(mut question) = args.clone() else { return Err(Fault("llm.arbitrateEntities args are an object".into())) };
    for key in ["asserted", "candidates", "constraints"] {
        let plain = wire.read(args.get(key).unwrap_or(&Json::Null)).map_err(Fault)?.js();
        question.insert(key.into(), json_of_js(&plain));
    }
    Ok(Json::Object(question))
}

/// `llm.transforms.answer`: a pure plugin's answer, as a listen's filter
/// is answered (crate::plugin_answers): kept, or asked of its module. One
/// its module could not be reached for is `{ unreachable }`, and the waits
/// the segment parks on are woken again later; an error its module answers
/// fails the run, as any plugin call's does.
async fn kept_answer(host: &SegmentHost<'_>, args: &Json) -> Result<Answer, Fault> {
    use crate::plugin_answers::{AnswersHost, HostFunctions};
    use movement_engine::listen_judge::{PluginAnswer, PluginQuestion};
    const LABEL: &str = "llm.transforms.answer";
    let plugin = text(args, "plugin", LABEL)?.to_string();
    let Some(asked) = args.get("args").and_then(Json::as_array) else { return Err(Fault(format!("{LABEL} args must be a list"))) };
    let question = PluginQuestion { plugin: plugin.clone(), args: asked.clone() };
    let externals = host.adapters.externals();
    let functions = HostFunctions { running: externals.running, credentials: externals.credentials, tenant: externals.tenant, origin: host.adapters.origin() };
    Ok(match functions.answer(std::slice::from_ref(&question)).await {
        Ok(answers) => match answers.get(&question) {
            Some(PluginAnswer::Value(value)) => Ok(Some(json!({ "value": value }))),
            Some(PluginAnswer::Unreachable(why)) => {
                host.host_unreachable.set(true);
                Ok(Some(json!({ "unreachable": why })))
            }
            None => return Err(Fault(format!("{LABEL}: {plugin} was asked and not answered"))),
        },
        Err(refused) => Err(failure(format!("plugin \"{plugin}\": {}", refused.why))),
    })
}

/// `llm.transforms.invoke`: the plugin external that serves the plugin is
/// called (`invokePlugin`), and its answer is the engine's: what it added,
/// and its own cost under `plugin:<name>` (`costSourceKey`).
async fn invoke_plugin(host: &SegmentHost<'_>, args: &Json) -> Result<Answer, Fault> {
    const LABEL: &str = "llm.transforms.invoke";
    let plugin = text(args, "plugin", LABEL)?.to_string();
    let config = read_wire(host, args.get("config"))?.js();
    let extracted = read_wire(host, args.get("extractedContext"))?.js();
    let externals = host.adapters.externals();
    let (running, declared) = match crate::externals::plugin_target(externals.running, &plugin) {
        Ok(Some(target)) => target,
        Ok(None) => return Ok(Err(failure(format!("plugin \"{plugin}\" cannot run: no plugin external in this project serves it")))),
        Err(message) => return Ok(Err(failure(message))),
    };
    // Checked here as well as where every call is sent, so the run fails by the limit's name.
    let package = running.external.manifest.module_name().unwrap_or(&running.external.manifest.name).to_owned();
    let past_the_limit = || {
        let requests = host.adapters.origin().run_requests()?;
        let refused = requests.room_for(&package).err()?;
        Some(HostFailure { message: refused, name: Some(crate::run_requests::RUN_REQUEST_LIMIT_NAME.to_owned()), lease_lost: false, write: None, refused: None })
    };
    if let Some(reached) = past_the_limit() {
        return Ok(Err(reached));
    }
    let params = json!({ "name": declared, "config": crate::wire::json_of_js(&config), "extractedContext": crate::wire::json_of_js(&extracted) });
    let call = crate::externals::ModuleCall {
        credentials: externals.credentials,
        credential: crate::secrets::credential_for(externals.credentials, &running.external.manifest.name),
        tenant: externals.tenant,
        method: "invokePlugin",
        params,
        settings: None,
        origin: host.adapters.origin(),
    };
    let (answer, spent) = crate::protocol::spending(remaining_budget(args, LABEL)?, crate::externals::rpc_reaching(running, call)).await;
    // What the module's answers said they spent rides the failure too, so the engine's ledger charges it.
    let failed = |failed: HostFailure| -> Result<Answer, Fault> { Ok(Ok(Some(failed_priced_call(host, failed, Js::Arr(cost_lines(&spent)))))) };
    let answer = match answer {
        Ok(answer) => answer,
        // A refused ask ends the run at its cap as a judge's does: the engine is answered the budget's refusal, with what the call spent.
        Err(crate::externals::Unanswered::BudgetSpent(_)) => {
            let cost = Js::Arr(cost_lines(&spent));
            host.charge(Some(&cost));
            let refusal = Js::Obj(obj! {
                "error" => Js::Obj(obj! { "kind" => Js::str("budget"), "message" => Js::str(crate::llm_calls::BUDGET_SPENT) }),
                "cost" => cost,
            });
            return Ok(Ok(Some(host.wire.borrow().write(&Hv::of_js(&refusal)))));
        }
        Err(unanswered) => {
            // A plugin component whose request the run's limit refused fails the run by that limit.
            if let Some(reached) = past_the_limit() {
                return failed(reached);
            }
            return failed(failure(String::from(unanswered)));
        }
    };
    let Js::Obj(answered) = &answer else {
        return failed(failure(format!("plugin \"{plugin}\": invokePlugin answered something other than an object")));
    };
    let lines = match plugin_cost(&plugin, PluginSpend { answered, spent: &spent }) {
        Ok(lines) => lines,
        Err(why) => return failed(failure(why)),
    };
    let mut out = Obj::new();
    for key in ["text", "data", "records", "outcome", "warnings"] {
        if let Some(value) = answered.get(key) {
            out.insert(key.into(), value.clone());
        }
    }
    let cost = Js::Arr(lines);
    if cost.as_array().is_some_and(|lines| !lines.is_empty()) {
        out.insert("cost".into(), cost.clone());
    }
    // Past here the plugin's own cost is billed too, so a failure carries all of it.
    let failed_with = |failed: HostFailure| -> Result<Answer, Fault> { Ok(Ok(Some(failed_priced_call(host, failed, cost.clone())))) };
    let mut value = Hv::of_js(&Js::Obj(out));
    match stored_plugin_files(host, answered.get("files")) {
        Ok(made) if made.is_empty() => {}
        Ok(made) => {
            let Hv::Obj(members) = &mut value else { unreachable!("the answer is an object") };
            let at = match members.iter().position(|(key, _)| key == "data") {
                Some(at) => at,
                None => {
                    members.push(("data".into(), Hv::Obj(Vec::new())));
                    members.len() - 1
                }
            };
            let Hv::Obj(data) = &mut members[at].1 else { return failed_with(failure(format!("plugin \"{plugin}\": `data` is not an object, so it cannot carry the files it made"))) };
            let mut wire = host.wire.borrow_mut();
            for (field, descriptor) in made {
                data.retain(|(key, _)| *key != field);
                data.push((field, wire.file(descriptor)));
            }
        }
        Err(message) => return failed_with(failure(format!("plugin \"{plugin}\": {message}"))),
    }
    host.charge(Some(&cost));
    Ok(Ok(Some(host.wire.borrow().write(&value))))
}

/// A plugin's answer, and what its module's answers said they spent.
struct PluginSpend<'a> {
    answered: &'a Obj,
    spent: &'a [(String, f64)],
}

/// The cost lines a plugin's answer rides: its own `costMicrodollars` under `plugin:<name>`, then what its
/// module's answers said they spent. A malformed `costMicrodollars` is why the call fails instead; the
/// caller then charges that spending to the run directly, as it does for any failed call.
fn plugin_cost(plugin: &str, PluginSpend { answered, spent }: PluginSpend<'_>) -> Result<Vec<Js>, String> {
    let mut lines = cost_lines(spent);
    if let Some(Js::Num(microdollars)) = answered.get("costMicrodollars") {
        microdollars
            .as_f64()
            .ok_or("a malformed cost: a line whose microdollars are not a number")
            .and_then(crate::remote_slots::cost_line_microdollars)
            .map_err(|why| format!("plugin \"{plugin}\": invokePlugin answered {why}"))?;
        lines.insert(0, Js::Obj(obj! { "source" => Js::Str(format!("plugin:{plugin}")), "microdollars" => Js::Num(microdollars.clone()) }));
    }
    Ok(lines)
}

/// The files a plugin made (`files`, by the `data` field each becomes),
/// stored as the run's documents: a descriptor per field.
fn stored_plugin_files(host: &SegmentHost<'_>, files: Option<&Js>) -> Result<Vec<(String, Obj)>, String> {
    use base64::Engine as _;
    let Some(Js::Obj(files)) = files else { return Ok(Vec::new()) };
    let mut made = Vec::new();
    for (field, file) in files {
        let Js::Obj(file) = file else { return Err(format!("`files.{field}` is not an object")) };
        let encoded = file.get("base64").and_then(Js::as_str).ok_or_else(|| format!("`files.{field}` has no base64 bytes"))?;
        let bytes = base64::engine::general_purpose::STANDARD.decode(encoded).map_err(|e| format!("`files.{field}`: its bytes are not base64 ({e})"))?;
        let name = file.get("name").and_then(Js::as_str).unwrap_or("plugin-file");
        let content_type = file.get("contentType").and_then(Js::as_str).unwrap_or("application/octet-stream");
        made.push((field.clone(), host.documents.put_bytes(crate::documents::PutBytes { tenant: host.store.tenant(), name, content_type, run: host.stores_for_run(), bytes: &bytes })?));
    }
    Ok(made)
}

/// What the run may still spend, as the engine sends it with a priced call (`budget`); none when the run has no cap.
fn remaining_budget(args: &Json, label: &str) -> Result<Option<f64>, Fault> {
    match args.get("budget").and_then(|b| b.get("remainingMicrodollars")) {
        None | Some(Json::Null) => Ok(None),
        Some(n) => n.as_f64().map(Some).ok_or_else(|| Fault(format!("{label} budget is {{remainingMicrodollars: number | null}}"))),
    }
}

fn read_wire(host: &SegmentHost<'_>, value: Option<&Json>) -> Result<Hv, Fault> {
    host.wire.borrow_mut().read(value.unwrap_or(&Json::Null)).map_err(Fault)
}

/// `adapters.call`: `{result}` or `{error}`, as data.
async fn adapters_call(host: &SegmentHost<'_>, args: &Json) -> Result<Answer, Fault> {
    let method = args.get("method").and_then(Json::as_str).unwrap_or_default().to_string();
    if !ADAPTER_METHODS.contains(&method.as_str()) {
        return Err(Fault(format!("adapters.call method {} is not an adapter method", args.get("method").unwrap_or(&Json::Null))));
    }
    if args.get("wire") != Some(&json!(true)) {
        return Err(Fault("adapters.call carries its args on the eval wire".into()));
    }
    let instance = text(args, "instance", "adapters.call")?.to_string();
    // Read before the call awaits anything, so a registration and a call
    // naming it in flight together are served in the order the engine made them.
    let call_args = {
        let rest = read_wire(host, args.get("args"))?;
        let Hv::Obj(rest) = rest else { return Err(Fault(format!("adapters.call {method}: args are one object"))) };
        match args.get("positionRef") {
            None => Hv::Obj(rest),
            Some(reference) => {
                let reference = reference.as_i64().ok_or_else(|| Fault("adapters.call positionRef is an integer".into()))?;
                if let Some(position) = args.get("position") {
                    if host.positions.borrow().contains_key(&reference) {
                        return Err(Fault(format!("adapters.call registered position {reference} twice")));
                    }
                    let position = read_wire(host, Some(position))?;
                    host.positions.borrow_mut().insert(reference, position);
                }
                let position = host
                    .positions
                    .borrow()
                    .get(&reference)
                    .cloned()
                    .ok_or_else(|| Fault(format!("adapters.call named position {reference}, which was never registered")))?;
                let mut entries = vec![("position".to_string(), position)];
                entries.extend(rest);
                Hv::Obj(entries)
            }
        }
    };
    let files_at = match args.get("filesAt") {
        None => None,
        Some(value) => Some(field_type_of(value).ok_or_else(|| Fault(format!("adapters.call {method} filesAt is a field type")))?),
    };
    let files_in = args.get("filesIn").and_then(Json::as_str);
    if args.get("filesIn").is_some() && files_in != Some("resources") {
        return Err(Fault(format!("adapters.call {method} filesIn is \"resources\" or absent")));
    }
    let (called, spent) = crate::protocol::spending(remaining_budget(args, "adapters.call")?, host.adapters.call(&instance, &method, &call_args)).await;
    // What the module said it spent rides the answer, failed or not: the
    // engine's ledger charges it at once, so the cap counts it before the
    // segment's next priced call, and the host's account matches.
    let lines = cost_lines(&spent);
    let cost = (!lines.is_empty()).then(|| Js::Arr(lines));
    host.charge(cost.as_ref());
    let with_cost = |mut answer: Json| {
        if let Some(cost) = &cost {
            answer["cost"] = json_of_js(cost);
        }
        answer
    };
    Ok(Ok(Some(with_cost(match called {
        Err(failed) => {
            let message = failed.message().to_string();
            let mut errors = host.host_errors.borrow_mut();
            let write = WriteOutcome::of_failed(&method, &failed);
            let refused = WriteRefused::of_call(&method, FailedWrite { write, refusal_kind: failed.refusal_kind(), record_type: call_args.get("recordType").and_then(Hv::as_str) });
            errors.push(HostFailure { message, name: failed.name().map(str::to_string), lease_lost: false, write, refused });
            let mut error = match failed.answer() {
                Js::Obj(map) => map,
                _ => Obj::new(),
            };
            if failed.is_budget_spent() {
                error.insert("kind".into(), Js::str("budget"));
            }
            error.insert("ref".into(), Js::Num((errors.len() - 1).into()));
            json!({ "error": json_of_js(&Js::Obj(error)) })
        }
        // An answer of nothing crosses as no result.
        Ok(None) => json!({}),
        Ok(Some(result)) => {
            let answered = if files_in == Some("resources") { resources_with_files(&mut host.wire.borrow_mut(), &result) } else { None };
            let mut wire = host.wire.borrow_mut();
            let value = match answered {
                Some(hv) => hv,
                None => files_at_type(&mut wire, files_at.as_ref(), &result),
            };
            json!({ "result": wire.write(&value) })
        }
    }))))
}

/// A priced call (a model call, a plugin call) that failed after it was billed: answered as an adapter
/// call's failure is, the error by its `ref` and the cost lines beside it, so the engine's ledger charges
/// them as the host's account does, and the cap counts them before the segment's next priced call.
fn failed_priced_call(host: &SegmentHost<'_>, failed: HostFailure, cost: Js) -> Json {
    host.charge(Some(&cost));
    let mut error = obj! { "message" => Js::str(&failed.message) };
    if let Some(name) = &failed.name {
        error.insert("name".into(), Js::str(name));
    }
    let mut errors = host.host_errors.borrow_mut();
    errors.push(failed);
    error.insert("ref".into(), Js::Num((errors.len() - 1).into()));
    host.wire.borrow().write(&Hv::of_js(&Js::Obj(obj! { "error" => Js::Obj(error), "cost" => cost })))
}

/// What a module's answers said they spent on paid services, as the
/// engine's cost lines (`adapter:<label>`), each rounded as its ledger
/// rounds it so the two accounts agree.
fn cost_lines(spent: &[(String, f64)]) -> Vec<Js> {
    spent
        .iter()
        .map(|(label, micro)| {
            let rounded = (micro + 0.5).floor();
            Js::Obj(obj! { "source" => Js::Str(format!("adapter:{label}")), "microdollars" => Js::Num(serde_json::Number::from_f64(rounded).unwrap_or(0.into())) })
        })
        .collect()
}

/// `relatedResourcesWithFiles`: a `_resources` reference's records, each
/// resource's `fileRef` slot made a file.
fn resources_with_files(wire: &mut Wire, related: &Js) -> Option<Hv> {
    let Js::Arr(items) = related else { return None };
    Some(Hv::List(
        items
            .iter()
            .map(|item| {
                let slot = item.get("position").and_then(|p| p.get("identity")).and_then(|i| i.get("data")).and_then(|d| d.get("fileRef"));
                let Some(descriptor) = slot.and_then(descriptor_of) else { return Hv::of_js(item) };
                let file = wire.file(descriptor);
                let mut hv = Hv::of_js(item);
                set_path(&mut hv, &["position", "identity", "data", "fileRef"], file);
                hv
            })
            .collect(),
    ))
}

fn set_path(value: &mut Hv, path: &[&str], to: Hv) {
    let Some((first, rest)) = path.split_first() else {
        *value = to;
        return;
    };
    if let Hv::Obj(entries) = value
        && let Some((_, member)) = entries.iter_mut().rev().find(|(k, _)| k == first)
    {
        set_path(member, rest, to);
    }
}

/// `files.resolveFileText` on listen-fire: a text file's text; a PDF's own text
/// layer, else the ocr slot's reading of it; an image's text from the ocr
/// slot (crate::ocr). `remaining` is the run's budget, in microdollars, for
/// a read OCR charges. Err fails the run.
async fn file_text(host: &SegmentHost<'_>, file: &Obj, remaining: Option<f64>) -> Result<Js, HostFailure> {
    let content_type = file.get("contentType").and_then(Js::as_str).unwrap_or_default();
    let name = file.get("name").and_then(Js::as_str);
    let extension = name.unwrap_or_default().rsplit('.').next().unwrap_or_default().to_lowercase();
    let pdf = content_type.to_lowercase().contains("pdf") || (content_type.is_empty() && extension == "pdf");
    let image = crate::ocr::image_type(content_type, &extension);
    let textual = if content_type.is_empty() {
        ["txt", "md", "markdown", "json", "csv", "tsv", "xml", "yaml", "yml", "html", "log"].contains(&extension.as_str())
    } else {
        is_text_type(content_type)
    };
    let unreadable = |why: &str, detail: Option<String>| {
        let mut out = obj! { "unreadable" => Js::str(why) };
        if let Some(detail) = detail {
            out.insert("detail".into(), Js::Str(detail));
        }
        Js::Obj(out)
    };
    if !textual && !pdf && image.is_none() {
        let named = if !content_type.is_empty() { content_type.to_string() } else if !extension.is_empty() { extension } else { "an unknown type".into() };
        return Ok(unreadable("unsupported_type", Some(format!("listen-fire reads text files, PDFs and images, not {named}"))));
    }
    let reading = format!("while reading the file \"{}\"", name.unwrap_or("a stored file"));
    let bytes = match owner_of(file.get("source")) {
        Some(Owner::Document { object_uri }) => match host.documents.open_stream(host.store.tenant(), &object_uri) {
            Ok(chunks) => crate::documents::collect(chunks, &object_uri, crate::documents::MAX_FILE_BYTES).await.map_err(|e| e.for_the_run(&reading)),
            Err(refused) => Err(refused.for_the_run(&reading)),
        },
        Some(Owner::Adapter { .. }) => match host.adapters.redeem(file).await {
            Ok((bytes, _)) => Ok(bytes),
            // A file with an owner whose bytes cannot be had is a broken file, not an empty one: reading on with
            // no text would hide it. (A file in the project's own store, above, still reads as unreadable.)
            Err(failed) => return Err(read_failure(name, failed)),
        },
        None => Err("a file with no owner has no bytes".into()),
    };
    let bytes = match bytes {
        Ok(bytes) => bytes,
        Err(message) => return Ok(unreadable("bytes_unavailable", Some(message))),
    };
    let ocr = crate::ocr::module();
    if let Some(image) = image {
        return crate::ocr::file_text(ocr.as_deref(), crate::ocr::Scanned::Image, &bytes, image, name, remaining).await.map_err(failure);
    }
    // A PDF named as text is still a PDF: its bytes say so.
    if pdf || bytes.starts_with(b"%PDF-") {
        return pdf_text(ocr.as_deref(), &bytes, name, remaining).await.map_err(failure);
    }
    let text = String::from_utf8_lossy(&bytes).into_owned();
    Ok(if text.trim().is_empty() { unreadable("no_text", None) } else { Js::Obj(obj! { "text" => Js::Str(text) }) })
}

/// How the read of a file with an owner fails when the owner would not give its bytes.
fn read_failure(name: Option<&str>, failed: crate::remote::CallFailure) -> HostFailure {
    use crate::remote::CallFailure;
    match &failed {
        // The run's own failure, which `onError` never forgives: wrapped as a plain failure it would be forgiven.
        CallFailure::RequestLimit { message, .. } => HostFailure { message: message.clone(), name: failed.name().map(str::to_string), lease_lost: false, write: None, refused: None },
        // A file the host could not take whole is a broken file, not an empty one: reading on with no text would hide it.
        CallFailure::VendorFile(message) => failure(message.clone()),
        CallFailure::Adapter { message, .. } => failure(format!("the file \"{}\" could not be read: {message}", name.unwrap_or("a stored file"))),
    }
}

/// A PDF: its own text layer first, the ocr slot second (packages/file-text's rule).
#[cfg(feature = "pdf")]
async fn pdf_text(ocr: Option<&crate::ocr::OcrModule>, bytes: &[u8], name: Option<&str>, remaining: Option<f64>) -> Result<Js, String> {
    // A file the reader could not survive is unreadable, not "scanned": OCR is paid, and the sender chose these bytes.
    let layer = match crate::pdf_text::read(bytes).await {
        Ok(layer) => layer,
        Err(why) => return Ok(Js::Obj(obj! { "unreadable" => Js::str("extraction_failed"), "detail" => Js::Str(why), "cost" => Js::Arr(Vec::new()) })),
    };
    match layer {
        crate::pdf_text::Layer::Text(text) => Ok(Js::Obj(obj! { "text" => Js::Str(text) })),
        crate::pdf_text::Layer::Scanned { pages } => crate::ocr::file_text(ocr, crate::ocr::Scanned::Pdf { pages }, bytes, "application/pdf", name, remaining).await,
    }
}

#[cfg(not(feature = "pdf"))]
async fn pdf_text(_: Option<&crate::ocr::OcrModule>, _: &[u8], _: Option<&str>, _: Option<f64>) -> Result<Js, String> {
    Ok(Js::Obj(obj! {
        "unreadable" => Js::str("unsupported_type"),
        "detail" => Js::str("this listen-fire was built without the `pdf` feature, so it reads no PDF (install the full listen-fire)"),
    }))
}

/// `TEXT_TYPES`: `text/*`, the textual `application/*` types and their `+json`/`+xml` kin.
fn is_text_type(content_type: &str) -> bool {
    if content_type.starts_with("text/") {
        return true;
    }
    let Some(sub) = content_type.strip_prefix("application/") else { return false };
    if ["json", "xml", "yaml", "x-yaml", "csv"].iter().any(|t| sub.starts_with(t)) {
        return true;
    }
    let name: String = sub.chars().take_while(|c| c.is_ascii_alphanumeric() || "_.+-".contains(*c)).collect();
    name.ends_with("+json") || name.ends_with("+xml") || name.contains("+json") || name.contains("+xml")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fire_files::Stop;

    /// The engine asks the judge with its values on the wire; a judge module
    /// reads plain data, and the engine reads the answer as plain JSON.
    #[test]
    fn the_judge_is_asked_in_plain_data_as_the_engine_wrote_it() {
        use movement_engine::host::llm::{Arbitration, arbitrate_entities};
        let on_wire = |value: &Json| movement_engine::env::encode_plain(&movement_engine::env::decode(value).unwrap());
        let request = arbitrate_entities(
            "s1",
            Arbitration {
                asserted: on_wire(&json!(["o", [["Name", "Acme"]]])),
                candidates: on_wire(&json!(["l", [["o", [["externalId", "co-1"], ["data", ["o", [["Name", "Acme Holdings"], ["Tags", ["l", ["a"]]]]]]]]]])),
                record_type: "Company",
                constraints: on_wire(&json!(["o", [["any", ["l", [["o", [["all", ["l", [["o", [["field", "Name"], ["fuzzy", true]]]]]]]]]]]]])),
                language_version: "0.17.0",
            },
            json!({ "remainingMicrodollars": null }),
        );
        let question = match judge_question(&mut Wire::default(), &request.args) {
            Ok(question) => question,
            Err(Fault(message)) => panic!("{message}"),
        };
        assert_eq!(question["asserted"], json!({ "Name": "Acme" }));
        assert_eq!(question["candidates"], json!([{ "externalId": "co-1", "data": { "Name": "Acme Holdings", "Tags": ["a"] } }]));
        assert_eq!(question["constraints"], json!({ "any": [{ "all": [{ "field": "Name", "fuzzy": true }] }] }));
        assert_eq!(question["recordType"], json!("Company"));
        assert_eq!(question["segmentId"], json!("s1"));
    }

    /// A run whose spend cannot be added still gets its requests added: the state file refuses the spend by a trigger.
    #[test]
    fn a_failed_spend_add_does_not_skip_the_requests_add() {
        use crate::store::RunStart;
        let dir = std::env::temp_dir().join(format!("lf-totals-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("state.db");
        let store = crate::store::Store::open(&path).unwrap();
        store.start_run(&RunStart { id: "run-1", file: "f", movement: "m", started_at: "2026-01-01T00:00:00.000Z", input: "{}", delivery_id: None, team_id: None, fired_by: None }).unwrap();
        rusqlite::Connection::open(&path)
            .unwrap()
            .execute_batch("create trigger refuse_spend before update of spent_microdollars on run begin select raise(abort, 'spend refused'); end;")
            .unwrap();
        let failure = add_run_totals(&store, "run-1", RunTotals { spent: 5.0, requests: 7 }).unwrap_err();
        assert!(failure.contains("spend refused"), "{failure}");
        assert_eq!(store.run_requests("run-1").unwrap(), 7);
        assert_eq!(add_run_totals(&store, "run-1", RunTotals { spent: 0.0, requests: 0 }), Ok(()));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_refusal_is_reported_only_for_the_creation_or_the_update_of_a_record() {
        let not_applied = FailedWrite { write: Some(WriteOutcome::NotApplied), refusal_kind: Some("LegalHold"), record_type: Some("Note") };
        let refused = |method| WriteRefused::of_call(method, not_applied);
        assert_eq!(refused("createRecord"), Some(WriteRefused { kind: "LegalHold".into(), record_type: "Note".into() }));
        assert!(refused("updateRecord").is_some());
        for method in ["deleteRecord", "getRecord", "listRecords", "describe"] {
            assert_eq!(refused(method), None, "{method}");
        }
        assert_eq!(WriteRefused::of_call("createRecord", FailedWrite { write: Some(WriteOutcome::MayHaveApplied), ..not_applied }), None);
        assert_eq!(WriteRefused::of_call("createRecord", FailedWrite { refusal_kind: None, ..not_applied }), None);
        assert_eq!(WriteRefused::of_call("createRecord", FailedWrite { record_type: None, ..not_applied }), None);
    }

    #[test]
    fn a_write_failure_is_read_from_its_code_and_method() {
        assert_eq!(WriteOutcome::of("createRecord", Some("write_not_applied")), Some(WriteOutcome::NotApplied));
        assert_eq!(WriteOutcome::of("updateRecord", Some("write_may_have_applied")), Some(WriteOutcome::MayHaveApplied));
        assert_eq!(WriteOutcome::of("deleteRecord", Some("credential_refused")), Some(WriteOutcome::NotApplied));
        assert_eq!(WriteOutcome::of("linkRecords", Some("unauthorized")), Some(WriteOutcome::NotApplied));
        assert_eq!(WriteOutcome::of("describe", Some("credential_refused")), None);
        assert_eq!(WriteOutcome::of("createRecord", Some("internal")), None);
        assert_eq!(WriteOutcome::of("createRecord", None), None);
        assert_eq!(WriteOutcome::NotApplied.json_name(), "notApplied");
        assert_eq!(WriteOutcome::MayHaveApplied.json_name(), "mayHaveApplied");
        assert_eq!(WriteOutcome::from_json_name("mayHaveApplied"), Some(WriteOutcome::MayHaveApplied));
        assert_eq!(WriteOutcome::from_json_name("applied"), None);
    }

    /// E21: a write that reached its module and ended without the module's answer may have been applied; a
    /// read that did is no write, and a call that never reached its module was not applied by it.
    #[test]
    fn a_write_that_ended_without_its_modules_answer_may_have_applied() {
        use crate::protocol::RpcError;
        use crate::remote::CallFailure;
        let unanswered = || CallFailure::from(RpcError::Unanswered("module \"tick\" did not answer \"createRecord\" within 2s".into()));
        assert_eq!(WriteOutcome::of_failed("createRecord", &unanswered()), Some(WriteOutcome::MayHaveApplied));
        assert_eq!(WriteOutcome::of_failed("deleteRecord", &unanswered()), Some(WriteOutcome::MayHaveApplied));
        assert_eq!(WriteOutcome::of_failed("getRelated", &unanswered()), None);
        let unreachable = CallFailure::from(RpcError::Unreachable("module \"tick\" could not be loaded: no file".into()));
        assert_eq!(WriteOutcome::of_failed("createRecord", &unreachable), None);
    }

    #[test]
    fn an_engine_error_reads_as_the_typescript_one() {
        assert_eq!(thrown_message(&json!({ "class": "MovementEngineError", "code": "MOVENG_CHECK", "message": "m" })), "MOVENG_CHECK: m");
        assert_eq!(thrown_message(&json!({ "class": "TypeError", "message": "t" })), "t");
        let chain: Vec<String> = (0..14).map(|i| format!("f{i}")).collect();
        let chain: Vec<&str> = chain.iter().map(String::as_str).collect();
        assert_eq!(describe_chain(&chain), "f0 → f1 → f2 → f3 → … 4 more … → f8 → f9 → f10 → f11 → f12 → f13");
    }

    /// A plugin's own cost rides its answer under `plugin:<name>`, before its module's spending; one that is
    /// malformed or past the most one cost line may be fails the call, and the spending its module's
    /// answers reported is what the failure carries (`failed_priced_call`).
    #[test]
    fn a_plugins_cost_rides_its_answer_and_a_malformed_one_fails_the_call() {
        let spent = vec![("ocr".to_owned(), 7.0)];
        let answered = |cost: Js| obj! { "text" => Js::str("t"), "costMicrodollars" => cost };
        let lines = plugin_cost("p", PluginSpend { answered: &answered(Js::Num(serde_json::Number::from(5))), spent: &spent }).unwrap();
        assert_eq!(Js::Arr(lines).to_json(), r#"[{"source":"plugin:p","microdollars":5},{"source":"adapter:ocr","microdollars":7.0}]"#);
        for (cost, why) in [
            (1e30, "a malformed cost: a line of more than 1000000000000 microdollars, the most one cost line may be"),
            (-5.0, "a malformed cost: a line of negative microdollars"),
        ] {
            let malformed = plugin_cost("p", PluginSpend { answered: &answered(Js::Num(serde_json::Number::from_f64(cost).unwrap())), spent: &spent }).unwrap_err();
            assert_eq!(malformed, format!("plugin \"p\": invokePlugin answered {why}"));
        }
        assert_eq!(cost_lines(&spent).len(), 1, "the spending charged on that failure");
    }

    /// The cost limit where a segment charges a cost line: a line past the most one may be, negative, or not
    /// a number charges nothing; the others are added by source.
    #[test]
    fn a_cost_line_past_the_limit_is_charged_nothing() {
        let cost = Js::parse(br#"[{"source":"plugin:p","microdollars":5},{"source":"plugin:p","microdollars":1e30},{"source":"plugin:p","microdollars":-5},{"source":"plugin:q","microdollars":"5"},{"source":"model:m","microdollars":1000000000000}]"#).unwrap();
        let mut spent = BTreeMap::new();
        add_cost(&mut spent, Some(&cost));
        assert_eq!(spent, BTreeMap::from([("model:m".to_owned(), 1e12), ("plugin:p".to_owned(), 5.0)]));
    }

    #[test]
    fn text_types_are_the_typescript_lfs() {
        for t in ["text/plain", "application/json", "application/ld+json", "application/x-yaml", "application/xml; charset=utf-8"] {
            assert!(is_text_type(t), "{t}");
        }
        for t in ["image/png", "application/pdf", "application/octet-stream"] {
            assert!(!is_text_type(t), "{t}");
        }
    }

    #[test]
    fn only_an_adapter_call_that_changes_the_external_is_a_write() {
        let call = |method: &str| json!({ "family": "adapters", "method": "call", "args": { "method": method } });
        assert!(writes_externally(&call("createRecord")));
        assert!(writes_externally(&call("ensureEventSubscription")));
        assert!(!writes_externally(&call("getFieldValue")));
        assert!(!writes_externally(&json!({ "family": "llm", "method": "extractCall.call", "args": { "method": "createRecord" } })));
    }

    #[tokio::test(start_paused = true)]
    async fn past_the_deadline_a_write_in_flight_finishes_and_a_read_still_waiting_is_dropped_after_the_grace() {
        let settled = std::rc::Rc::new(RefCell::new(Vec::new()));
        let mut in_flight = InFlight { futures: Vec::new() };
        for (id, writes, seconds) in [(1, true, 30), (2, false, 60), (3, false, 1)] {
            let settled = settled.clone();
            in_flight.push(
                writes,
                Box::pin(async move {
                    tokio::time::sleep(std::time::Duration::from_secs(seconds)).await;
                    settled.borrow_mut().push(id);
                    (id, Ok(json!({})))
                }),
            );
        }
        let stopping = tokio::time::Instant::now();
        in_flight.stop(PAST_DEADLINE_GRACE).await;
        // The quick read finished inside the grace, the write was awaited to
        // its end, and the slow read was dropped when the grace ran out.
        assert_eq!(*settled.borrow(), vec![3, 1]);
        assert_eq!(stopping.elapsed(), std::time::Duration::from_secs(30));
    }

    #[tokio::test]
    async fn requests_in_flight_together_are_first_served_in_the_order_the_engine_made_them_when_one_settles_at_once() {
        let begun = std::rc::Rc::new(RefCell::new(Vec::new()));
        let mut in_flight = InFlight { futures: Vec::new() };
        for id in 1..=4 {
            let begun = begun.clone();
            in_flight.push(
                false,
                Box::pin(async move {
                    begun.borrow_mut().push(id);
                    if id != 1 {
                        tokio::task::yield_now().await;
                    }
                    (id, Ok(json!({})))
                }),
            );
        }
        while !in_flight.futures.is_empty() {
            in_flight.next().await;
        }
        assert_eq!(*begun.borrow(), vec![1, 2, 3, 4]);
    }
    /// A fire's order: a fire answered with no run to start stores nothing; otherwise the run is
    /// started with the arguments the storing made, not the ones the program held.
    struct Fires {
        answer: Option<fn() -> FireAnswer>,
        started_with: std::cell::RefCell<Option<Vec<Js>>>,
    }

    impl FireRuns for Fires {
        fn answered_without_starting(&self, _: &FireRequest<'_>) -> Result<Option<FireAnswer>, String> {
            Ok(self.answer.map(|answer| answer()))
        }

        fn fire(&self, request: &FireRequest<'_>) -> Result<FireAnswer, String> {
            *self.started_with.borrow_mut() = Some(request.args.to_vec());
            Ok(FireAnswer::Started("run-1".into()))
        }
    }

    fn asked<'a>(args: &'a [Js]) -> FireRequest<'a> {
        FireRequest { file: None, function: "consume", imported: false, args, key: "k" }
    }

    #[test]
    fn a_fire_whose_run_exists_stores_nothing_and_a_new_one_is_started_with_what_was_stored() {
        let held = [Js::str("vendor file")];
        let stored = std::cell::Cell::new(0);
        let storing = async || {
            stored.set(stored.get() + 1);
            Ok(vec![Js::str("stored file")])
        };
        let already = Fires { answer: Some(|| FireAnswer::Started("run-0".into())), started_with: Default::default() };
        let answer = tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(fire_answered(&already, &asked(&held), storing, &|| true, &|| false)).unwrap();
        assert!(matches!(answer, FireAnswer::Started(run) if run == "run-0"));
        assert_eq!(stored.get(), 0, "nothing was stored for a fire that already ran");
        assert!(already.started_with.borrow().is_none());

        let fresh = Fires { answer: None, started_with: Default::default() };
        tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(fire_answered(&fresh, &asked(&held), storing, &|| true, &|| false)).unwrap();
        assert_eq!(stored.get(), 1);
        assert_eq!(fresh.started_with.borrow().as_deref(), Some(&[Js::str("stored file")][..]));

        let failing = async || -> Result<Vec<Js>, Stop> { Err("fire cannot pass the file \"a.txt\": gone".to_string().into()) };
        let refused = tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(fire_answered(&fresh, &asked(&held), failing, &|| true, &|| false));
        assert_eq!(refused.err(), Some(Stop::Failed("fire cannot pass the file \"a.txt\": gone".into())));

        // A lease lost while the files were stored: nothing is started.
        let lapsed = Fires { answer: None, started_with: Default::default() };
        let lost = tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(fire_answered(&lapsed, &asked(&held), storing, &|| false, &|| false));
        assert_eq!(lost.err(), Some(Stop::LeaseLost));
        assert!(lapsed.started_with.borrow().is_none(), "a stretch that lost its lease fires nothing");
    }

    #[test]
    fn a_fire_whose_segment_stopped_while_its_files_were_stored_starts_no_run() {
        let held = [Js::str("vendor file")];
        let fires = Fires { answer: None, started_with: Default::default() };
        let storing = async || Ok(vec![Js::str("stored file")]);
        let ended = tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(fire_answered(&fires, &asked(&held), storing, &|| true, &|| true));
        assert_eq!(ended.as_ref().err(), Some(&Stop::SegmentStopped));
        assert!(fires.started_with.borrow().is_none(), "a stopped segment fires nothing");
        let failed = fire_route_answer(ended, "run-7", wall_clock_fault(std::time::Duration::from_secs(5))).unwrap_err();
        assert!(failed.message.starts_with("MOVENG_LIMIT_WALL_CLOCK: this segment took longer than 5 seconds"), "{}", failed.message);
    }

    /// A lease lost while a fire stores its files, through the route itself (`runs.fire` served to a host whose
    /// segment's fence no run holds): the answer is the run's lease lost, by name, and no run was fired.
    #[test]
    fn a_lease_lost_while_a_fire_stores_its_files_is_the_routes_named_failure_and_nothing_is_fired() {
        use crate::doors::tests::{InboxProject, NOTED, SECRET};
        let project = InboxProject::with(NOTED, &format!("inbox:\n  external: inbox\n  webhook_secret: {SECRET}\n"), "");
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let fires = Fires { answer: None, started_with: Default::default() };
        let (answer, named_in_the_hosts_errors) = tokio::task::LocalSet::new().block_on(&runtime, async {
            let session = project.session().await;
            let (set, secrets) = (session.file_set(), session.secrets());
            let externals = session.externals_in(&set, &secrets);
            let host = SegmentHost::new(SegmentHostParts {
                segment_id: "seg-1".into(),
                run_id: "run-7".into(),
                fence: Some("a-fence-no-run-holds".into()),
                store: &*session.store,
                adapters: SegmentAdapters::new("seg-1", &externals, crate::credential_calls::CallOrigin::Arrival),
                documents: &session.documents,
                resumed_leaf: None,
                resumed_state: None,
                settling_race: None,
                keeps_trace: true,
                fires: Some(&fires),
            });
            let request = json!({ "family": "runs", "method": "fire", "args": { "segmentId": "seg-1", "function": "noted", "imported": false, "args": [], "key": "k" } });
            let answer = serve(&host, &request).await.unwrap_or_else(|Fault(message)| panic!("the host faulted: {message}"));
            let errors = host.host_errors.borrow();
            (answer, (errors.len(), errors.first().is_some_and(|error| error.lease_lost)))
        });
        assert_eq!(answer.pointer("/error/name"), Some(&json!("RunLeaseLost")), "{answer}");
        assert_eq!(named_in_the_hosts_errors, (1, true));
        assert!(fires.started_with.borrow().is_none(), "nothing was fired");
        let held = [Js::str("first"), Js::str("second")];
        // A refusal is the route's failure too, and starts nothing.
        let refusing = Fires { answer: None, started_with: Default::default() };
        let failing = async || -> Result<Vec<Js>, Stop> { Err("fire cannot pass the file \"b.txt\": gone".to_string().into()) };
        let refused = fire_route_answer(tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(fire_answered(&refusing, &asked(&held), failing, &|| true, &|| false)), "run-7", wall_clock_fault(std::time::Duration::from_secs(5))).unwrap_err();
        assert_eq!((refused.message.as_str(), refused.lease_lost), ("fire cannot pass the file \"b.txt\": gone", false));
        assert!(refusing.started_with.borrow().is_none(), "nothing was fired");
    }

    /// A priced call that failed after it was billed is answered with its error, by the `ref` of the host's
    /// own failure, and the cost lines beside it; the segment's account is charged them, so it agrees with the
    /// engine's ledger, and nothing goes to the run's total past the two.
    #[test]
    fn a_failed_priced_call_is_answered_with_its_error_and_cost_and_charged_to_the_segments_account() {
        use crate::doors::tests::{InboxProject, NOTED, SECRET};
        let project = InboxProject::with(NOTED, &format!("inbox:\n  external: inbox\n  webhook_secret: {SECRET}\n"), "");
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async {
            let session = project.session().await;
            let (set, secrets) = (session.file_set(), session.secrets());
            let externals = session.externals_in(&set, &secrets);
            let host = SegmentHost::new(SegmentHostParts {
                segment_id: "seg-1".into(),
                run_id: "run-7".into(),
                fence: None,
                store: &*session.store,
                adapters: SegmentAdapters::new("seg-1", &externals, crate::credential_calls::CallOrigin::Arrival),
                documents: &session.documents,
                resumed_leaf: None,
                resumed_state: None,
                settling_race: None,
                keeps_trace: true,
                fires: None,
            });
            let cost = Js::parse(br#"[{"source":"acme/small","microdollars":10}]"#).unwrap();
            let answer = failed_priced_call(&host, failure("cut short"), cost);
            assert_eq!(
                answer,
                json!(["o", [["error", ["o", [["message", "cut short"], ["ref", 0]]]], ["cost", ["l", [["o", [["source", "acme/small"], ["microdollars", 10]]]]]]]])
            );
            assert_eq!(*host.spent.borrow(), BTreeMap::from([("acme/small".to_owned(), 10.0)]));
            // A failure by name (a plugin call past the run's request limit) keeps its name, so the engine
            // does not forgive it where it forgives a plain failure.
            let limited = HostFailure { name: Some(crate::run_requests::RUN_REQUEST_LIMIT_NAME.to_owned()), ..failure("past the limit") };
            let answer = failed_priced_call(&host, limited, Js::parse(br#"[{"source":"adapter:scraper","microdollars":5}]"#).unwrap());
            assert_eq!(answer[1][0], json!(["error", ["o", [["message", "past the limit"], ["name", crate::run_requests::RUN_REQUEST_LIMIT_NAME], ["ref", 1]]]]));
            assert_eq!(*host.spent.borrow(), BTreeMap::from([("acme/small".to_owned(), 10.0), ("adapter:scraper".to_owned(), 5.0)]));
            let errors = host.host_errors.borrow();
            assert_eq!(errors.iter().map(|e| e.message.as_str()).collect::<Vec<_>>(), ["cut short", "past the limit"]);
            assert_eq!(errors[1].name.as_deref(), Some(crate::run_requests::RUN_REQUEST_LIMIT_NAME));
        });
    }

    /// A write that needs a vendor file, through the whole wiring: `drive` sets when the segment's reads end,
    /// and the fetch of the file (answered by the module with an address that never answers) is cut at that time,
    /// so the write is not sent. `drive` is given something that is no program, so it sets its clock and ends.
    #[test]
    fn a_write_needing_a_vendor_file_is_cut_with_the_segments_reads_and_is_not_applied() {
        use crate::doors::tests::{InboxProject, NOTED, SECRET};
        let project = InboxProject::with(NOTED, &format!("inbox:\n  external: inbox\n  webhook_secret: {SECRET}\n"), "");
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async {
            let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = format!("http://{}/file", silent.local_addr().unwrap());
            let asked = std::rc::Rc::new(Cell::new(0));
            tokio::task::spawn_local({
                let asked = asked.clone();
                async move {
                    let mut held = Vec::new();
                    while let Ok((stream, _)) = silent.accept().await {
                        asked.set(asked.get() + 1);
                        held.push(stream);
                    }
                }
            });
            let session = project.session().await;
            let (set, secrets) = (session.file_set(), session.secrets());
            let externals = session.externals_in(&set, &secrets);
            let adapters = SegmentAdapters::new("seg-1", &externals, crate::credential_calls::CallOrigin::Arrival);
            adapters.resolve("inbox", Some("inbox"), None, false).unwrap();
            let host = SegmentHost::new(SegmentHostParts {
                segment_id: "seg-1".into(),
                run_id: "run-7".into(),
                fence: None,
                store: &*session.store,
                adapters,
                documents: &session.documents,
                resumed_leaf: None,
                resumed_state: None,
                settling_race: None,
                keeps_trace: true,
                fires: None,
            });
            let started = std::time::Instant::now();
            let _ = drive(&host, "this is no program", std::time::Duration::from_millis(100)).await;
            let vendor = obj! { "__brand" => Js::str("FileRef"), "name" => Js::str("report.pdf"), "source" => Js::Obj(obj! { "adapterType" => Js::str("inbox"), "handle" => Js::Str(address) }) };
            let fields = Hv::Obj(vec![("Attachment".to_string(), Hv::File { id: 0, descriptor: vendor })]);
            let write = Hv::Obj(vec![("fields".to_string(), fields)]);
            // Without the cut the fetch waits for ever: the bound is only so that the test fails rather than hangs.
            let ended = tokio::time::timeout(std::time::Duration::from_secs(30), host.adapters.to_wire_write_input(&Js::Obj(Obj::new()), &write)).await;
            let failed = ended.expect("the fetch outlived the segment's reads").unwrap_err();
            assert_eq!(asked.get(), 1, "the vendor's address was asked, and never answered");
            assert!(started.elapsed() < std::time::Duration::from_secs(20), "{:?}", started.elapsed());
            assert!(failed.message().contains("the segment was stopped at its wall clock"), "{}", failed.message());
            assert_eq!(WriteOutcome::of_failed("createRecord", &failed), Some(WriteOutcome::NotApplied));
        });
    }

    /// A `fire` through the route itself (`runs.fire` served) whose segment has stopped: it fails with the wall clock's
    /// text and starts nothing.
    #[test]
    fn a_fire_served_to_a_stopped_segment_fails_with_the_wall_clock_and_fires_nothing() {
        use crate::doors::tests::{InboxProject, NOTED, SECRET};
        let project = InboxProject::with(NOTED, &format!("inbox:\n  external: inbox\n  webhook_secret: {SECRET}\n"), "");
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let fires = Fires { answer: None, started_with: Default::default() };
        let answer = tokio::task::LocalSet::new().block_on(&runtime, async {
            let session = project.session().await;
            let (set, secrets) = (session.file_set(), session.secrets());
            let externals = session.externals_in(&set, &secrets);
            let host = SegmentHost::new(SegmentHostParts {
                segment_id: "seg-1".into(),
                run_id: "run-7".into(),
                fence: None,
                store: &*session.store,
                adapters: SegmentAdapters::new("seg-1", &externals, crate::credential_calls::CallOrigin::Arrival),
                documents: &session.documents,
                resumed_leaf: None,
                resumed_state: None,
                settling_race: None,
                keeps_trace: true,
                fires: Some(&fires),
            });
            host.stops_at.set(Some((tokio::time::Instant::now(), std::time::Duration::from_secs(5))));
            let request = json!({ "family": "runs", "method": "fire", "args": { "segmentId": "seg-1", "function": "noted", "imported": false, "args": [], "key": "k" } });
            serve(&host, &request).await.unwrap_or_else(|Fault(message)| panic!("the host faulted: {message}"))
        });
        let message = answer.pointer("/error/message").and_then(Json::as_str).unwrap_or_default();
        assert!(message.starts_with("MOVENG_LIMIT_WALL_CLOCK: this segment took longer than 5 seconds"), "{answer}");
        assert!(fires.started_with.borrow().is_none(), "nothing was fired");
    }

    #[test]
    fn the_fetches_a_write_makes_end_when_the_segments_reads_do_and_the_write_is_then_not_applied() {
        use crate::doors::tests::{InboxProject, NOTED, SECRET};
        let project = InboxProject::with(NOTED, &format!("inbox:\n  external: inbox\n  webhook_secret: {SECRET}\n"), "");
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async {
            let session = project.session().await;
            let (set, secrets) = (session.file_set(), session.secrets());
            let externals = session.externals_in(&set, &secrets);
            let adapters = SegmentAdapters::new("seg-1", &externals, crate::credential_calls::CallOrigin::Arrival);
            adapters.reads_end_at(tokio::time::Instant::now() + std::time::Duration::from_millis(50));
            let sent = std::cell::Cell::new(false);
            let first_file = async {
                tokio::time::sleep(std::time::Duration::from_secs(60)).await;
                Ok(())
            };
            let started = std::time::Instant::now();
            let ended = adapters.read_until_the_segment_stops(first_file).await;
            // The write's own call comes after its fetches: it is reached only when they all ended.
            if ended.is_ok() {
                sent.set(true);
            }
            assert!(started.elapsed() < std::time::Duration::from_secs(5), "the fetch outlived the segment's reads");
            let failed = ended.unwrap_err().before_the_write_was_sent();
            assert_eq!(WriteOutcome::of_failed("createRecord", &failed), Some(WriteOutcome::NotApplied));
            assert!(!sent.get(), "the write was not sent");
        });
    }

    /// A file whose owner is a module no instance of which is in the segment has no bytes to have: the read fails, naming the file.
    #[test]
    fn a_read_of_a_file_whose_owner_is_not_in_the_segment_fails_naming_the_file() {
        use crate::doors::tests::{InboxProject, NOTED, SECRET};
        let project = InboxProject::with(NOTED, &format!("inbox:\n  external: inbox\n  webhook_secret: {SECRET}\n"), "");
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let failed = tokio::task::LocalSet::new().block_on(&runtime, async {
            let session = project.session().await;
            let (set, secrets) = (session.file_set(), session.secrets());
            let externals = session.externals_in(&set, &secrets);
            let host = SegmentHost::new(SegmentHostParts {
                segment_id: "seg-1".into(),
                run_id: "run-7".into(),
                fence: None,
                store: &*session.store,
                adapters: SegmentAdapters::new("seg-1", &externals, crate::credential_calls::CallOrigin::Arrival),
                documents: &session.documents,
                resumed_leaf: None,
                resumed_state: None,
                settling_race: None,
                keeps_trace: true,
                fires: None,
            });
            let file = obj! {
                "__brand" => Js::str("FileRef"),
                "name" => Js::str("a.txt"),
                "contentType" => Js::str("text/plain"),
                "source" => Js::Obj(obj! { "adapterType" => Js::str("crm"), "handle" => Js::str("h1") }),
            };
            file_text(&host, &file, None).await
        });
        let said = failed.expect_err("the file's owner is not here, so the read must fail, not give no text").message;
        assert!(said.starts_with("the file \"a.txt\" could not be read: ") && said.contains("no one instance of 'crm'"), "{said}");
    }

    /// The run's request limit is the run's own failure: `onError` never forgives it, so a read that hits it keeps its name.
    #[test]
    fn a_read_that_hits_the_request_limit_keeps_the_limits_name_and_message() {
        let hit = read_failure(Some("a.txt"), crate::remote::CallFailure::RequestLimit { message: "the run made 2 requests".into(), sent: false });
        assert_eq!(hit.name.as_deref(), Some("RunRequestLimitExceeded"));
        assert_eq!(hit.message, "the run made 2 requests");
    }

    /// Any other failure to get a file's bytes is a plain failure naming the file, which `onError` may forgive.
    #[test]
    fn a_read_the_module_failed_is_a_plain_failure_naming_the_file() {
        let failed = read_failure(Some("a.txt"), crate::remote::CallFailure::Adapter { message: "gone".into(), name: Some("NotFound".into()), status: None, code: None, refusal: None, unanswered: false });
        assert_eq!(failed.name, None);
        assert_eq!(failed.message, "the file \"a.txt\" could not be read: gone");
    }
}
