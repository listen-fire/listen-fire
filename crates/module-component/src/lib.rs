//! A listen-fire module built as a WebAssembly component, run in process on
//! wasmtime. The component speaks the `lf:module` world
//! (packages/module-kit/wit): it exports an async `handle` that takes one
//! adapter-protocol envelope, and reaches the network only through
//! `wasi:http`, where every request is checked against the hosts the module
//! may reach.
//!
//! Everything here runs on whatever tokio runtime polls it, the current-thread
//! one with a `LocalSet` included: no call blocks a thread or needs another.

use std::fmt;
use std::path::Path;
use std::sync::{Arc, Mutex};

use wasmtime::component::{Component, Linker, ResourceTable, TypedFunc};
use wasmtime::{Config, Engine, Store};
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView};
use wasmtime_wasi_http::{RequestOptions, WasiBody, WasiHttpCtx, WasiHttpCtxView, WasiHttpHooks, WasiHttpView};

/// The interface and function the component exports.
const ADAPTER: &str = "lf:module/adapter@0.1.0";
const HANDLE: &str = "handle";
const HOST: &str = "lf:module/host@0.1.0";

/// What went wrong loading or calling a component, with wasmtime's whole
/// account of it (a trap carries the guest's backtrace).
#[derive(Debug)]
pub struct ComponentError(String);

impl ComponentError {
    fn new(doing: &str, error: wasmtime::Error) -> Self {
        Self(format!("{doing}: {error:?}"))
    }
}

impl fmt::Display for ComponentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ComponentError {}

/// One line the module logged through `lf:module/host.log`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogLine {
    pub level: String,
    pub message: String,
}

/// A compiled component and the hosts it may reach; instantiate it to call it.
pub struct ComponentModule {
    engine: Engine,
    linker: Linker<Guest>,
    component: Component,
    reaches: Arc<[String]>,
}

impl ComponentModule {
    /// Compiles the component at `path`. `reaches` are the host names (no
    /// port) its outbound requests may go to; any other is refused by name.
    pub fn load(path: &Path, reaches: Vec<String>) -> Result<Self, ComponentError> {
        let mut config = Config::new();
        config.wasm_component_model_async(true);
        let engine = Engine::new(&config).map_err(|e| ComponentError::new("configuring wasmtime", e))?;
        let component =
            Component::from_file(&engine, path).map_err(|e| ComponentError::new(&format!("compiling {}", path.display()), e))?;
        let mut linker = Linker::new(&engine);
        // QuickJS itself is built against WASI 0.2; the module's own imports are 0.3.
        wasmtime_wasi::p2::add_to_linker_async(&mut linker).map_err(|e| ComponentError::new("linking WASI 0.2", e))?;
        wasmtime_wasi::p3::add_to_linker(&mut linker).map_err(|e| ComponentError::new("linking WASI 0.3", e))?;
        wasmtime_wasi_http::p3::add_to_linker(&mut linker).map_err(|e| ComponentError::new("linking wasi:http 0.3", e))?;
        linker
            .instance(HOST)
            .and_then(|mut host| {
                host.func_wrap(
                    "log",
                    |mut store: wasmtime::StoreContextMut<'_, Guest>, (level, message): (String, String)| {
                        store.data_mut().logs.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).push(LogLine { level, message });
                        Ok(())
                    },
                )
            })
            .map_err(|e| ComponentError::new("linking lf:module/host", e))?;
        Ok(Self { engine, linker, component, reaches: reaches.into() })
    }

    /// A fresh instance with its own memory; calls on it may overlap.
    pub async fn instantiate(&self) -> Result<ComponentInstance, ComponentError> {
        let logs = Arc::new(Mutex::new(Vec::new()));
        let guest = Guest {
            table: ResourceTable::new(),
            wasi: WasiCtx::builder().build(),
            http: WasiHttpCtx::new(),
            hooks: Reaches(self.reaches.clone()),
            logs: logs.clone(),
        };
        let mut store = Store::new(&self.engine, guest);
        let instance = self
            .linker
            .instantiate_async(&mut store, &self.component)
            .await
            .map_err(|e| ComponentError::new("instantiating", e))?;
        let handle = instance
            .get_export_index(&mut store, None, ADAPTER)
            .and_then(|adapter| instance.get_export_index(&mut store, Some(&adapter), HANDLE))
            .ok_or_else(|| ComponentError(format!("the component exports no {ADAPTER}#{HANDLE}")))?;
        let handle = instance
            .get_typed_func::<(String, String), (String,)>(&mut store, handle)
            .map_err(|e| ComponentError::new(&format!("reading {ADAPTER}#{HANDLE}"), e))?;
        Ok(ComponentInstance { store, handle, logs })
    }
}

/// One instance of a component.
pub struct ComponentInstance {
    store: Store<Guest>,
    handle: TypedFunc<(String, String), (String,)>,
    logs: Arc<Mutex<Vec<LogLine>>>,
}

impl ComponentInstance {
    /// Calls `handle` once.
    pub async fn handle(&mut self, tenant: &str, envelope: &str) -> Result<String, ComponentError> {
        let mut answers = self.handle_all(vec![(tenant.to_owned(), envelope.to_owned())]).await?;
        answers.pop().unwrap_or_else(|| Err(ComponentError("no answer".to_owned())))
    }

    /// Calls `handle` once per `(tenant, envelope)`, all at once on this one
    /// instance, and answers in the same order. The outer error is the
    /// instance failing; each inner one is that call's.
    pub async fn handle_all(&mut self, calls: Vec<(String, String)>) -> Result<Vec<Result<String, ComponentError>>, ComponentError> {
        let handle = self.handle;
        self.store
            .run_concurrent(async move |accessor| {
                let calls = calls.into_iter().map(|(tenant, envelope)| async move {
                    handle
                        .call_concurrent(accessor, (tenant, envelope))
                        .await
                        .map(|(answer,)| answer)
                        .map_err(|e| ComponentError::new("calling handle", e))
                });
                futures::future::join_all(calls).await
            })
            .await
            .map_err(|e| ComponentError::new("running the instance", e))
    }

    /// The lines logged so far, oldest first; taking them empties the log.
    pub fn take_logs(&self) -> Vec<LogLine> {
        std::mem::take(&mut *self.logs.lock().unwrap_or_else(|poisoned| poisoned.into_inner()))
    }
}

/// The store's state: WASI's, and the hosts the module may reach.
struct Guest {
    table: ResourceTable,
    wasi: WasiCtx,
    http: WasiHttpCtx,
    hooks: Reaches,
    logs: Arc<Mutex<Vec<LogLine>>>,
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

/// The hosts a module may reach. A request to any other fails before it is
/// sent, with an `internal-error` naming the host, which the module's `fetch`
/// rejects with.
struct Reaches(Arc<[String]>);

type Io = Box<dyn Future<Output = wasmtime_wasi_http::Result<()>> + Send>;
type Sent = Box<dyn Future<Output = wasmtime_wasi_http::Result<(http::Response<WasiBody>, Io)>> + Send>;

impl WasiHttpHooks for Reaches {
    fn send_request(
        &mut self,
        request: http::Request<WasiBody>,
        options: Option<RequestOptions>,
        processed: Io,
    ) -> Sent {
        let host = request.uri().host().unwrap_or_default();
        if !self.0.iter().any(|allowed| allowed.eq_ignore_ascii_case(host)) {
            let refusal = format!("this module may not reach {host}: it is not one of the hosts the module declares");
            return Box::new(async move { Err(wasmtime_wasi_http::Error::InternalError(Some(refusal))) });
        }
        wasmtime_wasi_http::default_hooks().send_request(request, options, processed)
    }
}
