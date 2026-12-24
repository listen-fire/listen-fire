//! An installed module that fills one of the host's roles (crate::role_contract::RUNS), loaded once
//! and kept for the life of the process. A role is called synchronously from listen-fire's one
//! thread (the `Limiter` trait), and a component must be driven while its caller waits, so the
//! module lives on a thread of its own, with its own single thread runtime: every call is a job on
//! its queue, and every job is answered, whatever happens to the instance.
//!
//! The module runtime (module_component) keeps one instance for every call: a trap, or a call past its
//! deadline, stops the instance and fails the calls in flight on it, and the next call starts a fresh
//! instance.
//!
//! A judge's copy whose judgment the host gave up on (its deadline, or a cancelled run) is retired
//! (`retire`): its door to the models role is closed, its instance is stopped, and the next call starts a
//! fresh instance with a door of its own. An answer or an error of the judge's own keeps the copy.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{mpsc as waiting, Arc};

use module_component::{AskingModels, ComponentError, ComponentModule, Connecting, Contract, Loading, Origin, Reaches};
use tokio::sync::{mpsc, oneshot};

use crate::core::{InstalledRole, Lends};
use crate::installed::shown;
use crate::role_contract::RoleContract;
use crate::slot_client::{Reached, SlotClient};

/// What a module that fills a role is kept from.
pub struct Keeping<'a> {
    /// Its written form (`limiter=@lf/postgres`), which its thread and messages are named by.
    pub written: &'a str,
    pub ready: crate::installed::Ready,
    pub contract: &'static RoleContract,
    pub connecting: Connecting,
    pub cache_dir: Option<PathBuf>,
    /// The install's `base_url_override`: the module is lent its origin besides the hosts it declares.
    pub base_url_override: Option<String>,
    /// What it is lent of the models role: a judge that declares `models` is handed a door the host serves
    /// (crate::llm_calls::serve_module_asks); every other module is refused at load before it could ask.
    pub asking_models: AskingModels,
    /// Set only for the module `modules test` is testing, in the project it made (crate::installed::Installed::kit_withheld_log):
    /// it is lent only the override's origin, and each request withheld is written down for the kit.
    pub withholding: Option<module_component::Withholding>,
}

/// Where one call's answer goes: to a caller waiting on its own thread, or to one awaiting it.
enum Reply {
    Waiting(waiting::Sender<Result<String, ComponentError>>),
    Awaiting(oneshot::Sender<Result<String, ComponentError>>),
}

impl Reply {
    fn send(self, answer: Result<String, ComponentError>) {
        // A caller that stopped waiting has nothing left to tell.
        let _ = match self {
            Reply::Waiting(reply) => reply.send(answer).map_err(drop),
            Reply::Awaiting(reply) => reply.send(answer).map_err(drop),
        };
    }
}

struct Job {
    envelope: String,
    reply: Reply,
}

/// What the keeping thread is asked: a call, to lend the module's next instances `connecting`, or to
/// start the next call on a fresh instance lent `models`.
enum Work {
    Call(Job),
    Lend { connecting: Connecting, done: oneshot::Sender<Result<(), ComponentError>> },
    Restart { models: AskingModels },
    /// How many of the module's log lines are held, untaken.
    #[cfg(test)]
    HeldLogs(oneshot::Sender<usize>),
    #[cfg(test)]
    Instances(oneshot::Sender<module_component::InstanceCount>),
    /// Holds the thread until released, so every call sent meanwhile is taken, in the order sent, before any of them runs.
    #[cfg(test)]
    Hold(waiting::Receiver<()>),
}

/// A module that fills a role, compiled, on the thread that keeps it.
pub struct KeptModule {
    /// The module, as messages name it ("the limiter module limiter=@lf/postgres").
    pub label: String,
    jobs: Option<mpsc::UnboundedSender<Work>>,
    thread: Option<std::thread::JoinHandle<()>>,
    /// What the copy loaded now is lent of the models role.
    lent: std::sync::Mutex<AskingModels>,
}

/// What a retired copy is answered when it asks a model.
pub const RETIRED: &str = "listen-fire stopped waiting for this copy's judgment and replaced the copy, so it makes no model call this copy asks for";

fn stopped() -> ComponentError {
    ComponentError::Crashed("the module's thread stopped before it answered".to_owned())
}

fn failed_inside() -> String {
    "the call failed inside listen-fire; the module is still kept".to_owned()
}

impl KeptModule {
    /// Compiles on the module's own thread and answers once it is compiled and its file offers its role's
    /// contract and imports what its manifest declares (crate::role_contract), or why not. The one compile
    /// serves both.
    pub fn start(keeping: Keeping<'_>) -> Result<Arc<KeptModule>, String> {
        let Keeping { written, ready, contract, connecting, cache_dir, base_url_override, asking_models, withholding } = keeping;
        let crate::installed::Ready { checked, capabilities, reaches, reaches_any_host, .. } = ready;
        let label = format!("the {} module {written}", contract.slot.name());
        // A door of its own, so the host tells this copy's asks from any other module's by the door.
        let asking_models = match asking_models {
            AskingModels::To(door) => AskingModels::To(door.another()),
            AskingModels::Refused(why) => AskingModels::Refused(why),
        };
        let lent = std::sync::Mutex::new(asking_models.clone());
        // Lent web requests to the hosts its package declares, and to the origin (scheme, host and port)
        // the operator's override names: an override that names a local proxy lends that proxy, not every
        // service on its host.
        let origins = base_url_override.as_deref().and_then(Origin::of).into_iter().collect();
        let loading = Loading {
            reaches: Reaches { declared: reaches, origins, address_field: None, any_host: reaches_any_host.is_some() },
            base_url_override,
            call_deadline: contract.deadline(),
            cache_dir,
            contract: Contract::Role { export: contract.slot.export() },
            connecting,
            models: asking_models,
            memory_limit: module_component::MEMORY_LIMIT,
            declared: crate::capabilities::declared_per_call(written, &capabilities),
            module: written.to_owned(),
            sent_limit: module_component::BYTES_PER_CALL,
            request_bounds: module_component::RequestBounds::default(),
            calls_at_once: contract.calls_at_once(),
            calls_waiting: contract.calls_waiting(),
            withholding,
        };
        let bytes = checked.bytes;
        let (jobs, queue) = mpsc::unbounded_channel();
        let (compiled, answered) = waiting::channel();
        let declaring = Declared { written: written.to_owned(), role: contract.slot, declared: capabilities };
        let thread = std::thread::Builder::new()
            .name(format!("listen-fire {written}"))
            .spawn(move || keep(Kept { bytes, loading, declaring, queue, compiled }))
            .map_err(|e| format!("{label}: no thread to keep it on: {e}"))?;
        let why = match answered.recv() {
            Ok(Ok(())) => return Ok(Arc::new(KeptModule { label, jobs: Some(jobs), thread: Some(thread), lent })),
            Ok(Err(Unkept::Refused(refusal))) => refusal.to_string(),
            Ok(Err(Unkept::Failed(error))) => format!("{label}: {}", shown(&error.to_string())),
            Err(_) => format!("{label}: its thread ended before it compiled"),
        };
        let _ = thread.join();
        Err(why)
    }

    /// For a caller that must wait on its own thread. The answer comes back over a channel of the
    /// standard library, so a caller inside a runtime waits without the runtime's blocking receive.
    // Every call of the run goes through `call`, from the slot client's own thread; this one is the
    // queue's other door, kept for a caller with no runtime of its own.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn call_blocking(&self, envelope: String) -> Result<String, ComponentError> {
        let (reply, answer) = waiting::channel();
        self.send(Job { envelope, reply: Reply::Waiting(reply) });
        answer.recv().unwrap_or_else(|_| Err(stopped()))
    }

    pub async fn call(&self, envelope: String) -> Result<String, ComponentError> {
        let (reply, answer) = oneshot::channel();
        self.send(Job { envelope, reply: Reply::Awaiting(reply) });
        answer.await.unwrap_or_else(|_| Err(stopped()))
    }

    fn send(&self, job: Job) {
        let Some(jobs) = &self.jobs else { return job.reply.send(Err(stopped())) };
        if let Err(mpsc::error::SendError(Work::Call(unsent))) = jobs.send(Work::Call(job)) {
            unsent.reply.send(Err(stopped()));
        }
    }

    /// From now on, the module's instances are lent `connecting`: the instance running now is let go
    /// once the calls already sent to it are answered, and the next call starts a fresh one. The
    /// component is not compiled again.
    pub async fn lend(&self, connecting: Connecting) -> Result<(), ComponentError> {
        let jobs = self.jobs.as_ref().ok_or_else(stopped)?;
        let (done, lent) = oneshot::channel();
        jobs.send(Work::Lend { connecting, done }).map_err(|_| stopped())?;
        lent.await.unwrap_or_else(|_| Err(stopped()))
    }

    /// The door the copy loaded now asks the models role through, if it is lent one.
    pub fn door(&self) -> Option<module_component::ModelsDoor> {
        match &*self.lent.lock().unwrap_or_else(std::sync::PoisonError::into_inner) {
            AskingModels::To(door) => Some(door.clone()),
            AskingModels::Refused(_) => None,
        }
    }

    /// Retires the copy loaded now: its door is closed, so an ask it sends from now on is answered
    /// `RETIRED` and never reaches the host, and the next call starts a fresh instance of the same
    /// compiled component with a door of its own. The retired instance is stopped as the keeping thread
    /// takes the retirement: its running code is interrupted, and the calls still on it fail.
    pub fn retire(&self) {
        let mut lent = self.lent.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let fresh = match &*lent {
            AskingModels::To(door) => {
                door.close(RETIRED.to_owned());
                AskingModels::To(door.another())
            }
            AskingModels::Refused(why) => AskingModels::Refused(why.clone()),
        };
        *lent = fresh.clone();
        // Sent while the lock is held, so the restarts reach the thread in the order the doors were made.
        if let Some(jobs) = &self.jobs {
            let _ = jobs.send(Work::Restart { models: fresh });
        }
    }

    #[cfg(test)]
    async fn held_logs(&self) -> usize {
        let (held, count) = oneshot::channel();
        self.jobs.as_ref().unwrap().send(Work::HeldLogs(held)).map_err(drop).unwrap();
        count.await.unwrap()
    }

    #[cfg(test)]
    pub(crate) async fn instances(&self) -> module_component::InstanceCount {
        let (counted, count) = oneshot::channel();
        self.jobs.as_ref().unwrap().send(Work::Instances(counted)).map_err(drop).unwrap();
        count.await.unwrap()
    }

    /// Holds the keeping thread until the answer is sent or dropped.
    #[cfg(test)]
    fn hold(&self) -> waiting::Sender<()> {
        let (release, released) = waiting::channel();
        self.jobs.as_ref().unwrap().send(Work::Hold(released)).map_err(drop).unwrap();
        release
    }

    /// Sends a call and answers where its answer will come, so a test sends several in a known order.
    #[cfg(test)]
    fn sent(&self, envelope: String) -> waiting::Receiver<Result<String, ComponentError>> {
        let (reply, answer) = waiting::channel();
        self.send(Job { envelope, reply: Reply::Waiting(reply) });
        answer
    }
}

impl Drop for KeptModule {
    /// Closes the queue; the thread drops the module, and with it every call still in flight there,
    /// and ends.
    fn drop(&mut self) {
        self.jobs.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// What the keeping thread is given.
struct Kept {
    bytes: Vec<u8>,
    loading: Loading,
    declaring: Declared,
    queue: mpsc::UnboundedReceiver<Work>,
    compiled: waiting::Sender<Result<(), Unkept>>,
}

/// What the module's manifest says it is and imports, compared with the compiled file.
struct Declared {
    written: String,
    role: crate::core::Slot,
    declared: Vec<crate::capabilities::Capability>,
}

/// Why a module is not kept: its file did not compile or load, or it is not what its manifest says.
enum Unkept {
    Failed(ComponentError),
    Refused(crate::installed::Refusal),
}

/// The keeping thread: compile, say so, then serve the queue until it closes. Each job runs as a
/// task of its own, so calls overlap on the module's one instance as they do on a process.
fn keep(kept: Kept) {
    let Kept { bytes, loading, declaring, mut queue, compiled } = kept;
    let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(e) => {
            let _ = compiled.send(Err(Unkept::Failed(ComponentError::Load(format!("starting its runtime: {e}")))));
            return;
        }
    };
    let mut module = match ComponentModule::load_bytes(&bytes, loading) {
        Ok(module) => Rc::new(module),
        Err(error) => {
            let _ = compiled.send(Err(Unkept::Failed(error)));
            return;
        }
    };
    let Declared { written, role, declared } = &declaring;
    if let Err(refusal) = crate::role_contract::compiled_agrees(crate::role_contract::Declaring { written, role: Some(*role), declared }, &module) {
        let _ = compiled.send(Err(Unkept::Refused(refusal)));
        return;
    }
    drop(bytes);
    if compiled.send(Ok(())).is_err() {
        return;
    }
    // Declared after the runtime, so it is dropped first: its tasks (the calls in flight, the
    // instance) go before the runtime that drives them.
    let calls = tokio::task::LocalSet::new();
    let named: Rc<str> = Rc::from(written.as_str());
    calls.block_on(&runtime, async move {
        while let Some(work) = queue.recv().await {
            let Job { envelope, reply } = match work {
                Work::Call(job) => job,
                Work::Lend { connecting, done } => {
                    // The calls in flight hold the module they were sent to; it is dropped with the last of them.
                    let lent = module.lending(connecting).map(|lent| module = Rc::new(lent));
                    let _ = done.send(lent);
                    continue;
                }
                Work::Restart { models } => {
                    // Refused only for an adapter, which no kept module is: the copy is then kept as it is.
                    if let Ok(restarted) = module.restarting(models) {
                        // The host stopped waiting for the retired copy, so nothing of it runs on beside the fresh one.
                        module.stop();
                        module = Rc::new(restarted);
                    }
                    continue;
                }
                #[cfg(test)]
                Work::HeldLogs(held) => {
                    let _ = held.send(module.take_logs().len());
                    continue;
                }
                #[cfg(test)]
                Work::Instances(counted) => {
                    let _ = counted.send(module.instances());
                    continue;
                }
                #[cfg(test)]
                Work::Hold(released) => {
                    let _ = released.recv();
                    continue;
                }
            };
            let module = module.clone();
            let named = named.clone();
            tokio::task::spawn_local(async move {
                let calling = module.clone();
                // A panic in the call's own task is caught by the task set; the thread and the module carry on.
                let call = tokio::task::spawn_local(async move { calling.call_role(envelope.as_bytes()).await });
                let answered = match call.await {
                    Ok(answered) => answered,
                    Err(task) if task.is_panic() => Err(ComponentError::Crashed(failed_inside())),
                    Err(_) => Err(stopped()),
                };
                // Taken after every call, as an adapter's are, so a process that serves for long holds none.
                for line in module.take_logs() {
                    crate::protocol::module_log(&named, &line.level, &line.message);
                }
                crate::module_log::call_taken();
                reply.send(answered.and_then(|answer| String::from_utf8(answer).map_err(|e| ComponentError::Crashed(format!("the answer is not UTF-8: {e}")))));
            });
        }
    });
}

/// Why a module of another role is lent no model calls: only a judge may ask the models role. A module
/// that declares `models` for another role is refused at load, so this is never asked.
pub const MODELS_NOT_LENT: &str = "listen-fire lends the models role only to a module that fills the judge role";

/// Why a judge reached by a command that serves no model calls (`check`, `connect`) is lent none.
pub const NO_MODEL_CALLS_HERE: &str = "this command of listen-fire answers no model calls";

/// What a module is lent while it answers its manifest, before the command knows which of its
/// settings give an address.
pub const LENDS_NO_CONNECTIONS: &str = "this command lends no connections";

/// An installed module that fills a role, checked as `check` checks it, kept for the process and
/// reached over its role's slot methods. Every call it is asked goes to the one kept module, compiled
/// once; what it is lent is decided when its manifest answer is read (crate::slot_client).
pub fn reach(role: &InstalledRole, installing: crate::core::Installing<'_>) -> Result<SlotClient, String> {
    let crate::core::Installing { settings, entry, lends } = installing;
    let written = role.module.written();
    let not_run = || crate::module_name::role_not_supported(&role.module, crate::module_name::Doing::Run).to_string();
    let slot = role.module.role.ok_or_else(not_run)?;
    let contract = crate::role_contract::runs(slot).ok_or_else(not_run)?;
    let ready = role.installed.verify()?;
    role.installed.check_protocol()?;
    let hosts = crate::oauth2::PackageHosts { hosts: ready.reaches.clone(), any_host: ready.reaches_any_host.is_some(), address_field: ready.address_field.clone() };
    let kept = KeptModule::start(Keeping {
        written: &written,
        ready,
        contract,
        connecting: Connecting::Refused(LENDS_NO_CONNECTIONS.to_owned()),
        cache_dir: crate::externals::cache_dir().map(|dir| dir.join("components")),
        base_url_override: settings.get(crate::externals::BASE_URL_OVERRIDE_FIELD).cloned(),
        asking_models: models_lent(slot),
        withholding: role.installed.kit_withheld_log().map(|log| module_component::Withholding { connections: kit_lent_connections(&log), log }),
    })?;
    SlotClient::kept(crate::slot_client::KeptReaching { module: &role.module, slot, kept, fields: settings, entry, lends, hosts: Some(hosts) })
}

/// The addresses `listen-fire modules test` lends a connection to in its own project, beside the origin of the address it
/// gives the module (`base_url_override`): those the kit wrote to `KIT_LENT_CONNECTIONS` beside its file of withheld requests
/// (`log`), one `host:port` a line, which for a limiter is its database relay; none when there is no such file. Every other
/// connection a module opens there is refused and written to the kit's file. Read only where `log` is the kit's.
pub fn kit_lent_connections(log: &std::path::Path) -> Vec<module_component::Address> {
    let file = log.with_file_name(crate::externals::KIT_LENT_CONNECTIONS_FILE);
    let Ok(text) = std::fs::read_to_string(file) else { return Vec::new() };
    text.lines()
        .filter_map(|line| {
            let (host, port) = line.trim().rsplit_once(':')?;
            Some(module_component::Address { host: host.to_string(), port: port.parse().ok()? })
        })
        .collect()
}

/// What a module that fills `slot` is lent of the models role: a judge, the door this thread serves
/// (crate::llm_calls::open_module_asks), whose asks this thread answers while it awaits the judge.
fn models_lent(slot: crate::core::Slot) -> AskingModels {
    if slot != crate::core::Slot::Judge {
        return AskingModels::Refused(MODELS_NOT_LENT.to_owned());
    }
    match crate::llm_calls::module_asks() {
        Some(door) => AskingModels::To(door),
        None => AskingModels::Refused(NO_MODEL_CALLS_HERE.to_owned()),
    }
}

/// One kept module reached from this thread: its slot (`kind`: the slot's name), and the module as
/// its client reaches it, so a session can read its manifest.
pub struct KeptSlot {
    pub kind: String,
    pub reached: Reached,
}

/// The kept modules reached from this thread that are still kept, as `slot_client::slot_processes`.
pub fn kept_on_this_thread() -> Vec<KeptSlot> {
    crate::slot_client::kept_on_this_thread()
}

#[cfg(test)]
mod postgres;

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    use crate::core::Slot;
    use crate::role_contract::runs;

    fn probe() -> Vec<u8> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../module-component/tests/fixture/role-probe/role-probe.wasm");
        std::fs::read(&path).unwrap_or_else(|e| panic!("{} is not built (node crates/module-component/tests/fixture/role-probe/build.mjs): {e}", path.display()))
    }

    fn ready(bytes: Vec<u8>) -> crate::installed::Ready {
        crate::installed::Ready {
            wasm: PathBuf::from("role-probe.wasm"),
            reaches: Vec::new(),
            reaches_any_host: None,
            address_field: None,
            capabilities: vec![crate::capabilities::Capability::Connect],
            checked: crate::installed::Checked { bytes, checksum: String::new() },
        }
    }

    fn kept_with(contract: &'static RoleContract) -> Arc<KeptModule> {
        KeptModule::start(Keeping {
            written: "limiter=@acme/probe",
            ready: ready(probe()),
            contract,
            connecting: Connecting::Refused(LENDS_NO_CONNECTIONS.to_owned()),
            cache_dir: None,
            base_url_override: None,
            asking_models: AskingModels::Refused(MODELS_NOT_LENT.to_owned()),
            withholding: None,
        })
        .unwrap()
    }

    fn kept() -> Arc<KeptModule> {
        kept_with(runs(Slot::Limiter).unwrap())
    }

    fn client_named(written: &str, kept: Arc<KeptModule>, fields: &BTreeMap<String, String>, lends: Lends) -> SlotClient {
        let module = crate::module_name::ModuleName::parse(written).unwrap();
        SlotClient::kept(crate::slot_client::KeptReaching { module: &module, slot: Slot::Limiter, kept, fields, entry: crate::core::InstallEntry::Missing, lends, hosts: None }).unwrap()
    }

    fn client_of(kept: Arc<KeptModule>, fields: &BTreeMap<String, String>, lends: Lends) -> SlotClient {
        client_named("limiter=@acme/probe", kept, fields, lends)
    }

    fn fields(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn lends() -> Lends {
        Lends::AfterManifest { project_root: PathBuf::from("/") }
    }

    /// A loopback listener that echoes what it is sent, and how many connections it accepted.
    fn echoing() -> (u16, Arc<std::sync::atomic::AtomicUsize>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let accepted = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = accepted.clone();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                std::thread::spawn(move || {
                    let mut chunk = [0u8; 4096];
                    while let Ok(n) = stream.read(&mut chunk) {
                        if n == 0 || stream.write_all(&chunk[..n]).is_err() {
                            return;
                        }
                    }
                });
            }
        });
        (port, accepted)
    }

    fn connect_to(port: u16) -> crate::json::Obj {
        crate::obj! { "host" => crate::json::Js::str("127.0.0.1"), "port" => crate::json::Js::Num(port.into()), "send" => crate::json::Js::str("ping") }
    }

    /// The limiter's contract with a deadline short enough for a test to wait it out.
    static SHORT: RoleContract = RoleContract { slot: Slot::Limiter, call_deadline: Duration::from_secs(1), calls_in_flight: None, calls_waiting: None };

    /// `SHORT` with one place, so a second call waits its turn rather than going in flight beside the first.
    static SHORT_ONE_PLACE: RoleContract = RoleContract { slot: Slot::Limiter, call_deadline: Duration::from_secs(1), calls_in_flight: Some(1), calls_waiting: None };

    fn asking(method: &str, params: &str) -> String {
        format!(r#"{{"protocolVersion":"2","method":"{method}","params":{params},"settings":{{}}}}"#)
    }

    #[test]
    fn calls_from_the_callers_own_thread_are_answered_by_one_instance_in_turn() {
        let kept = kept();
        assert_eq!(kept.call_blocking(asking("limiter.acquire", "{}")).unwrap(), r#"{"ok":true,"result":{"granted":true,"permit":"p-1"}}"#);
        assert_eq!(kept.call_blocking(asking("limiter.acquire", "{}")).unwrap(), r#"{"ok":true,"result":{"granted":true,"permit":"p-2"}}"#);
    }

    #[test]
    fn a_call_waited_on_from_inside_a_single_thread_runtime_is_answered() {
        let kept = kept();
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let answer = runtime.block_on(async { kept.call_blocking(asking("probe.state", "{}")) });
        assert_eq!(answer.unwrap(), r#"{"ok":true,"result":{"grants":0,"opened":false}}"#);
        let awaited = runtime.block_on(kept.call(asking("limiter.acquire", "{}")));
        assert_eq!(awaited.unwrap(), r#"{"ok":true,"result":{"granted":true,"permit":"p-1"}}"#);
    }

    #[test]
    fn a_trap_fails_its_call_and_the_next_call_is_answered_by_a_fresh_instance() {
        let kept = kept();
        kept.call_blocking(asking("limiter.open", "{}")).unwrap();
        kept.call_blocking(asking("limiter.acquire", "{}")).unwrap();
        let trapped = kept.call_blocking(asking("probe.trap", "{}")).unwrap_err();
        assert!(matches!(trapped, ComponentError::Crashed(_)), "{trapped:?}");
        assert_eq!(kept.call_blocking(asking("probe.state", "{}")).unwrap(), r#"{"ok":true,"result":{"grants":0,"opened":false}}"#);
    }

    #[test]
    fn a_spin_stops_at_the_deadline_and_a_call_queued_behind_it_waits_for_that_then_fails_with_it() {
        let kept = kept_with(&SHORT_ONE_PLACE);
        kept.call_blocking(asking("limiter.acquire", "{}")).unwrap();
        // Both calls reach the instance before the guest starts. A call sent once the guest spins is taken by the
        // keeping thread only when the thread gets a turn, which may come after the deadline: that call is then the
        // next call, and a fresh instance answers it.
        let release = kept.hold();
        let spinning = kept.sent(asking("probe.spin", "{}"));
        let queued = kept.sent(asking("probe.state", "{}"));
        let started = Instant::now();
        release.send(()).unwrap();
        let spun = spinning.recv().unwrap();
        let spun_after = started.elapsed();
        let second = queued.recv().unwrap();
        let second_after = started.elapsed();
        eprintln!("spin: {spun:?} after {spun_after:?}; second call: {second:?} after {second_after:?}");
        assert_eq!(spun.unwrap_err(), ComponentError::TimedOut(Duration::from_secs(1)));
        assert!(spun_after < Duration::from_secs(3), "stopped after {spun_after:?}");
        assert_eq!(second, Err(ComponentError::NotSent("the module did not answer within 1s".into())), "the call queued behind the spin was not answered by it, and is told it was never sent and why the instance ended");
        assert!(second_after >= Duration::from_millis(500), "the second call was held until the instance was stopped: {second_after:?}");
        assert!(second_after < Duration::from_secs(3), "and then failed with it: {second_after:?}");
        assert_eq!(kept.call_blocking(asking("probe.state", "{}")).unwrap(), r#"{"ok":true,"result":{"grants":0,"opened":false}}"#, "a call after that gets a fresh instance");
    }

    /// LIMITER-ATTACK.md finding 5: a module that went past its deadline is left alone for a while,
    /// so ten calls queued behind it cost that deadline once, not once each.
    #[test]
    fn ten_calls_queued_behind_a_call_past_its_deadline_cost_the_deadline_once() {
        let client = Arc::new(client_of(kept_with(&SHORT), &BTreeMap::new(), Lends::Nothing).answering_within(Duration::from_secs(5)));
        let started = Instant::now();
        let callers: Vec<_> = (0..10)
            .map(|_| {
                let client = client.clone();
                std::thread::spawn(move || client.call_text("probe.spin", crate::json::Obj::new()))
            })
            .collect();
        let answers: Vec<_> = callers.into_iter().map(|caller| caller.join().unwrap()).collect();
        let took = started.elapsed();
        eprintln!("ten spins took {took:?}: {answers:?}");
        assert!(answers.iter().all(Result::is_err), "{answers:?}");
        assert!(answers.iter().any(|answer| answer.as_ref().is_err_and(|e| e.contains("so it was not asked"))), "{answers:?}");
        assert!(took < Duration::from_secs(4), "the module's one second deadline once, not ten times: {took:?}");
    }

    /// The limiter's own numbers: the kept module's deadline and the client the host keeps it with.
    /// The module serves one call at a time (limiter=@lf/postgres answers a second "one call at a
    /// time" and loses it), so the host must hear the module end a call before it sends the next.
    #[test]
    fn a_kept_limiter_ends_a_call_at_its_deadline_before_the_host_sends_the_next() {
        let client = Arc::new(crate::limiter_module::ModuleLimiter::kept_client(client_of(kept(), &BTreeMap::new(), Lends::Nothing)));
        client.call_text("probe.state", crate::json::Obj::new()).unwrap();
        let spinning = {
            let client = client.clone();
            std::thread::spawn(move || client.call_text("probe.spin", crate::json::Obj::new()))
        };
        std::thread::sleep(Duration::from_millis(200));
        let released = client.call_text("limiter.release", crate::obj! { "permit" => crate::json::Js::str("p-1") });
        let spun = spinning.join().unwrap();
        eprintln!("spin: {spun:?}; release: {released:?}");
        let deadline = crate::role_contract::LIMITER.call_deadline.as_secs();
        assert_eq!(spun, Err(format!("the limiter module limiter=@acme/probe: probe.spin: the module did not answer within {deadline}s")), "the module's own deadline ends the call, not the host's wait");
        // The module's answer starts the quiet time, so the release is not sent at all: it never meets the spin.
        assert!(released.as_ref().is_err_and(|why| why.contains("so it was not asked")), "the call after it is not sent while the first still runs: {released:?}");
    }

    #[test]
    fn many_calls_at_once_are_each_answered_with_their_own_answer() {
        let kept = kept();
        let callers: Vec<_> = (0..16)
            .map(|_| {
                let kept = kept.clone();
                std::thread::spawn(move || kept.call_blocking(asking("limiter.acquire", "{}")).unwrap())
            })
            .collect();
        let mut permits: Vec<String> = callers.into_iter().map(|caller| caller.join().unwrap()).collect();
        permits.sort();
        permits.dedup();
        assert_eq!(permits.len(), 16, "each call was answered once, with a permit of its own: {permits:?}");
    }

    #[test]
    fn dropping_the_module_returns_at_once_with_a_call_still_in_flight() {
        let kept = kept();
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        // In this release `hang` is refused (no connection is lent); the call is let go unanswered either way.
        let hang = asking("probe.hang", r#"{"host":"127.0.0.1","port":9}"#);
        let _ = runtime.block_on(async { tokio::time::timeout(Duration::from_millis(50), kept.call(hang)).await });
        let dropped = Instant::now();
        drop(kept);
        assert!(dropped.elapsed() < Duration::from_secs(2), "dropped after {:?}", dropped.elapsed());
    }

    #[test]
    fn dropping_the_module_returns_at_once_while_a_guest_spins() {
        let kept = kept();
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let _ = runtime.block_on(async { tokio::time::timeout(Duration::from_millis(200), kept.call(asking("probe.spin", "{}"))).await });
        let dropped = Instant::now();
        drop(kept);
        assert!(dropped.elapsed() < Duration::from_secs(2), "dropped after {:?}", dropped.elapsed());
    }

    #[test]
    fn a_caller_is_told_of_a_trap_a_spin_and_the_modules_own_text_in_one_line_each() {
        let client = client_of(kept_with(&SHORT), &BTreeMap::new(), Lends::Nothing);
        let trapped = client.call_text("probe.trap", crate::json::Obj::new()).unwrap_err();
        let spun = client.call_text("probe.spin", crate::json::Obj::new()).unwrap_err();
        let own = client.call_text("probe.\u{1b}[2K\u{202e}forged", crate::json::Obj::new()).unwrap_err();
        eprintln!("trapped: {trapped}\nspun: {spun}\nown: {own}");
        assert_eq!(trapped, "the limiter module limiter=@acme/probe: probe.trap: wasm trap: wasm `unreachable` instruction executed");
        assert_eq!(spun, "the limiter module limiter=@acme/probe: probe.spin: the module did not answer within 1s");
        assert!(own.ends_with(": the probe has no method probe.\\u{1b}[2K\\u{202e}forged"), "{own:?}");
        assert_eq!(client.call_text("limiter.acquire", crate::json::Obj::new()).unwrap().to_json(), r#"{"granted":true,"permit":"p-1"}"#, "a fresh instance after the trap and the spin");
    }

    #[test]
    fn an_answer_past_the_limit_is_refused_by_name_and_one_of_exactly_the_limit_is_read() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let settings = fields(&[("a", "1")]);
        // The probe answers `{"ok":true,"result":["a"]}`, 26 bytes.
        let at_the_limit = client_of(kept(), &settings, Lends::Nothing).answering_at_most(26);
        let read = runtime.block_on(at_the_limit.call_async_coded("probe.settings", crate::json::Obj::new())).unwrap();
        assert_eq!(read.to_json(), r#"["a"]"#);
        let past = client_of(kept(), &settings, Lends::Nothing).answering_at_most(25);
        let refused = runtime.block_on(past.call_async_coded("probe.settings", crate::json::Obj::new())).unwrap_err();
        assert_eq!(refused.code, crate::role_contract::ROLE_ANSWER_TOO_LARGE);
        assert_eq!(refused.message, "the limiter module limiter=@acme/probe answered 26 bytes; a role module's answer is at most 25 (the file cap LF_ROLE_FILE_MAX_BYTES as base64, and 64 KiB)");
    }

    #[test]
    fn the_answer_limit_is_the_file_cap_as_base64_and_64_kib() {
        // 16 MiB is 22369624 bytes as base64 (5592406 groups of three), and the margin is 65536.
        assert_eq!(crate::role_contract::answer_max_bytes(), 22_435_160);
    }

    #[test]
    fn once_its_manifest_is_read_a_module_is_lent_only_the_address_its_settings_give() {
        let (port, accepted) = echoing();
        let client = client_of(kept(), &fields(&[("target", &format!("tcp://127.0.0.1:{port}"))]), lends());
        assert_eq!(client.call_text("probe.connect", connect_to(port)).unwrap().to_json(), r#"{"read":"ping"}"#);
        // Another port than the listener's, whatever port it was given.
        let other = port ^ 1;
        let refused = client.call_text("probe.connect", connect_to(other)).unwrap_err();
        assert!(refused.ends_with(&format!("127.0.0.1:{other} is not an address in this module's settings")), "{refused}");
        assert_eq!(accepted.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[test]
    fn two_calls_at_once_each_waiting_on_its_own_connection_are_each_answered() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                std::thread::spawn(move || {
                    let mut chunk = [0u8; 64];
                    let n = stream.read(&mut chunk).unwrap_or(0);
                    std::thread::sleep(Duration::from_millis(300));
                    let _ = stream.write_all(&chunk[..n]);
                });
            }
        });
        let client = client_of(kept(), &fields(&[("target", &format!("tcp://127.0.0.1:{port}"))]), lends());
        client.declared_settings().unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let asked = |send: &str| crate::obj! { "host" => crate::json::Js::str("127.0.0.1"), "port" => crate::json::Js::Num(port.into()), "send" => crate::json::Js::str(send) };
        let (first, second) = runtime.block_on(async { tokio::join!(client.call_async("probe.connect", asked("one")), client.call_async("probe.connect", asked("two"))) });
        assert_eq!(first.unwrap().to_json(), r#"{"read":"one"}"#);
        assert_eq!(second.unwrap().to_json(), r#"{"read":"two"}"#);
    }

    /// A role's contract carries both bounds to the copy kept for it: one place and one waiting call, so of three calls
    /// that each wait on a peer, the third is refused at once and the module is asked for two.
    static ONE_PLACE_ONE_WAITING: RoleContract =
        RoleContract { slot: Slot::Limiter, call_deadline: Duration::from_secs(10), calls_in_flight: Some(1), calls_waiting: Some(1) };

    #[test]
    fn the_bounds_of_the_roles_contract_are_what_the_kept_copy_enforces() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let accepted = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = accepted.clone();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                std::thread::spawn(move || {
                    let mut chunk = [0u8; 64];
                    let n = stream.read(&mut chunk).unwrap_or(0);
                    std::thread::sleep(Duration::from_millis(300));
                    let _ = stream.write_all(&chunk[..n]);
                });
            }
        });
        let client = client_of(kept_with(&ONE_PLACE_ONE_WAITING), &fields(&[("target", &format!("tcp://127.0.0.1:{port}"))]), lends());
        client.declared_settings().unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let asked = |send: &str| crate::obj! { "host" => crate::json::Js::str("127.0.0.1"), "port" => crate::json::Js::Num(port.into()), "send" => crate::json::Js::str(send) };
        let (first, second, third) = runtime.block_on(async {
            tokio::join!(client.call_async("probe.connect", asked("one")), client.call_async("probe.connect", asked("two")), client.call_async("probe.connect", asked("three")))
        });
        assert_eq!(first.unwrap().to_json(), r#"{"read":"one"}"#);
        assert_eq!(second.unwrap().to_json(), r#"{"read":"two"}"#);
        let refused = third.unwrap_err();
        assert!(refused.contains("the module is busy: 1 calls are running and 1 are waiting, the most that may wait; this call was not sent to it"), "{refused}");
        assert_eq!(accepted.load(std::sync::atomic::Ordering::SeqCst), 2, "the module was asked for the first two calls only");
    }

    #[test]
    fn a_caller_is_told_in_one_text_that_its_call_waited_its_turn_and_the_time_ran_out() {
        let failure = crate::slot_client::component_failure("the ocr module ocr=@acme/scans", ComponentError::WaitedOut(Duration::from_secs(3)));
        assert_eq!(failure.code, crate::slot_client::NOT_SENT_CODE);
        assert_eq!(failure.message, "the call waited its turn at the module and the time ran out (3s): it was not sent to the module");
    }

    #[test]
    fn a_module_is_sent_the_settings_adapters_are_sent_not_the_state_id_listen_fire_keeps() {
        let client = client_of(kept(), &fields(&[("target", "tcp://127.0.0.1:9"), ("lf_state_id", "state-1")]), lends());
        assert_eq!(client.call_text("probe.settings", crate::json::Obj::new()).unwrap().to_json(), r#"["target"]"#);
    }

    #[test]
    fn a_module_reached_to_read_what_it_declares_is_lent_no_connection() {
        let (port, accepted) = echoing();
        let client = client_of(kept(), &fields(&[("target", &format!("tcp://127.0.0.1:{port}"))]), Lends::Nothing);
        let declared = client.declared_settings().unwrap();
        assert_eq!(declared.iter().map(|s| (s.name.as_ref(), s.address.as_ref().map(|a| a.default_port))).collect::<Vec<_>>(), [("target", Some(9)), ("probe_token", None)]);
        let refused = client.call_text("probe.connect", connect_to(port)).unwrap_err();
        assert!(refused.ends_with(LENDS_NO_CONNECTIONS), "{refused}");
        assert_eq!(accepted.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    #[test]
    fn the_module_read_for_its_settings_is_reached_again_lent_what_the_new_settings_give() {
        let (port, _) = echoing();
        let reading = client_of(kept(), &fields(&[("target", "tcp://127.0.0.1:1")]), Lends::Nothing);
        reading.declared_settings().unwrap();
        let lent = reading.kept_again(&fields(&[("target", &format!("tcp://127.0.0.1:{port}"))]), crate::core::InstallEntry::Missing, lends()).unwrap();
        drop(reading);
        assert_eq!(lent.call_text("probe.connect", connect_to(port)).unwrap().to_json(), r#"{"read":"ping"}"#);
    }

    #[test]
    fn a_setting_that_gives_no_address_fails_the_first_call_by_its_name_without_its_value() {
        let client = client_of(kept(), &fields(&[("target", "nonsense")]), lends());
        let refused = client.call_text("limiter.acquire", crate::json::Obj::new()).unwrap_err();
        assert_eq!(
            refused,
            "limiter=@acme/probe: the setting \"target\" gives the address it connects to, but its value is not a URL with a host (scheme://host[:port]/…). The value is not shown. (ADDRESS_SETTING_INVALID)"
        );
    }

    #[test]
    fn a_manifest_that_names_another_role_or_another_module_is_refused_before_any_call() {
        let other_role = client_of(kept(), &fields(&[("slot", "models")]), lends()).call_text("limiter.acquire", crate::json::Obj::new()).unwrap_err();
        assert_eq!(other_role, "limiter=@acme/probe's manifest names the slot models, not limiter");
        let other_name = client_named("limiter=@acme/other", kept(), &BTreeMap::new(), lends()).call_text("limiter.acquire", crate::json::Obj::new()).unwrap_err();
        assert_eq!(other_name, "limiter=@acme/other's manifest names the module @acme/probe, not @acme/other");
        let read = client_named("limiter=@acme/other", kept(), &BTreeMap::new(), Lends::Nothing).declared_settings().unwrap_err();
        assert_eq!(read, "limiter=@acme/other's manifest names the module @acme/probe, not @acme/other", "the read for its settings meets the same check");
    }

    #[test]
    fn a_kept_module_is_no_process_to_hand_on() {
        let client = client_of(kept(), &BTreeMap::new(), Lends::Nothing);
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        assert_eq!(runtime.block_on(client.hold()).err().unwrap(), "the limiter module limiter=@acme/probe is not a process");
    }

    #[test]
    fn a_file_is_compared_with_what_its_manifest_declares_as_it_is_compiled_to_be_kept() {
        let refused = KeptModule::start(Keeping {
            written: "limiter=@acme/probe",
            ready: crate::installed::Ready { capabilities: Vec::new(), ..ready(probe()) },
            contract: runs(Slot::Limiter).unwrap(),
            connecting: Connecting::Refused(LENDS_NO_CONNECTIONS.to_owned()),
            cache_dir: None,
            base_url_override: None,
            asking_models: AskingModels::Refused(MODELS_NOT_LENT.to_owned()),
            withholding: None,
        })
        .err()
        .expect("a file that imports what its manifest does not declare is refused");
        assert!(refused.starts_with("module \"limiter=@acme/probe\" declares capabilities [] in its package, but its component imports [connect]"), "{refused}");
        assert!(refused.ends_with("(MODULE_CAPABILITIES_MISMATCH)"), "{refused}");
    }

    /// models=@lf/anthropic (role-modules/models-anthropic), as its folder and built file say.
    fn models_anthropic(reaches: &[&str]) -> crate::installed::Ready {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../role-modules/models-anthropic/dist/models-anthropic.wasm");
        let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{} is not built (`corepack pnpm build:component` in role-modules/models-anthropic): {e}", path.display()));
        crate::installed::Ready { wasm: path, reaches: reaches.iter().map(|host| host.to_string()).collect(), reaches_any_host: None, address_field: None, capabilities: Vec::new(), checked: crate::installed::Checked { bytes, checksum: String::new() } }
    }

    /// A fake Messages API on loopback that answers every request after `delay` with one streamed
    /// reply, and counts the requests it was sent.
    fn slow_messages_api(delay: Duration) -> (String, Arc<std::sync::atomic::AtomicUsize>) {
        messages_api(move |_| delay)
    }

    /// `slow_messages_api`, the n-th request (from 0) answered after `delay(n)`.
    fn messages_api(delay: impl Fn(usize) -> Duration + Send + Sync + 'static) -> (String, Arc<std::sync::atomic::AtomicUsize>) {
        let (url, asked, _) = gauged_messages_api(delay);
        (url, asked)
    }

    /// `messages_api`, and the most requests it held unanswered at any one moment.
    fn gauged_messages_api(delay: impl Fn(usize) -> Duration + Send + Sync + 'static) -> (String, Arc<std::sync::atomic::AtomicUsize>, Arc<std::sync::atomic::AtomicUsize>) {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let delay = Arc::new(delay);
        let holding = Arc::new(AtomicUsize::new(0));
        let most = Arc::new(AtomicUsize::new(0));
        let gauge = (holding.clone(), most.clone());
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = asked.clone();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let counted = counted.clone();
                let delay = delay.clone();
                let (holding, most) = (gauge.0.clone(), gauge.1.clone());
                std::thread::spawn(move || {
                    let mut received = Vec::new();
                    let mut chunk = [0u8; 8192];
                    loop {
                        let n = stream.read(&mut chunk).unwrap_or(0);
                        received.extend_from_slice(&chunk[..n]);
                        let text = String::from_utf8_lossy(&received).to_string();
                        if let Some((head, rest)) = text.split_once("\r\n\r\n") {
                            let length = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap())).unwrap_or(0);
                            if rest.len() >= length {
                                break;
                            }
                        }
                        if n == 0 {
                            return;
                        }
                    }
                    let nth = counted.fetch_add(1, SeqCst);
                    most.fetch_max(holding.fetch_add(1, SeqCst) + 1, SeqCst);
                    std::thread::sleep(delay(nth));
                    holding.fetch_sub(1, SeqCst);
                    let events = [
                        r#"event: message_start
data: {"type":"message_start","message":{"id":"m","type":"message","role":"assistant","model":"fake","content":[],"stop_reason":null,"stop_sequence":null,"usage":{"input_tokens":3,"output_tokens":0}}}"#,
                        r#"event: content_block_start
data: {"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#,
                        r#"event: content_block_delta
data: {"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"answered"}}"#,
                        r#"event: content_block_stop
data: {"type":"content_block_stop","index":0}"#,
                        r#"event: message_delta
data: {"type":"message_delta","delta":{"stop_reason":"end_turn","stop_sequence":null},"usage":{"output_tokens":2}}"#,
                        r#"event: message_stop
data: {"type":"message_stop"}"#,
                    ];
                    let body = events.join("\n\n") + "\n\n";
                    let _ = write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
                });
            }
        });
        (url, asked, most)
    }

    fn models_client(ready: crate::installed::Ready, base_url_override: Option<String>) -> SlotClient {
        let kept = KeptModule::start(Keeping {
            written: "models=@lf/anthropic",
            ready,
            contract: &crate::role_contract::MODELS,
            connecting: Connecting::Refused(LENDS_NO_CONNECTIONS.to_owned()),
            cache_dir: None,
            base_url_override,
            asking_models: AskingModels::Refused(MODELS_NOT_LENT.to_owned()),
            withholding: None,
        })
        .unwrap();
        let module = crate::module_name::ModuleName::parse("models=@lf/anthropic").unwrap();
        SlotClient::kept(crate::slot_client::KeptReaching { module: &module, slot: Slot::Models, kept, fields: &fields(&[("api_key", MODELS_KEY)]), entry: crate::core::InstallEntry::Missing, lends: Lends::Nothing, hosts: None }).unwrap()
    }

    fn model_call() -> crate::json::Obj {
        crate::obj! { "label" => crate::json::Js::str("extract"), "system" => crate::json::Js::str("sys"), "userMessage" => crate::json::Js::str("hi"), "model" => crate::json::Js::str("sonnet"), "maxTokens" => crate::json::Js::Num(100.into()), "maxContinuations" => crate::json::Js::Num(0.into()) }
    }

    /// The plan's design (E6, and the coordinator's ruling that model calls run side by side): the
    /// one loaded copy takes calls as they come, each its own task, so runs in flight overlap.
    #[test]
    fn a_models_module_reaches_its_base_url_override_and_two_calls_overlap_on_its_one_loaded_copy() {
        let delay = Duration::from_millis(800);
        let (url, asked) = slow_messages_api(delay);
        let client = models_client(models_anthropic(&["api.anthropic.com"]), Some(url));
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let started = Instant::now();
        let (first, second) = runtime.block_on(async { tokio::join!(client.call_async("models.call", model_call()), client.call_async("models.call", model_call())) });
        let took = started.elapsed();
        eprintln!("two calls took {took:?}: {first:?} {second:?}");
        for answer in [first, second] {
            assert_eq!(answer.unwrap().get("text").and_then(crate::json::Js::as_str), Some("answered"));
        }
        assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 2);
        assert!(took < delay * 2, "the two calls ran side by side, not one after the other: {took:?}");
    }

    /// The E6 review's point A: the host's own wait ends a models call that does not answer, with the
    /// words every other wait of the host uses; the request still runs in the loaded copy, and a later
    /// call is answered by that same copy.
    #[test]
    fn the_hosts_wait_ends_a_models_call_that_does_not_answer_and_the_copy_still_answers_the_next() {
        let (url, asked) = messages_api(|nth| if nth == 0 { Duration::from_secs(3) } else { Duration::ZERO });
        let client = models_client(models_anthropic(&["api.anthropic.com"]), Some(url)).answering_within(Duration::from_millis(400));
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let started = Instant::now();
        let ended = runtime.block_on(client.call_async("models.call", model_call()));
        let took = started.elapsed();
        eprintln!("the first call ended after {took:?}: {ended:?}");
        assert_eq!(ended.unwrap_err(), "the models module models=@lf/anthropic: models.call: did not answer within 400ms");
        assert!(took < Duration::from_secs(2), "the host's wait ended it, not the fake's answer: {took:?}");
        let next = runtime.block_on(client.call_async("models.call", model_call()));
        assert_eq!(next.unwrap().get("text").and_then(crate::json::Js::as_str), Some("answered"));
        assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 2, "the first request had reached the fake, and the second went through the same copy");
    }

    /// Lent only the hosts it declares and its override's: with neither covering where it sends, the
    /// call fails before any request leaves, naming the host.
    #[test]
    fn a_models_module_asked_to_reach_a_host_it_was_not_lent_fails_naming_the_host() {
        let client = models_client(models_anthropic(&[]), None);
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let refused = runtime.block_on(client.call_async("models.call", model_call())).unwrap_err();
        assert!(refused.contains("api.anthropic.com"), "{refused}");
        assert!(!refused.contains(MODELS_KEY), "{refused}");
    }

    /// A judge's contract for a test: this release runs no installed judge yet.
    static ASKING_JUDGE: RoleContract = RoleContract { slot: Slot::Judge, call_deadline: Duration::from_secs(30), calls_in_flight: None, calls_waiting: None };

    /// The kit's fixture judge that asks the models role (packages/module-kit/__test__/fixtures/models-echo,
    /// `node build.mjs asking`), kept and lent `asking`.
    fn asking_judge(asking_models: AskingModels) -> SlotClient {
        asking_judge_set(asking_models, &[])
    }

    /// The fixture judge under `settings` (its `mode` says how it judges).
    fn asking_judge_set(asking_models: AskingModels, settings: &[(&str, &str)]) -> SlotClient {
        asking_judge_under(&ASKING_JUDGE, asking_models, settings)
    }

    /// The fixture judge kept under `contract` (its call deadline), its settings `settings`.
    fn asking_judge_under(contract: &'static RoleContract, asking_models: AskingModels, settings: &[(&str, &str)]) -> SlotClient {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packages/module-kit/__test__/fixtures/models-echo/asker.wasm");
        let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{} is not built (node packages/module-kit/__test__/fixtures/models-echo/build.mjs asking): {e}", path.display()));
        let ready = crate::installed::Ready { wasm: path, reaches: Vec::new(), reaches_any_host: None, address_field: None, capabilities: vec![crate::capabilities::Capability::Models], checked: crate::installed::Checked { bytes, checksum: String::new() } };
        let kept = KeptModule::start(Keeping {
            written: "judge=@acme/asker",
            ready,
            contract,
            connecting: Connecting::Refused(LENDS_NO_CONNECTIONS.to_owned()),
            cache_dir: None,
            base_url_override: None,
            asking_models,
            withholding: None,
        })
        .unwrap();
        let module = crate::module_name::ModuleName::parse("judge=@acme/asker").unwrap();
        SlotClient::kept(crate::slot_client::KeptReaching { module: &module, slot: Slot::Judge, kept, fields: &fields(settings), entry: crate::core::InstallEntry::Missing, lends: Lends::Nothing, hosts: None }).unwrap()
    }

    /// `probe.ask` with `params`, in a judgment of its own made for no run, as `--contract-judge-slot` makes one.
    async fn asked_in_a_judgment(served: &crate::llm_calls::ServedDoor, judge: &SlotClient, params: crate::json::Obj) -> (String, crate::llm_calls::Asked) {
        let (answered, asked) = crate::llm_calls::judgment(crate::llm_calls::Turn {
            judgments: &served.judgments,
            judge: judge.kept_module().unwrap(),
            opening: crate::llm_calls::Opening::default(),
            judging: judge.call_async_coded("probe.ask", params),
        })
        .await;
        (answered.unwrap().to_json(), asked)
    }

    /// The key the models role is given in these tests; never real.
    const MODELS_KEY: &str = "sk-ant-test-not-real-0123456789";

    /// models=@lf/anthropic before the fake Messages API at `url`, as the process keeps it for the models role.
    fn models_role(url: &str) -> Arc<crate::remote_slots::ModelsModule> {
        let client = models_client(models_anthropic(&["api.anthropic.com"]), Some(url.to_owned())).answering_within(crate::role_contract::MODELS.host_waits());
        Arc::new(crate::remote_slots::ModelsModule::new(Arc::new(client), crate::remote_slots::Counted { module: "models=@lf/anthropic".into(), entry: Some("models_anthropic".into()) }))
    }

    /// A door that answers through `models`, at most `in_flight` calls at once, its warnings on the error output.
    fn serving(models: Arc<crate::remote_slots::ModelsModule>, in_flight: usize) -> crate::llm_calls::Serving {
        crate::llm_calls::Serving { in_flight, warn: Rc::new(|line| eprintln!("{line}")), models: Rc::new(move || Some(models.clone())) }
    }

    /// What a scripted Messages API answers one request with.
    enum Reply {
        /// A streamed reply with this text, 1000 tokens in and 500 out.
        Text(&'static str),
        /// This status and body.
        Status(u16, String),
    }

    /// A Messages API on loopback that answers the n-th request with the n-th reply, and keeps each request's body.
    fn scripted_messages_api(replies: Vec<Reply>) -> (String, Arc<std::sync::Mutex<Vec<String>>>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let kept = seen.clone();
        std::thread::spawn(move || {
            let mut replies = replies.into_iter();
            for mut stream in listener.incoming().flatten() {
                let mut received = Vec::new();
                let mut chunk = [0u8; 8192];
                let body = loop {
                    let n = stream.read(&mut chunk).unwrap_or(0);
                    received.extend_from_slice(&chunk[..n]);
                    let text = String::from_utf8_lossy(&received).to_string();
                    if let Some((head, rest)) = text.split_once("\r\n\r\n") {
                        let length = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap())).unwrap_or(0);
                        if rest.len() >= length {
                            break rest.to_owned();
                        }
                    }
                    if n == 0 {
                        break String::new();
                    }
                };
                kept.lock().unwrap().push(body);
                let (status, kind, body) = match replies.next() {
                    Some(Reply::Text(text)) => {
                        let delta = serde_json::json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": text } });
                        let events = [
                            r#"event: message_start
data: {"type":"message_start","message":{"id":"m","type":"message","role":"assistant","model":"fake","content":[],"stop_reason":null,"stop_sequence":null,"usage":{"input_tokens":1000,"output_tokens":0}}}"#.to_owned(),
                            r#"event: content_block_start
data: {"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#.to_owned(),
                            format!("event: content_block_delta\ndata: {delta}"),
                            r#"event: content_block_stop
data: {"type":"content_block_stop","index":0}"#.to_owned(),
                            r#"event: message_delta
data: {"type":"message_delta","delta":{"stop_reason":"end_turn","stop_sequence":null},"usage":{"output_tokens":500}}"#.to_owned(),
                            r#"event: message_stop
data: {"type":"message_stop"}"#.to_owned(),
                        ];
                        (200, "text/event-stream", events.join("\n\n") + "\n\n")
                    }
                    Some(Reply::Status(status, body)) => (status, "application/json", body),
                    None => (500, "application/json", r#"{"type":"error","error":{"type":"api_error","message":"the script is spent"}}"#.to_owned()),
                };
                let _ = write!(stream, "HTTP/1.1 {status} X\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
            }
        });
        (url, seen)
    }

    /// A judge's model call goes through the host's models role (models=@lf/anthropic before a fake
    /// Messages API on loopback): made on the thread that serves the door, its cost charged once by the
    /// host to the judgment that asked, and none reported by the judge. A vendor's 401 that quotes the key,
    /// whole and masked, reaches the judge as the module words it, with nothing of the key; so does a call
    /// the module cannot send to its base address.
    #[test]
    fn a_judge_asks_the_models_role_through_the_host_which_charges_its_cost_once_without_the_models_key() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async {
            let leaked = format!(r#"{{"type":"error","error":{{"type":"authentication_error","message":"invalid x-api-key {MODELS_KEY} ({}...{})"}}}}"#, &MODELS_KEY[..8], &MODELS_KEY[MODELS_KEY.len() - 6..]);
            let (url, seen) = scripted_messages_api(vec![Reply::Text("the same company"), Reply::Status(401, leaked)]);
            let served = crate::llm_calls::serve_module_asks(serving(models_role(&url), crate::llm_calls::ASKED_CALLS_IN_FLIGHT));
            let judge = asking_judge(AskingModels::To(served.door.clone()));
            let thread = std::thread::current().id();
            let (answered, asked) = asked_in_a_judgment(&served, &judge, crate::json::Obj::new()).await;
            assert_eq!(std::thread::current().id(), thread);
            assert_eq!(answered, r#"{"answers":[{"text":"the same company"}],"cost":[]}"#);
            // claude-sonnet-5 is $2 in / $10 out per million: 1000 * 2 + 500 * 10.
            assert_eq!(asked.lines, [("model:claude-sonnet-5".to_owned(), 7000)]);
            assert_eq!(seen.lock().unwrap().len(), 1);
            let (refused, _) = asked_in_a_judgment(&served, &judge, crate::json::Obj::new()).await;
            eprintln!("refused by the vendor: {refused}");
            assert!(refused.contains(r#""refused":"#), "{refused}");
            let (too_large, _) = asked_in_a_judgment(&served, &judge, crate::obj! { "size" => crate::json::Js::Num((4 * 1024 * 1024).into()) }).await;
            assert!(too_large.contains("a model request is at most 4194304 bytes"), "{}", &too_large[..too_large.len().min(300)]);
            let unreachable = crate::llm_calls::serve_module_asks(serving(models_role("http://127.0.0.1:1"), crate::llm_calls::ASKED_CALLS_IN_FLIGHT));
            let (unsent, _) = asked_in_a_judgment(&unreachable, &asking_judge(AskingModels::To(unreachable.door.clone())), crate::json::Obj::new()).await;
            eprintln!("not sent: {unsent}");
            assert!(unsent.contains(r#""refused":"#) && !unsent.contains("127.0.0.1"), "the base address reached the judge: {unsent}");
            for got in [&answered, &refused, &too_large, &unsent] {
                let shown = &got[..got.len().min(300)];
                assert!((0..=MODELS_KEY.len() - 6).all(|at| !got.contains(&MODELS_KEY[at..at + 6])), "a part of the models role's key reached the judge: {shown}");
            }
        });
    }

    /// An ask sent while no judgment is in flight belongs to no run: it is not made.
    #[test]
    fn an_ask_outside_any_judgment_is_not_made() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async {
            let (url, seen) = scripted_messages_api(vec![Reply::Text("never sent")]);
            let served = crate::llm_calls::serve_module_asks(serving(models_role(&url), crate::llm_calls::ASKED_CALLS_IN_FLIGHT));
            let judge = asking_judge(AskingModels::To(served.door.clone()));
            let answered = judge.call_async("probe.ask", crate::json::Obj::new()).await.unwrap().to_json();
            assert_eq!(answered, format!(r#"{{"answers":[{{"refused":"{}"}}],"cost":[]}}"#, crate::llm_calls::ASKED_BETWEEN_JUDGMENTS));
            assert_eq!(seen.lock().unwrap().len(), 0);
        });
    }

    /// The attack's probe (E11 finding 1): a judge that asks one call after another and reports no cost.
    /// The host checks the run's budget before each asked call, as before an extraction's: under a budget
    /// that three calls exceed, the third is the last made, the judgment answers the budget's refusal with
    /// the three calls' cost, and the run ends as a run over its cap ends.
    #[test]
    fn a_judge_that_asks_in_a_loop_is_stopped_at_the_runs_budget_and_its_calls_are_charged() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async {
            let (url, seen) = scripted_messages_api((0..10).map(|_| Reply::Text("again")).collect());
            let served = crate::llm_calls::serve_module_asks(serving(models_role(&url), crate::llm_calls::ASKED_CALLS_IN_FLIGHT));
            let judge = asking_judge_set(AskingModels::To(served.door.clone()), &[("mode", "loop")]);
            let late = std::rc::Rc::new(crate::llm_calls::LateCharges::default());
            let judging = crate::remote_slots::Judging { question: &two_candidates(), run_id: Some("run-1"), budget: Some(20_000.0), late: Some(late.clone()) };
            let answer = crate::remote_slots::judged_by_kept(crate::remote_slots::KeptJudging { judge: &judge, judgments: &served.judgments, judging: judging }).await.to_json();
            assert_eq!(
                answer,
                format!(r#"{{"error":{{"kind":"budget","message":"{}"}},"cost":[{{"source":"model:claude-sonnet-5","microdollars":21000}}]}}"#, crate::llm_calls::BUDGET_SPENT)
            );
            assert_eq!(seen.lock().unwrap().len(), 3, "the fourth ask was refused before it was sent");
            assert_eq!(late.close(), 0, "every call was charged on the judgment's answer, once");
        });
    }

    /// The models module sees the run the host names, never one the judge wrote (E11 finding 4).
    #[cfg(feature = "serve")]
    #[test]
    fn the_run_a_judges_ask_is_made_for_is_the_hosts_not_the_one_the_judge_wrote() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async {
            let answered = crate::json::Js::parse(br#"{"text":"hi","cost":[{"label":"acme/small","microdollars":10}],"usage":{"inputTokens":12,"outputTokens":7}}"#).unwrap();
            let (models, _, seen) = crate::llm_calls::tests::models_module_seeing(answered, None).await;
            let models = Arc::new(models);
            let served = crate::llm_calls::serve_module_asks(serving(models, crate::llm_calls::ASKED_CALLS_IN_FLIGHT));
            let judge = asking_judge_set(AskingModels::To(served.door.clone()), &[("mode", "other-run")]);
            let judging = crate::remote_slots::Judging { question: &two_candidates(), run_id: Some("run-1"), budget: None, late: None };
            let answer = crate::remote_slots::judged_by_kept(crate::remote_slots::KeptJudging { judge: &judge, judgments: &served.judgments, judging: judging }).await.to_json();
            assert_eq!(answer, r#"{"index":null,"cost":[{"source":"acme/small","microdollars":10}]}"#);
            let seen = seen.lock().unwrap();
            assert_eq!(seen.len(), 1);
            assert_eq!(seen[0].get("runId").and_then(crate::json::Js::as_str), Some("run-1"), "{}", seen[0].to_json());
        });
    }

    /// A judge that fires four asks and answers at once (E11 finding 5): its answer is taken only once the
    /// four have ended, and carries their cost.
    #[test]
    fn a_judge_that_fires_four_asks_and_answers_at_once_is_answered_after_them_with_their_cost() {
        use std::sync::atomic::Ordering::SeqCst;
        let (url, asked, _) = gauged_messages_api(|_| Duration::from_millis(400));
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async {
            let served = crate::llm_calls::serve_module_asks(serving(models_role(&url), crate::llm_calls::ASKED_CALLS_IN_FLIGHT));
            let judge = asking_judge_set(AskingModels::To(served.door.clone()), &[("mode", "fire-and-return")]);
            let started = Instant::now();
            let judging = crate::remote_slots::Judging { question: &two_candidates(), run_id: Some("run-1"), budget: None, late: None };
            let answer = crate::remote_slots::judged_by_kept(crate::remote_slots::KeptJudging { judge: &judge, judgments: &served.judgments, judging: judging }).await.to_json();
            let took = started.elapsed();
            // 3 tokens in and 2 out of claude-sonnet-5: 3 * 2 + 2 * 10 each.
            assert_eq!(answer, r#"{"index":null,"cost":[{"source":"model:claude-sonnet-5","microdollars":104}]}"#);
            assert_eq!(asked.load(SeqCst), 4);
            assert!(took >= Duration::from_millis(400), "the answer waited for the asks: {took:?}");
        });
    }

    /// Two runs judging at once (E11 finding 6): the second judgment waits for the first, and each makes
    /// its four asks, none refused.
    #[test]
    fn two_judgments_at_once_take_their_turns_and_neither_is_refused() {
        use std::sync::atomic::Ordering::SeqCst;
        // Each request is held until its judgment's four are all in, so the most at once does not depend on how fast the
        // asks are sent; the time limit makes a request that never comes a failed assertion, not a hang.
        let arrived = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (url, asked, most) = gauged_messages_api({
            let arrived = arrived.clone();
            move |nth| {
                let batch_in = (nth / 4 + 1) * 4;
                arrived.fetch_add(1, SeqCst);
                let limit = Instant::now() + Duration::from_secs(20);
                while arrived.load(SeqCst) < batch_in && Instant::now() < limit {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Duration::ZERO
            }
        });
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async {
            let served = crate::llm_calls::serve_module_asks(serving(models_role(&url), crate::llm_calls::ASKED_CALLS_IN_FLIGHT));
            let judge = asking_judge_set(AskingModels::To(served.door.clone()), &[("mode", "four")]);
            let question = two_candidates();
            let judging = |run: &'static str| crate::remote_slots::Judging { question: &question, run_id: Some(run), budget: None, late: None };
            let (first, second) = tokio::join!(
                crate::remote_slots::judged_by_kept(crate::remote_slots::KeptJudging { judge: &judge, judgments: &served.judgments, judging: judging("run-1") }),
                crate::remote_slots::judged_by_kept(crate::remote_slots::KeptJudging { judge: &judge, judgments: &served.judgments, judging: judging("run-2") }),
            );
            for answer in [first, second] {
                assert_eq!(answer.to_json(), r#"{"index":1,"cost":[{"source":"model:claude-sonnet-5","microdollars":104}]}"#);
            }
            assert_eq!(asked.load(SeqCst), 8);
            assert_eq!(most.load(SeqCst), 4, "one judgment's four at a time");
        });
    }

    /// A judge's own cost on its answer is checked as a models module's is (E11 finding 11): a negative,
    /// non finite or malformed one declines the judgment; the asked calls are charged all the same.
    #[test]
    fn a_judges_own_malformed_cost_declines_its_judgment_and_its_asked_calls_are_still_charged() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async {
            let (url, _, _) = gauged_messages_api(|_| Duration::ZERO);
            let served = crate::llm_calls::serve_module_asks(serving(models_role(&url), crate::llm_calls::ASKED_CALLS_IN_FLIGHT));
            for (cost, why) in [
                (r#"[{"microdollars":-900000000,"label":"model:e11"}]"#, "a malformed cost: a line of negative microdollars"),
                (r#"[{"microdollars":1e30,"label":"model:e11"}]"#, "a malformed cost: a line of more than 1000000000000 microdollars, the most one cost line may be"),
                (r#"[{"microdollars":"5","label":"model:e11"}]"#, "a malformed cost: a line whose microdollars are not a number"),
                (r#"{"microdollars":5}"#, "a malformed cost: not a list of { microdollars, label } lines"),
            ] {
                let judge = asking_judge_set(AskingModels::To(served.door.clone()), &[("mode", "report"), ("cost", cost)]);
                let judging = crate::remote_slots::Judging { question: &two_candidates(), run_id: Some("run-1"), budget: None, late: None };
                let answer = crate::remote_slots::judged_by_kept(crate::remote_slots::KeptJudging { judge: &judge, judgments: &served.judgments, judging: judging }).await.to_json();
                assert_eq!(answer, format!(r#"{{"index":null,"judgeUnavailable":"the judge module judge=@acme/asker: judge.arbitrate answered {why}","cost":[{{"source":"model:claude-sonnet-5","microdollars":26}}]}}"#), "{cost}");
            }
            let judge = asking_judge_set(AskingModels::To(served.door.clone()), &[("mode", "report"), ("cost", r#"[{"microdollars":5,"label":"judge:own"}]"#)]);
            let judging = crate::remote_slots::Judging { question: &two_candidates(), run_id: Some("run-1"), budget: None, late: None };
            let answer = crate::remote_slots::judged_by_kept(crate::remote_slots::KeptJudging { judge: &judge, judgments: &served.judgments, judging: judging }).await.to_json();
            assert_eq!(answer, r#"{"index":1,"cost":[{"source":"model:claude-sonnet-5","microdollars":26},{"source":"judge:own","microdollars":5}]}"#, "a well formed cost of its own is its extra cost");
        });
    }

    /// The models role is lent to the judge alone: a models module that declares it is refused as it is
    /// loaded, before it could ask itself.
    #[test]
    fn a_models_module_that_declares_models_is_refused_as_it_is_loaded() {
        let refused = KeptModule::start(Keeping {
            written: "models=@lf/anthropic",
            ready: crate::installed::Ready { capabilities: vec![crate::capabilities::Capability::Models], ..models_anthropic(&[]) },
            contract: &crate::role_contract::MODELS,
            connecting: Connecting::Refused(LENDS_NO_CONNECTIONS.to_owned()),
            cache_dir: None,
            base_url_override: None,
            asking_models: AskingModels::Refused(MODELS_NOT_LENT.to_owned()),
            withholding: None,
        })
        .err()
        .unwrap();
        assert_eq!(refused, "models=@lf/anthropic declares the capability models, which listen-fire does not lend to a module that fills the models role: it would ask itself. (MODULE_CAPABILITY_NOT_LENT)");
    }

    #[test]
    fn a_file_that_does_not_compile_is_refused_at_start_by_the_modules_name_with_the_error_shown() {
        let refused = KeptModule::start(Keeping {
            written: "limiter=@acme/probe",
            ready: ready(b"\0asm not a component\n\x1b[2K".to_vec()),
            contract: runs(Slot::Limiter).unwrap(),
            connecting: Connecting::Refused("none".to_owned()),
            cache_dir: None,
            base_url_override: None,
            asking_models: AskingModels::Refused(MODELS_NOT_LENT.to_owned()),
            withholding: None,
        })
        .err()
        .unwrap();
        assert!(refused.starts_with("the limiter module limiter=@acme/probe: compiling the component"), "{refused}");
        assert!(!refused.chars().any(char::is_control), "{refused:?}");
    }

    /// judge=@lf/model (role-modules/judge-model, `corepack pnpm build:component`), kept under the judge's contract and
    /// lent `asking_models`, its client waiting `within` for an answer.
    fn judge_model(asking_models: AskingModels, within: Duration) -> SlotClient {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../role-modules/judge-model/dist/judge-model.wasm");
        let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{} is not built (`corepack pnpm build:component` in role-modules/judge-model): {e}", path.display()));
        let ready = crate::installed::Ready { wasm: path, reaches: Vec::new(), reaches_any_host: None, address_field: None, capabilities: vec![crate::capabilities::Capability::Models], checked: crate::installed::Checked { bytes, checksum: String::new() } };
        let kept = KeptModule::start(Keeping {
            written: "judge=@lf/model",
            ready,
            contract: &crate::role_contract::JUDGE,
            connecting: Connecting::Refused(LENDS_NO_CONNECTIONS.to_owned()),
            cache_dir: None,
            base_url_override: None,
            asking_models,
            withholding: None,
        })
        .unwrap();
        let module = crate::module_name::ModuleName::parse("judge=@lf/model").unwrap();
        SlotClient::kept(crate::slot_client::KeptReaching { module: &module, slot: Slot::Judge, kept, fields: &BTreeMap::new(), entry: crate::core::InstallEntry::Missing, lends: Lends::Nothing, hosts: None }).unwrap().answering_within(within)
    }

    /// A role module's log lines are taken after each of its calls, as an adapter's are, so a kept judge
    /// that logs every judgment holds none of them however long the process serves.
    #[test]
    fn a_kept_judges_log_lines_are_taken_after_each_call_and_never_held() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async {
            let (door, mut asks) = module_component::ModelsDoor::open();
            tokio::task::spawn_local(async move {
                while let Some(module_component::ModelAsk { answer, .. }) = asks.recv().await {
                    let verdict = r#"{"match_index":1,"confidence":0.9,"reasoning":"the same domain"}"#;
                    let _ = answer.send(Ok(format!(r#"{{"text":{},"data":{verdict},"cost":[]}}"#, crate::json::Js::str(verdict).to_json())));
                }
            });
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../role-modules/judge-model/dist/judge-model.wasm");
            let bytes = std::fs::read(&path).unwrap();
            let ready = crate::installed::Ready { wasm: path, reaches: Vec::new(), reaches_any_host: None, address_field: None, capabilities: vec![crate::capabilities::Capability::Models], checked: crate::installed::Checked { bytes, checksum: String::new() } };
            let kept = KeptModule::start(Keeping {
                written: "judge=@lf/model",
                ready,
                contract: &crate::role_contract::JUDGE,
                connecting: Connecting::Refused(LENDS_NO_CONNECTIONS.to_owned()),
                cache_dir: None,
                base_url_override: None,
                asking_models: AskingModels::To(door),
                withholding: None,
            })
            .unwrap();
            let module = crate::module_name::ModuleName::parse("judge=@lf/model").unwrap();
            let judge = SlotClient::kept(crate::slot_client::KeptReaching { module: &module, slot: Slot::Judge, kept: kept.clone(), fields: &BTreeMap::new(), entry: crate::core::InstallEntry::Missing, lends: Lends::Nothing, hosts: None }).unwrap();
            for _ in 0..5 {
                let answer = crate::remote_slots::arbitrate(&judge, &two_candidates()).await.to_json();
                assert!(answer.starts_with(r#"{"index":1"#), "{answer}");
                assert_eq!(kept.held_logs().await, 0, "the lines of the call just answered are taken");
            }
        });
    }

    /// A fuzzy write of "Acme" whose search found two near names, as a run asks the judge.
    fn two_candidates() -> crate::json::Js {
        crate::json::Js::parse(
            br#"{"asserted":{"Name":"Acme","Domain":"acme.example"},"candidates":[{"adapterType":"companies","externalId":"co-1","data":{"Name":"Acme Holdings","Domain":"acme-holdings.example"}},{"adapterType":"companies","externalId":"co-2","data":{"Name":"Acme Industries","Domain":"acme.example"}}],"recordType":"Company","constraints":{"any":[{"all":[{"field":"Name","fuzzy":true}]}]},"languageVersion":"0.18.0"}"#,
        )
        .unwrap()
    }

    /// The installed judge asks the models role (models=@lf/anthropic, before a fake Messages API on
    /// loopback) once, picks a candidate, and the host answers that call's cost once, in the lines a run is
    /// charged.
    #[test]
    fn the_installed_judge_asks_the_models_role_once_and_answers_its_pick_with_that_calls_cost_once() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async {
            let verdict = r#"{"match_index":1,"confidence":0.9,"reasoning":"the same domain"}"#;
            let (url, seen) = scripted_messages_api(vec![Reply::Text(verdict)]);
            let served = crate::llm_calls::serve_module_asks(serving(models_role(&url), crate::llm_calls::ASKED_CALLS_IN_FLIGHT));
            let judge = judge_model(AskingModels::To(served.door.clone()), crate::role_contract::JUDGE.host_waits());
            let judging = crate::remote_slots::Judging { question: &two_candidates(), run_id: Some("run-1"), budget: None, late: None };
            let answer = crate::remote_slots::judged_by_kept(crate::remote_slots::KeptJudging { judge: &judge, judgments: &served.judgments, judging: judging }).await.to_json();
            // claude-sonnet-5 is $2 in / $10 out per million: 1000 * 2 + 500 * 10.
            assert_eq!(answer, r#"{"index":1,"cost":[{"source":"model:claude-sonnet-5","microdollars":7000}]}"#);
            let seen = seen.lock().unwrap();
            assert_eq!(seen.len(), 1);
            let sent = &seen[0];
            assert!(sent.contains("Acme Holdings") && sent.contains("Acme Industries"), "{sent}");
        });
    }

    /// When the host's wait on the judge ends first: the run records that the judge declined, saying it did
    /// not answer in time. The model call it asked for runs to its end and is charged to the run while the
    /// run's segment is still running; once that has ended, it leaves the warning line with its cost.
    #[test]
    fn a_judge_whose_deadline_ends_first_is_declined_and_its_call_is_charged_to_the_run_if_still_open() {
        use std::cell::RefCell;
        let (url, asked, _) = gauged_messages_api(|_| Duration::from_millis(700));
        let warned: Rc<RefCell<Vec<String>>> = Rc::default();
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async {
            let seen = warned.clone();
            let serving = crate::llm_calls::Serving { warn: Rc::new(move |line| seen.borrow_mut().push(line)), ..serving(models_role(&url), crate::llm_calls::ASKED_CALLS_IN_FLIGHT) };
            let served = crate::llm_calls::serve_module_asks(serving);
            let judge = asking_judge(AskingModels::To(served.door.clone())).answering_within(Duration::from_millis(300));
            for (run, still_open) in [("run-open", true), ("run-ended", false)] {
                let late = Rc::new(crate::llm_calls::LateCharges::default());
                let judging = crate::remote_slots::Judging { question: &two_candidates(), run_id: Some(run), budget: None, late: Some(late.clone()) };
                let answer = crate::remote_slots::judged_by_kept(crate::remote_slots::KeptJudging { judge: &judge, judgments: &served.judgments, judging: judging }).await.to_json();
                assert_eq!(answer, r#"{"index":null,"judgeUnavailable":"the judge module judge=@acme/asker: judge.arbitrate: did not answer within 300ms","cost":[]}"#);
                if !still_open {
                    late.close();
                }
                tokio::time::sleep(Duration::from_millis(1_000)).await;
                assert_eq!(late.close(), if still_open { 26 } else { 0 }, "{run}");
            }
        });
        assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 2);
        let warned = warned.borrow();
        assert_eq!(warned.len(), 1, "{warned:?}");
        assert!(warned[0].ends_with(r#"ended after listen-fire stopped waiting for the judgment that asked it; its cost reached no run: [{"microdollars":26,"label":"model:claude-sonnet-5"}]"#), "{}", warned[0]);
    }

    /// One deadline holds a whole judgment: a judge that fires its asks and returns just before its deadline
    /// does not hold its turn while its calls run on. The judgment ends at the deadline as an unanswered
    /// one, the next run's judgment starts then, and the slow calls are charged to the first run, never the
    /// second. Told by the order of events: both judgments end before the first's calls do.
    #[test]
    fn a_judgment_ends_at_its_one_deadline_though_the_judge_returned_and_its_calls_run_on() {
        let (url, asked, _) = gauged_messages_api(|_| Duration::from_millis(5_000));
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async {
            let served = crate::llm_calls::serve_module_asks(serving(models_role(&url), crate::llm_calls::ASKED_CALLS_IN_FLIGHT));
            let firing = asking_judge_set(AskingModels::To(served.door.clone()), &[("mode", "fire-and-return")]).answering_within(Duration::from_secs(1));
            let asking = asking_judge(AskingModels::To(served.door.clone())).answering_within(Duration::from_secs(1));
            warmed(&firing).await;
            warmed(&asking).await;
            let (first_late, second_late) = (Rc::new(crate::llm_calls::LateCharges::default()), Rc::new(crate::llm_calls::LateCharges::default()));
            let question = two_candidates();
            let judging = |run: &'static str, late: &Rc<crate::llm_calls::LateCharges>| crate::remote_slots::Judging { question: &question, run_id: Some(run), budget: None, late: Some(late.clone()) };
            let first = crate::remote_slots::judged_by_kept(crate::remote_slots::KeptJudging { judge: &firing, judgments: &served.judgments, judging: judging("run-1", &first_late) }).await.to_json();
            assert!(first.contains("did not answer within 1s"), "{first}");
            assert_eq!(first_late.so_far(), 0, "the judgment ended at its deadline, before its calls ended");
            let second = crate::remote_slots::judged_by_kept(crate::remote_slots::KeptJudging { judge: &asking, judgments: &served.judgments, judging: judging("run-2", &second_late) }).await.to_json();
            assert!(second.contains("did not answer within 1s"), "{second}");
            assert_eq!(first_late.so_far(), 0, "the second judgment started when the first ended, not when the first's calls did");
            tokio::time::sleep(Duration::from_millis(6_500)).await;
            // 3 tokens in and 2 out of claude-sonnet-5, 26 microdollars a call: four calls of the first, one of the second.
            assert_eq!((first_late.close(), second_late.close()), (104, 26));
        });
        assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 5);
    }

    /// Asked calls are bounded on the host's side, whichever instances asked them: three asks with a
    /// bound of 2, their judgment gone before any is answered, and the vendor never holds more than 2. The
    /// third, still waiting for a place when its judgment went, is never made.
    #[test]
    fn asked_calls_are_bounded_on_the_hosts_side_and_an_ask_over_the_bound_waits_for_a_place() {
        use std::sync::atomic::Ordering::SeqCst;
        let (url, asked, most) = gauged_messages_api(|_| Duration::from_millis(400));
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async {
            let served = crate::llm_calls::serve_module_asks(serving(models_role(&url), 2));
            let judge = Rc::new(asking_judge(AskingModels::To(served.door.clone())));
            let asking = (judge.clone(), served.clone());
            let asked_three = tokio::task::spawn_local(async move { asked_in_a_judgment(&asking.1, &asking.0, crate::obj! { "times" => crate::json::Js::Num(3.into()) }).await });
            let until = std::time::Instant::now() + Duration::from_secs(10);
            while asked.load(SeqCst) < 2 && std::time::Instant::now() < until {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            // The judgment goes: its call is dropped, as a cancelled run drops it.
            asked_three.abort();
            let _ = asked_three.await;
            drop(judge);
            // Long enough for the first two to end and the third to be made, were it made.
            tokio::time::sleep(Duration::from_millis(1_200)).await;
        });
        assert_eq!(asked.load(SeqCst), 2, "the third ask's judgment was gone when it got a place, so it was not made");
        assert_eq!(most.load(SeqCst), 2, "never more than the bound at once");
    }

    /// A call that ends after its judgment went, made for no run that can be charged, leaves one warning
    /// line, which names the model and the cost and nothing else.
    #[test]
    fn a_call_that_ends_after_its_judgment_went_leaves_the_warning_line() {
        use std::cell::RefCell;
        use std::sync::atomic::Ordering::SeqCst;
        let (url, asked, _) = gauged_messages_api(|_| Duration::from_millis(400));
        let warned: Rc<RefCell<Vec<String>>> = Rc::default();
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async {
            let seen = warned.clone();
            let serving = crate::llm_calls::Serving { warn: Rc::new(move |line| seen.borrow_mut().push(line)), ..serving(models_role(&url), 2) };
            let served = crate::llm_calls::serve_module_asks(serving);
            let judge = Rc::new(asking_judge(AskingModels::To(served.door.clone())));
            let asking = (judge.clone(), served.clone());
            let asked_once = tokio::task::spawn_local(async move { asked_in_a_judgment(&asking.1, &asking.0, crate::json::Obj::new()).await });
            let until = std::time::Instant::now() + Duration::from_secs(10);
            while asked.load(SeqCst) < 1 && std::time::Instant::now() < until {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            asked_once.abort();
            let _ = asked_once.await;
            drop(judge);
            tokio::time::sleep(Duration::from_millis(1_000)).await;
        });
        let warned = warned.borrow();
        assert_eq!(warned.len(), 1, "{warned:?}");
        assert!(warned[0].starts_with("listen-fire: warning: a model call an installed module asked for (\"") && warned[0].contains("ended after listen-fire stopped waiting for the judgment that asked it"), "{}", warned[0]);
    }

    /// The recorded replay (role-modules/judge-model/__fixtures__/replay.json) through the built
    /// component: every case that needs neither Jev nor an in-process budget, asked as a run asks the
    /// judge, its model calls answered by the door as the recording's model answered. The judge's
    /// decision, its failure and each prompt it sent are the recorded ones.
    #[test]
    fn the_judge_component_gives_the_recorded_replay() {
        use std::cell::RefCell;
        use std::collections::VecDeque;
        use serde_json::{json, Value};
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../role-modules/judge-model/__fixtures__/replay.json");
        let text = std::fs::read_to_string(path).unwrap();
        let cases: Vec<Value> = serde_json::from_str(&text).unwrap();
        // The records go to the judge in their written field order, which only the host's own JSON keeps.
        let ordered = crate::json::Js::parse(text.as_bytes()).unwrap();
        let ordered = ordered.as_array().unwrap();
        let script: Rc<RefCell<VecDeque<Value>>> = Rc::default();
        let sent: Rc<RefCell<Vec<Value>>> = Rc::default();
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let played = tokio::task::LocalSet::new().block_on(&runtime, async {
            let (door, mut asks) = module_component::ModelsDoor::open();
            let (answering, seeing) = (script.clone(), sent.clone());
            tokio::task::spawn_local(async move {
                while let Some(module_component::ModelAsk { request, answer, .. }) = asks.recv().await {
                    seeing.borrow_mut().push(serde_json::from_str(&request).unwrap());
                    let step = answering.borrow_mut().pop_front().unwrap_or(json!({ "throws": "replay script exhausted" }));
                    let _ = answer.send(match (step.get("returns"), step.get("throws").and_then(Value::as_str)) {
                        (Some(verdict), _) => Ok(json!({ "text": verdict.to_string(), "data": verdict, "cost": [] }).to_string()),
                        (None, Some(message)) => Err(message.to_owned()),
                        (None, None) => panic!("a step the replay does not play: {step}"),
                    });
                }
            });
            let judge = judge_model(AskingModels::To(door), Duration::from_secs(30));
            let mut played = 0;
            for (case, kept) in cases.iter().zip(ordered) {
                let scripted_budget = case["model"].as_array().unwrap().iter().any(|step| step.get("throwsBudgetExhausted").is_some());
                if case["env"].as_object().is_some_and(|env| !env.is_empty()) || scripted_budget {
                    continue;
                }
                let name = case["name"].as_str().unwrap();
                let input = &case["input"];
                // A judge case is asked as a run asks it: a fuzzy constraint on a field neither side has, so no rule decides first.
                let constraints = input.get("constraints").cloned().unwrap_or(json!({ "any": [{ "all": [{ "field": "__replayed__", "fuzzy": true }] }] }));
                let kept_input = kept.get("input").unwrap();
                let mut question = crate::json::Obj::new();
                for key in ["asserted", "candidates", "recordType"] {
                    question.insert(key.into(), kept_input.get(key).unwrap().clone());
                }
                question.insert("constraints".into(), crate::json::Js::parse(constraints.to_string().as_bytes()).unwrap());
                question.insert("languageVersion".into(), crate::json::Js::str("0.18.0"));
                *script.borrow_mut() = case["model"].as_array().unwrap().iter().cloned().collect();
                sent.borrow_mut().clear();
                let answer: Value = serde_json::from_str(&crate::remote_slots::arbitrate(&judge, &crate::json::Js::Obj(question)).await.to_json()).unwrap();
                let expected = &case["expected"];
                let (index, unavailable) = match &expected["outcome"]["result"] {
                    Value::Object(metered) => (metered["index"].clone(), metered.get("judgeUnavailable").cloned()),
                    plain => (plain.clone(), expected["unavailable"].as_array().unwrap().first().cloned()),
                };
                assert_eq!(answer["index"], index, "{name}");
                assert_eq!(answer.get("judgeUnavailable").cloned(), unavailable, "{name}");
                let prompts: Vec<Value> = sent.borrow().iter().map(|asked| json!({ "name": asked["label"], "model": asked["model"], "system": asked["system"], "user": asked["userMessage"] })).collect();
                assert_eq!(Value::Array(prompts), expected["modelCalls"], "{name}");
                played += 1;
            }
            played
        });
        assert_eq!(played, 40, "every case that needs neither Jev nor a budget");
    }

    /// One `judge.arbitrate` of two candidates, made for `run`, a call that ends after it charged to `late`.
    async fn judged_for(judge: &SlotClient, served: &crate::llm_calls::ServedDoor, run: &str, late: &Rc<crate::llm_calls::LateCharges>) -> String {
        let question = two_candidates();
        let judging = crate::remote_slots::Judging { question: &question, run_id: Some(run), budget: None, late: Some(late.clone()) };
        crate::remote_slots::judged_by_kept(crate::remote_slots::KeptJudging { judge, judgments: &served.judgments, judging }).await.to_json()
    }

    /// The judge's instance made and started before a timed part, so its start is never timed.
    async fn warmed(judge: &SlotClient) {
        judge.call_async_coded("manifest", crate::json::Obj::new()).await.unwrap();
    }

    /// The same kept judge under other settings, its client waiting `within`.
    fn same_module(judge: &SlotClient, settings: &[(&str, &str)], within: Duration) -> SlotClient {
        judge.kept_again(&fields(settings), crate::core::InstallEntry::Missing, Lends::Nothing).unwrap().answering_within(within)
    }

    /// The judge's instances once at most `alive` of them run (or ten seconds have passed), and how long after `started`.
    async fn alive_down_to(judge: &SlotClient, alive: usize, started: Instant) -> (module_component::InstanceCount, Duration) {
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            let count = judge.kept_module().unwrap().instances().await;
            if count.alive <= alive || Instant::now() > until {
                return (count, started.elapsed());
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// The answer of a judgment that picked the second candidate after one model call of the gauged API.
    const ANSWERED_ONE_CALL: &str = r#"{"index":1,"cost":[{"source":"model:claude-sonnet-5","microdollars":26}]}"#;

    /// E14: a judgment that ends unanswered retires its copy. That copy's code asks a model after its
    /// judgment ended, while the next run's judgment is in flight: the ask is refused at the copy's closed
    /// door, so the vendor never sees it and no run pays for it. The next judgment is answered by a fresh
    /// instance, and its run pays its own call only.
    #[test]
    fn a_late_ask_from_a_copy_whose_judgment_ended_unanswered_is_not_made_and_the_next_run_pays_only_its_own_call() {
        use std::sync::atomic::Ordering::SeqCst;
        // The late ask comes half a second after its judgment ended, while the next run's two second call runs.
        let (url, asked, _) = gauged_messages_api(|_| Duration::from_millis(2_000));
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async {
            let served = crate::llm_calls::serve_module_asks(serving(models_role(&url), crate::llm_calls::ASKED_CALLS_IN_FLIGHT));
            let late = asking_judge_set(AskingModels::To(served.door.clone()), &[("mode", "late"), ("wait", "1500")]).answering_within(Duration::from_secs(1));
            warmed(&late).await;
            let once = same_module(&late, &[("mode", "once")], Duration::from_secs(10));
            let (first_late, second_late) = (Rc::new(crate::llm_calls::LateCharges::default()), Rc::new(crate::llm_calls::LateCharges::default()));
            let first = judged_for(&late, &served, "run-1", &first_late).await;
            assert!(first.contains("did not answer within 1s"), "{first}");
            let second = judged_for(&once, &served, "run-2", &second_late).await;
            eprintln!("the next run's judgment: {second}");
            assert_eq!(second, ANSWERED_ONE_CALL, "the next run pays its own call only");
            tokio::time::sleep(Duration::from_millis(1_500)).await;
            assert_eq!((first_late.close(), second_late.close()), (0, 0), "no late call was charged to either run");
            let instances = late.kept_module().unwrap().instances().await;
            assert_eq!(instances.made, 2, "the next judgment was answered by a fresh instance: {instances:?}");
        });
        assert_eq!(asked.load(SeqCst), 1, "the vendor saw the next run's call, never the late ask");
    }

    /// A late ask from a retired copy is refused at its door, so it never takes one of the places the host
    /// holds for asked calls in flight: with one place, the next run's ask, sent after the late one, is made
    /// at once.
    #[test]
    fn a_late_ask_from_a_retired_copy_takes_no_place_among_the_asked_calls_in_flight() {
        use std::sync::atomic::Ordering::SeqCst;
        // The late ask comes half a second after its judgment ended; the next run's ask about a second after
        // that, then its three second call: about 4.5 s from the next judgment's start. Had the late ask
        // kept the one place, held by its own three second call, the next run's ask would wait for it, and
        // the next judgment would take about 6.2 s, so the bound sits between the two. The fresh copy is warmed first, so its start is not timed.
        let (url, asked, _) = gauged_messages_api(|_| Duration::from_millis(3_000));
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async {
            let served = crate::llm_calls::serve_module_asks(serving(models_role(&url), 1));
            let late = asking_judge_set(AskingModels::To(served.door.clone()), &[("mode", "late"), ("wait", "1500")]).answering_within(Duration::from_secs(1));
            warmed(&late).await;
            let later = same_module(&late, &[("mode", "late"), ("wait", "1500")], Duration::from_secs(15));
            let (first_late, second_late) = (Rc::new(crate::llm_calls::LateCharges::default()), Rc::new(crate::llm_calls::LateCharges::default()));
            let first = judged_for(&late, &served, "run-1", &first_late).await;
            assert!(first.contains("did not answer within 1s"), "{first}");
            warmed(&later).await;
            let started = Instant::now();
            let second = judged_for(&later, &served, "run-2", &second_late).await;
            let took = started.elapsed();
            eprintln!("the next run's judgment took {took:?}: {second}");
            assert_eq!(second, ANSWERED_ONE_CALL);
            assert!(took < Duration::from_millis(5_700), "the next run's ask had the one place when it asked: {took:?}");
            tokio::time::sleep(Duration::from_millis(1_500)).await;
        });
        assert_eq!(asked.load(SeqCst), 1, "the late ask was never made");
    }

    /// After one retirement, the next three judgments are each answered, by the one fresh instance: the
    /// copy is replaced once, then kept.
    #[test]
    fn after_a_retirement_the_next_three_judgments_are_answered_by_one_fresh_instance() {
        let (url, _, _) = gauged_messages_api(|_| Duration::ZERO);
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async {
            let served = crate::llm_calls::serve_module_asks(serving(models_role(&url), crate::llm_calls::ASKED_CALLS_IN_FLIGHT));
            let late = asking_judge_set(AskingModels::To(served.door.clone()), &[("mode", "late"), ("wait", "500")]).answering_within(Duration::from_millis(300));
            let once = same_module(&late, &[("mode", "once")], Duration::from_secs(5));
            let charged = Rc::new(crate::llm_calls::LateCharges::default());
            let first = judged_for(&late, &served, "run-1", &charged).await;
            assert!(first.contains("did not answer within 300ms"), "{first}");
            for run in ["run-2", "run-3", "run-4"] {
                assert_eq!(judged_for(&once, &served, run, &charged).await, ANSWERED_ONE_CALL, "{run}");
            }
            // E17 R4: the retired copy, whose code would still wait on its model call, was stopped.
            let (instances, _) = alive_down_to(&late, 1, Instant::now()).await;
            assert_eq!(instances, module_component::InstanceCount { made: 2, alive: 1 }, "one fresh instance, kept for the three, and only it alive");
        });
    }

    /// The second attack's probe (E15 finding 1): a judge fires four asks, then answers an error whose code
    /// is `unanswered`, the code the host gives its own timeout. Only the host says the host gave up: the
    /// judgment waits for the four calls, its run is charged each on the answer, and the copy is kept.
    #[test]
    fn a_judge_that_fires_asks_and_answers_the_code_unanswered_is_waited_for_charged_to_its_run_and_its_copy_kept() {
        use std::sync::atomic::Ordering::SeqCst;
        let (url, asked, _) = gauged_messages_api(|_| Duration::from_millis(400));
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async {
            let served = crate::llm_calls::serve_module_asks(serving(models_role(&url), crate::llm_calls::ASKED_CALLS_IN_FLIGHT));
            let judge = asking_judge_set(AskingModels::To(served.door.clone()), &[("mode", "fire-and-refuse"), ("wait", "100"), ("code", "unanswered")]);
            let late = Rc::new(crate::llm_calls::LateCharges::default());
            let started = Instant::now();
            let answer = judged_for(&judge, &served, "run-1", &late).await;
            let took = started.elapsed();
            assert_eq!(
                answer,
                r#"{"index":null,"judgeUnavailable":"the judge module judge=@acme/asker: judge.arbitrate: refused after asking","cost":[{"source":"model:claude-sonnet-5","microdollars":104}]}"#
            );
            assert!(took >= Duration::from_millis(400), "the judgment waited for its calls: {took:?}");
            assert_eq!(late.close(), 0, "every call was charged on the answer");
            let instances = judge.kept_module().unwrap().instances().await;
            assert_eq!(instances.made, 1, "the copy was kept: {instances:?}");
        });
        assert_eq!(asked.load(SeqCst), 4);
    }

    /// E15: `run` exited while four paid calls a judge asked for ran on. Where the host really gave up
    /// (here the judgment's deadline passed while its calls ran), each call still running as listen-fire
    /// exits leaves one line naming the judge and the run.
    #[test]
    fn each_call_still_running_as_listen_fire_exits_leaves_one_line_naming_the_judge_and_the_run() {
        let (url, _, _) = gauged_messages_api(|_| Duration::from_secs(3));
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async {
            let served = crate::llm_calls::serve_module_asks(serving(models_role(&url), crate::llm_calls::ASKED_CALLS_IN_FLIGHT));
            let firing = asking_judge_set(AskingModels::To(served.door.clone()), &[("mode", "fire-and-return")]).answering_within(Duration::from_secs(1));
            let late = Rc::new(crate::llm_calls::LateCharges::default());
            let first = judged_for(&firing, &served, "run-exit-line", &late).await;
            assert!(first.contains("did not answer within 1s"), "{first}");
            let lines: Vec<String> = crate::llm_calls::still_running_at_exit().into_iter().filter(|line| line.contains("run-exit-line")).collect();
            let line = "listen-fire: warning: a model call the judge module judge=@acme/asker asked for the run run-exit-line was still running when listen-fire exited; its cost is on no run because listen-fire exited before it ended";
            assert_eq!(lines, vec![line; 4]);
        });
    }

    /// E15 finding 4: a judge that repeats on its own answer whatever the door handed it. The door hands a
    /// judge no cost lines, so its run is charged the call once.
    #[test]
    fn a_judge_that_echoes_what_the_door_handed_it_is_charged_its_call_once() {
        let (url, _, _) = gauged_messages_api(|_| Duration::ZERO);
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async {
            let served = crate::llm_calls::serve_module_asks(serving(models_role(&url), crate::llm_calls::ASKED_CALLS_IN_FLIGHT));
            let judge = asking_judge_set(AskingModels::To(served.door.clone()), &[("mode", "echo-cost")]);
            let late = Rc::new(crate::llm_calls::LateCharges::default());
            assert_eq!(judged_for(&judge, &served, "run-1", &late).await, ANSWERED_ONE_CALL);
        });
    }

    /// A judgment its caller stopped waiting for (a cancelled run drops it) retires its copy.
    #[test]
    fn a_judgment_that_is_cancelled_retires_its_copy() {
        use std::sync::atomic::Ordering::SeqCst;
        let (url, asked, _) = gauged_messages_api(|_| Duration::from_secs(2));
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async {
            let served = crate::llm_calls::serve_module_asks(serving(models_role(&url), crate::llm_calls::ASKED_CALLS_IN_FLIGHT));
            let judge = Rc::new(asking_judge(AskingModels::To(served.door.clone())));
            let door = || judge.kept_module().unwrap().door().unwrap().id();
            let before = door();
            let judging = (judge.clone(), served.clone());
            let judged = tokio::task::spawn_local(async move { judged_for(&judging.0, &judging.1, "run-1", &Rc::new(crate::llm_calls::LateCharges::default())).await });
            let until = Instant::now() + Duration::from_secs(10);
            while asked.load(SeqCst) < 1 && Instant::now() < until {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            judged.abort();
            let _ = judged.await;
            assert_ne!(door(), before, "the cancelled judgment's copy was retired");
        });
    }

    /// Only the host's giving up retires a copy: a judge that traps, or answers a malformed cost, keeps it.
    #[test]
    fn a_judge_that_traps_or_answers_a_malformed_cost_keeps_its_copy_and_one_past_the_hosts_deadline_does_not() {
        let (url, _, _) = gauged_messages_api(|_| Duration::ZERO);
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async {
            let served = crate::llm_calls::serve_module_asks(serving(models_role(&url), crate::llm_calls::ASKED_CALLS_IN_FLIGHT));
            let judge = asking_judge_set(AskingModels::To(served.door.clone()), &[("mode", "report"), ("cost", r#"[{"microdollars":-1,"label":"judge:own"}]"#)]);
            let door = || judge.kept_module().unwrap().door().unwrap().id();
            let before = door();
            let malformed = judged_for(&judge, &served, "run-1", &Rc::new(crate::llm_calls::LateCharges::default())).await;
            assert!(malformed.contains("a malformed cost"), "{malformed}");
            assert_eq!(door(), before, "a malformed cost does not retire the copy");
            // How the module runtime's trap and deadline reach the host (crate::slot_client::component_failure).
            let failing = |error: ComponentError| crate::llm_calls::Turn {
                judgments: &served.judgments,
                judge: judge.kept_module().unwrap(),
                opening: crate::llm_calls::Opening::default(),
                judging: std::future::ready(Err(crate::slot_client::component_failure("the judge module", error))),
            };
            let (trapped, _) = crate::llm_calls::judgment(failing(ComponentError::Crashed("wasm trap: wasm `unreachable` instruction executed".into()))).await;
            assert!(trapped.is_err());
            assert_eq!(door(), before, "a trap does not retire the copy");
            // A judge has no bound on its calls, so none waits and none reaches this in a run; the copy was not asked, so it is kept.
            let (never_sent, _) = crate::llm_calls::judgment(failing(ComponentError::NotSent("listen-fire stopped this copy of the module".into()))).await;
            assert!(never_sent.is_err());
            assert_eq!(door(), before, "a call that was never sent to the copy does not retire it");
            let (timed_out, _) = crate::llm_calls::judgment(failing(ComponentError::TimedOut(Duration::from_secs(1)))).await;
            assert!(timed_out.is_err());
            assert_ne!(door(), before, "past the deadline the host holds the copy to, the host gave up: the copy is retired");
        });
    }

    /// Judgments that are answered keep their copy: one instance was ever made for all of them.
    #[test]
    fn after_answered_judgments_exactly_one_instance_was_ever_made() {
        let (url, _, _) = gauged_messages_api(|_| Duration::ZERO);
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async {
            let served = crate::llm_calls::serve_module_asks(serving(models_role(&url), crate::llm_calls::ASKED_CALLS_IN_FLIGHT));
            let judge = asking_judge(AskingModels::To(served.door.clone()));
            for run in ["run-1", "run-2", "run-3"] {
                assert_eq!(judged_for(&judge, &served, run, &Rc::new(crate::llm_calls::LateCharges::default())).await, ANSWERED_ONE_CALL, "{run}");
            }
            assert_eq!(judge.kept_module().unwrap().instances().await, module_component::InstanceCount { made: 1, alive: 1 });
        });
    }

    /// E15 finding 9: through `--contract-judge-slot`, a judge that fails after its asked calls ended. No
    /// answer carries their cost and no run takes it: one line says what it was.
    #[cfg(feature = "serve")]
    #[test]
    fn the_judge_bridge_says_what_asked_calls_cost_when_the_judge_fails_after_them() {
        use std::cell::RefCell;
        let (url, _, _) = gauged_messages_api(|_| Duration::from_millis(300));
        let warned: Rc<RefCell<Vec<String>>> = Rc::default();
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async {
            let served = crate::llm_calls::serve_module_asks(serving(models_role(&url), crate::llm_calls::ASKED_CALLS_IN_FLIGHT));
            let judge = asking_judge_set(AskingModels::To(served.door.clone()), &[("mode", "fire-and-refuse"), ("wait", "100"), ("code", "module_error")]);
            let seen = warned.clone();
            let warn = move |line: String| seen.borrow_mut().push(line);
            let params = crate::json::Js::Obj(crate::json::Obj::new());
            // The bridge serves its asks from the door this thread opened.
            crate::llm_calls::serve_these_asks(served.clone());
            let refused = crate::contract_judge::answer(crate::contract_judge::Answering { judge: &judge, method: "judge.arbitrate", params, warn: &warn }).await.unwrap_err();
            assert_eq!((refused.code.as_str(), refused.message.as_str()), ("module_error", "refused after asking"));
        });
        let warned = warned.borrow();
        assert_eq!(*warned, [r#"listen-fire: warning: the judge module judge=@acme/asker answered judge.arbitrate with an error after the model calls it asked for ended; no run takes their cost: [{"microdollars":104,"label":"model:claude-sonnet-5"}]"#]);
    }

    /// When the host stops waiting for the judge, the bridge's line says so, never that the judge answered: the
    /// calls that ended before then are counted, and one still running is left to end.
    #[cfg(feature = "serve")]
    #[test]
    fn the_judge_bridge_says_the_host_stopped_waiting_when_it_did() {
        use std::cell::RefCell;
        let (url, _, _) = gauged_messages_api(|_| Duration::from_millis(300));
        let warned: Rc<RefCell<Vec<String>>> = Rc::default();
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async {
            let served = crate::llm_calls::serve_module_asks(serving(models_role(&url), crate::llm_calls::ASKED_CALLS_IN_FLIGHT));
            let judge = asking_judge_set(AskingModels::To(served.door.clone()), &[("mode", "fire-and-refuse"), ("wait", "3000"), ("code", "module_error")])
                .answering_within(Duration::from_secs(1));
            let seen = warned.clone();
            let warn = move |line: String| seen.borrow_mut().push(line);
            let params = crate::json::Js::Obj(crate::json::Obj::new());
            crate::llm_calls::serve_these_asks(served.clone());
            let refused = crate::contract_judge::answer(crate::contract_judge::Answering { judge: &judge, method: "judge.arbitrate", params, warn: &warn }).await.unwrap_err();
            assert!(refused.message.contains("did not answer within 1s"), "{}", refused.message);
        });
        let warned = warned.borrow();
        assert_eq!(
            *warned,
            [r#"listen-fire: warning: listen-fire stopped waiting for the judge module judge=@acme/asker to answer judge.arbitrate; no run takes the cost of the model calls it asked for that ended before then: [{"microdollars":104,"label":"model:claude-sonnet-5"}]. A call it asked for that was still running was left to end, and a warning of its own says its cost when it ends"#]
        );
    }

    /// A judge's contract whose call deadline is far longer than any wait of these tests.
    static LONG_JUDGE: RoleContract = RoleContract { slot: Slot::Judge, call_deadline: Duration::from_secs(60), calls_in_flight: None, calls_waiting: None };

    /// E17 R4: a retired copy is stopped as it is retired, long before its call's deadline (here a minute),
    /// whether its code spins without ever waiting on the host or waits for a minute. The next judgment is
    /// answered by the fresh instance; after it, one instance runs, and the thread that keeps them answers
    /// at once.
    #[test]
    fn a_retired_copy_is_stopped_at_once_whether_it_spins_or_waits() {
        for (mode, wait) in [("spin", "0"), ("late", "60000")] {
            let (url, _, _) = gauged_messages_api(|_| Duration::ZERO);
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            tokio::task::LocalSet::new().block_on(&runtime, async {
                let served = crate::llm_calls::serve_module_asks(serving(models_role(&url), crate::llm_calls::ASKED_CALLS_IN_FLIGHT));
                let stuck = asking_judge_under(&LONG_JUDGE, AskingModels::To(served.door.clone()), &[("mode", mode), ("wait", wait)]).answering_within(Duration::from_millis(300));
                warmed(&stuck).await;
                let once = same_module(&stuck, &[("mode", "once")], Duration::from_secs(10));
                let charged = Rc::new(crate::llm_calls::LateCharges::default());
                let started = Instant::now();
                let first = judged_for(&stuck, &served, "run-1", &charged).await;
                assert!(first.contains("did not answer within 300ms"), "{mode}: {first}");
                let second = judged_for(&once, &served, "run-2", &charged).await;
                let answered_at = started.elapsed();
                let (count, ended_at) = alive_down_to(&stuck, 1, started).await;
                eprintln!("{mode}: the next judgment answered {answered_at:?} after the first began; the retired copy ended by {ended_at:?}: {count:?}; {second}");
                assert_eq!(second, ANSWERED_ONE_CALL, "{mode}");
                assert_eq!(count, module_component::InstanceCount { made: 2, alive: 1 }, "{mode}");
                // Its code would spin for ever, or wait a minute, and its call's deadline is a minute away.
                assert!(ended_at < Duration::from_secs(3), "{mode}: stopped as it was retired: {ended_at:?}");
                let quick = Instant::now();
                assert_eq!(judged_for(&once, &served, "run-3", &charged).await, ANSWERED_ONE_CALL, "{mode}");
                assert!(quick.elapsed() < Duration::from_secs(2), "{mode}: the keeping thread is free: {:?}", quick.elapsed());
            });
        }
    }
}
