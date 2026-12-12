//! Module state, lent to a component one call at a time. A component that
//! keeps state imports `lf:module/call-scope` and exports
//! `lf:module/scoped-adapter`, whose `handle` takes a `call-ctx`: the host
//! makes one for each call and lends it owned. Its methods reach the place
//! the call was lent, through a `StateStore` the host's caller provides, and
//! answer `this call has ended` once the call has answered or passed its
//! deadline.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use wasmtime::component::{Accessor, Component, ComponentType, Lift, Linker, Lower, Resource, ResourceType};
use wasmtime::Engine;

use super::{ComponentError, Guest};

/// The most writes (`set`, `delete`, `compare-and-set`, counted whether or
/// not they wrote) one call may make.
pub const WRITES_PER_CALL: u32 = 1000;

pub(crate) const CALL_SCOPE: &str = "lf:module/call-scope@0.1.0";
pub(crate) const SCOPED_ADAPTER: &str = "lf:module/scoped-adapter@0.1.0";

const ENDED: &str = "this call has ended";

/// Where module state is kept. Every method runs on the runtime's blocking
/// pool, so it may block.
pub trait StateStore: Send + Sync {
    fn get(&self, at: &StateAt, key: &str) -> Result<Option<String>, String>;
    fn set(&self, at: &StateAt, key: &str, value: &str) -> Result<(), String>;
    fn delete(&self, at: &StateAt, key: &str) -> Result<(), String>;
    /// The entries whose key starts with `prefix`, in the order their keys
    /// were first written, after the cursor `after`.
    fn entries(&self, at: &StateAt, prefix: &str, after: Option<&str>) -> Result<StatePage, String>;
    /// Writes `change.value` only when the key holds `change.expected`
    /// (`None`: the key is unset); whether it wrote.
    fn compare_and_set(&self, at: &StateAt, change: Swap<'_>) -> Result<bool, String>;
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
    /// It imports `lf:module/call-scope`: it keeps module state.
    pub state: bool,
}

impl Capabilities {
    /// What a component importing `imports` and exporting `exports` takes.
    fn of<'a>(imports: impl IntoIterator<Item = &'a str>, exports: impl IntoIterator<Item = &'a str>) -> Result<Capabilities, String> {
        let state = imports.into_iter().any(|name| name == CALL_SCOPE);
        if state && exports.into_iter().any(|name| name == super::ADAPTER) {
            return Err(format!(
                "the component imports {CALL_SCOPE} and also exports {}; a module that keeps state exports only {SCOPED_ADAPTER}",
                super::ADAPTER
            ));
        }
        Ok(Capabilities { state })
    }
}

/// What the component in `bytes` takes from its host, read from its imports
/// (compiling it, or reading it compiled from `cache_dir`).
pub fn capabilities_of(bytes: &[u8], cache_dir: Option<&std::path::Path>) -> Result<Capabilities, ComponentError> {
    let engine = super::engine(cache_dir)?;
    let component = Component::from_binary(&engine, bytes).map_err(|e| ComponentError::load("compiling the component", e))?;
    capabilities_in(&engine, &component)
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
    writes: AtomicU32,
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
    /// A new handle for a call lent `lending`; none once this instance has
    /// given every number it has.
    pub(crate) fn open(self: &Arc<Self>, lending: Lending) -> Option<Opened> {
        let given = self.given.try_update(Ordering::Relaxed, Ordering::Relaxed, |given| given.checked_add(1)).ok()?;
        let rep = given + 1;
        self.lock().insert(rep, Arc::new(OpenCall { lending, writes: AtomicU32::new(0) }));
        Some(Opened { handles: self.clone(), rep })
    }

    fn find(&self, rep: u32) -> Option<Arc<OpenCall>> {
        self.lock().get(&rep).cloned()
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
}

impl Drop for Opened {
    fn drop(&mut self) {
        self.handles.lock().remove(&self.rep);
    }
}

#[derive(Clone, Copy)]
enum Use {
    Read,
    Write,
}

/// Where one method of an open call reaches.
struct Place {
    store: Arc<dyn StateStore>,
    at: StateAt,
}

impl Place {
    fn of(place: &StatePlace) -> Place {
        Place { store: place.store.clone(), at: place.at.clone() }
    }

    /// `work` on the runtime's blocking pool: a slow store delays only the
    /// call that asked, never the thread every module runs on.
    async fn run<R: Send + 'static>(self, work: impl FnOnce(&dyn StateStore, &StateAt) -> Result<R, String> + Send + 'static) -> Result<R, String> {
        let Place { store, at } = self;
        tokio::task::spawn_blocking(move || work(store.as_ref(), &at))
            .await
            .unwrap_or_else(|failed| Err(format!("the module state store failed: {failed}")))
    }
}

impl OpenCall {
    fn place(&self, using: Use) -> Result<Place, String> {
        match (&self.lending.state, using) {
            (StateAccess::Refused(why), Use::Read | Use::Write) => Err(why.clone()),
            (StateAccess::Read { place, .. } | StateAccess::ReadWrite(place), Use::Read) => Ok(Place::of(place)),
            (StateAccess::Read { writes_refused, .. }, Use::Write) => Err(writes_refused.clone()),
            (StateAccess::ReadWrite(place), Use::Write) => {
                self.writes
                    .try_update(Ordering::Relaxed, Ordering::Relaxed, |made| (made < WRITES_PER_CALL).then_some(made + 1))
                    .map_err(|_| format!("this call made {WRITES_PER_CALL} writes to module state, the most one call may"))?;
                Ok(Place::of(place))
            }
        }
    }
}

/// Where the handle `this` reaches for `using`, or why it reaches nowhere.
fn lent(accessor: &Accessor<Guest>, this: &Resource<CallCtx>, using: Use) -> Result<Place, String> {
    let handles = accessor.with(|mut access| access.get().handles.clone());
    handles.find(this.rep()).ok_or_else(|| ENDED.to_owned())?.place(using)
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
            let answer = async { lent(accessor, &this, Use::Read)?.run(move |store, at| store.get(at, &key)).await }.await;
            Answer::Ok((answer,))
        })
    })?;
    scope.func_wrap_concurrent("[method]call-ctx.set", |accessor: &Accessor<Guest>, (this, key, value): (Resource<CallCtx>, String, String)| {
        Box::pin(async move {
            let answer = async { lent(accessor, &this, Use::Write)?.run(move |store, at| store.set(at, &key, &value)).await }.await;
            Answer::Ok((answer,))
        })
    })?;
    scope.func_wrap_concurrent("[method]call-ctx.delete", |accessor: &Accessor<Guest>, (this, key): (Resource<CallCtx>, String)| {
        Box::pin(async move {
            let answer = async { lent(accessor, &this, Use::Write)?.run(move |store, at| store.delete(at, &key)).await }.await;
            Answer::Ok((answer,))
        })
    })?;
    scope.func_wrap_concurrent(
        "[method]call-ctx.entries",
        |accessor: &Accessor<Guest>, (this, prefix, after): (Resource<CallCtx>, String, Option<String>)| {
            Box::pin(async move {
                let answer = async { lent(accessor, &this, Use::Read)?.run(move |store, at| store.entries(at, &prefix, after.as_deref())).await }.await;
                Answer::Ok((answer,))
            })
        },
    )?;
    scope.func_wrap_concurrent(
        "[method]call-ctx.compare-and-set",
        |accessor: &Accessor<Guest>, (this, key, expected, value): (Resource<CallCtx>, String, Option<String>, String)| {
            Box::pin(async move {
                let answer = async {
                    lent(accessor, &this, Use::Write)?
                        .run(move |store, at| store.compare_and_set(at, Swap { key: &key, expected: expected.as_deref(), value: &value }))
                        .await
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
    use super::{CALL_SCOPE, Capabilities, SCOPED_ADAPTER};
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
        assert_eq!(Capabilities::of([HOST, CALL_SCOPE], [SCOPED_ADAPTER]), Ok(Capabilities { state: true }));
        assert_eq!(Capabilities::of([HOST], [ADAPTER]), Ok(Capabilities { state: false }));
    }
}
