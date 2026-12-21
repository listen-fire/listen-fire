//! Local module processes (Henry 2026-10-19, "local module processes"): a
//! module's process starts the first time a run or a check needs it, stays
//! up while it is used, and stops after an idle period, or as soon as no
//! file set holds it any more (`Hold`: no movement imports it); one that
//! crashed starts again on its next use. Modules from the release's own folder, or with
//! `trusted: true` in their install, share one Node host, each under its own
//! path; any other module gets a process of its own, never shared.
//!
//! A host is started from a `Launch` and answers with its address; how that
//! address is learned (`spawn`) is the one place that knows the transport
//! (crate::module_transport): a Unix socket where the system has them, else
//! loopback TCP. A host keeps one socket path for its life, so a restarted
//! process answers where the first one did (a module listen-fire handed the browser
//! slot's address to still reaches it).
//!
//! Every started process is told to exit with listen-fire (`LF_EXIT_WITH_PARENT`:
//! listen-fire holds its stdin), and is recorded through the store slot so the next
//! listen-fire on the same machine stops what a killed listen-fire left behind (`track_in`).

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::process::Stdio;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};

use crate::backend::RunHostStore;
use crate::json::Js;

/// How long a module process may sit unused before listen-fire stops it, when
/// lf.yaml's `moduleIdleTimeout` names no other.
pub const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(300);
/// How long one protocol call may take, when lf.yaml's `callTimeout` names
/// no other: high, since a module call may wait on a slow provider or a model.
pub const DEFAULT_CALL_TIMEOUT: Duration = Duration::from_secs(600);

static IDLE_TIMEOUT_MS: AtomicU64 = AtomicU64::new(DEFAULT_IDLE_TIMEOUT.as_millis() as u64);
static CALL_TIMEOUT_MS: AtomicU64 = AtomicU64::new(DEFAULT_CALL_TIMEOUT.as_millis() as u64);

pub fn configure(idle_timeout: Duration, call_timeout: Duration) {
    IDLE_TIMEOUT_MS.store(idle_timeout.as_millis() as u64, Ordering::Relaxed);
    CALL_TIMEOUT_MS.store(call_timeout.as_millis() as u64, Ordering::Relaxed);
}

static ANSWER_BYTES: AtomicU64 = AtomicU64::new(crate::project::DEFAULT_ANSWER_BYTES);

pub fn configure_answer_limit(bytes: u64) {
    ANSWER_BYTES.store(bytes, Ordering::Relaxed);
}

/// The most bytes one answer from a module may be (lf.yaml's `maxAnswerBytes`).
pub fn answer_limit() -> u64 {
    ANSWER_BYTES.load(Ordering::Relaxed)
}

pub fn call_timeout() -> Duration {
    Duration::from_millis(CALL_TIMEOUT_MS.load(Ordering::Relaxed))
}

/// A time limit as a message names it: `2s`, and `0.3s` for one that is not whole seconds.
pub fn seconds(limit: Duration) -> String {
    format!("{}s", limit.as_secs_f64())
}

fn idle_timeout() -> Duration {
    Duration::from_millis(IDLE_TIMEOUT_MS.load(Ordering::Relaxed))
}

/// What starts a process: its command line, folder and whole environment.
#[derive(Clone, Debug, PartialEq)]
pub struct Launch {
    pub program: String,
    pub args: Vec<String>,
    pub dir: PathBuf,
    pub env: Vec<(String, String)>,
    /// How long it has to say where it answers.
    pub start_timeout: Duration,
    /// An installed Node module: every start of it, a restart included, runs its checks again on what is on disk
    /// then, and runs the command just checked, with its install entry's `env` after `env` here.
    pub node: Option<crate::node_start::NodeStart>,
}

/// A trusted module in the shared host: served under `/<path>/`, loaded
/// from `module` in `dir`, with its own MODULE_* settings.
#[derive(Clone, Debug, PartialEq)]
pub struct Mount {
    pub path: String,
    pub module: String,
    pub dir: PathBuf,
    pub env: BTreeMap<String, String>,
}

/// The settings serve-module reads per module (its `moduleOptionsOf`): only
/// a module whose install sets nothing else can share a process, since
/// anything else would be the whole process's environment.
pub const PER_MODULE_ENV: &[&str] = &["MODULE_TOKEN", "MODULE_BASE_URL_OVERRIDE", "MODULE_STATE_DIR", "MODULE_CONSTRUCTION_ARGS", "MODULE_PUBLIC_URL"];

/// A mount path is one URL path segment.
pub fn is_mount_path(path: &str) -> bool {
    let mut bytes = path.bytes();
    bytes.next().is_some_and(|b| b.is_ascii_alphanumeric()) && bytes.all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum HostKey {
    Shared,
    Own(String),
}

struct Host {
    key: HostKey,
    /// Where each process it starts listens (None: loopback TCP).
    socket: Option<PathBuf>,
    /// Serialises starts: one start at a time, and a lease waits for it.
    starting: tokio::sync::Mutex<()>,
    state: Mutex<HostState>,
}

struct HostState {
    /// For the shared host, the serve-module command without a module; its
    /// mounts are added when it starts.
    launch: Launch,
    running: Option<Running>,
    in_flight: usize,
    last_used: Instant,
    /// Bumped on each start, so a stale idle timer leaves a newer process be.
    generation: u64,
    /// The holds on it (`ModuleProcess::hold`): when the last is let go it
    /// stops, at once or as its last call ends.
    held: usize,
    /// Of those, the ones that keep it up (`Keep::Up`): while any is held,
    /// no idle stop fires.
    kept_up: usize,
    /// Its last hold was let go while a call was in flight: it stops as
    /// that call ends.
    let_go: bool,
    /// This host's own idle period, where it is not the process-wide one.
    /// Only a test sets it: `configure` is global, so a parallel test that
    /// loads a project would change the period under it.
    idle_timeout: Option<Duration>,
}

struct Running {
    /// Killed when dropped.
    _child: Child,
    /// Set as listen-fire lets it go, so its end is not news (`module_exited`).
    stopping: Arc<AtomicBool>,
    child_id: Option<u32>,
    address: String,
    socket: Option<PathBuf>,
    /// The shared host's mounts when it started.
    mounts: Vec<String>,
    exited: Arc<Mutex<Option<String>>>,
}

#[derive(Default)]
struct Pool {
    hosts: HashMap<HostKey, Arc<Host>>,
    /// Every trusted module registered for the shared host, by path.
    mounts: BTreeMap<String, Mount>,
    /// The holds on each mount: one let go by its last hold is left out of
    /// the shared host's next start.
    mount_holds: BTreeMap<String, usize>,
}

static POOL: LazyLock<Mutex<Pool>> = LazyLock::new(|| Mutex::new(Pool::default()));

fn pool() -> std::sync::MutexGuard<'static, Pool> {
    POOL.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// One module's way to its process. Cloning it shares the process.
#[derive(Clone)]
pub struct ModuleProcess {
    host: Arc<Host>,
    /// Where in the shared host it is served; None for a process of its own.
    mount: Option<String>,
    /// How errors name it.
    label: String,
}

impl ModuleProcess {
    /// A process of its own, started by `launch`. A different launch for the
    /// same module (its install changed) stops the old process.
    pub fn isolated(name: &str, launch: Launch) -> ModuleProcess {
        ModuleProcess::own(&format!("external:{name}"), &format!("external \"{name}\""), launch)
    }

    /// A process of its own under `key` (unique among listen-fire's module processes),
    /// named `label` in errors: a core slot's module, say.
    pub fn own(key: &str, label: &str, launch: Launch) -> ModuleProcess {
        let host = host_for(HostKey::Own(key.to_string()), launch);
        ModuleProcess { host, mount: None, label: label.to_string() }
    }

    /// A place in the shared host, started by `base` (serve-module with no
    /// module named) with every registered mount.
    pub fn shared(mount: Mount, base: Launch) -> ModuleProcess {
        let path = mount.path.clone();
        let label = format!("external \"{path}\"");
        pool().mounts.insert(path.clone(), mount);
        let host = host_for(HostKey::Shared, base);
        ModuleProcess { host, mount: Some(path), label }
    }

    /// Its address for one call: the process started (or started again,
    /// after a crash, an idle stop, or a mount it lacks), and kept from an
    /// idle stop until the lease is dropped.
    pub async fn lease(&self) -> Result<Lease, NotStarted> {
        list_unlisted();
        let _starting = self.host.starting.lock().await;
        let launch = {
            let mut state = lock(&self.host.state);
            if let Some(running) = &state.running {
                let crashed = lock(&running.exited).clone();
                if let Some(status) = crashed {
                    eprintln!("listen-fire: {} exited ({status}); starting it again", self.host_label());
                    state.running = None;
                }
            }
            if let Some(running) = &state.running {
                if self.mount.as_ref().is_none_or(|m| running.mounts.contains(m)) {
                    let address = joined(&running.address, self.mount.as_deref());
                    state.in_flight += 1;
                    state.last_used = Instant::now();
                    return Ok(Lease { address, host: Some(self.host.clone()) });
                }
                // A trusted module joined after the shared host started: it
                // starts again with every mount.
                state.running = None;
            }
            state.launch.clone()
        };
        let (launch, mounts) = match self.host.key {
            HostKey::Shared => with_mounts(launch)?,
            HostKey::Own(_) => (launch, Vec::new()),
        };
        let (label, starting, socket) = (self.host_label(), launch.clone(), self.host.socket.clone());
        let started = watcher().spawn(async move { spawn(&label, &starting, socket.as_deref()).await }).await.map_err(|e| NotStarted::Failed(format!("{}: {e}", self.host_label())))??;
        record(started.child_id, &launch);
        let mut state = lock(&self.host.state);
        state.generation += 1;
        state.in_flight += 1;
        state.last_used = Instant::now();
        let address = joined(&started.address, self.mount.as_deref());
        let mut started = started;
        started.mounts = mounts;
        state.running = Some(started);
        stop_when_idle(self.host.clone(), state.generation);
        Ok(Lease { address, host: Some(self.host.clone()) })
    }

    /// A claim on the process for as long as the hold is kept: `Keep::Up`
    /// suspends its idle stop (a worker that must not pay a start inside a
    /// run), `Keep::Idle` leaves it to stop when idle. When the last hold is
    /// let go nothing needs the module, and its process stops; a module in
    /// the shared host is left out of that host's next start, and the host
    /// stops when no module in it is held.
    pub fn hold(&self, keep: Keep) -> Hold {
        if let Some(mount) = &self.mount {
            *pool().mount_holds.entry(mount.clone()).or_default() += 1;
        }
        let mut state = lock(&self.host.state);
        state.held += 1;
        state.let_go = false;
        if keep == Keep::Up {
            state.kept_up += 1;
        }
        Hold { host: self.host.clone(), mount: self.mount.clone(), keep }
    }

    /// Its process started, if it is not up, on listen-fire's module thread: a slot's
    /// own client (crate::slot_client) may lease it from its thread while
    /// the caller's thread waits on that client.
    pub async fn start(&self) -> Result<(), String> {
        let process = self.clone();
        watcher().spawn(async move { process.lease().await.map(drop).map_err(String::from) }).await.map_err(|e| format!("{}: {e}", self.host_label()))?
    }

    /// Whether `other` is the same process (a module reached again, under a
    /// launch that may differ).
    pub fn is_same_process(&self, other: &ModuleProcess) -> bool {
        Arc::ptr_eq(&self.host, &other.host) && self.mount == other.mount
    }

    /// Whether its process is up now.
    #[cfg(test)]
    pub fn is_running(&self) -> bool {
        lock(&self.host.state).running.is_some()
    }

    /// Whether a hold keeps it from the idle stop now.
    #[cfg(test)]
    pub fn is_kept_up(&self) -> bool {
        lock(&self.host.state).kept_up > 0
    }

    fn host_label(&self) -> String {
        match &self.host.key {
            HostKey::Shared => "the shared module host".to_string(),
            HostKey::Own(_) => self.label.clone(),
        }
    }
}

/// Whether the external `name`'s own process is up now.
#[cfg(test)]
pub fn external_is_running(name: &str) -> bool {
    let host = pool().hosts.get(&HostKey::Own(format!("external:{name}"))).cloned();
    host.is_some_and(|host| lock(&host.state).running.is_some())
}

fn host_for(key: HostKey, launch: Launch) -> Arc<Host> {
    let mut pool = pool();
    if let Some(host) = pool.hosts.get(&key) {
        let mut state = lock(&host.state);
        if state.launch != launch {
            state.launch = launch;
            state.running = None;
        }
        return host.clone();
    }
    let host = Arc::new(Host {
        key: key.clone(),
        socket: crate::module_transport::fresh_socket_path(),
        starting: tokio::sync::Mutex::new(()),
        state: Mutex::new(HostState { launch, running: None, in_flight: 0, last_used: Instant::now(), generation: 0, held: 0, kept_up: 0, let_go: false, idle_timeout: None }),
    });
    pool.hosts.insert(key, host.clone());
    host
}

/// The shared host's launch with every registered mount (`MODULE_MOUNTS`).
fn with_mounts(mut launch: Launch) -> Result<(Launch, Vec<String>), String> {
    let mounts: Vec<Mount> = pool().mounts.values().cloned().collect();
    let json = Js::Arr(
        mounts
            .iter()
            .map(|m| {
                Js::Obj(crate::obj! {
                    "path" => Js::str(&m.path),
                    "module" => Js::str(&m.module),
                    "cwd" => Js::Str(m.dir.display().to_string()),
                    "env" => Js::Obj(m.env.iter().map(|(k, v)| (k.clone(), Js::str(v))).collect()),
                })
            })
            .collect(),
    );
    launch.env.push(("MODULE_MOUNTS".into(), json.to_json()));
    Ok((launch, mounts.into_iter().map(|m| m.path).collect()))
}

/// A mount's address under its host's: a path below a socket is the
/// transport's `http+unix://<socket, percent-encoded>/<path>/` form.
fn joined(address: &str, mount: Option<&str>) -> String {
    match (mount, address.strip_prefix("unix:")) {
        (Some(path), Some(socket)) => format!("http+unix://{}/{path}/", crate::http_out::encode_uri_component(socket)),
        (Some(path), None) => format!("{}/{path}/", address.trim_end_matches('/')),
        (None, _) => address.to_string(),
    }
}

/// Whether a hold keeps its process from the idle stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keep {
    Up,
    Idle,
}

/// A claim on a module's process (`ModuleProcess::hold`), let go when dropped.
pub struct Hold {
    host: Arc<Host>,
    mount: Option<String>,
    keep: Keep,
}

impl Drop for Hold {
    fn drop(&mut self) {
        if let Some(mount) = &self.mount {
            let mut pool = pool();
            let holds = pool.mount_holds.entry(mount.clone()).or_default();
            *holds = holds.saturating_sub(1);
            if *holds == 0 {
                pool.mount_holds.remove(mount);
                pool.mounts.remove(mount);
            }
        }
        let mut state = lock(&self.host.state);
        state.held = state.held.saturating_sub(1);
        if self.keep == Keep::Up {
            state.kept_up = state.kept_up.saturating_sub(1);
            // Its idle period counts from now, not from its last call.
            state.last_used = Instant::now();
        }
        if state.held == 0 {
            if state.in_flight == 0 {
                state.running = None;
            } else {
                state.let_go = true;
            }
        }
    }
}

/// An address held for one call.
pub struct Lease {
    pub address: String,
    host: Option<Arc<Host>>,
}

impl Lease {
    /// An address listen-fire does not manage (a module that is only a manifest).
    pub fn remote(url: &str) -> Lease {
        Lease { address: url.to_string(), host: None }
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(host) = &self.host {
            let mut state = lock(&host.state);
            state.in_flight = state.in_flight.saturating_sub(1);
            state.last_used = Instant::now();
            if state.let_go && state.in_flight == 0 {
                state.let_go = false;
                state.running = None;
            }
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // Before the child is killed (fields drop after this), so its output
        // closing reads as listen-fire's stop.
        self.stopping.store(true, Ordering::Relaxed);
        if let Some(socket) = &self.socket {
            let _ = std::fs::remove_file(socket);
        }
    }
}

static EXITED: LazyLock<tokio::sync::Notify> = LazyLock::new(tokio::sync::Notify::new);

/// Resolves once a module process listen-fire started has ended on its own (it
/// crashed, or was killed or exited to reload), not by listen-fire stopping it. Its
/// next use starts it again, so whatever read its answers (`listen-fire lsp`'s
/// catalog) reads it again. One waiter: an exit while nobody waits is kept.
pub async fn module_exited() {
    EXITED.notified().await;
}

/// Stops the host once nothing has used it for the idle period.
fn stop_when_idle(host: Arc<Host>, generation: u64) {
    let idle_of = |host: &Host| lock(&host.state).idle_timeout.unwrap_or_else(idle_timeout);
    watcher().spawn(async move {
        let mut wait = idle_of(&host);
        loop {
            tokio::time::sleep(wait).await;
            let mut state = lock(&host.state);
            if state.generation != generation || state.running.is_none() {
                return;
            }
            let idle = state.idle_timeout.unwrap_or_else(idle_timeout);
            let unused = state.last_used.elapsed();
            if state.in_flight == 0 && state.kept_up == 0 && unused >= idle {
                state.running = None;
                return;
            }
            wait = if state.kept_up > 0 { idle } else { idle.saturating_sub(unused).max(Duration::from_millis(100)) };
        }
    });
}

/// The runtime every module process is started and watched on (its output
/// read, its idle stop timed): listen-fire's own thread, so a process started for a
/// caller on a short-lived runtime (a slot client's) is still watched after it.
fn watcher() -> &'static tokio::runtime::Handle {
    static HANDLE: LazyLock<tokio::runtime::Handle> = LazyLock::new(|| {
        let (sender, handle) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("listen-fire module processes".into())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime for the module processes");
                let _ = sender.send(runtime.handle().clone());
                runtime.block_on(std::future::pending::<()>());
            })
            .expect("a thread for the module processes");
        handle.recv().expect("the module processes' runtime started")
    });
    &HANDLE
}

/// Stops every module process (listen-fire is exiting).
pub fn stop_all() {
    let hosts: Vec<Arc<Host>> = pool().hosts.values().cloned().collect();
    for host in hosts {
        lock(&host.state).running = None;
    }
}

/// Why a module's process was not started: a check of its start refused it, under the refusal's own name, or
/// the start itself failed.
#[derive(Debug, Clone, PartialEq)]
pub enum NotStarted {
    Refused(crate::installed::Refusal),
    Failed(String),
}

impl std::fmt::Display for NotStarted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NotStarted::Refused(refusal) => refusal.fmt(f),
            NotStarted::Failed(message) => f.write_str(message),
        }
    }
}

impl From<String> for NotStarted {
    fn from(message: String) -> NotStarted {
        NotStarted::Failed(message)
    }
}

impl From<NotStarted> for String {
    fn from(not_started: NotStarted) -> String {
        not_started.to_string()
    }
}

/// An installed Node module's checks run first, on what is on disk now (`Launch::node`), then `start` runs the
/// launch they produced.
async fn spawn(label: &str, launch: &Launch, socket: Option<&std::path::Path>) -> Result<Running, NotStarted> {
    match &launch.node {
        Some(node) => {
            let (node, base) = (node.clone(), launch.clone());
            let checked = tokio::task::spawn_blocking(move || node.launch(&base)).await.map_err(|e| format!("{label}: {e}"))?.map_err(NotStarted::Refused)?;
            Ok(start(label, &checked, socket).await?)
        }
        None => Ok(start(label, launch, socket).await?),
    }
}

/// Start `launch` and learn where it answers: told to listen on `socket`
/// (`MODULE_SOCKET`; else, or when it ignores that, loopback TCP on `PORT=0`),
/// it prints `listening unix:<socket>` or `listening <port>`.
async fn start(label: &str, launch: &Launch, socket: Option<&std::path::Path>) -> Result<Running, String> {
    if let Some(socket) = socket {
        let _ = std::fs::remove_file(socket);
    }
    let mut child = Command::new(&launch.program)
        .args(&launch.args)
        .current_dir(&launch.dir)
        .env_clear()
        .envs(crate::module_transport::listen_env(socket))
        .envs(launch.env.iter().map(|(k, v)| (k, v)))
        .env("LF_EXIT_WITH_PARENT", "1")
        // listen-fire holds its stdin: its end closing tells the process listen-fire is gone.
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("{label}: {} could not be started ({e})", launch.program))?;
    let stdout = child.stdout.take().ok_or("no stdout")?;
    let mut lines = BufReader::new(stdout).lines();
    let waited = launch.start_timeout;
    let address = tokio::time::timeout(waited, async {
        while let Ok(Some(line)) = lines.next_line().await {
            if let Some(address) = crate::module_transport::listening_address(&line) {
                return Ok(address);
            }
        }
        Err(format!("{label} exited before listening"))
    })
    .await
    .map_err(|_| {
        format!(
            "{label} did not print \"listening <port>\" or \"listening unix:<socket>\" within {} (lf.yaml's `startTimeout`, or --start-timeout, waits longer)",
            seconds(waited)
        )
    })??;
    let socket = socket.map(std::path::Path::to_path_buf);
    // Keep reading what it prints, so a full pipe never blocks it; its
    // stdout ending is it gone, and the next lease starts it again.
    let exited = Arc::new(Mutex::new(None));
    let noticed = exited.clone();
    let stopping = Arc::new(AtomicBool::new(false));
    let stopped_by_lf = stopping.clone();
    tokio::spawn(async move {
        while let Ok(Some(_)) = lines.next_line().await {}
        *lock(&noticed) = Some("its output closed".to_string());
        if !stopped_by_lf.load(Ordering::Relaxed) {
            EXITED.notify_one();
        }
    });
    let child_id = child.id();
    Ok(Running { _child: child, stopping, child_id, address, socket, mounts: Vec::new(), exited })
}

/// A declared runtime (`runtime: node 24`): the program and the lowest
/// major version it must be.
pub fn check_runtime(external: &str, declared: &str) -> Result<(), String> {
    thread_local! {
        /// Each program's `--version`, asked once.
        static VERSIONS: RefCell<HashMap<String, Result<String, String>>> = RefCell::new(HashMap::new());
    }
    let malformed = || format!("external \"{external}\": runtime \"{declared}\" is not `<program> <major version>`, e.g. `node 24`");
    let mut words = declared.split_whitespace();
    let (Some(program), Some(version), None) = (words.next(), words.next(), words.next()) else { return Err(malformed()) };
    let wanted = leading_number(version).ok_or_else(malformed)?;
    let found = VERSIONS.with(|versions| {
        versions
            .borrow_mut()
            .entry(program.to_string())
            .or_insert_with(|| {
                std::process::Command::new(program)
                    .arg("--version")
                    .stdin(Stdio::null())
                    .stderr(Stdio::null())
                    .output()
                    .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
                    .map_err(|_| format!("`{program}` is not installed (not on PATH)"))
            })
            .clone()
    });
    match found {
        Ok(text) => compare_runtime(external, declared, program, wanted, &text),
        Err(missing) => Err(format!("external \"{external}\" runs on {declared}, but {missing}")),
    }
}

fn compare_runtime(external: &str, declared: &str, program: &str, wanted: u64, version_text: &str) -> Result<(), String> {
    match version_text.split(|c: char| !c.is_ascii_digit()).find(|part| !part.is_empty()).and_then(leading_number) {
        Some(major) if major >= wanted => Ok(()),
        Some(_) => Err(format!("external \"{external}\" runs on {declared}, but `{program} --version` is {version_text}: install {program} {wanted} or newer")),
        None => Err(format!("external \"{external}\" runs on {declared}, but `{program} --version` printed no version (\"{version_text}\")")),
    }
}

fn leading_number(text: &str) -> Option<u64> {
    let digits: String = text.trim_start_matches(['v', '>', '=']).chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

// --- Leftovers, tracked through the store slot --------------------------

thread_local! {
    static TRACKER: RefCell<Option<Rc<dyn RunHostStore>>> = const { RefCell::new(None) };
}

/// Processes started on a thread that holds no store (a slot client's), to
/// be listed by the next call on the thread that does.
static UNLISTED: Mutex<Vec<Record>> = Mutex::new(Vec::new());

#[derive(Clone, Debug, PartialEq)]
struct Record {
    pid: u32,
    /// The listen-fire that started it.
    lf: u32,
    machine: String,
    command: String,
}

impl Record {
    fn to_js(&self) -> Js {
        Js::Obj(crate::obj! {
            "pid" => Js::Num(self.pid.into()),
            "lf" => Js::Num(self.lf.into()),
            "machine" => Js::str(&self.machine),
            "command" => Js::str(&self.command),
        })
    }

    fn of(value: &Js) -> Option<Record> {
        let number = |k: &str| value.get(k).and_then(|v| if let Js::Num(n) = v { n.as_u64() } else { None }).and_then(|n| u32::try_from(n).ok());
        let text = |k: &str| value.get(k).and_then(Js::as_str).map(str::to_string);
        Some(Record { pid: number("pid")?, lf: number("lf")?, machine: text("machine")?, command: text("command")? })
    }
}

/// How often a change to the list is tried again when another listen-fire changed it
/// between this one's read and its write.
const SWAP_ATTEMPTS: usize = 8;

/// Change the store's list by `edit`, by compare-and-set: read it at its
/// version, write the edit over that version, and read again when another listen-fire
/// wrote first. The edit is applied to the list as it was when the write won.
fn change_list(store: &dyn RunHostStore, edit: impl Fn(Vec<Record>) -> Vec<Record>) -> Result<Vec<Record>, String> {
    for _ in 0..SWAP_ATTEMPTS {
        let list = store.module_processes().map_err(|e| e.to_string())?;
        let before: Vec<Record> = list.processes.as_array().into_iter().flatten().filter_map(Record::of).collect();
        let after = edit(before.clone());
        if store.swap_module_processes(list.version, &Js::Arr(after.iter().map(Record::to_js).collect())).map_err(|e| e.to_string())? {
            return Ok(before);
        }
    }
    Err(format!("the list kept changing under this listen-fire ({SWAP_ATTEMPTS} tries)"))
}

/// Stops the module processes a listen-fire on this machine started and left
/// behind (it was killed before it could stop them), then lists the ones
/// this listen-fire starts in `store`.
pub fn track_in(store: Rc<dyn RunHostStore>) {
    let (me, here) = (std::process::id(), machine());
    let leftover = |record: &Record| record.machine == here && record.lf != me && !alive(record.lf);
    match change_list(&*store, |list| list.into_iter().filter(|r| !leftover(r)).collect()) {
        Ok(before) => {
            for record in before.iter().filter(|r| leftover(r)) {
                if alive(record.pid) && command_of(record.pid).is_some_and(|c| c.contains(&record.command)) {
                    eprintln!("listen-fire: stopping a module process an earlier listen-fire left running (pid {}, {})", record.pid, record.command);
                    terminate(record.pid);
                }
            }
        }
        Err(e) => eprintln!("listen-fire: the store did not keep the module process list ({e})"),
    }
    TRACKER.with(|t| *t.borrow_mut() = Some(store));
    list_unlisted();
}

fn record(pid: Option<u32>, launch: &Launch) {
    let Some(pid) = pid else { return };
    lock(&UNLISTED).push(Record { pid, lf: std::process::id(), machine: machine(), command: launch.program.clone() });
    list_unlisted();
}

/// Lists what this listen-fire started and has not listed yet, from the thread that
/// holds the store; elsewhere it waits for that thread's next start or call.
fn list_unlisted() {
    let Some(store) = TRACKER.with(|t| t.borrow().clone()) else { return };
    let started: Vec<Record> = std::mem::take(&mut *lock(&UNLISTED));
    if started.is_empty() {
        return;
    }
    let (me, here) = (std::process::id(), machine());
    let listed = change_list(&*store, |list| {
        let kept = list.into_iter().filter(|r| !(r.machine == here && r.lf == me && !alive(r.pid)));
        kept.chain(started.iter().cloned()).collect()
    });
    if let Err(e) = listed {
        eprintln!("listen-fire: the store did not keep the module process list ({e})");
    }
}

// ── The list in listen-fire's SQLite store ──────────────────────────────────────────

impl crate::store::Store {
    pub fn module_processes(&self) -> Result<crate::backend::ModuleProcesses, crate::store::StoreError> {
        use rusqlite::OptionalExtension;
        let row: Option<(String, i64)> =
            self.db.query_row("select processes, version from module_processes where id = 1", [], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
        Ok(match row {
            None => crate::backend::ModuleProcesses { processes: Js::Arr(Vec::new()), version: 0 },
            Some((text, version)) => crate::backend::ModuleProcesses {
                processes: Js::parse(text.as_bytes()).map_err(|e| crate::store::StoreError::Invalid(format!("the stored module process list is not JSON: {e}")))?,
                version,
            },
        })
    }

    pub fn swap_module_processes(&self, version: i64, processes: &Js) -> Result<bool, crate::store::StoreError> {
        let text = processes.to_json();
        let written = if version == 0 {
            self.db.execute("insert into module_processes (id, processes, version) values (1, ?, 1) on conflict (id) do nothing", rusqlite::params![text])?
        } else {
            self.db.execute("update module_processes set processes = ?, version = version + 1 where id = 1 and version = ?", rusqlite::params![text, version])?
        };
        Ok(written == 1)
    }
}

fn machine() -> String {
    static NAME: LazyLock<String> = LazyLock::new(|| {
        std::process::Command::new("hostname")
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "localhost".into())
    });
    NAME.clone()
}

#[cfg(unix)]
fn alive(pid: u32) -> bool {
    std::process::Command::new("kill").args(["-0", &pid.to_string()]).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}

#[cfg(unix)]
fn command_of(pid: u32) -> Option<String> {
    let out = std::process::Command::new("ps").args(["-o", "command=", "-p", &pid.to_string()]).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[cfg(unix)]
fn terminate(pid: u32) {
    let _ = std::process::Command::new("kill").args(["-TERM", &pid.to_string()]).stderr(Stdio::null()).status();
}

#[cfg(not(unix))]
fn alive(_pid: u32) -> bool {
    false
}

#[cfg(not(unix))]
fn command_of(_pid: u32) -> Option<String> {
    None
}

#[cfg(not(unix))]
fn terminate(_pid: u32) {}

#[cfg(test)]
mod tests {
    /// E21 finding 9: a limit under a second, or not whole, is named as it was set.
    #[test]
    fn a_time_limit_is_named_with_its_fraction() {
        assert_eq!(super::seconds(std::time::Duration::from_millis(300)), "0.3s");
        assert_eq!(super::seconds(std::time::Duration::from_millis(2_500)), "2.5s");
        assert_eq!(super::seconds(std::time::Duration::from_secs(2)), "2s");
    }

    use super::*;


    #[test]
    fn a_mount_is_one_path_segment_under_the_hosts_address() {
        assert!(is_mount_path("attio") && is_mount_path("acme_crm") && is_mount_path("a.b-c"));
        assert!(!is_mount_path("") && !is_mount_path("a/b") && !is_mount_path("-a") && !is_mount_path("@lf"));
        assert_eq!(joined("http://127.0.0.1:9/", Some("attio")), "http://127.0.0.1:9/attio/");
        assert_eq!(joined("http://127.0.0.1:9/", None), "http://127.0.0.1:9/");
        assert_eq!(joined("unix:/tmp/lf-a.sock", Some("attio")), "http+unix://%2Ftmp%2Flf-a.sock/attio/");
        assert_eq!(joined("unix:/tmp/lf-a.sock", None), "unix:/tmp/lf-a.sock");
    }

    #[test]
    fn a_runtime_is_a_program_and_its_lowest_major_version() {
        assert_eq!(compare_runtime("m", "node 22", "node", 22, "v22.20.0"), Ok(()));
        assert_eq!(compare_runtime("m", "node 22", "node", 22, "v24.1.0"), Ok(()));
        let old = compare_runtime("m", "node 22", "node", 22, "v20.11.1").unwrap_err();
        assert!(old.contains("external \"m\" runs on node 22") && old.contains("v20.11.1"), "{old}");
        assert!(check_runtime("m", "node").unwrap_err().contains("<program> <major version>"));
        let missing = check_runtime("m", "lf-no-such-runtime-xyz 3").unwrap_err();
        assert!(missing.contains("`lf-no-such-runtime-xyz` is not installed"), "{missing}");
    }

    #[test]
    fn a_record_round_trips_through_the_store_row() {
        let record = Record { pid: 7, lf: 3, machine: "box".into(), command: "node".into() };
        assert_eq!(Record::of(&record.to_js()), Some(record));
    }

    #[test]
    fn a_change_another_lf_wrote_under_is_made_again_over_what_it_wrote() {
        let dir = std::env::temp_dir().join(format!("lf-processes-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = crate::store::Store::open(&dir.join("state.db")).unwrap();
        let entry = |pid: u32, lf: u32| Record { pid, lf, machine: "box".into(), command: "node".into() };
        let other_lf_wrote = std::cell::Cell::new(false);
        // The first edit is read, then another listen-fire lists its process before this write lands.
        let before = change_list(&store, |list| {
            if !other_lf_wrote.replace(true) {
                let version = store.module_processes().unwrap().version;
                assert!(store.swap_module_processes(version, &Js::Arr(vec![entry(1, 1).to_js()])).unwrap());
            }
            list.into_iter().chain([entry(2, 2)]).collect()
        })
        .unwrap();
        assert_eq!(before, vec![entry(1, 1)], "the write that won was made over the other listen-fire's list");
        let listed = store.module_processes().unwrap();
        assert_eq!(listed.version, 2);
        assert_eq!(listed.processes.as_array().unwrap().iter().filter_map(Record::of).collect::<Vec<_>>(), vec![entry(1, 1), entry(2, 2)]);
    }

    fn sh(script: &str) -> Launch {
        Launch {
            program: "sh".into(),
            args: vec!["-c".into(), script.into()],
            dir: std::env::temp_dir(),
            env: vec![("PATH".into(), std::env::var("PATH").unwrap_or_default())],
            start_timeout: Duration::from_secs(10),
            node: None,
        }
    }

    #[tokio::test]
    async fn a_process_starts_on_first_use_and_again_after_it_crashed() {
        // Prints a port it never serves, then exits when told to (a crash).
        let name = format!("crash-{}", uuid::Uuid::new_v4());
        let process = ModuleProcess::isolated(&name, sh("echo listening 1; echo $$ > /dev/null; sleep 0.2"));
        assert!(lock(&process.host.state).running.is_none(), "nothing starts before it is needed");
        let first = process.lease().await.unwrap();
        assert_eq!(first.address, "http://127.0.0.1:1/");
        drop(first);
        let first_id = lock(&process.host.state).running.as_ref().and_then(|r| r.child_id);
        tokio::time::sleep(Duration::from_millis(600)).await;
        let _second = process.lease().await.unwrap();
        let second_id = lock(&process.host.state).running.as_ref().and_then(|r| r.child_id);
        assert_ne!(first_id, second_id, "the crashed process was started again");
    }

    #[tokio::test]
    async fn a_process_that_ends_on_its_own_is_news() {
        let name = format!("exits-{}", uuid::Uuid::new_v4());
        let process = ModuleProcess::isolated(&name, sh("echo listening 3"));
        drop(process.lease().await.unwrap());
        tokio::time::timeout(Duration::from_secs(5), module_exited()).await.expect("its end was told");
    }

    #[tokio::test]
    async fn a_hold_that_keeps_it_up_suspends_the_idle_stop() {
        let name = format!("kept-{}", uuid::Uuid::new_v4());
        let process = ModuleProcess::isolated(&name, sh("echo listening 4; sleep 30"));
        lock(&process.host.state).idle_timeout = Some(Duration::from_millis(200));
        let kept = process.hold(Keep::Up);
        drop(process.lease().await.unwrap());
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert!(process.is_running(), "kept up, it outlives its idle period");
        drop(kept);
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert!(!process.is_running(), "let go, it is stopped when idle");
    }

    #[tokio::test]
    async fn a_hold_that_does_not_keep_it_up_leaves_the_idle_stop_be() {
        let name = format!("held-{}", uuid::Uuid::new_v4());
        let process = ModuleProcess::isolated(&name, sh("echo listening 5; sleep 30"));
        lock(&process.host.state).idle_timeout = Some(Duration::from_millis(200));
        let _held = process.hold(Keep::Idle);
        drop(process.lease().await.unwrap());
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert!(!process.is_running(), "idle, it was stopped");
    }

    #[tokio::test]
    async fn the_last_hold_let_go_stops_it_at_once_or_as_its_last_call_ends() {
        let name = format!("let-go-{}", uuid::Uuid::new_v4());
        let process = ModuleProcess::isolated(&name, sh("echo listening 6; sleep 30"));
        let (first, second) = (process.hold(Keep::Idle), process.hold(Keep::Up));
        drop(process.lease().await.unwrap());
        drop(first);
        assert!(process.is_running(), "another hold keeps it");
        let call = process.lease().await.unwrap();
        drop(second);
        assert!(process.is_running(), "a call in flight finishes on it");
        drop(call);
        assert!(!process.is_running(), "the call over, it stopped");
        drop(process.lease().await.unwrap());
        assert!(process.is_running(), "used again, it starts again");
    }

    #[test]
    fn a_shared_module_let_go_is_left_out_of_the_hosts_next_start() {
        let mount = |path: &str| Mount { path: path.into(), module: format!("./{path}.ts"), dir: std::env::temp_dir(), env: BTreeMap::new() };
        let (kept, gone) = (format!("kept{}", uuid::Uuid::new_v4().simple()), format!("gone{}", uuid::Uuid::new_v4().simple()));
        let base = sh("echo listening 7; sleep 30");
        let holds = [ModuleProcess::shared(mount(&kept), base.clone()).hold(Keep::Idle), ModuleProcess::shared(mount(&gone), base).hold(Keep::Idle)];
        let [kept_hold, gone_hold] = holds;
        drop(gone_hold);
        let mounts = pool().mounts.keys().cloned().collect::<Vec<_>>();
        assert!(mounts.contains(&kept) && !mounts.contains(&gone), "{mounts:?}");
        drop(kept_hold);
    }

    #[tokio::test]
    async fn an_idle_process_is_stopped_and_a_leased_one_is_not() {
        let name = format!("idle-{}", uuid::Uuid::new_v4());
        let process = ModuleProcess::isolated(&name, sh("echo listening 2; sleep 30"));
        lock(&process.host.state).idle_timeout = Some(Duration::from_millis(200));
        let held = process.lease().await.unwrap();
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(lock(&process.host.state).running.is_some(), "a lease keeps it up");
        drop(held);
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert!(lock(&process.host.state).running.is_none(), "idle, it was stopped");
    }
}
