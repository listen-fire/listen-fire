//! A listen-fire module built as a WebAssembly component, run in process on
//! wasmtime. The component speaks the `lf:module` world
//! (packages/module-kit/wit): it exports an async `handle` that takes one
//! adapter-protocol envelope, and reaches the network only through
//! `wasi:http`, where every request is checked against the hosts the module
//! may reach.
//!
//! A module keeps one instance for every caller, as a served module keeps one
//! process: its caches outlive a call. That instance lives in a task of its
//! own on the caller's `LocalSet`, fed by a channel, so calls from separate
//! callers overlap on it. A call that traps, or outlasts its deadline, fails
//! every call then in flight, and the next call starts a fresh instance: what
//! a crashed module process gives, and what restarting it gives.
//!
//! Everything here runs on the current-thread runtime listen-fire runs on: no
//! call blocks the thread or needs another. A guest that loops is interrupted
//! by the engine's epoch, ticked by one thread for the whole program.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use futures::StreamExt;
use futures::stream::FuturesUnordered;
use tokio::sync::{mpsc, oneshot};
use wasmtime::component::{Component, Linker, ResourceTable, TypedFunc};
use wasmtime::{Config, Engine, Store, UpdateDeadline};
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView};
use wasmtime_wasi_http::{RequestOptions, WasiBody, WasiHttpCtx, WasiHttpCtxView, WasiHttpHooks, WasiHttpView};

/// The interface and function the component exports.
const ADAPTER: &str = "lf:module/adapter@0.1.0";
const HANDLE: &str = "handle";
const HOST: &str = "lf:module/host@0.1.0";

/// How often a running guest gives the thread back.
const EPOCH_TICK: Duration = Duration::from_millis(10);

/// What a call answers when nothing says otherwise: a served module's
/// default `callTimeout`.
const DEFAULT_CALL_DEADLINE: Duration = Duration::from_secs(300);

/// What went wrong loading or calling a component, with wasmtime's whole
/// account of it (a trap carries the guest's backtrace).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComponentError {
    /// The component could not be read, compiled, linked or instantiated.
    Load(String),
    /// The instance failed mid-call (a trap): a crashed module.
    Crashed(String),
    /// The call outlasted its deadline; the instance was dropped.
    TimedOut(Duration),
}

impl ComponentError {
    fn load(doing: &str, error: wasmtime::Error) -> Self {
        Self::Load(format!("{doing}: {error:?}"))
    }
}

impl fmt::Display for ComponentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Load(message) | Self::Crashed(message) => f.write_str(message),
            Self::TimedOut(deadline) => write!(f, "the module did not answer within {}s", deadline.as_secs_f64()),
        }
    }
}

impl std::error::Error for ComponentError {}

/// One line the module logged through `lf:module/host.log`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogLine {
    pub level: String,
    pub message: String,
}

/// The hosts a module may reach. A request to any other fails before it is
/// sent, as `HTTP-request-denied`, which the module's `fetch` marks so
/// `retryingFetch` does not retry it.
#[derive(Debug, Clone, Default)]
pub struct Reaches {
    /// The hosts its package declares (`lf.reaches`): over HTTPS, on the
    /// default port, only.
    pub declared: Vec<String>,
    /// The host of a base URL the module's user gave it (a fake, a proxy):
    /// over any scheme, on any port, as the user wrote it.
    pub user: Vec<String>,
}

impl Reaches {
    fn allow(&self, uri: &http::Uri) -> bool {
        let Some(host) = uri.host() else { return false };
        let named = |hosts: &[String]| hosts.iter().any(|allowed| allowed.eq_ignore_ascii_case(host));
        let https_default = uri.scheme() == Some(&http::uri::Scheme::HTTPS) && uri.port_u16().is_none_or(|port| port == 443);
        named(&self.user) || (https_default && named(&self.declared))
    }
}

/// What a module's instances are made from: the compiled component, the
/// hosts it may reach and what the module reads of its user's configuration.
struct Loaded {
    engine: Engine,
    linker: Linker<Guest>,
    component: Component,
    reaches: Arc<Reaches>,
    base_url_override: Option<String>,
    deadline: Duration,
    logs: Arc<Mutex<Vec<LogLine>>>,
}

/// A compiled component and the one instance its calls share.
pub struct ComponentModule {
    loaded: Rc<Loaded>,
    driver: RefCell<Option<mpsc::UnboundedSender<Job>>>,
}

/// One call waiting for the instance.
struct Job {
    tenant: String,
    envelope: String,
    answer: oneshot::Sender<Result<String, ComponentError>>,
}

/// The engine every module shares, its epoch ticked by one thread.
fn engine() -> Result<Engine, ComponentError> {
    static ENGINE: OnceLock<Result<Engine, String>> = OnceLock::new();
    ENGINE
        .get_or_init(|| {
            let mut config = Config::new();
            config.wasm_component_model_async(true);
            config.epoch_interruption(true);
            let engine = Engine::new(&config).map_err(|e| format!("configuring wasmtime: {e:?}"))?;
            let ticked = engine.weak();
            std::thread::Builder::new()
                .name("lf-wasm-epoch".into())
                .spawn(move || {
                    while let Some(engine) = ticked.upgrade() {
                        engine.increment_epoch();
                        drop(engine);
                        std::thread::sleep(EPOCH_TICK);
                    }
                })
                .map_err(|e| format!("starting the epoch thread: {e}"))?;
            Ok(engine)
        })
        .clone()
        .map_err(ComponentError::Load)
}

impl ComponentModule {
    /// Compiles the component at `path`; its outbound requests may reach
    /// `reaches` and no other host.
    pub fn load(path: &Path, reaches: Reaches) -> Result<Self, ComponentError> {
        let engine = engine()?;
        let component =
            Component::from_file(&engine, path).map_err(|e| ComponentError::load(&format!("compiling {}", path.display()), e))?;
        let mut linker = Linker::new(&engine);
        // QuickJS itself is built against WASI 0.2; the module's own imports are 0.3.
        wasmtime_wasi::p2::add_to_linker_async(&mut linker).map_err(|e| ComponentError::load("linking WASI 0.2", e))?;
        wasmtime_wasi::p3::add_to_linker(&mut linker).map_err(|e| ComponentError::load("linking WASI 0.3", e))?;
        wasmtime_wasi_http::p3::add_to_linker(&mut linker).map_err(|e| ComponentError::load("linking wasi:http 0.3", e))?;
        linker
            .instance(HOST)
            .and_then(|mut host| {
                host.func_wrap(
                    "log",
                    |mut store: wasmtime::StoreContextMut<'_, Guest>, (level, message): (String, String)| {
                        store.data_mut().logs.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).push(LogLine { level, message });
                        Ok(())
                    },
                )?;
                host.func_wrap("base-url-override", |store: wasmtime::StoreContextMut<'_, Guest>, (): ()| {
                    Ok((store.data().base_url_override.clone(),))
                })
            })
            .map_err(|e| ComponentError::load("linking lf:module/host", e))?;
        let loaded = Loaded {
            engine,
            linker,
            component,
            reaches: Arc::new(reaches),
            base_url_override: None,
            deadline: DEFAULT_CALL_DEADLINE,
            logs: Arc::default(),
        };
        Ok(Self { loaded: Rc::new(loaded), driver: RefCell::new(None) })
    }

    /// The API root the module calls in place of its provider's (a served
    /// module's `MODULE_BASE_URL_OVERRIDE`): `ctx.config.baseUrlOverride`.
    pub fn with_base_url_override(self, url: Option<String>) -> Self {
        self.reconfigured(|loaded| loaded.base_url_override = url)
    }

    /// How long one call may take before the instance is dropped.
    pub fn with_call_deadline(self, deadline: Duration) -> Self {
        self.reconfigured(|loaded| loaded.deadline = deadline)
    }

    fn reconfigured(mut self, change: impl FnOnce(&mut Loaded)) -> Self {
        // Before its first call nothing else holds what it is made from.
        change(Rc::get_mut(&mut self.loaded).expect("a module is configured before its first call"));
        self
    }

    /// Calls `handle` once with one adapter-protocol envelope, on the
    /// module's instance (started now if none is running), and answers the
    /// module's answer envelope. Must run inside a `LocalSet`.
    pub async fn call(&self, tenant: &str, envelope: &[u8]) -> Result<Vec<u8>, ComponentError> {
        let envelope = String::from_utf8(envelope.to_vec()).map_err(|e| ComponentError::Crashed(format!("the envelope is not UTF-8: {e}")))?;
        let (answer, answered) = oneshot::channel();
        self.instance().send(Job { tenant: tenant.to_owned(), envelope, answer }).unwrap_or_else(|unsent| {
            let _ = unsent.0.answer.send(Err(ComponentError::Crashed("the instance stopped".to_owned())));
        });
        match answered.await {
            Ok(answer) => answer.map(String::into_bytes),
            Err(_) => Err(ComponentError::Crashed("the instance stopped before it answered".to_owned())),
        }
    }

    /// The lines logged so far, by every instance, oldest first; taking them
    /// empties the log.
    pub fn take_logs(&self) -> Vec<LogLine> {
        std::mem::take(&mut *self.loaded.logs.lock().unwrap_or_else(|poisoned| poisoned.into_inner()))
    }

    /// The running instance's queue, or a fresh instance's when the last one
    /// stopped.
    fn instance(&self) -> mpsc::UnboundedSender<Job> {
        let mut driver = self.driver.borrow_mut();
        if let Some(jobs) = driver.as_ref().filter(|jobs| !jobs.is_closed()) {
            return jobs.clone();
        }
        let (jobs, queue) = mpsc::unbounded_channel();
        tokio::task::spawn_local(drive(self.loaded.clone(), queue));
        *driver = Some(jobs.clone());
        jobs
    }
}

/// How a call ended, for the instance.
enum Ended {
    Answered,
    /// The instance is no use any more: every call on it fails.
    Fatal,
}

/// One instance, serving the queue until a call is fatal to it or every
/// sender is gone.
async fn drive(loaded: Rc<Loaded>, mut queue: mpsc::UnboundedReceiver<Job>) {
    let Some(first) = queue.recv().await else { return };
    let (mut store, handle) = match instantiate(&loaded).await {
        Ok(started) => started,
        Err(error) => {
            let _ = first.answer.send(Err(error.clone()));
            queue.close();
            while let Some(job) = queue.recv().await {
                let _ = job.answer.send(Err(error.clone()));
            }
            return;
        }
    };
    // The answers owed, kept outside the instance's run so a failing run
    // still answers each of them with why.
    let owed: Rc<RefCell<HashMap<u64, oneshot::Sender<Result<String, ComponentError>>>>> = Rc::default();
    let deadline = loaded.deadline;
    let overdue = store.data().overdue.clone();
    let failed = |trap: &wasmtime::Error| match overdue.load(Ordering::Relaxed) {
        true => ComponentError::TimedOut(deadline),
        false => ComponentError::Crashed(format!("the module crashed: {trap:?}")),
    };
    let run = {
        let owed = owed.clone();
        let failed = &failed;
        store.run_concurrent(async move |accessor| {
            let mut next_id = 0u64;
            let mut in_flight = FuturesUnordered::new();
            let mut call = |job: Job| {
                let id = next_id;
                next_id += 1;
                owed.borrow_mut().insert(id, job.answer);
                let owed = owed.clone();
                async move {
                    accessor.with(|mut store| store.get().started.insert(id, Instant::now()));
                    // A call waiting on its provider is timed here; one that
                    // keeps the guest busy, by the epoch (`instantiate`).
                    let called = tokio::time::timeout(deadline, handle.call_concurrent(accessor, (job.tenant, job.envelope))).await;
                    accessor.with(|mut store| store.get().started.remove(&id));
                    let (answer, ended) = match called {
                        Ok(Ok((answer,))) => (Ok(answer), Ended::Answered),
                        Ok(Err(trap)) => (Err(failed(&trap)), Ended::Fatal),
                        Err(_) => (Err(ComponentError::TimedOut(deadline)), Ended::Fatal),
                    };
                    if let Some(owed) = owed.borrow_mut().remove(&id) {
                        let _ = owed.send(answer);
                    }
                    ended
                }
            };
            in_flight.push(call(first));
            loop {
                tokio::select! {
                    job = queue.recv() => match job {
                        Some(job) => in_flight.push(call(job)),
                        None if in_flight.is_empty() => return,
                        None => {
                            while let Some(Ended::Answered) = in_flight.next().await {}
                            return;
                        }
                    },
                    Some(ended) = in_flight.next(), if !in_flight.is_empty() => {
                        if matches!(ended, Ended::Fatal) {
                            queue.close();
                            return;
                        }
                    }
                }
            }
        })
    };
    let why = match run.await {
        Ok(()) => ComponentError::Crashed("an earlier call crashed the instance".to_owned()),
        Err(trap) => failed(&trap),
    };
    for (_, owed) in owed.borrow_mut().drain() {
        let _ = owed.send(Err(why.clone()));
    }
}

/// A fresh instance with its own memory, and its `handle`.
async fn instantiate(loaded: &Loaded) -> Result<(Store<Guest>, TypedFunc<(String, String), (String,)>), ComponentError> {
    let guest = Guest {
        table: ResourceTable::new(),
        wasi: WasiCtx::builder().build(),
        http: WasiHttpCtx::new(),
        hooks: Hooks(loaded.reaches.clone()),
        logs: loaded.logs.clone(),
        base_url_override: loaded.base_url_override.clone(),
        started: HashMap::new(),
        overdue: Arc::default(),
    };
    let mut store = Store::new(&loaded.engine, guest);
    // Every tick a running guest yields to the runtime, so a module that
    // loops cannot hold the thread; once a call is past its deadline the
    // guest traps instead. A guest that never stops running gives the
    // instance's own loop no turn, so its timer could not do this.
    let deadline = loaded.deadline;
    store.set_epoch_deadline(1);
    store.epoch_deadline_callback(move |store| {
        let guest = store.data();
        if guest.started.values().any(|started| started.elapsed() > deadline) {
            guest.overdue.store(true, Ordering::Relaxed);
            return Ok(UpdateDeadline::Interrupt);
        }
        Ok(UpdateDeadline::Yield(1))
    });
    let instance = loaded
        .linker
        .instantiate_async(&mut store, &loaded.component)
        .await
        .map_err(|e| ComponentError::load("instantiating", e))?;
    let handle = instance
        .get_export_index(&mut store, None, ADAPTER)
        .and_then(|adapter| instance.get_export_index(&mut store, Some(&adapter), HANDLE))
        .ok_or_else(|| ComponentError::Load(format!("the component exports no {ADAPTER}#{HANDLE}")))?;
    let handle = instance
        .get_typed_func::<(String, String), (String,)>(&mut store, handle)
        .map_err(|e| ComponentError::load(&format!("reading {ADAPTER}#{HANDLE}"), e))?;
    Ok((store, handle))
}

/// The store's state: WASI's, the hosts the module may reach, and what the
/// host lends it.
struct Guest {
    table: ResourceTable,
    wasi: WasiCtx,
    http: WasiHttpCtx,
    hooks: Hooks,
    logs: Arc<Mutex<Vec<LogLine>>>,
    base_url_override: Option<String>,
    /// When each call in flight started, by its id.
    started: HashMap<u64, Instant>,
    /// Set once a call outlasted the deadline and the guest was stopped.
    overdue: Arc<AtomicBool>,
}

impl WasiView for Guest {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView { ctx: &mut self.wasi, table: &mut self.table }
    }
}

impl WasiHttpView for Guest {
    fn http(&mut self) -> WasiHttpCtxView<'_> {
        WasiHttpCtxView { ctx: &mut self.http, table: &mut self.table, hooks: &mut self.hooks }
    }
}

struct Hooks(Arc<Reaches>);

type Io = Box<dyn Future<Output = wasmtime_wasi_http::Result<()>> + Send>;
type Sent = Box<dyn Future<Output = wasmtime_wasi_http::Result<(http::Response<WasiBody>, Io)>> + Send>;

impl WasiHttpHooks for Hooks {
    // `HttpRequestDenied` comes from here alone: wasmtime's own send path
    // never answers it, so the module reads it as this refusal and no other.
    fn send_request(
        &mut self,
        request: http::Request<WasiBody>,
        options: Option<RequestOptions>,
        processed: Io,
    ) -> Sent {
        if !self.0.allow(request.uri()) {
            return Box::new(async { Err(wasmtime_wasi_http::Error::HttpRequestDenied) });
        }
        wasmtime_wasi_http::default_hooks().send_request(request, options, processed)
    }
}

#[cfg(test)]
mod tests {
    use super::Reaches;

    fn reaches() -> Reaches {
        Reaches { declared: vec!["api.airtable.com".into()], user: vec!["127.0.0.1".into()] }
    }

    #[test]
    fn a_declared_host_is_reached_over_https_on_the_default_port_only() {
        let allow = |uri: &str| reaches().allow(&uri.parse().unwrap());
        assert!(allow("https://api.airtable.com/v0/meta"));
        assert!(allow("https://API.airtable.com:443/v0/meta"));
        assert!(!allow("http://api.airtable.com/v0/meta"));
        assert!(!allow("https://api.airtable.com:8443/v0/meta"));
        assert!(!allow("https://api.airtable.com./v0/meta"));
    }

    #[test]
    fn the_users_own_host_is_reached_on_any_scheme_and_port() {
        let allow = |uri: &str| reaches().allow(&uri.parse().unwrap());
        assert!(allow("http://127.0.0.1:5123/airtable"));
        assert!(allow("https://127.0.0.1/airtable"));
        assert!(!allow("http://localhost:5123/airtable"));
    }
}
