//! Module state, lent to a component one call at a time. A component that
//! keeps state imports `lf:module/call-scope` and exports
//! `lf:module/scoped-adapter`, whose `handle` takes a `call-ctx`: the host
//! makes one for each call and lends it owned. Its methods reach the place
//! the call was lent, through a `StateStore` the host's caller provides, and
//! answer `this call has ended` once the call has answered or passed its
//! deadline.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use tokio::sync::Semaphore;
use wasmtime::component::{Accessor, Component, ComponentType, Lift, Linker, Lower, Resource, ResourceType};
use wasmtime::Engine;

use super::Logs;
use super::files::{CallFiles, Closing, Counted, FilesLending};
use super::{ComponentError, Guest};

/// The most writes (`set`, `delete`, `compare-and-set`, counted whether or
/// not they wrote) one call may make.
pub const WRITES_PER_CALL: u32 = 1000;
/// The most reads (`get` and `entries`) one call may make.
pub const READS_PER_CALL: u32 = 10_000;
/// The most store calls of one handle under way at once; the next waits its
/// turn. After a call's time limit, at most this many of its store calls can
/// still run.
pub const IN_FLIGHT_PER_CALL: usize = 16;
/// The most store calls of one handle that may wait for a turn; each holds its
/// arguments (up to `VALUE_BYTES`), so the next is refused rather than kept.
/// One call's waiting and running store calls hold at most (256 + 16) × (512
/// + 2 × 262,144) bytes of arguments, about 136 MiB: a compare-and-set's key,
/// expected value and value.
pub const WAITING_PER_CALL: usize = 256;
/// The most module state calls on the runtime's blocking pool at once, in the
/// whole process: the same pool does DNS lookups and file calls, which module
/// state must never be able to fill.
pub const BLOCKING_AT_ONCE: usize = 4;
pub const KEY_BYTES: usize = 512;
pub const VALUE_BYTES: usize = 262_144;
/// A cursor the store gives is the decimal text of a place number.
pub const CURSOR_BYTES: usize = 64;

static BLOCKING: Semaphore = Semaphore::const_new(BLOCKING_AT_ONCE);

pub(crate) const CALL_SCOPE: &str = "lf:module/call-scope@0.1.0";
pub(crate) const SCOPED_ADAPTER: &str = "lf:module/scoped-adapter@0.1.0";

const ENDED: &str = "this call has ended";
/// What a module is told when its store fails; the store's own error goes to the host's log.
pub const STORE_FAILED: &str = "the module state store failed";

/// Why a store did not do what it was asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StateError {
    /// A refusal meant for the module (a limit, a value that is not JSON): it is told the text as it is.
    Refused(String),
    /// The store itself failed. Its error can quote an address or a key, so the
    /// module is told only `STORE_FAILED`, and the error goes to the host's log.
    Failed(String),
}

/// As the host's operator reads it.
impl std::fmt::Display for StateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StateError::Refused(why) => f.write_str(why),
            StateError::Failed(error) => write!(f, "{STORE_FAILED}: {error}"),
        }
    }
}

/// Where module state is kept. Every method runs on the runtime's blocking
/// pool, so it may block.
pub trait StateStore: Send + Sync {
    fn get(&self, at: &StateAt, key: &str) -> Result<Option<String>, StateError>;
    fn set(&self, at: &StateAt, key: &str, value: &str) -> Result<(), StateError>;
    fn delete(&self, at: &StateAt, key: &str) -> Result<(), StateError>;
    /// The entries whose key starts with `prefix`, in the order their keys
    /// were first written, after the cursor `after`.
    fn entries(&self, at: &StateAt, prefix: &str, after: Option<&str>) -> Result<StatePage, StateError>;
    /// Writes `change.value` only when the key holds `change.expected` as
    /// `same_json` compares them (`None`: the key is unset); whether it wrote.
    fn compare_and_set(&self, at: &StateAt, change: Swap<'_>) -> Result<bool, StateError>;
}

pub struct Swap<'a> {
    pub key: &'a str,
    pub expected: Option<&'a str>,
    pub value: &'a str,
}

/// One state: one credential's, for one module. Which tenant it belongs to
/// is the store's own business.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct StateAt {
    pub state_id: String,
    pub module: String,
}

#[derive(ComponentType, Lower, Lift, Clone, Debug, PartialEq, Eq)]
#[component(record)]
pub struct StateEntry {
    pub key: String,
    pub value: String,
}

#[derive(ComponentType, Lower, Lift, Clone, Debug, PartialEq, Eq)]
#[component(record)]
pub struct StatePage {
    pub entries: Vec<StateEntry>,
    /// The cursor of the following page; none on the last.
    pub next: Option<String>,
}

#[derive(Clone)]
pub struct StatePlace {
    pub store: Arc<dyn StateStore>,
    pub at: StateAt,
}

/// What one call may do with its module state; each refusal is the text the
/// module is answered.
pub enum StateAccess {
    Refused(String),
    Read { place: StatePlace, writes_refused: String },
    ReadWrite(StatePlace),
}

/// What the host lends one call.
pub struct Lending {
    pub state: StateAccess,
    /// The run the call is part of, when it is part of one.
    pub run: Option<String>,
}

impl Lending {
    /// Lends no state: every method of the call's handle answers `why`.
    pub fn refusing(why: impl Into<String>) -> Lending {
        Lending { state: StateAccess::Refused(why.into()), run: None }
    }
}

/// What a component takes from its host beyond the network.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Capabilities {
    /// It imports `lf:module/call-scope`, so its entry is the scoped one and its call has a handle.
    /// That says it can ask for state, not that its package declares state: a component that
    /// moves files imports the scope too, for the handle's type.
    pub call_handle: bool,
    /// It imports `lf:module/net`: it asks to be lent connections.
    pub connect: bool,
    /// It imports `lf:module/host-models`: it asks the models role.
    pub models: bool,
    /// It imports `lf:module/call-files`: it moves files through the call's handle. Such a
    /// component also imports `call-scope`, which holds the handle's type, so `call_handle` does
    /// not say whether it keeps state.
    pub files: bool,
}

impl Capabilities {
    /// What a component importing `imports` and exporting `exports` takes.
    fn of<'a>(imports: impl IntoIterator<Item = &'a str>, exports: impl IntoIterator<Item = &'a str>) -> Result<Capabilities, String> {
        let imports: Vec<&str> = imports.into_iter().collect();
        let call_handle = imports.contains(&CALL_SCOPE);
        let connect = imports.contains(&super::net::NET);
        let models = imports.contains(&super::host_models::HOST_MODELS);
        let files = imports.contains(&super::files::CALL_FILES);
        if call_handle && exports.into_iter().any(|name| name == super::ADAPTER) {
            return Err(format!(
                "the component imports {CALL_SCOPE} and also exports {}; a module that keeps state exports only {SCOPED_ADAPTER}",
                super::ADAPTER
            ));
        }
        Ok(Capabilities { call_handle, connect, models, files })
    }
}

/// What the component in `bytes` takes from its host, read from its imports
/// (compiling it, or reading it compiled from `cache_dir`).
pub fn capabilities_of(bytes: &[u8], cache_dir: Option<&std::path::Path>) -> Result<Capabilities, ComponentError> {
    let engine = super::engine(cache_dir)?;
    let component = Component::from_binary(&engine, bytes).map_err(|e| ComponentError::load("compiling the component", e))?;
    capabilities_in(&engine, &component)
}

/// The adapter contract the component in `bytes` exports, if it exports one: a module that fills a
/// role offers that role's contract instead.
pub fn adapter_export_of(bytes: &[u8], cache_dir: Option<&std::path::Path>) -> Result<Option<&'static str>, ComponentError> {
    let engine = super::engine(cache_dir)?;
    let component = Component::from_binary(&engine, bytes).map_err(|e| ComponentError::load("compiling the component", e))?;
    let ty = component.component_type();
    let exported: Vec<String> = ty.exports(&engine).map(|(name, _)| name.to_owned()).collect();
    Ok([super::ADAPTER, SCOPED_ADAPTER].into_iter().find(|adapter| exported.iter().any(|name| name == adapter)))
}

pub(crate) fn capabilities_in(engine: &Engine, component: &Component) -> Result<Capabilities, ComponentError> {
    let ty = component.component_type();
    let imports: Vec<String> = ty.imports(engine).map(|(name, _)| name.to_owned()).collect();
    let exports: Vec<String> = ty.exports(engine).map(|(name, _)| name.to_owned()).collect();
    Capabilities::of(imports.iter().map(String::as_str), exports.iter().map(String::as_str)).map_err(ComponentError::Load)
}

/// The host's side of the `call-ctx` resource: its number is the call's.
pub(crate) struct CallCtx;

/// One call's handle, while the call runs.
struct OpenCall {
    lending: Lending,
    files: Arc<CallFiles>,
    writes: AtomicU32,
    reads: AtomicU32,
    in_flight: Arc<Semaphore>,
    waiting: Arc<AtomicUsize>,
}

/// One store call's place among those waiting for a turn on its handle; it
/// gives the place back however the call ends, being dropped at its time
/// limit included.
struct Waiting(Arc<AtomicUsize>);

impl Waiting {
    fn join(count: &Arc<AtomicUsize>) -> Result<Self, String> {
        count
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |waiting| (waiting < WAITING_PER_CALL).then_some(waiting + 1))
            .map_err(|_| format!("more than {WAITING_PER_CALL} module state calls are waiting in this call"))?;
        Ok(Self(count.clone()))
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// The handles of one instance's calls in flight, by number.
#[derive(Default)]
pub(crate) struct Handles {
    open: Mutex<HashMap<u32, Arc<OpenCall>>>,
    /// A module may keep an owned handle after its call, so a number is never
    /// given twice: a reused one would hand the kept handle a later call's state.
    given: AtomicU32,
}

impl Handles {
    /// A new handle for a call lent `lending` and `files`; none once this
    /// instance has given every number it has.
    pub(crate) fn open(self: &Arc<Self>, lending: Lending, files: FilesLending, logs: Arc<Mutex<Logs>>, counted: Counted) -> Option<Opened> {
        let given = self.given.try_update(Ordering::Relaxed, Ordering::Relaxed, |given| given.checked_add(1)).ok()?;
        let rep = given + 1;
        let open = OpenCall { lending, files: Arc::new(CallFiles::new(files, logs, counted)), writes: AtomicU32::new(0), reads: AtomicU32::new(0), in_flight: Arc::new(Semaphore::new(IN_FLIGHT_PER_CALL)), waiting: Arc::new(AtomicUsize::new(0)) };
        self.lock().insert(rep, Arc::new(open));
        Some(Opened { handles: self.clone(), rep })
    }

    fn find(&self, rep: u32) -> Option<Arc<OpenCall>> {
        self.lock().get(&rep).cloned()
    }

    /// The files part of the handle numbered `rep`, while its call runs.
    pub(crate) fn files(&self, rep: u32) -> Option<Arc<CallFiles>> {
        self.find(rep).map(|open| open.files.clone())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<u32, Arc<OpenCall>>> {
        self.open.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// A call's open handle; dropped with the call's future, however it ends.
pub(crate) struct Opened {
    handles: Arc<Handles>,
    rep: u32,
}

impl Opened {
    pub(crate) fn handle(&self) -> Resource<CallCtx> {
        Resource::new_own(self.rep)
    }

    /// Closes the handle of a call that passed its time limit `limit`.
    pub(crate) fn passed_its_time(self, limit: std::time::Duration) {
        self.close(Closing::PassedItsTime(limit));
    }

    fn close(&self, closing: Closing) {
        let open = self.handles.lock().remove(&self.rep);
        if let Some(open) = open {
            open.files.close(closing);
        }
    }
}

impl Drop for Opened {
    fn drop(&mut self) {
        self.close(Closing::Returned);
    }
}

#[derive(Clone, Copy)]
enum Use {
    Read,
    Write,
}

impl OpenCall {
    fn place(&self, using: Use) -> Result<StatePlace, String> {
        match (&self.lending.state, using) {
            (StateAccess::Refused(why), Use::Read | Use::Write) => Err(why.clone()),
            (StateAccess::Read { place, .. } | StateAccess::ReadWrite(place), Use::Read) => {
                self.reads
                    .try_update(Ordering::Relaxed, Ordering::Relaxed, |made| (made < READS_PER_CALL).then_some(made + 1))
                    .map_err(|_| format!("this call made {READS_PER_CALL} reads of module state, the most one call may"))?;
                Ok(place.clone())
            }
            (StateAccess::Read { writes_refused, .. }, Use::Write) => Err(writes_refused.clone()),
            (StateAccess::ReadWrite(place), Use::Write) => {
                self.writes
                    .try_update(Ordering::Relaxed, Ordering::Relaxed, |made| (made < WRITES_PER_CALL).then_some(made + 1))
                    .map_err(|_| format!("this call made {WRITES_PER_CALL} writes to module state, the most one call may"))?;
                Ok(place.clone())
            }
        }
    }
}

/// `work` through the handle `this`, or why it reaches nowhere.
async fn through<R: Send + 'static>(
    accessor: &Accessor<Guest>,
    this: &Resource<CallCtx>,
    using: Use,
    work: impl FnOnce(&dyn StateStore, &StateAt) -> Result<R, StateError> + Send + 'static,
) -> Result<R, String> {
    let (handles, logs) = accessor.with(|mut access| {
        let guest = access.get();
        (guest.handles.clone(), guest.logs.clone())
    });
    handles.through(this.rep(), using, work).await.map_err(|error| match error {
        StateError::Refused(why) => why,
        StateError::Failed(_) => {
            logs.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).push(super::LogLine { level: "error".into(), message: error.to_string() });
            STORE_FAILED.to_owned()
        }
    })
}

impl Handles {
    /// `work` through the handle numbered `rep`, on the runtime's blocking
    /// pool (a slow store delays only the call that asked, never the thread
    /// every module runs on), or why it reaches nowhere. It waits for a turn
    /// among its call's store calls and then among the process's; a call that
    /// ended meanwhile is refused.
    async fn through<R: Send + 'static>(
        self: Arc<Self>,
        rep: u32,
        using: Use,
        work: impl FnOnce(&dyn StateStore, &StateAt) -> Result<R, StateError> + Send + 'static,
    ) -> Result<R, StateError> {
        let ended = || StateError::Refused(ENDED.to_owned());
        let (StatePlace { store, at }, in_flight, waiting) = {
            let open = self.find(rep).ok_or_else(ended)?;
            (open.place(using).map_err(StateError::Refused)?, open.in_flight.clone(), open.waiting.clone())
        };
        let turn = match in_flight.clone().try_acquire_owned() {
            Ok(turn) => turn,
            Err(_) => {
                let _place = Waiting::join(&waiting).map_err(StateError::Refused)?;
                in_flight.acquire_owned().await.map_err(|_| ended())?
            }
        };
        if self.find(rep).is_none() {
            return Err(ended());
        }
        // Only the module's own instance polls this future, and a module that
        // computes without waiting gives it no turn: a process permit handed
        // to it would stay held. The runtime polls a spawned task whenever the
        // module yields, so the permit is taken, used and given back there. A
        // dropped call leaves the task to finish on its own.
        let asked = tokio::spawn(async move {
            let pool = BLOCKING.acquire().await.map_err(|_| ended())?;
            if self.find(rep).is_none() {
                return Err(ended());
            }
            // The turns go with the work, not with this task: work already
            // handed to the blocking pool still runs, and must still count.
            tokio::task::spawn_blocking(move || {
                let _turns = (turn, pool);
                work(store.as_ref(), &at)
            })
            .await
            .unwrap_or_else(|failed| Err(StateError::Failed(failed.to_string())))
        });
        asked.await.unwrap_or_else(|failed| Err(StateError::Failed(failed.to_string())))
    }
}

/// A key the store would refuse, refused before it is sent anywhere.
pub fn check_key(key: &str) -> Result<(), String> {
    match key.len() {
        1..=KEY_BYTES => Ok(()),
        n => Err(format!("a module state key is 1 to {KEY_BYTES} bytes; this one is {n}")),
    }
}

/// A value too long for the store, refused before it is sent anywhere.
pub fn check_value_size(key: &str, value: &str) -> Result<(), String> {
    match value.len() {
        0..=VALUE_BYTES => Ok(()),
        n => Err(format!("the value of \"{key}\" is {n} bytes; a module state value may be at most {VALUE_BYTES} bytes")),
    }
}

/// How deep a value may nest: the parser recurses once per level.
pub const VALUE_DEPTH: usize = 128;

/// A value the store would refuse: one past `VALUE_BYTES`, one that is not
/// JSON, or one nested past `VALUE_DEPTH`.
pub fn check_value(key: &str, value: &str) -> Result<(), String> {
    check_value_size(key, value)?;
    match parse_json(value) {
        Ok(_) => Ok(()),
        Err(Unreadable::TooDeep) => Err(format!("the value of \"{key}\" is nested more than {VALUE_DEPTH} levels deep; a module state value may nest at most {VALUE_DEPTH}")),
        Err(Unreadable::NotJson) => Err(format!("the value of \"{key}\" is not JSON")),
    }
}

enum Unreadable {
    TooDeep,
    NotJson,
}

fn parse_json(text: &str) -> Result<serde_json::Value, Unreadable> {
    if nests_too_deep(text) {
        return Err(Unreadable::TooDeep);
    }
    // The parser's own limit is 127, not 128, and its refusal reads only as a
    // message; with depth already bounded above, it is lifted so 128 is the one limit.
    let mut parser = serde_json::Deserializer::from_str(text);
    parser.disable_recursion_limit();
    let value = <serde_json::Value as serde::Deserialize>::deserialize(&mut parser).map_err(|_| Unreadable::NotJson)?;
    parser.end().map_err(|_| Unreadable::NotJson)?;
    Ok(value)
}

/// Whether the text opens more than `VALUE_DEPTH` arrays or objects inside one
/// another, reading strings as the parser does, so it never undercounts what
/// the parser would enter before it stops.
fn nests_too_deep(text: &str) -> bool {
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for byte in text.bytes() {
        if in_string {
            match (escaped, byte) {
                (true, _) => escaped = false,
                (false, b'\\') => escaped = true,
                (false, b'"') => in_string = false,
                (false, _) => {}
            }
            continue;
        }
        match byte {
            b'"' => in_string = true,
            b'[' | b'{' => {
                depth += 1;
                if depth > VALUE_DEPTH {
                    return true;
                }
            }
            b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    false
}

/// Whether two JSON texts hold the same value, as the module kit's
/// `sameJsonValue` judges it: objects are equal whatever the order of their
/// keys, and numbers are the doubles they read as (`1.0` is `1`, `-0` is `0`).
/// A text the parser refuses (`{`, `1e400`, a lone surrogate) equals nothing.
/// A store's `compare_and_set` compares by this.
pub fn same_json(stored: &str, expected: &str) -> bool {
    match (parse_json(stored), parse_json(expected)) {
        (Ok(stored), Ok(expected)) => same_value(&stored, &expected),
        (Err(_), _) | (_, Err(_)) => false,
    }
}

fn same_value(a: &serde_json::Value, b: &serde_json::Value) -> bool {
    use serde_json::Value;
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(a), Value::Bool(b)) => a == b,
        (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
        (Value::String(a), Value::String(b)) => a == b,
        (Value::Array(a), Value::Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_value(a, b)),
        (Value::Object(a), Value::Object(b)) => a.len() == b.len() && a.iter().all(|(key, a)| b.get(key).is_some_and(|b| same_value(a, b))),
        (Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Array(_) | Value::Object(_), _) => false,
    }
}

fn check_prefix(prefix: &str) -> Result<(), String> {
    match prefix.len() {
        0..=KEY_BYTES => Ok(()),
        n => Err(format!("a module state prefix is at most {KEY_BYTES} bytes; this one is {n}")),
    }
}

fn check_expected(key: &str, expected: Option<&str>) -> Result<(), String> {
    match expected.map_or(0, str::len) {
        0..=VALUE_BYTES => Ok(()),
        n => Err(format!("the expected value of \"{key}\" is {n} bytes; a module state value may be at most {VALUE_BYTES} bytes")),
    }
}

fn check_cursor(after: Option<&str>) -> Result<(), String> {
    match after.map_or(0, str::len) {
        0..=CURSOR_BYTES => Ok(()),
        n => Err(format!("a module state cursor is at most {CURSOR_BYTES} bytes; this one is {n}")),
    }
}

type Answer<T> = wasmtime::Result<(Result<T, String>,)>;

/// Links `call-scope`; a component that does not import it is unaffected.
pub(crate) fn link(linker: &mut Linker<Guest>) -> wasmtime::Result<()> {
    let mut scope = linker.instance(CALL_SCOPE)?;
    // A handle's entry leaves when its call ends, whether or not the module
    // still holds it, so the module letting go of it frees nothing.
    scope.resource("call-ctx", ResourceType::host::<CallCtx>(), |_, _| Ok(()))?;
    scope.func_wrap_concurrent("[method]call-ctx.get", |accessor: &Accessor<Guest>, (this, key): (Resource<CallCtx>, String)| {
        Box::pin(async move {
            let answer = async {
                check_key(&key)?;
                through(accessor, &this, Use::Read, move |store, at| store.get(at, &key)).await
            }
            .await;
            Answer::Ok((answer,))
        })
    })?;
    scope.func_wrap_concurrent("[method]call-ctx.set", |accessor: &Accessor<Guest>, (this, key, value): (Resource<CallCtx>, String, String)| {
        Box::pin(async move {
            let answer = async {
                check_key(&key)?;
                check_value_size(&key, &value)?;
                through(accessor, &this, Use::Write, move |store, at| store.set(at, &key, &value)).await
            }
            .await;
            Answer::Ok((answer,))
        })
    })?;
    scope.func_wrap_concurrent("[method]call-ctx.delete", |accessor: &Accessor<Guest>, (this, key): (Resource<CallCtx>, String)| {
        Box::pin(async move {
            let answer = async {
                check_key(&key)?;
                through(accessor, &this, Use::Write, move |store, at| store.delete(at, &key)).await
            }
            .await;
            Answer::Ok((answer,))
        })
    })?;
    scope.func_wrap_concurrent(
        "[method]call-ctx.entries",
        |accessor: &Accessor<Guest>, (this, prefix, after): (Resource<CallCtx>, String, Option<String>)| {
            Box::pin(async move {
                let answer = async {
                    check_prefix(&prefix)?;
                    check_cursor(after.as_deref())?;
                    through(accessor, &this, Use::Read, move |store, at| store.entries(at, &prefix, after.as_deref())).await
                }
                .await;
                Answer::Ok((answer,))
            })
        },
    )?;
    scope.func_wrap_concurrent(
        "[method]call-ctx.compare-and-set",
        |accessor: &Accessor<Guest>, (this, key, expected, value): (Resource<CallCtx>, String, Option<String>, String)| {
            Box::pin(async move {
                let answer = async {
                    check_key(&key)?;
                    check_expected(&key, expected.as_deref())?;
                    check_value_size(&key, &value)?;
                    through(accessor, &this, Use::Write, move |store, at| store.compare_and_set(at, Swap { key: &key, expected: expected.as_deref(), value: &value })).await
                }
                .await;
                Answer::Ok((answer,))
            })
        },
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::files::Counted;
    use std::future::Future;
    use std::sync::{Arc, Condvar, Mutex};
    use std::task::{Context, Poll, Waker};
    use std::time::Duration;

    use super::{BLOCKING, BLOCKING_AT_ONCE, CALL_SCOPE, Capabilities, Handles, Lending, SCOPED_ADAPTER, StateAccess, StateAt, StateError, StatePage, StatePlace, StateStore, Swap, Use};
    use crate::ADAPTER;

    const HOST: &str = "lf:module/host@0.1.0";

    #[test]
    fn a_component_that_keeps_state_and_exports_the_plain_adapter_too_is_refused() {
        assert_eq!(
            Capabilities::of([HOST, CALL_SCOPE], [ADAPTER, SCOPED_ADAPTER]),
            Err("the component imports lf:module/call-scope@0.1.0 and also exports lf:module/adapter@0.1.0; a module that keeps state exports only lf:module/scoped-adapter@0.1.0".to_owned())
        );
    }

    #[test]
    fn state_is_what_the_component_imports() {
        assert_eq!(Capabilities::of([HOST, CALL_SCOPE], [SCOPED_ADAPTER]), Ok(Capabilities { call_handle: true, connect: false, models: false, files: false }));
        assert_eq!(Capabilities::of([HOST], [ADAPTER]), Ok(Capabilities { call_handle: false, connect: false, models: false, files: false }));
        assert_eq!(Capabilities::of([HOST, "lf:module/net@0.1.0"], ["lf:module/limiter@0.1.0"]), Ok(Capabilities { call_handle: false, connect: true, models: false, files: false }));
        assert_eq!(Capabilities::of([HOST, "lf:module/host-models@0.1.0"], ["lf:module/judge@0.1.0"]), Ok(Capabilities { call_handle: false, connect: false, models: true, files: false }));
    }

    #[test]
    fn files_are_what_the_component_imports_beside_the_handle_s_type() {
        let files = "lf:module/call-files@0.1.0";
        assert_eq!(Capabilities::of([HOST, CALL_SCOPE, files], [SCOPED_ADAPTER]), Ok(Capabilities { call_handle: true, connect: false, models: false, files: true }));
    }

    /// A store whose `get` holds its thread until the test opens the gate.
    #[derive(Default)]
    struct Gated {
        open: Mutex<bool>,
        opened: Condvar,
        in_store: Mutex<usize>,
    }

    impl Gated {
        fn open(&self) {
            *self.open.lock().unwrap() = true;
            self.opened.notify_all();
        }

        fn in_store(&self) -> usize {
            *self.in_store.lock().unwrap()
        }
    }

    impl StateStore for Gated {
        fn get(&self, _: &StateAt, _: &str) -> Result<Option<String>, StateError> {
            *self.in_store.lock().unwrap() += 1;
            let open = self.open.lock().unwrap();
            drop(self.opened.wait_while(open, |open| !*open).unwrap());
            Ok(None)
        }
        fn set(&self, _: &StateAt, _: &str, _: &str) -> Result<(), StateError> {
            unreachable!("only read")
        }
        fn delete(&self, _: &StateAt, _: &str) -> Result<(), StateError> {
            unreachable!("only read")
        }
        fn entries(&self, _: &StateAt, _: &str, _: Option<&str>) -> Result<StatePage, StateError> {
            unreachable!("only read")
        }
        fn compare_and_set(&self, _: &StateAt, _: Swap<'_>) -> Result<bool, StateError> {
            unreachable!("only read")
        }
    }

    /// Polls `future` once, as an instance would before its module stops
    /// giving it a turn, and hands it back to be kept but never polled again.
    fn polled_once<F: Future>(future: F) -> std::pin::Pin<Box<F>> {
        let mut future = Box::pin(future);
        assert!(matches!(future.as_mut().poll(&mut Context::from_waker(Waker::noop())), Poll::Pending), "the read finished at once");
        future
    }

    #[test]
    fn the_process_turns_come_back_while_the_calls_that_asked_are_never_polled_again() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            let store = Arc::new(Gated::default());
            let handles = Arc::new(Handles::default());
            let lend = || Lending { state: StateAccess::ReadWrite(StatePlace { store: store.clone(), at: StateAt { state_id: "s".into(), module: "@lf/keeper".into() } }), run: None };
            let none = || crate::FilesLending::not_lent("records.list");
            let (spinning, other) = (handles.open(lend(), none(), Arc::default(), Counted::default()).unwrap(), handles.open(lend(), none(), Arc::default(), Counted::default()).unwrap());
            let read = |rep: u32| handles.clone().through(rep, Use::Read, |store, at| store.get(at, "k"));
            // Four reads take every turn the process has and wait in the store;
            // four more queue for a turn. Their module then computes without
            // waiting, so not one of the eight is polled again.
            let mut unpolled: Vec<_> = (0..BLOCKING_AT_ONCE).map(|_| polled_once(read(spinning.rep))).collect();
            tokio::time::timeout(Duration::from_secs(5), async {
                while store.in_store() < BLOCKING_AT_ONCE {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .expect("four reads in the store");
            unpolled.extend((0..BLOCKING_AT_ONCE).map(|_| polled_once(read(spinning.rep))));
            tokio::task::yield_now().await;
            assert_eq!(store.in_store(), BLOCKING_AT_ONCE, "the queued reads wait for a turn");
            store.open();
            let answered = tokio::time::timeout(Duration::from_secs(5), read(other.rep)).await;
            assert_eq!(answered, Ok(Ok(None)), "a read through another handle got a turn");
            // The other read needed only one of the queued reads to end; the
            // rest may still be starting on the blocking pool.
            tokio::time::timeout(Duration::from_secs(5), async {
                while store.in_store() < 2 * BLOCKING_AT_ONCE + 1 {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .expect("the queued reads were let in and ran without being polled");
            tokio::time::timeout(Duration::from_secs(5), async {
                while BLOCKING.available_permits() < BLOCKING_AT_ONCE {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .expect("every turn given back");
            drop(unpolled);
        });
    }
}
