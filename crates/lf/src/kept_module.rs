//! An installed module that fills one of the host's roles (crate::role_contract::RUNS), loaded once
//! and kept for the life of the process. A role is called synchronously from listen-fire's one
//! thread (the `Limiter` trait), and a component must be driven while its caller waits, so the
//! module lives on a thread of its own, with its own single thread runtime: every call is a job on
//! its queue, and every job is answered, whatever happens to the instance.
//!
//! The module runtime (module_component) keeps one instance for every call: a trap or a spin fails
//! the calls in flight on it and the next call starts a fresh instance; a call past its deadline is
//! answered `TimedOut` and the instance carries on.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{mpsc as waiting, Arc};

use module_component::{ComponentError, ComponentModule, Connecting, Contract, Loading, Reaches};
use tokio::sync::{mpsc, oneshot};

use crate::core::InstalledRole;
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

/// A module that fills a role, compiled, on the thread that keeps it.
pub struct KeptModule {
    /// The module, as messages name it ("the limiter module limiter=@lf/postgres").
    pub label: String,
    jobs: Option<mpsc::UnboundedSender<Job>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

fn stopped() -> ComponentError {
    ComponentError::Crashed("the module's thread stopped before it answered".to_owned())
}

fn failed_inside() -> String {
    "the call failed inside listen-fire; the module is still kept".to_owned()
}

impl KeptModule {
    /// Compiles on the module's own thread and answers once it is compiled, or why not.
    pub fn start(keeping: Keeping<'_>) -> Result<Arc<KeptModule>, String> {
        let Keeping { written, ready, contract, connecting, cache_dir } = keeping;
        let label = format!("the {} module {written}", contract.slot.name());
        let loading = Loading {
            reaches: Reaches::default(),
            base_url_override: None,
            call_deadline: contract.call_deadline,
            cache_dir,
            contract: Contract::Role { export: contract.slot.export() },
            connecting,
        };
        let bytes = ready.checked.bytes;
        let (jobs, queue) = mpsc::unbounded_channel();
        let (compiled, answered) = waiting::channel();
        let thread = std::thread::Builder::new()
            .name(format!("listen-fire {written}"))
            .spawn(move || keep(Kept { bytes, loading, queue, compiled }))
            .map_err(|e| format!("{label}: no thread to keep it on: {e}"))?;
        let why = match answered.recv() {
            Ok(Ok(())) => return Ok(Arc::new(KeptModule { label, jobs: Some(jobs), thread: Some(thread) })),
            Ok(Err(error)) => shown(&error.to_string()),
            Err(_) => "its thread ended before it compiled".to_owned(),
        };
        let _ = thread.join();
        Err(format!("{label}: {why}"))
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
        if let Err(unsent) = jobs.send(job) {
            unsent.0.reply.send(Err(stopped()));
        }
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
    queue: mpsc::UnboundedReceiver<Job>,
    compiled: waiting::Sender<Result<(), ComponentError>>,
}

/// The keeping thread: compile, say so, then serve the queue until it closes. Each job runs as a
/// task of its own, so calls overlap on the module's one instance as they do on a process.
fn keep(kept: Kept) {
    let Kept { bytes, loading, mut queue, compiled } = kept;
    let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(e) => {
            let _ = compiled.send(Err(ComponentError::Load(format!("starting its runtime: {e}"))));
            return;
        }
    };
    let module = match ComponentModule::load_bytes(&bytes, loading) {
        Ok(module) => Rc::new(module),
        Err(error) => {
            let _ = compiled.send(Err(error));
            return;
        }
    };
    drop(bytes);
    if compiled.send(Ok(())).is_err() {
        return;
    }
    // Declared after the runtime, so it is dropped first: its tasks (the calls in flight, the
    // instance) go before the runtime that drives them.
    let calls = tokio::task::LocalSet::new();
    calls.block_on(&runtime, async move {
        while let Some(Job { envelope, reply }) = queue.recv().await {
            let module = module.clone();
            tokio::task::spawn_local(async move {
                // A panic in the call's own task is caught by the task set; the thread and the module carry on.
                let call = tokio::task::spawn_local(async move { module.call_role(envelope.as_bytes()).await });
                let answered = match call.await {
                    Ok(answered) => answered,
                    Err(task) if task.is_panic() => Err(ComponentError::Crashed(failed_inside())),
                    Err(_) => Err(stopped()),
                };
                reply.send(answered.and_then(|answer| String::from_utf8(answer).map_err(|e| ComponentError::Crashed(format!("the answer is not UTF-8: {e}")))));
            });
        }
    });
}

/// An installed module that fills a role, checked as `check` checks it, kept for the process and
/// reached over its role's slot methods. Every call it is asked goes to the one kept module.
pub fn reach(role: &InstalledRole, settings: &BTreeMap<String, String>) -> Result<SlotClient, String> {
    let written = role.module.written();
    let not_run = || crate::module_name::role_not_supported(&role.module, crate::module_name::Doing::Run).to_string();
    let slot = role.module.role.ok_or_else(not_run)?;
    let contract = crate::role_contract::runs(slot).ok_or_else(not_run)?;
    let ready = role.installed.verify()?;
    role.installed.check_protocol()?;
    crate::role_contract::component_agrees(&ready.checked.bytes, crate::role_contract::Declaring { written: &written, role: Some(slot), declared: &ready.capabilities })?;
    let kept = KeptModule::start(Keeping {
        written: &written,
        ready,
        contract,
        connecting: Connecting::Refused("listen-fire lends this module no connections yet".to_owned()),
        cache_dir: crate::externals::cache_dir().map(|dir| dir.join("components")),
    })?;
    SlotClient::kept(slot.name(), &written, kept, settings)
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
            capabilities: Vec::new(),
            checked: crate::installed::Checked { bytes, checksum: String::new() },
        }
    }

    fn kept_with(contract: &'static RoleContract) -> Arc<KeptModule> {
        KeptModule::start(Keeping {
            written: "limiter=@acme/probe",
            ready: ready(probe()),
            contract,
            connecting: Connecting::Refused("listen-fire lends this module no connections yet".to_owned()),
            cache_dir: None,
        })
        .unwrap()
    }

    fn kept() -> Arc<KeptModule> {
        kept_with(runs(Slot::Limiter).unwrap())
    }

    /// The limiter's contract with a deadline short enough for a test to wait it out.
    static SHORT: RoleContract = RoleContract { slot: Slot::Limiter, call_deadline: Duration::from_secs(1) };

    fn asking(method: &str, params: &str) -> String {
        format!(r#"{{"protocolVersion":2,"method":"{method}","params":{params},"settings":{{}}}}"#)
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
    fn a_spin_stops_at_the_deadline_and_a_call_sent_meanwhile_waits_for_that_then_fails_with_it() {
        let kept = kept_with(&SHORT);
        kept.call_blocking(asking("limiter.acquire", "{}")).unwrap();
        let spinning = {
            let kept = kept.clone();
            std::thread::spawn(move || {
                let started = Instant::now();
                (kept.call_blocking(asking("probe.spin", "{}")), started.elapsed())
            })
        };
        std::thread::sleep(Duration::from_millis(200));
        let meanwhile = {
            let kept = kept.clone();
            std::thread::spawn(move || {
                let started = Instant::now();
                (kept.call_blocking(asking("probe.state", "{}")), started.elapsed())
            })
        };
        let (spun, spun_after) = spinning.join().unwrap();
        let (second, second_after) = meanwhile.join().unwrap();
        eprintln!("spin: {spun:?} after {spun_after:?}; second call: {second:?} after {second_after:?}");
        assert_eq!(spun.unwrap_err(), ComponentError::TimedOut(Duration::from_secs(1)));
        assert!(spun_after < Duration::from_secs(3), "stopped after {spun_after:?}");
        assert_eq!(second, Err(ComponentError::Crashed("the instance stopped before it answered".to_owned())), "the call sent while the guest spun was not answered by it");
        assert!(second_after >= Duration::from_millis(500), "the second call was held until the instance was stopped: {second_after:?}");
        assert!(second_after < Duration::from_secs(3), "and then failed with it: {second_after:?}");
        assert_eq!(kept.call_blocking(asking("probe.state", "{}")).unwrap(), r#"{"ok":true,"result":{"grants":0,"opened":false}}"#, "a call after that gets a fresh instance");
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
        let client = SlotClient::kept("limiter", "limiter=@acme/probe", kept_with(&SHORT), &BTreeMap::new()).unwrap();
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
    fn a_kept_module_is_no_process_to_hand_on() {
        let client = SlotClient::kept("limiter", "limiter=@acme/probe", kept(), &BTreeMap::new()).unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        assert_eq!(runtime.block_on(client.hold()).err().unwrap(), "the limiter module limiter=@acme/probe is not a process");
    }

    #[test]
    fn a_file_that_does_not_compile_is_refused_at_start_by_the_modules_name_with_the_error_shown() {
        let refused = KeptModule::start(Keeping {
            written: "limiter=@acme/probe",
            ready: ready(b"\0asm not a component\n\x1b[2K".to_vec()),
            contract: runs(Slot::Limiter).unwrap(),
            connecting: Connecting::Refused("none".to_owned()),
            cache_dir: None,
        })
        .err()
        .unwrap();
        assert!(refused.starts_with("the limiter module limiter=@acme/probe: compiling the component"), "{refused}");
        assert!(!refused.chars().any(char::is_control), "{refused:?}");
    }
}
