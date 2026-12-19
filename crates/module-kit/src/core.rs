//! Core slots: the host's own services, filled by a module
//! (docs/contracts/store-slot.md, limiter-slot.md,
//! wake-slot.md). Each
//! slot's methods are those documents' tables, method for method, carried in
//! the adapter protocol's envelope like every other module's (`store.open`,
//! `runs.start`, …), with a slot's results as its table gives them.
//!
//! A fenced store write that finds the run's lease gone fails with
//! [`ModuleError::run_lease_lost`].

use std::collections::BTreeMap;
use std::future::Future;

use module_wire::json::Js;
use serde::ser::SerializeMap;
use serde::{Deserialize, Serialize, Serializer};

use crate::context::{Answer, Ctx, ModuleError, from_js, to_js};
use crate::module::{LocalFuture, Module, manifest_frame};

/// The error code of a fenced write that found the run's lease gone: the
/// host treats it as losing the run.
pub const RUN_LEASE_LOST_CODE: &str = "run_lease_lost";

impl ModuleError {
    pub fn run_lease_lost(run_id: &str) -> ModuleError {
        ModuleError::new(RUN_LEASE_LOST_CODE, format!("run {run_id}'s lease is gone"))
            .with_data(Js::Obj(module_wire::obj! { "name" => Js::str("RunLeaseLost"), "runId" => Js::str(run_id) }))
    }
}

/// One slot: its params, its trait, and the module the host serves for it.
macro_rules! slot {
    (
        $(#[$doc:meta])*
        pub trait $Trait:ident served as $Served:ident in slot $slot:literal {
            $(
                $(#[$mdoc:meta])*
                $wire:literal => fn $method:ident($Params:ident { $( $(#[$fmeta:meta])* $field:ident : $fty:ty ),* $(,)? }) -> $Ret:ty;
            )*
        }
    ) => {
        $(
            #[derive(Debug, Clone, Deserialize)]
            #[serde(rename_all = "camelCase")]
            pub struct $Params { $( $(#[$fmeta])* pub $field: $fty, )* }
        )*

        $(#[$doc])*
        pub trait $Trait {
            $( $(#[$mdoc])* fn $method(&self, ctx: &Ctx, params: $Params) -> impl Future<Output = Answer<$Ret>>; )*
        }

        #[doc = concat!("A module filling the `", $slot, "` slot, as the host serves it.")]
        pub struct $Served<T> {
            name: String,
            module: T,
        }

        impl<T: $Trait> $Served<T> {
            pub fn new(name: impl Into<String>, module: T) -> $Served<T> {
                $Served { name: name.into(), module }
            }

            async fn answer(&self, ctx: &Ctx, method: &str, params: Js) -> Answer<Js> {
                match method {
                    $( $wire => to_js(&self.module.$method(ctx, from_js(method, &params)?).await?), )*
                    unknown => Err(ModuleError::not_implemented(unknown)),
                }
            }
        }

        impl<T: $Trait> Module for $Served<T> {
            fn manifest(&self) -> Js {
                let methods = [$( $wire.to_string() ),*];
                manifest_frame("core", &self.name, &[], &methods, &module_wire::obj! { "slot" => Js::str($slot) })
            }

            fn call<'a>(&'a self, ctx: &'a Ctx, method: &'a str, params: Js) -> LocalFuture<'a, Answer<Js>> {
                Box::pin(self.answer(ctx, method, params))
            }
        }
    };
}

// ── store ────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize)]
pub struct Opened {
    /// The team id the host's own runs are kept under.
    pub tenant: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunRow {
    pub id: String,
    pub file: String,
    pub movement: String,
    pub status: String,
    pub started_at: String,
    pub input: String,
    pub outcome: Option<String>,
    /// The delivery whose event started it (`runs.start`'s `deliveryId`).
    #[serde(default)]
    pub delivery_id: Option<String>,
    /// The run whose `fire` statement started it (`runs.start`'s `firedBy`).
    #[serde(default)]
    pub fired_by: Option<String>,
    /// The latest attempt's number, from 1; left out by a store that keeps no
    /// attempts (one attempt).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt: Option<i64>,
    /// The earlier attempts (`runs.rerun` keeps them), oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attempts: Vec<RunAttempt>,
}

/// One earlier attempt of a run, as `runs.rerun` kept it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunAttempt {
    pub attempt: i64,
    pub status: String,
    pub started_at: String,
    pub finished_at: Option<String>,
    /// The JSON object the attempt settled with.
    pub outcome: Js,
}

/// `runs.rerun`'s answer: the attempt the run now runs as.
#[derive(Debug, Clone, Serialize)]
pub struct Rerun {
    pub attempt: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct CancelRequest {
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ClaimedLeaf {
    pub reason: String,
    pub state: Js,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LeafRow {
    pub address: String,
    pub reason: String,
    pub status: String,
    pub wake_at: Option<String>,
}

/// `parks.states`'s answer row: a parked leaf of a parked run, with its state
/// (`null` for a state the store cannot read: that run is then left uncompared).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ParkedState {
    pub run_id: String,
    pub address: String,
    pub state: Js,
}

/// `parks.states`'s cursor: the last row of the page before.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatesCursor {
    pub run_id: String,
    pub address: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct JoinClosed {
    pub closed: bool,
}

/// A race the run owes (`parks.owedRaces`'s answer, and
/// `parks.commitSegment`'s `owedRaces`): its frame, and the state of an arm
/// that won it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OwedRace {
    pub frame_address: String,
    pub state: Js,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchExport {
    pub branch_address: String,
    pub branch_index: i64,
    pub exports: Js,
}

#[derive(Debug, Clone, Serialize)]
pub struct Lease {
    pub token: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ClaimedWork {
    pub id: String,
    pub kind: String,
    pub key: String,
    pub payload: Js,
    pub claim: String,
    /// The row's claims since it last succeeded, this one included, less
    /// those released as `busy`.
    pub attempts: i64,
}

/// One park's kind and what wakes it (`parks.commit`'s `park`).
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ParkKind {
    /// Arms the run's `resume_timer` row at `wake_at` (an earlier due time kept).
    #[serde(rename_all = "camelCase")]
    Timer { wake_at: String },
    /// Parks the wait at the address (its leaf's reason is `await`); a run
    /// with no such wait writes nothing. Any park at an address unparks the
    /// run's wait parked there before.
    #[serde(rename_all = "camelCase")]
    Wait { wait_id: String },
    /// A run paused at a limit.
    Limit,
}

/// A join frame's pending count a segment recorded (`parks.commitSegment`'s `joins`).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeldJoin {
    pub frame_address: String,
    pub pending: i64,
}

/// A park a segment made (`parks.commitSegment`'s `parks`): `parks.commit`'s
/// park without its run and fence.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeldPark {
    pub address: String,
    pub state: Js,
    pub park: ParkKind,
}

/// Where a segment leaves its run (`parks.commitSegment`'s `settle`):
/// `runs.settle`'s settle, kept in the segment's one write.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SegmentSettle {
    pub status: String,
    pub outcome: Js,
    pub at: String,
}

/// One arrival a module reported (`waits.log`'s `arrivals`).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewArrival {
    pub edge: String,
    /// The record whose edge it arrived on.
    pub key: String,
    /// `None`: this report is an arrival of its own (`#` and its seq is its identity).
    #[serde(default)]
    pub identity: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub landing: Option<Js>,
    /// The record is gone: nothing more arrives on its edges.
    #[serde(default)]
    pub gone: bool,
}

/// A wait parked at `address` that a logged arrival answers.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WaitWake {
    pub run_id: String,
    pub wait_id: String,
    pub address: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenedWait {
    pub wait_id: String,
}

/// An arrival a wait has yet to judge (`identity`: the reported one, else `#` and its seq).
#[derive(Debug, Clone, Serialize)]
pub struct LoggedArrival {
    pub seq: i64,
    pub identity: String,
    pub version: Option<String>,
    pub landing: Js,
}

#[derive(Debug, Clone, Serialize)]
pub struct WaitArrivals {
    pub arrivals: Vec<LoggedArrival>,
}

/// A wait parked on a record whose newest report is that it went
/// (`waits.stranded`, docs/contracts/stranded-waits.md).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Stranded {
    pub wait_id: String,
    pub run_id: String,
    pub adapter_type: String,
    pub edge: String,
    /// `None` for a wait opened on a record already gone.
    pub key: Option<String>,
    /// The record waited on, by its id, when `waits.open` named it.
    pub record_id: Option<String>,
    /// When the store found the wait parked on a deleted record.
    pub at: String,
    /// Whether the wait's leaf is still parked.
    pub parked: bool,
}

/// `waits.log`'s answer: the waits it answered and the waits it stranded.
#[derive(Debug, Clone, Serialize)]
pub struct Logged {
    pub wakes: Vec<WaitWake>,
    pub stranded: Vec<Stranded>,
}

/// Where a page of `waits.stranded` left off: its last wait.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StrandedAfter {
    pub at: String,
    pub wait_id: String,
}

/// Where a page of `runs.failed` left off: its last run.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FailedAfter {
    pub at: String,
    pub run_id: String,
}

/// Where a page of `releases.list` left off: its last release.
#[derive(Debug, Clone, Deserialize)]
pub struct ReleaseAfter {
    pub at: String,
    pub version: String,
}

/// A release the store was opened under, and when it first was (`releases.list`).
#[derive(Debug, Clone, Serialize)]
pub struct SeenRelease {
    pub version: String,
    pub at: String,
}

/// Where a page of `unjudged.list` left off: its last unjudged arrival.
#[derive(Debug, Clone, Deserialize)]
pub struct UnjudgedAfter {
    pub at: String,
    pub pipeline: String,
    pub arrival: String,
    #[serde(default)]
    pub attempt: u32,
}

/// A listen that could not judge an arrival (`unjudged.list`): the listen by
/// its pipeline, the arrival by its receipt key, its file and movement, the
/// kept delivery it came in, its edge, the module it came from and the
/// record, what landed as its module reported it, why, the run whose write
/// caused it, when, and which attempt at judging it (0 as delivered, one
/// more per replay).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnjudgedArrival {
    pub pipeline: String,
    pub arrival: String,
    pub file: String,
    pub movement: String,
    #[serde(default)]
    pub delivery_id: Option<String>,
    pub edge: String,
    #[serde(default)]
    pub adapter: Option<String>,
    #[serde(default)]
    pub record_id: Option<String>,
    /// `{ recordId?, recordType?, fields }`, as kept by `unjudged.note`.
    #[serde(default)]
    pub landing: Option<Js>,
    pub reason: String,
    #[serde(default)]
    pub cause: Option<String>,
    pub at: String,
    #[serde(default)]
    pub attempt: u32,
    /// Its listen waits on it: the host could not answer a function its
    /// filter calls, or an earlier arrival waits so (`unjudged.judged`
    /// clears it).
    #[serde(default)]
    pub waiting: bool,
}

/// What a `work.release` says of the claim.
#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ReleaseWhy {
    /// The work failed: the claim was an attempt.
    #[default]
    Failed,
    /// The row's run was held elsewhere: the attempt is given back.
    Busy,
    /// The work was done and is due again: the attempts start over.
    Rescheduled,
}

/// A work row to queue, as `work.enqueue` takes it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewWork {
    pub kind: String,
    pub key: String,
    pub payload: Js,
    pub due_at: Option<String>,
    pub team_id: Option<String>,
}

/// Where a delivery came in.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DeliverySource {
    Webhook,
    Hook,
    Emit,
    Cli,
    /// A poll of a listenable edge that fired a listen.
    Poll,
}

/// A delivery's receipt (`inbound.keepDelivery`'s `delivery`): the events it
/// produced, and the request it was received as (`request`: sensitive, kept
/// while the delivery is, for a replay). A second one with the same
/// `external_id` at the same subscription is a duplicate.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewDelivery {
    pub id: String,
    #[serde(default)]
    pub external_id: Option<String>,
    pub received_at: String,
    pub source: DeliverySource,
    pub inline: bool,
    #[serde(default)]
    pub replay_of: Option<String>,
    pub events: Vec<Js>,
    #[serde(default)]
    pub request: Option<Js>,
}

/// A delivery's arrivals (`inbound.keepDelivery`'s `arrivals`), logged in
/// the write that keeps it, after the receipt: a duplicate logs none.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeliveryArrivals {
    pub team_id: String,
    pub adapter_type: String,
    pub arrivals: Vec<NewArrival>,
    pub at: String,
    /// The module's re-send window, as `waits.log` takes it.
    pub resend_window_ms: i64,
}

/// A wait a kept delivery opens for a run it queued, before the run exists
/// (`inbound.keepDelivery`'s `waits`): reading from the mark before the
/// delivery's arrivals, live while the `fire_event` row `fire_key` is queued
/// or the run exists. `pre_noted` is the run's trigger, noted on it as
/// judged and not matching.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeliveryWait {
    pub run_id: String,
    pub edge: String,
    #[serde(default)]
    pub key: Option<String>,
    pub fire_key: String,
    #[serde(default)]
    pub pre_noted: Option<PreNoted>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PreNoted {
    pub identity: String,
    #[serde(default)]
    pub version: Option<String>,
}

/// `inbound.keepDelivery`'s answer: `false` for a duplicate, which wrote
/// nothing. When kept, `arrival_mark` is the mark before its arrivals (the
/// `arrivalMark` its `fire_event` rows carry). When the call carried
/// `arrivals`, `wakes` is the `wake_await` rows it queued, one per wait they
/// answer (an empty list for none): the rows its `waits.log` queued, never a
/// second set.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Kept {
    pub kept: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wakes: Option<Vec<NewWork>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arrival_mark: Option<i64>,
}

/// `waits.sweep`'s answer: how many arrivals went.
#[derive(Debug, Clone, Serialize)]
pub struct Swept {
    pub swept: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct DeliveryRun {
    pub id: String,
    pub status: String,
}

/// A kept delivery: `events` and `request` only from `inbound.delivery`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeliveryRow {
    pub id: String,
    pub subscription_id: String,
    pub external_id: Option<String>,
    pub received_at: String,
    pub source: DeliverySource,
    pub inline: bool,
    pub replay_of: Option<String>,
    pub event_count: i64,
    pub runs: Vec<DeliveryRun>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub events: Option<Vec<Js>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request: Option<Js>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Checkpoint {
    pub checkpoint: Js,
}

/// What a listen's heads were last resolved to: the heads, when, and why
/// the resolve failed (`None`: it did not).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListenResolution {
    pub heads: Vec<String>,
    pub resolved_at: Option<String>,
    pub failure: Option<String>,
    /// For each resolved hop whose changes are reported per record it hangs
    /// off, by its edge: those records' ids. Absent: none.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub parents: std::collections::BTreeMap<String, Vec<String>>,
}

/// A listen's kept state (`listens.states`): its resolution, why it is
/// paused (`None`: it is not) and how many arrivals it held and did not run
/// while paused (`listens.hold`; a resume clears it).
#[derive(Debug, Clone, Serialize)]
pub struct ListenState {
    #[serde(flatten)]
    pub resolution: ListenResolution,
    pub paused: Option<String>,
    pub held: u64,
}

/// The deepest write of a record within the loop window (`writes.depth`):
/// the run that made it and its place in its chain.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeepestWrite {
    pub run_id: String,
    pub depth: u32,
}

/// The module processes the hosts on this store started, at the version a
/// `processes.swap` writes over (0: never written).
#[derive(Debug, Clone, Serialize)]
pub struct ModuleProcesses {
    pub processes: Js,
    pub version: i64,
}

slot! {
    /// The store slot: a host's run state (runs, parks, joins, waits and
    /// the arrivals they read, leases, the work queue, library sources, pull
    /// cursors and event receipts). The meaning of each method is the
    /// run host's contract suite's.
    pub trait Store served as StoreModule in slot "store" {
        /// Always the first request.
        "store.open" => fn open(StoreOpen { #[serde(default)] settings: BTreeMap<String, String> }) -> Opened;
        "runs.start" => fn start_run(RunsStart { id: String, file: String, movement: String, started_at: String, input: String, #[serde(default)] delivery_id: Option<String>, #[serde(default)] fired_by: Option<String> }) -> ();
        /// `runs.start` and `events.claim` as one write: `false`, and no run,
        /// for an event the listen has run before.
        "events.startRun" => fn start_event_run(EventsStartRun {
            listen: String,
            key: String,
            id: String,
            file: String,
            movement: String,
            started_at: String,
            input: String,
            #[serde(default)]
            delivery_id: Option<String>,
            #[serde(default)]
            fired_by: Option<String>,
        }) -> bool;
        /// Runs still `running` whose lease lapsed or was never taken,
        /// started more than `stale_ms` ago, oldest first. A fired run
        /// (`fired_by`) whose lease was never taken is left out: it waits
        /// for its `fired_run` work row, however long.
        "runs.lapsed" => fn lapsed_runs(RunsLapsed { stale_ms: i64, limit: i64 }) -> Vec<String>;
        /// How many fired runs (`fired_by`) are still `running` or `parked`,
        /// under the store's tenant: the host's cap on fired runs open at
        /// once reads it, so a store must count them, never answer 0.
        "runs.openFired" => fn open_fired_runs(RunsOpenFired {}) -> i64;
        /// The ids of the runs `run_id` fired, oldest first (ties by id).
        "runs.firedBy" => fn runs_fired_by(RunsFiredBy { run_id: String }) -> Vec<String>;
        /// `status`: `completed`, `parked`, `running` or `failed`.
        "runs.settle" => fn settle_run(RunsSettle { run_id: String, status: String, outcome: Js, at: String }) -> ();
        /// A failed run's next attempt, as one write fenced like `parks.commit`:
        /// `None`, and nothing written, when the run's status is not `failed`.
        "runs.rerun" => fn rerun_run(RunsRerun { run_id: String, input: String, at: String, fence: String }) -> Option<Rerun>;
        "runs.markParked" => fn mark_parked(RunsMarkParked { run_id: String }) -> ();
        "runs.get" => fn run(RunsGet { run_id: String }) -> Option<RunRow>;
        /// Most recent first.
        "runs.list" => fn runs(RunsList { limit: i64 }) -> Vec<RunRow>;
        "runs.appendTrace" => fn append_trace(RunsAppendTrace { run_id: String, segment_id: String, entries: Vec<Js> }) -> ();
        "runs.traceLength" => fn trace_length(RunsTraceLength { run_id: String }) -> i64;
        /// Microdollars spent since the spend baseline.
        "runs.spent" => fn spent(RunsSpent { run_id: String }) -> f64;
        "runs.addSpend" => fn add_spend(RunsAddSpend { run_id: String, microdollars: f64 }) -> ();
        /// How many requests to outside systems the run has made, over all its segments.
        "runs.requests" => fn requests(RunsRequests { run_id: String }) -> u64;
        "runs.addRequests" => fn add_requests(RunsAddRequests { run_id: String, requests: u64 }) -> ();
        "runs.resetSpendBaseline" => fn reset_spend_baseline(RunsResetSpendBaseline { run_id: String }) -> ();
        "runs.requestCancel" => fn request_cancel(RunsRequestCancel { run_id: String, reason: Option<String> }) -> ();
        /// `None` when no cancel was asked.
        "records.cancelRequest" => fn cancel_request(RecordsCancelRequest { run_id: String }) -> Option<CancelRequest>;
        "records.markFailed" => fn mark_failed(RecordsMarkFailed { run_id: String, message: String }) -> ();
        "parks.putLeaf" => fn put_leaf(ParksPutLeaf { run_id: String, address: String, reason: String, wake_at: Option<String>, state: Js, fence: Option<String> }) -> ();
        "parks.claimLeaf" => fn claim_leaf(ParksClaimLeaf { run_id: String, address: String, reason: Option<String> }) -> Option<ClaimedLeaf>;
        "parks.finishLeaf" => fn finish_leaf(ParksFinishLeaf { run_id: String, address: String, fence: Option<String> }) -> ();
        "parks.leaves" => fn leaves(ParksLeaves { run_id: String, parked_only: bool, reason: Option<String>, due_by: Option<String> }) -> Vec<LeafRow>;
        /// Every leaf still `parked` of a run whose status is `parked`, with
        /// its saved state as `parks.claimLeaf` hands it back, by run id then
        /// address, strictly after `after`, at most `limit`. Claims nothing.
        /// A store may answer `method_not_implemented`: listen-fire then reads
        /// it as unable to list its waiting runs and does not compare them.
        "parks.states" => fn parked_states(ParksStates { after: Option<StatesCursor>, limit: i64 }) -> Vec<ParkedState>;
        "parks.deleteLeaves" => fn delete_leaves(ParksDeleteLeaves { run_id: String, addresses: Vec<String> }) -> ();
        /// One fenced write: the leaf, its kind's row, the run marked parked.
        /// A `Wait` park on a record already gone (the newest arrival logged
        /// on it after the wait's `since` is gone, or no key) strands the
        /// wait, now.
        "parks.commit" => fn commit_park(ParksCommit { run_id: String, address: String, state: Js, fence: Option<String>, park: ParkKind }) -> ();
        /// A segment's held writes as one fenced write: `joins` recorded as
        /// `joins.recordJoin` records them, `parks` committed in order as
        /// `parks.commit` commits each, `resumed` finished as
        /// `parks.finishLeaf` finishes it unless one of `parks` is at its
        /// address, the run marked parked when `parks` is not empty, and
        /// then `settle`, when given, settled as `runs.settle` settles it.
        /// Then `settled_race`'s `settle_race` row is deleted, and each of
        /// `owed_races` is queued as one (`work.enqueue` of key
        /// `settle_race:<runId>:<frameAddress>`, payload `{ runId,
        /// frameAddress, state }`, under `team_id`, due now).
        /// In the same write, each wait parked whose arrivals are unread
        /// (`waits.arrivals` lists some) gets a `wake_await { waitId,
        /// runId, address }` row under `team_id` (a deleted record wakes
        /// nothing: its waits keep waiting, stranded as `parks.commit`
        /// strands them);
        /// those wakes are the answer.
        "parks.commitSegment" => fn commit_segment(ParksCommitSegment {
            run_id: String,
            team_id: String,
            fence: Option<String>,
            resumed: Option<String>,
            joins: Vec<HeldJoin>,
            parks: Vec<HeldPark>,
            #[serde(default)]
            settle: Option<SegmentSettle>,
            #[serde(default)]
            owed_races: Vec<OwedRace>,
            #[serde(default)]
            settled_race: Option<String>,
        }) -> Vec<WaitWake>;
        /// The races the run owes: its `settle_race` rows' payloads, oldest first.
        "parks.owedRaces" => fn owed_races(ParksOwedRaces { run_id: String }) -> Vec<OwedRace>;
        "joins.recordJoin" => fn record_join(JoinsRecordJoin { run_id: String, frame_address: String, pending: i64, fence: Option<String> }) -> ();
        "joins.decrementJoin" => fn decrement_join(JoinsDecrementJoin { run_id: String, frame_address: String, branch_address: String, leaf_address: String }) -> JoinClosed;
        "joins.persistBranchExport" => fn persist_branch_export(JoinsPersistBranchExport { run_id: String, frame_address: String, branch_address: String, branch_index: i64, exports: Js }) -> ();
        "joins.collectBranchExports" => fn collect_branch_exports(JoinsCollectBranchExports { run_id: String, frame_address: String }) -> Vec<BranchExport>;
        "joins.hasPendingJoins" => fn has_pending_joins(JoinsHasPendingJoins { run_id: String }) -> bool;
        "joins.frames" => fn frames(JoinsFrames { run_id: String }) -> Vec<String>;
        /// The frames, their exports, and the `settle_race` rows owed at them.
        "joins.deleteFrames" => fn delete_frames(JoinsDeleteFrames { run_id: String, frame_addresses: Vec<String> }) -> ();
        /// The latest seq logged (store-wide; 0 for none): every `waits.log`
        /// call made after it logs under a greater seq.
        "waits.mark" => fn arrival_mark(WaitsMark {}) -> i64;
        /// Log the arrivals in order and queue a `wake_await` row per parked
        /// wait on their records, as one write: a crash leaves both or
        /// neither. Each row is `{ kind: "wake_await", key:
        /// "wake_await:<unique>", payload: { waitId, runId, address }, teamId }`,
        /// due now, one per wait however many of the arrivals answer it; the
        /// answer is those waits (a wait is parked while its leaf is kept).
        /// Never interleaved with a `Wait` park on the same record's edge. A
        /// repeat (an identity and version its record's edge logged within
        /// the retention) is skipped and wakes nothing; an arrival without an
        /// identity is never one. The answer is `{ wakes, stranded }`. A gone
        /// arrival (its record deleted) is logged but wakes nothing: it
        /// strands each wait parked on its record not stranded already
        /// (`stranded_at` = `at`, written as an ISO 8601 instant with
        /// milliseconds in UTC). Any other arrival clears the stranding of
        /// every wait on its record (the newest report wins) and wakes the
        /// parked ones. `stranded` is the waits the log left stranded. A
        /// wait whose record is deleted keeps waiting.
        /// An arrival whose identity and version its record's edge logged
        /// within the module's re-send window (`resend_window_ms` after
        /// that log) is a repeat and is not logged again, even after the
        /// sweep forgot its entry: keep identities apart from entries.
        "waits.log" => fn log_arrivals(WaitsLog { team_id: String, adapter_type: String, arrivals: Vec<NewArrival>, at: String, resend_window_ms: i64 }) -> Logged;
        /// A run that already waits on this edge of this record keeps that
        /// wait, and its `since`. No `key`: the record was already gone, so
        /// nothing arrives on it and a park on it strands it; a run that
        /// already waits on this edge of a record already gone keeps that
        /// wait.
        /// `record_id`: the record waited on, by its id, kept for
        /// `waits.stranded` to answer.
        "waits.open" => fn open_wait(WaitsOpen { run_id: String, team_id: String, adapter_type: String, edge: String, #[serde(default)] key: Option<String>, #[serde(default)] record_id: Option<String>, since: i64 }) -> OpenedWait;
        /// The arrivals logged after the wait's `since` on its record's edge
        /// that it has not noted, the first of each identity and version
        /// only, in log order.
        "waits.arrivals" => fn wait_arrivals(WaitsArrivals { wait_id: String }) -> WaitArrivals;
        /// Whether the arrival counts: it matched, and its identity did not
        /// at its last noted arrival. A noted arrival counts no more.
        "waits.note" => fn note_arrival(WaitsNote { wait_id: String, identity: String, version: Option<String>, matched: bool, leaf: Option<String>, fence: Option<String> }) -> bool;
        /// Forget at most `limit` arrivals that no live wait on their
        /// record's edge reads with a `since` below them and that are at or
        /// below the floor: the lowest mark an unexpired run lease took when
        /// it was claimed (`leases.claim` keeps `waits.mark` then), else the
        /// latest seq. A wait is live while its run exists, or one
        /// `inbound.keepDelivery` opened while its `fire_event` row is
        /// queued (not buried). `floor`: a mark the caller's own running
        /// steps hold in its process; nothing above it goes either. Forget
        /// too the identities past their re-send window. How many arrivals
        /// went.
        "waits.sweep" => fn sweep_arrivals(WaitsSweep { limit: i64, #[serde(default)] floor: Option<i64> }) -> Swept;
        /// The stranded waits, oldest stranded first (ties by wait id): the
        /// run's, given `run_id`; else every run's, at most `limit`, after
        /// the wait `after` names. A wait is stranded when it is parked on a
        /// record already gone: by a gone arrival `waits.log` logs while it
        /// is parked, or as `parks.commit` (or `parks.commitSegment`) parks
        /// it on a record whose newest arrival after its `since` is gone, or
        /// with no key. It stays stranded until `waits.log` logs another
        /// arrival on its record, or its run's rows go.
        "waits.stranded" => fn stranded_waits(WaitsStranded {
            #[serde(default)]
            run_id: Option<String>,
            #[serde(default)]
            after: Option<StrandedAfter>,
            #[serde(default)]
            limit: Option<i64>,
        }) -> Vec<Stranded>;
        /// `None` while another holds it.
        /// Keeps `waits.mark` now as the lease's mark: the sweep's floor
        /// while the lease holds.
        "leases.claim" => fn claim_lease(LeasesClaim { run_id: String, ttl_ms: i64 }) -> Option<Lease>;
        "leases.renew" => fn renew_lease(LeasesRenew { run_id: String, token: String, ttl_ms: i64 }) -> bool;
        "leases.release" => fn release_lease(LeasesRelease { run_id: String, token: String }) -> ();
        /// Drops the run's leaves, joins, waits and `settle_race` rows.
        "leases.dropRunState" => fn drop_run_state(LeasesDropRunState { run_id: String, fence: Option<String> }) -> bool;
        "work.enqueue" => fn enqueue(WorkEnqueue { kind: String, key: String, payload: Js, due_at: Option<String>, team_id: Option<String> }) -> ();
        /// Insert when no row has the key, in one write; a row there in any
        /// state (due, leased, dead) is left as it is. Whether it was queued.
        "work.enqueueIfAbsent" => fn enqueue_if_absent(WorkEnqueueIfAbsent { kind: String, key: String, payload: Js, due_at: Option<String>, team_id: Option<String> }) -> bool;
        /// `kinds` (a drain pool's) leases only rows of those kinds; absent, every kind.
        "work.claimDue" => fn claim_due(WorkClaimDue { limit: i64, lease_ms: i64, due_by: Option<String>, kinds: Option<Vec<String>> }) -> Vec<ClaimedWork>;
        "work.complete" => fn complete_work(WorkComplete { id: String, claim: String }) -> ();
        /// A row its caller queued a run lease out and ran itself, done:
        /// deleted unless a live claim holds it, with the waits opened under
        /// its key for runs that never started. Whether it was deleted.
        "work.completeKey" => fn complete_work_key(WorkCompleteKey { key: String }) -> bool;
        /// `why` absent is `failed`.
        "work.release" => fn release_work(WorkRelease { id: String, claim: String, due_at: Option<String>, #[serde(default)] why: ReleaseWhy }) -> ();
        /// Never claimed again, kept with `reason`, unless re-armed since the claim.
        "work.bury" => fn bury_work(WorkBury { id: String, claim: String, reason: String }) -> ();
        "sources.put" => fn put_source(SourcesPut { team_id: String, hash: String, source: String }) -> ();
        "sources.get" => fn source(SourcesGet { team_id: String, hash: String }) -> Option<String>;
        "inbound.checkpoint" => fn inbound_checkpoint(InboundCheckpoint { subscription_id: String }) -> Option<Checkpoint>;
        "inbound.saveCheckpoint" => fn save_inbound_checkpoint(InboundSaveCheckpoint { subscription_id: String, checkpoint: Js }) -> ();
        /// Each named listen's state, by its pipeline; one with nothing kept
        /// is absent.
        "listens.states" => fn listen_states(ListensStates { pipelines: Vec<String> }) -> BTreeMap<String, ListenState>;
        /// Hold the listen's resolve for `ttl_ms`, so one process lists it
        /// at a time; `None` while another's hold has not lapsed.
        "listens.claimResolve" => fn claim_listen_resolve(ListensClaimResolve { pipeline: String, ttl_ms: i64 }) -> Option<Lease>;
        /// Keep what the resolve held by `token` came to, the listen's
        /// `paused` as it is, and let the hold go, as one write. `false`, and
        /// nothing kept, when the hold lapsed and another took it since.
        "listens.saveResolution" => fn save_listen_resolution(ListensSaveResolution { pipeline: String, token: String, resolution: ListenResolution }) -> bool;
        /// Why the listen is paused (`None`: it is not), its resolution as it is.
        "listens.setPaused" => fn set_listen_paused(ListensSetPaused { pipeline: String, #[serde(default)] paused: Option<String> }) -> ();
        /// Count one arrival the paused listen held and did not run, adding
        /// to whatever other processes add; a listen that is not paused
        /// counts none.
        "listens.hold" => fn hold_listen_arrival(ListensHold { pipeline: String }) -> ();
        /// Keep a run's record write in the write ledger, with the run's
        /// place in its chain of writes and arrivals (`depth`, 0 for a run
        /// nothing in the ledger caused) and when it was sent (`at`), and
        /// forget every write made before `forget_before`, as one write.
        "writes.record" => fn record_write(WritesRecord {
            adapter: String,
            record_type: String,
            external_id: String,
            run_id: String,
            depth: u32,
            at: String,
            forget_before: String,
        }) -> ();
        /// The deepest write of the record made at or after `since`, the
        /// latest of those as deep; `None` for none.
        "writes.depth" => fn deepest_write(WritesDepth { adapter: String, record_type: String, external_id: String, since: String }) -> Option<DeepestWrite>;
        /// The failed runs, oldest failure first (ties by id): failed at or
        /// before `until`, after the run `after` names, at most `limit`.
        /// Read by the host's records door; a store that keeps none may
        /// answer `method_not_implemented`.
        "runs.failed" => fn failed_runs(RunsFailed { #[serde(default)] after: Option<FailedAfter>, until: String, limit: i64 }) -> Vec<RunRow>;
        /// Keep `version` as a release the store was opened under, at `at`,
        /// unless it was before: whether it is new.
        "releases.note" => fn note_release(ReleasesNote { version: String, at: String }) -> bool;
        /// The releases kept, oldest first (ties by version), after the one
        /// `after` names, at most `limit`.
        "releases.list" => fn releases(ReleasesList { #[serde(default)] after: Option<ReleaseAfter>, limit: i64 }) -> Vec<SeenRelease>;
        /// Keep that a listen could not judge an arrival, unless it was kept
        /// before for the same `pipeline`, `arrival` and `attempt` (whether
        /// it is new), and forget what was kept before `forget_before`, as
        /// one write. A store that keeps none may answer
        /// `method_not_implemented`.
        "unjudged.note" => fn note_unjudged(UnjudgedNote {
            pipeline: String,
            arrival: String,
            file: String,
            movement: String,
            #[serde(default)]
            delivery_id: Option<String>,
            edge: String,
            #[serde(default)]
            adapter: Option<String>,
            #[serde(default)]
            record_id: Option<String>,
            #[serde(default)]
            landing: Option<Js>,
            reason: String,
            #[serde(default)]
            cause: Option<String>,
            at: String,
            #[serde(default)]
            attempt: u32,
            #[serde(default)]
            waiting: bool,
            forget_before: String,
        }) -> bool;
        /// The unjudged arrivals kept, oldest first (ties by pipeline, then
        /// arrival, then attempt), after the one `after` names, only the
        /// listen `pipeline`'s when it names one, only those that wait when
        /// `waiting`, at most `limit`.
        "unjudged.list" => fn unjudged_arrivals(UnjudgedList { #[serde(default)] after: Option<UnjudgedAfter>, #[serde(default)] pipeline: Option<String>, #[serde(default)] waiting: bool, limit: i64 }) -> Vec<UnjudgedArrival>;
        /// The listen `pipeline` judged `arrival`: none of its facts waits
        /// any more. A store that keeps none waiting may answer
        /// `method_not_implemented`.
        "unjudged.judged" => fn judged_unjudged(UnjudgedJudged { pipeline: String, arrival: String }) -> ();
        /// One write: the receipt first, then the cursor (absent: left as it
        /// is), the arrivals and the work rows. A duplicate
        /// (`delivery.external_id` kept at this subscription before) writes
        /// nothing and answers `kept: false`. With `arrivals`: they are
        /// logged as `waits.log` logs them, with the `wake_await` row it
        /// queues per wait they answer, after `waits` open, each from
        /// `waits.mark` before the arrivals (its `pre_noted` trigger noted on
        /// it); each `fire_event` row's payload gains `arrivalMark`, that
        /// mark; and those wake rows are answered as `wakes`. The mark is
        /// answered as `arrival_mark`. A `fire_event` row this write queued
        /// that is buried (`work.bury`) takes with it the waits it opened
        /// for runs that never started. A `keep_delivery` that logs through the
        /// store's own `log_arrivals` has queued them already: it must not
        /// queue them a second time, or each wait wakes twice. Each of
        /// `unjudged` is kept as `unjudged.note` keeps one, in the same
        /// write (a store that keeps none ignores them).
        "inbound.keepDelivery" => fn keep_delivery(InboundKeepDelivery {
            subscription_id: String,
            #[serde(default, deserialize_with = "present")]
            checkpoint: Option<Js>,
            delivery: NewDelivery,
            work: Vec<NewWork>,
            #[serde(default)]
            arrivals: Option<DeliveryArrivals>,
            #[serde(default)]
            waits: Vec<DeliveryWait>,
            #[serde(default)]
            unjudged: Vec<UnjudgedArrival>,
        }) -> Kept;
        /// Clear a kept delivery's `external_id`, its receipt kept: its
        /// events failed inside the request, so the sender's retry under
        /// that id is a delivery of its own.
        "inbound.forgetDeliveryId" => fn forget_delivery_id(InboundForgetDeliveryId { id: String }) -> ();
        /// Most recent first, each with its runs and without its events;
        /// `since`: received at or after it.
        "inbound.deliveries" => fn deliveries(InboundDeliveries { subscription_id: Option<String>, since: Option<String>, limit: i64 }) -> Vec<DeliveryRow>;
        /// With its events and its runs; `None` when none is kept.
        "inbound.delivery" => fn delivery(InboundDelivery { id: String }) -> Option<DeliveryRow>;
        /// Forget at most `limit` deliveries received before `before` whose
        /// runs are settled (none `running` or `parked`) and that no
        /// `fire_event` row names (`payload.deliveryId`); how many went.
        "inbound.sweepDeliveries" => fn sweep_deliveries(InboundSweepDeliveries { before: String, limit: i64 }) -> i64;
        /// The module processes the hosts on this store started (so the next
        /// stops what a killed one left), with the list's version.
        "processes.list" => fn module_processes(ProcessesList {}) -> ModuleProcesses;
        /// Write `processes` only if the list is still at `version` (it moves
        /// to `version + 1`); `true` when it wrote.
        "processes.swap" => fn swap_module_processes(ProcessesSwap { version: i64, processes: Js }) -> bool;
        /// `true` the first time this event key reaches this listen; `false`
        /// for a redelivery, which runs nothing.
        "events.claim" => fn claim_event(EventsClaim { listen: String, key: String }) -> bool;
    }
}

/// A field that is present, even as `null`, is Some: `inbound.keepDelivery`'s
/// cursor is absent when it did not move, and may move to `null`.
fn present<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<Js>, D::Error> {
    Js::deserialize(deserializer).map(Some)
}

// ── limiter ──────────────────────────────────────────────────────────────────

/// One limit a call counts in: at most `calls` per `per_ms`, kept by a token
/// bucket ([`bucket_of`]), and at most `concurrent` permits held at once, in
/// the bucket `key` names (opaque). A `burst` the contract refuses
/// ([`burst_bound`]) is refused when the request is read, as `bad_request`.
#[derive(Debug, Clone, Deserialize)]
#[serde(try_from = "WireLimit")]
pub struct Limit {
    pub key: String,
    pub calls: Option<f64>,
    pub per_ms: Option<f64>,
    /// The bucket's size in calls, where the module declared one: a whole
    /// number, sent only beside `calls`.
    pub burst: Option<f64>,
    pub concurrent: Option<f64>,
}

impl Limit {
    /// `calls` per `per_ms`, when the limit gives both.
    pub fn rate(&self) -> Option<Rate> {
        Some(Rate { calls: self.calls?, per_ms: self.per_ms?, burst: self.burst })
    }
}

/// A limit as the wire carries it, before its `burst` is held to the contract.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireLimit {
    /// Read as any value, so a key that is not a text is refused in the contract's words.
    key: serde_json::Value,
    calls: Option<f64>,
    per_ms: Option<f64>,
    burst: Option<serde_json::Value>,
    concurrent: Option<f64>,
}

impl TryFrom<WireLimit> for Limit {
    type Error = String;

    fn try_from(WireLimit { key, calls, per_ms, burst, concurrent }: WireLimit) -> Result<Limit, String> {
        let serde_json::Value::String(key) = key else { return Err(".key: expected a string".into()) };
        for (name, n) in [("calls", calls), ("perMs", per_ms), ("concurrent", concurrent)] {
            if n.is_some_and(|n| counted(n).is_none()) {
                return Err(format!(".{name}: {WHOLE_NUMBER}"));
            }
        }
        if calls.is_some() != per_ms.is_some() {
            return Err(": calls and perMs go together".into());
        }
        let burst = burst_of(calls, burst.as_ref()).map_err(|m| format!(".{m}"))?;
        Ok(Limit { key, calls, per_ms, burst, concurrent })
    }
}

/// The text every limiter refuses a number it counts with (`WHOLE_NUMBER` in
/// TypeScript and in listen-fire).
pub const WHOLE_NUMBER: &str = "expected a whole number from 1 to 9007199254740991";

/// `n`, if it is a whole number from 1 that an `f64` holds exactly.
fn counted(n: f64) -> Option<f64> {
    whole(n).filter(|n| *n >= 1).map(|_| n)
}

/// `limiter.acquire`'s `cost`, a number the limiter counts.
fn cost_read<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<f64, D::Error> {
    counted(f64::deserialize(deserializer)?).ok_or_else(|| serde::de::Error::custom(format!("cost: {WHOLE_NUMBER}")))
}

/// `limiter.acquire`'s `holdMs`, a number the limiter counts. Absent or null, it is refused in
/// the shared text, as every limiter refuses it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HoldMs(pub i64);

impl<'de> Deserialize<'de> for HoldMs {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // A field left out reaches here as serde's reader of a missing field, which gives no
        // value: read as absent. A present value always reads as a JSON value.
        let given = serde_json::Value::deserialize(deserializer).ok();
        // Counted, so a whole number within the safe integers: the cast is exact.
        given.as_ref().and_then(serde_json::Value::as_f64).and_then(counted).map(|ms| HoldMs(ms as i64)).ok_or_else(|| serde::de::Error::custom(format!("holdMs: {WHOLE_NUMBER}")))
    }
}

/// A throttle with no `forMs`: the host sends the wire of before 0.18.0 (`OLD_HOST` in
/// TypeScript and in listen-fire).
pub const OLD_HOST: &str = "forMs: missing: the host speaks the limiter slot's wire of before 0.18.0 (until, an instant) and must be upgraded to 0.18.0";

/// `limiter.throttle`'s `forMs`, how long the hold lasts. Absent, it is the wire of before 0.18.0,
/// never a hold of none; null is refused as any other value that is not a count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ForMs(pub i64);

impl<'de> Deserialize<'de> for ForMs {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // As for `HoldMs`: only a field left out fails to read as a JSON value.
        let given = serde_json::Value::deserialize(deserializer).map_err(|_| serde::de::Error::custom(OLD_HOST))?;
        given.as_f64().and_then(counted).map(|ms| ForMs(ms as i64)).ok_or_else(|| serde::de::Error::custom(format!("forMs: {WHOLE_NUMBER}, got {given}")))
    }
}

/// `limiter.acquire`'s `limits`, each refusal naming the limit by its place,
/// as the contract's texts do (`limits[1].burst: …`): each key named once,
/// and each number the limiter counts a whole number from 1.
fn limits_read<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Vec<Limit>, D::Error> {
    let mut read: Vec<Limit> = Vec::new();
    for (i, limit) in Vec::<WireLimit>::deserialize(deserializer)?.into_iter().enumerate() {
        let limit = Limit::try_from(limit).map_err(|m| serde::de::Error::custom(format!("limits[{i}]{m}")))?;
        if read.iter().any(|earlier| earlier.key == limit.key) {
            return Err(serde::de::Error::custom(format!("limits[{i}].key: {} is named twice", serde_json::Value::from(limit.key))));
        }
        read.push(limit);
    }
    Ok(read)
}

/// A limit's `burst` as the wire gives it beside its `calls`, held to
/// [`burst_bound`]: the reading of every limiter (`burstRefusal` in
/// TypeScript, `burst_of` in listen-fire), with the same texts.
fn burst_of(calls: Option<f64>, burst: Option<&serde_json::Value>) -> Result<Option<f64>, String> {
    let burst = match burst {
        None | Some(serde_json::Value::Null) => return Ok(None),
        Some(burst) => burst,
    };
    let Some(calls) = calls else { return Err("burst: goes with `calls` and `per`".into()) };
    let calls = whole(calls).ok_or("calls: expected a whole number above 0")?;
    let burst = burst.as_u64().ok_or_else(|| format!("burst: expected a whole number above 0, got {burst}"))?;
    burst_bound(calls, burst)?;
    Ok(Some(burst as f64))
}

/// `n` as a whole number, if it is one that an `f64` holds exactly.
fn whole(n: f64) -> Option<u64> {
    (n.fract() == 0.0 && (0.0..=9_007_199_254_740_991.0).contains(&n)).then_some(n as u64)
}

/// A `burst` leaves at least one call of refill in a window: at most 95% of
/// `calls` less one. Reckoned in whole numbers, so every limiter agrees at
/// the edge (`0.95 × calls` can land a bit under a whole number).
pub fn burst_bound(calls: u64, burst: u64) -> Result<(), String> {
    if burst < 1 {
        return Err(format!("burst: expected a whole number above 0, got {burst}"));
    }
    let most = (95 * u128::from(calls)).saturating_sub(100) / 100;
    if most < 1 {
        return Err(format!("burst: a limit of 1 or 2 calls takes no burst, and this one has {calls}"));
    }
    if u128::from(burst) > most {
        return Err(format!("burst: {burst} is above {most}, the most a limit of {calls} calls takes (95% of calls, less one)"));
    }
    Ok(())
}

/// The share of a declared `calls` left unused: margin for the vendor's
/// clock and the network's delay.
pub const HEADROOM: f64 = 0.05;
/// The share of the usable calls that may go at once, where a limit declares no `burst`.
pub const BURST_SHARE: f64 = 0.25;
/// How much later than the earliest grant a refusal may name, as a share of
/// its wait, at random: callers refused together then do not all ask again
/// at one instant. listen-fire's own limiters add it.
pub const RETRY_SPREAD: f64 = 0.1;

/// At most `calls` in any `per_ms`, with the bucket `burst` calls deep where
/// the limit declares one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rate {
    pub calls: f64,
    pub per_ms: f64,
    pub burst: Option<f64>,
}

/// A rate's token bucket: the calls a window may use, what may go at once,
/// what refills over one window, and so how fast.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BucketSize {
    pub usable: f64,
    pub bucket: f64,
    pub refill: f64,
    pub rate_per_ms: f64,
}

/// The bucket of "`calls` per `per_ms`", as every limiter sizes it
/// (docs/contracts/limiter-slot.md): 95% of `calls` are usable; the bucket is
/// `burst`, else a quarter of them, and at least one token, or a call costing
/// one could never pass; the rest refill over each `per_ms`, at least one, so
/// a limit always refills. A window then passes fewer than the bucket plus
/// the refill, which is never more than `calls`. Fractions are kept, and the
/// arithmetic is done in listen-fire's order, so the results are the same bits.
pub fn bucket_of(rate: &Rate) -> BucketSize {
    let usable = rate.calls - rate.calls * HEADROOM;
    let bucket = rate.burst.unwrap_or_else(|| (usable * BURST_SHARE).max(1.0));
    let refill = (usable - bucket).max(1.0);
    BucketSize { usable, bucket, refill, rate_per_ms: refill / rate.per_ms }
}

/// An `acquire`'s answer. A refused call counts in no limit.
#[derive(Debug, Clone)]
pub enum Grant {
    Granted { permit: String },
    /// Ask again after this many milliseconds. A length of time, not an instant: the host
    /// turns it into one by its own clock, which may not be this module's.
    Refused { retry_after_ms: u64 },
}

impl Serialize for Grant {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(2))?;
        match self {
            Grant::Granted { permit } => {
                map.serialize_entry("granted", &true)?;
                map.serialize_entry("permit", permit)?;
            }
            Grant::Refused { retry_after_ms } => {
                map.serialize_entry("granted", &false)?;
                map.serialize_entry("retryAfterMs", retry_after_ms)?;
            }
        }
        map.end()
    }
}

slot! {
    /// The limiter slot: keeps the host's calls to modules and models inside
    /// the providers' limits. No method waits; the host does the waiting.
    /// Every request carries its limits, so a limiter keeps no configuration.
    pub trait Limiter served as LimiterModule in slot "limiter" {
        "limiter.open" => fn open(LimiterOpen { #[serde(default)] settings: BTreeMap<String, String> }) -> ();
        /// Granted only when every limit has room and `key` is not throttled;
        /// then the call counts in all of them at once. A permit never
        /// released lapses after `hold_ms`.
        "limiter.acquire" => fn acquire(LimiterAcquire { key: String, #[serde(deserialize_with = "cost_read")] cost: f64, #[serde(deserialize_with = "limits_read")] limits: Vec<Limit>, hold_ms: HoldMs }) -> Grant;
        /// A permit released twice, or never given, changes nothing.
        "limiter.release" => fn release(LimiterRelease { permit: String }) -> ();
        /// No call on `key` for the next `for_ms` milliseconds, from the module's own clock:
        /// the host sends how long, never an instant, as the two clocks may differ.
        "limiter.throttle" => fn throttle(LimiterThrottle { key: String, for_ms: ForMs }) -> ();
    }
}

// ── wake ─────────────────────────────────────────────────────────────────────

slot! {
    /// The wake slot: the host saying work is due, so whatever starts its
    /// workers (a cloud queue, a scheduled task service) starts one then.
    /// Each method answers once the wake is arranged, not once the work ran.
    /// `kind` is the work row's kind (`fire_event`, `resume_timer`, …); a
    /// module may start a worker for that kind's pool, or ignore it.
    pub trait Wake served as WakeModule in slot "wake" {
        /// Start a worker soon. Many in a row may start one.
        "wake.now" => fn now(WakeNow { kind: String }) -> ();
        /// Start a worker at `at` (an instant, as `Date.toISOString` writes
        /// it), never before; one in the past is `now`. Refuse an `at` that
        /// is not an instant with `ModuleError::bad_request`.
        "wake.at" => fn at(WakeAt { kind: String, at: String }) -> ();
    }
}

// ── ocr ──────────────────────────────────────────────────────────────────────

/// One cost line of a read: what it spent, as the run's spend counts it.
#[derive(Debug, Clone, Serialize)]
pub struct OcrCost {
    pub label: String,
    pub microdollars: u64,
}

/// An `ocr.read`'s answer.
#[derive(Debug, Clone, Serialize)]
pub struct OcrRead {
    /// Every page's text, in page order; empty when the pages hold none.
    pub text: String,
    /// The pages read (an image is one).
    pub pages: u64,
    /// Required, and not zero for pages read unless the module is free:
    /// the host refuses a read its run's cost cap cannot count.
    pub cost: Vec<OcrCost>,
}

slot! {
    /// The ocr slot: a scanned PDF's or an image's bytes in, their text out.
    /// The host asks it of a file with no text layer of its own; a module
    /// asks it through the host (`Ctx::ocr`). Refuse bytes of a type the
    /// module does not read with the code `unsupported_type`. The optional
    /// `ocr.prices` (a price per page) is not part of this trait: a module
    /// publishing one serves it beside it.
    pub trait Ocr served as OcrModule in slot "ocr" {
        "ocr.read" => fn read(OcrReadRequest {
            #[serde(deserialize_with = "crate::host_ocr::base64_bytes")]
            bytes: Vec<u8>,
            content_type: String,
            #[serde(default)]
            name: Option<String>,
            label: String,
        }) -> OcrRead;
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    /// The table every limiter sizes its buckets by: listen-fire's tests and
    /// the TypeScript limiter's read it too.
    fn shared_sizes() -> Value {
        serde_json::from_str(include_str!("../../../packages/engine-contracts/conformance/limiter-buckets.json")).unwrap()
    }

    fn acquire_of(limit: Value) -> Answer<LimiterAcquire> {
        let params = json!({ "key": "k", "cost": 1, "holdMs": 1000, "limits": [{ "key": "a", "concurrent": 1 }, limit] });
        from_js("limiter.acquire", &Js::parse(params.to_string().as_bytes()).unwrap())
    }

    #[test]
    fn every_bucket_in_the_shared_table_is_sized_as_the_table_says() {
        let table = shared_sizes();
        assert_eq!((table["headroom"].as_f64(), table["burstShare"].as_f64()), (Some(HEADROOM), Some(BURST_SHARE)));
        let sizes = table["sizes"].as_array().unwrap();
        assert!(sizes.len() >= 10);
        for size in sizes {
            let rate = Rate { calls: size["calls"].as_f64().unwrap(), per_ms: size["perMs"].as_f64().unwrap(), burst: size["burst"].as_f64() };
            let sized = bucket_of(&rate);
            let near = |got: f64, key: &str| assert!((got - size[key].as_f64().unwrap()).abs() < 1e-9, "{size}: {key} {got}");
            near(sized.bucket, "bucket");
            near(sized.refill, "refill");
            assert_eq!(sized.usable, rate.calls - rate.calls * HEADROOM, "{size}");
            assert_eq!(sized.rate_per_ms, sized.refill / rate.per_ms, "{size}");
            assert_eq!((sized.bucket + sized.refill).ceil() - 1.0, size["mostInWindow"].as_f64().unwrap(), "{size}");
        }
    }

    #[test]
    fn a_limit_is_sized_from_what_the_wire_carries() {
        let read = acquire_of(json!({ "key": "r", "calls": 900, "perMs": 60000, "burst": 200 })).unwrap();
        let rate = read.limits[1].rate().unwrap();
        assert_eq!(rate, Rate { calls: 900.0, per_ms: 60_000.0, burst: Some(200.0) });
        assert_eq!((bucket_of(&rate).bucket, bucket_of(&rate).refill), (200.0, 655.0));
        assert_eq!(read.limits[0].rate(), None);
        let without = acquire_of(json!({ "key": "r", "calls": 900, "perMs": 60000, "burst": null })).unwrap();
        assert_eq!(without.limits[1].burst, None);
    }

    #[test]
    fn every_burst_in_the_shared_table_is_refused_as_the_table_says() {
        for case in shared_sizes()["bursts"].as_array().unwrap() {
            let refused = case["refused"].as_bool().unwrap();
            let read = acquire_of(json!({ "key": "r", "calls": case["calls"], "perMs": 60000, "burst": case["burst"] }));
            match read {
                Ok(read) => {
                    assert!(!refused, "{case}: read");
                    assert_eq!(read.limits[1].burst, case["burst"].as_f64(), "{case}");
                }
                Err(error) => {
                    assert!(refused, "{case}: {}", error.message);
                    assert_eq!(error.code, "bad_request", "{case}");
                }
            }
        }
    }

    /// serde puts the place in the request after the kit's text (` at line 1 column …`).
    #[test]
    fn every_request_the_shared_table_refuses_is_refused_with_its_text() {
        let refused = shared_sizes()["refusedRequests"].as_array().unwrap().clone();
        assert!(refused.len() >= 26, "{} refused requests", refused.len());
        for case in refused {
            let read = from_js::<LimiterAcquire>("limiter.acquire", &Js::parse(case["params"].to_string().as_bytes()).unwrap());
            let error = read.err().unwrap_or_else(|| panic!("{}: read", case["what"]));
            let said = format!("limiter.acquire: {} at line 1 column ", case["refusal"].as_str().unwrap());
            assert!(error.code == "bad_request" && error.message.starts_with(&said), "{}: {} {}", case["what"], error.code, error.message);
        }
    }

    /// A throttle says how long, not until when: the host's clock is not the limiter's.
    #[test]
    fn a_throttle_is_read_as_how_long_and_one_of_the_wire_before_0_18_0_is_refused() {
        let read = |params: Value| from_js::<LimiterThrottle>("limiter.throttle", &Js::parse(params.to_string().as_bytes()).unwrap());
        assert_eq!(read(json!({ "key": "k", "forMs": 30_000 })).unwrap().for_ms, ForMs(30_000));
        let old = read(json!({ "key": "k", "until": "2026-10-21T12:00:30.000Z" })).err().unwrap();
        assert!(old.code == "bad_request" && old.message.contains("forMs"), "{} {}", old.code, old.message);
        assert_eq!(old.message.split(" at line ").next(), Some(format!("limiter.throttle: {OLD_HOST}").as_str()), "the shared text");
        for hold in [json!(0), json!(-5), json!(1.5), json!("5"), json!(null)] {
            let refused = read(json!({ "key": "k", "forMs": hold })).err().unwrap();
            assert!(refused.code == "bad_request" && refused.message.contains(&format!("forMs: {WHOLE_NUMBER}")), "{hold}: {}", refused.message);
        }
    }

    #[test]
    fn a_refused_burst_says_why_in_the_contracts_words_and_names_its_limit() {
        let message = |limit: Value| acquire_of(limit).unwrap_err().message;
        let starts = |limit: Value, text: &str| {
            let message = message(limit);
            assert!(message.starts_with(&format!("limiter.acquire: {text}")), "{message}");
        };
        starts(json!({ "key": "r", "calls": 900, "perMs": 60000, "burst": 855 }), "limits[1].burst: 855 is above 854, the most a limit of 900 calls takes (95% of calls, less one)");
        starts(json!({ "key": "r", "calls": 2, "perMs": 60000, "burst": 1 }), "limits[1].burst: a limit of 1 or 2 calls takes no burst, and this one has 2");
        starts(json!({ "key": "r", "calls": 900, "perMs": 60000, "burst": 1.5 }), "limits[1].burst: expected a whole number above 0, got 1.5");
        starts(json!({ "key": "r", "calls": 900, "perMs": 60000, "burst": 0 }), "limits[1].burst: expected a whole number above 0, got 0");
        starts(json!({ "key": "r", "concurrent": 2, "burst": 3 }), "limits[1].burst: goes with `calls` and `per`");
        starts(json!({ "key": "r", "calls": 9.5, "perMs": 60000, "burst": 3 }), "limits[1].calls: expected a whole number from 1 to 9007199254740991");
    }
}
