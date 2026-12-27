//! What a run asks of the world, one trait per host family. Each mirrors a
//! core slot (store, models, judge, files, adapters, modules, secrets,
//! clock and ids, trace); the run host's rules (leases, fencing, parking)
//! stay the engine's and the store's. A family a host leaves unfilled
//! refuses whatever is asked of it, naming the request, so a movement that
//! needs it fails loudly rather than silently doing nothing.
//!
//! These are the same requests the JSON boundary carries
//! (docs/contracts/host-families.md, crate::host builds each one): the typed
//! route reads them into these calls (super::serve), so there is one
//! engine and one request shape.
//!
//! Every call is asynchronous, and there is no other shape: a call is made
//! with the host to itself (`&mut self`) and returns a [`HostFuture`] that
//! owns whatever it still needs, so the run can lend the host to its next
//! request while this one is out. The engine asks several things at once
//! (the arms of an `all(...)`, a concurrent `map`), and the run starts each
//! as it is asked and reads each answer as it lands, in any order. A host
//! that answers from memory returns [`ready`].

use std::future::Future;
use std::pin::Pin;

use serde::{Deserialize, Serialize};

use super::data::{Data, FileDescriptor, FileRef};

/// A request the host could not serve. The run fails with its message.
#[derive(Debug, Clone, PartialEq)]
pub struct HostFailure {
    pub message: String,
    /// The error's class, when the host has one (`LeaseLostError`, …).
    pub name: Option<String>,
}

impl HostFailure {
    pub fn new(message: impl Into<String>) -> HostFailure {
        HostFailure { message: message.into(), name: None }
    }

    /// A priced call (a model, the judge, a plugin, a file read) refused
    /// because the run's budget (its `budget` field) cannot cover it. The run
    /// ends at its cost cap where its own figures say the cap is met, and
    /// fails with this message where they do not.
    pub fn budget(message: impl Into<String>) -> HostFailure {
        HostFailure { message: message.into(), name: Some(BUDGET.into()) }
    }

    pub(crate) fn is_budget(&self) -> bool {
        self.name.as_deref() == Some(BUDGET)
    }
}

const BUDGET: &str = "budget";

impl From<String> for HostFailure {
    fn from(message: String) -> HostFailure {
        HostFailure::new(message)
    }
}

impl From<&str> for HostFailure {
    fn from(message: &str) -> HostFailure {
        HostFailure::new(message)
    }
}

pub type HostResult<T> = Result<T, HostFailure>;

/// One host call's answer, still to come. Runtime-agnostic: any executor
/// polls it, and nothing here needs one in particular.
pub type HostFuture<T> = Pin<Box<dyn Future<Output = HostResult<T>>>>;

/// An answer already in hand, as a call's future.
pub fn ready<T: 'static>(result: HostResult<T>) -> HostFuture<T> {
    Box::pin(std::future::ready(result))
}

pub(crate) fn unserved_failure(what: &str) -> HostFailure {
    HostFailure::new(format!("this host does not serve {what}"))
}

pub(crate) fn unserved<T: 'static>(what: &str) -> HostFuture<T> {
    ready(Err(unserved_failure(what)))
}

/// What a paid service spent on one call, charged to the run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cost {
    /// Who charged it (`model:<id>`, `adapter:<slug>`, `plugin:<name>`).
    pub source: String,
    pub microdollars: f64,
}

/// A parked flow's state, as the engine wrote it. Opaque: a store keeps it
/// (serde writes it as JSON) and hands it back to resume from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ParkedState(pub(crate) serde_json::Value);

impl ParkedState {
    /// Parked on an `until`'s timer: woken, it tests its condition again
    /// rather than stepping past.
    pub(crate) fn is_until(&self) -> bool {
        let entries = self.0.get(1).and_then(serde_json::Value::as_array);
        entries.into_iter().flatten().any(|entry| entry.get(0).and_then(serde_json::Value::as_str) == Some("until") && entry.get(1) == Some(&serde_json::Value::Bool(true)))
    }
}

/// A finished branch's exports at a join, as the engine wrote them. Opaque,
/// as a parked state is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct BranchExports(pub(crate) serde_json::Value);

// ── store ──

#[derive(Debug, Clone, PartialEq)]
pub struct TimerPark {
    pub address: String,
    pub state: ParkedState,
    /// When to resume it, an ISO 8601 instant.
    pub wake_at: String,
}

/// A flow parked on a wait ([`Store::open_wait`]): an arrival the wait
/// reads wakes it.
#[derive(Debug, Clone, PartialEq)]
pub struct WaitPark {
    pub address: String,
    pub state: ParkedState,
    pub wait_id: String,
}

/// A wait to open: this run waits on `edge` of the record its adapter keys
/// `key`, reading what arrives after the mark `since`. `key` None: the
/// adapter said the record is gone, so nothing will arrive on the wait,
/// and a flow parked on it is stranded.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenWait {
    pub adapter_type: String,
    pub edge: String,
    pub key: Option<String>,
    /// The record waited on, as the engine reads its id; None from an
    /// engine that names none.
    pub record_id: Option<String>,
    pub since: i64,
}

/// One arrival logged on a wait's record, not yet judged by the wait.
#[derive(Debug, Clone, PartialEq)]
pub struct LoggedArrival {
    pub seq: i64,
    pub identity: String,
    pub version: Option<String>,
    /// `{recordId?, recordType?, fields}`, or null.
    pub landing: Data,
}

/// What a wait has yet to judge, in log order.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WaitArrivals {
    pub arrivals: Vec<LoggedArrival>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BranchExport {
    pub branch_address: String,
    pub branch_index: i64,
    pub exports: BranchExports,
}

/// Where a run's parked flows live, and the run's control: its locks and
/// its cancel gate. `keeps_parks` false (the default) tells the engine the
/// host cannot park, and a `sleep` or an `await` fails the run.
///
/// Saving and loading a library's text (`save_source`, `load_source`) are
/// required, with no default: a run that links a library and then parks names
/// the library's text by hash in the park, and a store that cannot keep it
/// would fail only at park time. A store without them does not compile
/// (error E0046 names the missing method); the remedy is to keep each text
/// under its content hash and answer a load from the same place.
///
/// ```compile_fail,E0046
/// use movement_engine::embed::Store;
/// struct NoSources;
/// impl Store for NoSources {
///     fn keeps_parks(&self) -> bool {
///         true
///     }
/// }
/// ```
pub trait Store {
    fn keeps_parks(&self) -> bool {
        false
    }
    fn commit_timer_park(&mut self, _park: TimerPark) -> HostFuture<()> {
        unserved("park.sink.commitTimerPark")
    }
    fn commit_suspension(&mut self, _address: &str, _state: ParkedState) -> HostFuture<()> {
        unserved("park.sink.commitSuspension")
    }
    fn record_join(&mut self, _frame_address: &str, _parked_children: i64) -> HostFuture<()> {
        unserved("park.sink.recordJoin")
    }
    /// A resumed branch completed: whether that closed its join.
    fn decrement_join(&mut self, _frame_address: &str, _branch_address: &str, _leaf_address: &str) -> HostFuture<bool> {
        unserved("park.sink.decrementJoin")
    }
    fn persist_branch_export(&mut self, _frame_address: &str, _export: BranchExport) -> HostFuture<()> {
        unserved("park.sink.persistBranchExport")
    }
    fn collect_branch_exports(&mut self, _frame_address: &str) -> HostFuture<Vec<BranchExport>> {
        unserved("park.sink.collectBranchExports")
    }
    /// Every park at or below each prefix withdrawn (a race's losers).
    fn cancel_subtrees(&mut self, _subtree_addresses: &[String], _exclude_leaf: Option<&str>) -> HostFuture<()> {
        unserved("park.sink.cancelSubtrees")
    }
    /// The arrival log's mark now: every arrival logged after this answer is
    /// above it. The waits family (`park.waits`) is what an `await` on an
    /// adapter's listenable edge reads. A store that keeps parks and leaves
    /// it unserved fails such a run where the awaited record enters it (the
    /// mark is asked for before the record's write or read), not at the
    /// await.
    fn wait_mark(&mut self) -> HostFuture<i64> {
        unserved("park.waits.mark")
    }
    /// The wait's id; a run that already waits on this edge of this record
    /// keeps that wait and its mark.
    fn open_wait(&mut self, _wait: OpenWait) -> HostFuture<String> {
        unserved("park.waits.open")
    }
    /// The arrivals after the wait's mark it has not noted, the first of each
    /// identity and version only.
    fn wait_arrivals(&mut self, _wait_id: &str) -> HostFuture<WaitArrivals> {
        unserved("park.waits.arrivals")
    }
    /// The wait judged an arrival: whether it counts (it matched, and the
    /// record did not match at its last noted arrival).
    fn note_arrival(&mut self, _wait_id: &str, _identity: &str, _version: Option<&str>, _matched: bool) -> HostFuture<bool> {
        unserved("park.waits.note")
    }
    fn commit_wait_park(&mut self, _park: WaitPark) -> HostFuture<()> {
        unserved("park.sink.commitAwaitPark")
    }
    /// "Resume the run parked on this wait": something landed while it parked.
    fn wake_wait(&mut self, _wait_id: &str) -> HostFuture<()> {
        unserved("park.wake")
    }
    /// A library's text kept once by its content: answered with its hash.
    fn save_source(&mut self, source: &str) -> HostFuture<String>;
    /// A kept text by its hash; `None` when none is kept under it.
    fn load_source(&mut self, hash: &str) -> HostFuture<Option<String>>;
    /// The cross-run write locks: answered with a token once held. One
    /// process running one segment at a time holds a lock as soon as it asks.
    fn acquire_locks(&mut self, names: &[String]) -> HostFuture<String> {
        ready(Ok(names.join(",")))
    }
    fn release_locks(&mut self, _token: &str) -> HostFuture<()> {
        ready(Ok(()))
    }
    /// The cancel gate, asked as a segment starts, before every request
    /// that leaves the run, and once every 256 statements (crate::cancel_gate).
    fn cancelled(&mut self) -> HostFuture<bool> {
        ready(Ok(false))
    }
}

// ── models and the judge ──

/// One model call, the extraction call's: its user turn as `blocks`, the last
/// the shape.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelCall {
    pub system: String,
    pub blocks: Vec<serde_json::Value>,
    pub label: String,
    pub model: String,
    pub effort: Option<String>,
    pub max_tokens: Option<u64>,
    /// The run's remaining budget, as the engine states it.
    pub budget: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelReply {
    /// The reply's JSON, as the model wrote it.
    pub parsed_json: Data,
    pub raw_text: Option<String>,
    pub cost: Vec<Cost>,
}

/// The models slot.
pub trait Models {
    fn call(&mut self, call: ModelCall) -> HostFuture<ModelReply>;
}

#[derive(Debug, Clone, PartialEq)]
pub struct Arbitration {
    /// What the write asserts, and the records it might be.
    pub asserted: Data,
    pub candidates: Data,
    pub record_type: String,
    pub constraints: Data,
    /// The asking run's pin (a release's version).
    pub language_version: String,
    pub budget: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Verdict {
    /// Which candidate the write is, if any.
    pub index: Option<usize>,
    /// Why the judge could not judge, when it could not: the write then
    /// goes on without a match, as the engine's own rules leave it.
    pub judge_unavailable: Option<String>,
    pub cost: Vec<Cost>,
}

/// The judge slot: the fuzzy identity judge for `unique by`.
pub trait Judge {
    fn arbitrate(&mut self, arbitration: Arbitration) -> HostFuture<Verdict>;
}

// ── files ──

#[derive(Debug, Clone, PartialEq)]
pub enum FileText {
    Text { text: String, raw_text_id: Option<String> },
    Unreadable { detail: Option<String> },
}

/// The files slot. A file the host makes is numbered by the host
/// (`FileRef::id`) and named back to it by that number.
pub trait Files {
    /// `FILE(content, type)`'s artifact, `kind` "pdf" or "text".
    fn render(&mut self, _content: &str, _kind: &str) -> HostFuture<FileRef> {
        unserved("files.render")
    }
    fn file_text(&mut self, _file: &FileRef, _budget: &serde_json::Value) -> HostFuture<(FileText, Vec<Cost>)> {
        unserved("files.resolveFileText")
    }
}

impl FileRef {
    /// A file the host made, numbered `id`.
    pub fn made(id: u32, descriptor: FileDescriptor) -> FileRef {
        FileRef { id, descriptor: Some(descriptor) }
    }
}

// ── adapters ──

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Source,
    Target,
}

/// `connect <adapter> using <credential>`, resolved for this run.
#[derive(Debug, Clone, PartialEq)]
pub struct AdapterRequest {
    pub adapter_type: String,
    pub credentials_id: Option<String>,
    pub construction_args: Vec<(String, String)>,
    pub role: Role,
    /// A rehearsal: the instance captures its writes and never makes them.
    pub dry_run: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AdapterInstance {
    /// The host's id for it, meaningful within the run.
    pub id: String,
    /// The adapter protocol methods it implements.
    pub methods: Vec<String>,
}

/// One adapter protocol call: `args` is its one argument object, the
/// position it reads from leading (`{position, …}`) when it has one.
#[derive(Debug, Clone, PartialEq)]
pub struct AdapterCall {
    pub instance: String,
    pub method: String,
    pub args: Data,
}

/// The adapter's own refusal, which a movement can see (`kind` is the
/// protocol's: `adapter_error`, `not_found`, …).
#[derive(Debug, Clone, PartialEq)]
pub struct AdapterError {
    pub kind: String,
    pub message: String,
    /// The refusal a module met a write with, in the one shape every host
    /// hands on (`{ kind, message, fields }`). The engine, not the host,
    /// decides whether a handler takes it.
    pub refusal: Option<WriteRefusal>,
}

/// A write a system refused for a reason a program may handle: the `kind` its
/// module declared on the record type, the module's own sentence, and the
/// fields the module sent with it, as sent.
#[derive(Debug, Clone, PartialEq)]
pub struct WriteRefusal {
    pub kind: String,
    pub message: String,
    pub fields: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AdapterReply {
    pub outcome: Result<Option<Data>, AdapterError>,
    pub cost: Vec<Cost>,
}

impl AdapterReply {
    pub fn ok(result: Data) -> AdapterReply {
        AdapterReply { outcome: Ok(Some(result)), cost: Vec::new() }
    }
    /// Answered with nothing (`undefined`).
    pub fn nothing() -> AdapterReply {
        AdapterReply { outcome: Ok(None), cost: Vec::new() }
    }
    pub fn error(kind: impl Into<String>, message: impl Into<String>) -> AdapterReply {
        AdapterReply { outcome: Err(AdapterError { kind: kind.into(), message: message.into(), refusal: None }), cost: Vec::new() }
    }
    /// The system refused a write with a kind the record type declares
    /// (`write_not_applied`: nothing changed there). A refusal with an empty
    /// kind is none: the failure is a plain `adapter_error` with the sentence,
    /// as every host reads it (crates/lf `remote.rs` `refusal_detail`,
    /// engine-contracts `writeRefusalOf`).
    pub fn refused(refusal: WriteRefusal) -> AdapterReply {
        if refusal.kind.is_empty() {
            return AdapterReply::error("adapter_error", refusal.message);
        }
        let message = format!("write_not_applied ({}) — {}", refusal.kind, refusal.message);
        AdapterReply { outcome: Err(AdapterError { kind: "adapter_error".into(), message, refusal: Some(refusal) }), cost: Vec::new() }
    }
}

/// The adapters slot: every system a movement reads or writes.
pub trait Adapters {
    fn resolve(&mut self, request: AdapterRequest) -> HostFuture<AdapterInstance>;
    fn call(&mut self, call: AdapterCall) -> HostFuture<AdapterReply>;
}

// ── modules (plugins) ──

#[derive(Debug, Clone, PartialEq)]
pub struct PluginCall {
    /// The plugin as the catalog registers it.
    pub plugin: String,
    pub config: Data,
    /// The entity's fields so far.
    pub extracted_context: Data,
    pub budget: serde_json::Value,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PluginReply {
    pub text: Option<String>,
    pub data: Option<Data>,
    pub records: Option<Vec<Data>>,
    pub outcome: Option<Data>,
    pub cost: Vec<Cost>,
}

/// The modules slot's plugins: a call a movement makes by name.
pub trait Modules {
    fn invoke(&mut self, call: PluginCall) -> HostFuture<PluginReply>;
}

// ── secrets ──

/// The secrets slot: the credential a movement's `using <name>` names, as
/// the id an adapter is resolved with. The engine never sees a secret.
pub trait Secrets {
    /// `None`: the name is the id.
    fn credential_id(&mut self, name: &str) -> HostFuture<Option<String>>;
}

// ── clock and ids ──

/// The clock and ids slot: the engine reads no clock and mints no id of its
/// own.
pub trait Clock {
    /// Now, an ISO 8601 instant (`Date.toISOString`'s form).
    fn now_iso(&mut self) -> HostFuture<String>;
    /// `count` fresh, distinct ids.
    fn mint_ids(&mut self, count: usize) -> HostFuture<Vec<String>>;
}

// ── runs ──

/// A fire's request: the function to start and what to start it with, as
/// the engine writes them (docs/contracts/host-families.md, `runs.fire`).
#[derive(Debug, Clone, PartialEq)]
pub struct FireRequest {
    /// The file that declares the function, as an import names it; None is
    /// the asking run's own root program.
    pub file: Option<String>,
    pub function: String,
    /// Reached through an import, so only an exported function may be started.
    pub imported: bool,
    /// One saved descriptor per parameter, to hand back untouched as the new
    /// run's `RunInput::args`.
    pub args: Vec<serde_json::Value>,
    /// The same each time the same statement fires in the same place.
    pub key: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FireAnswer {
    /// The id of the run it started.
    Started(String),
    Refused { refusal: FireRefusalKind, message: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FireRefusalKind {
    /// The run has started as many runs as the host lets one start.
    Cap,
    /// The function is not there to start: gone, or no longer exported.
    Missing,
    /// The arguments do not fit the function as its file reads now.
    Misfit,
}

/// The runs slot: the host starts the run a `fire` asks for. Without one, a
/// `fire` fails its run naming that this host starts none.
pub trait Runs {
    /// Start a run of `fire.function`; the asking run does not wait for it.
    fn fire(&mut self, fire: FireRequest) -> HostFuture<FireAnswer>;
}

// ── trace ──

#[derive(Debug, Clone, PartialEq)]
pub struct LogLine {
    pub level: String,
    pub message: String,
    pub fields: serde_json::Value,
}

/// The trace slot: the run's trace entries as they land, and its log lines.
pub trait Trace {
    fn append(&mut self, entries: Vec<Data>) -> HostFuture<()>;
    fn log(&mut self, _line: LogLine) -> HostFuture<()> {
        ready(Ok(()))
    }
}
