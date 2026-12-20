// Module state lent to a component (tests/fixture/keeper) through the handle
// the host makes for each call, on the runtime listen-fire itself uses: one
// thread, a `LocalSet`, the module held in an `Rc`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use module_component::{
    Calling, ComponentError, ComponentModule, Lending, Loading, Reaches, StateAccess, StateAt, StateEntry, StateError, StatePage, StatePlace, StateStore, Swap,
};

/// Builds a fixture once per test binary, with module-kit's tools.
fn built(script: &'static str, once: &'static OnceLock<PathBuf>) -> PathBuf {
    once.get_or_init(|| {
        let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(script);
        let output = Command::new("node")
            .arg(&script)
            .output()
            .unwrap_or_else(|e| panic!("running `node {}` (needs Node and `pnpm install`): {e}", script.display()));
        assert!(output.status.success(), "`node {}` failed:\n{}", script.display(), String::from_utf8_lossy(&output.stderr));
        PathBuf::from(String::from_utf8(output.stdout).unwrap().trim())
    })
    .clone()
}

fn keeper_wasm() -> PathBuf {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    built("tests/fixture/keeper/build.mjs", &BUILT)
}

fn hello_wasm() -> PathBuf {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    built("tests/fixture/hello/build.mjs", &BUILT)
}

fn on_listen_fire_runtime<F: Future>(future: F) -> F::Output {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    tokio::task::LocalSet::new().block_on(&runtime, future)
}

/// Module state in memory, each key with the place it was first written at.
#[derive(Default)]
struct Memory {
    kept: Mutex<HashMap<(StateAt, String), (u64, String)>>,
    places: AtomicU64,
    /// How long a `get` holds the thread it runs on.
    slow_get: Option<Duration>,
    /// How many times any method was called.
    asked: AtomicU64,
    /// How many `get`s are under way now, and the most there ever were at once.
    in_store: AtomicU64,
    most_in_store: AtomicU64,
    /// What every `get` answers instead of a value, when set.
    fails: Option<StateError>,
}

impl Memory {
    fn slow(get: Duration) -> Self {
        Self { slow_get: Some(get), ..Self::default() }
    }

    /// Every (state id, key, value), oldest first.
    fn held(&self) -> Vec<(String, String, String)> {
        let kept = self.kept.lock().unwrap();
        let mut held: Vec<_> = kept.iter().map(|((at, key), (place, value))| (*place, at.state_id.clone(), key.clone(), value.clone())).collect();
        held.sort();
        held.into_iter().map(|(_, state, key, value)| (state, key, value)).collect()
    }
}

impl StateStore for Memory {
    fn get(&self, at: &StateAt, key: &str) -> Result<Option<String>, StateError> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        let now = self.in_store.fetch_add(1, Ordering::SeqCst) + 1;
        self.most_in_store.fetch_max(now, Ordering::SeqCst);
        if let Some(slow) = self.slow_get {
            std::thread::sleep(slow);
        }
        self.in_store.fetch_sub(1, Ordering::SeqCst);
        if let Some(error) = &self.fails {
            return Err(error.clone());
        }
        Ok(self.kept.lock().unwrap().get(&(at.clone(), key.to_owned())).map(|(_, value)| value.clone()))
    }

    fn set(&self, at: &StateAt, key: &str, value: &str) -> Result<(), StateError> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        let place = self.places.fetch_add(1, Ordering::Relaxed);
        let mut kept = self.kept.lock().unwrap();
        let entry = kept.entry((at.clone(), key.to_owned())).or_insert((place, String::new()));
        entry.1 = value.to_owned();
        Ok(())
    }

    fn delete(&self, at: &StateAt, key: &str) -> Result<(), StateError> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        self.kept.lock().unwrap().remove(&(at.clone(), key.to_owned()));
        Ok(())
    }

    fn entries(&self, at: &StateAt, prefix: &str, after: Option<&str>) -> Result<StatePage, StateError> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        let after: Option<u64> = after.map(|after| after.parse().map_err(|_| StateError::Refused(format!("{after:?} is not a cursor")))).transpose()?;
        let kept = self.kept.lock().unwrap();
        let mut found: Vec<_> = kept
            .iter()
            .filter(|((there, key), (place, _))| there == at && key.starts_with(prefix) && after.is_none_or(|after| *place > after))
            .map(|((_, key), (place, value))| (*place, StateEntry { key: key.clone(), value: value.clone() }))
            .collect();
        found.sort_by_key(|(place, _)| *place);
        Ok(StatePage { entries: found.into_iter().map(|(_, entry)| entry).collect(), next: None })
    }

    fn compare_and_set(&self, at: &StateAt, change: Swap<'_>) -> Result<bool, StateError> {
        let present = self.get(at, change.key)?;
        if present.as_deref() != change.expected {
            return Ok(false);
        }
        self.set(at, change.key, change.value).map(|()| true)
    }
}

fn at(state_id: &str) -> StateAt {
    StateAt { state_id: state_id.to_owned(), module: "@lf/keeper".to_owned() }
}

fn place(store: &Arc<Memory>, state_id: &str) -> StatePlace {
    StatePlace { store: store.clone(), at: at(state_id) }
}

fn read_write(store: &Arc<Memory>, state_id: &str) -> Lending {
    Lending { state: StateAccess::ReadWrite(place(store, state_id)), run: None }
}

fn keeper(loading: Loading) -> Rc<ComponentModule> {
    Rc::new(ComponentModule::load(&keeper_wasm(), loading).unwrap())
}

fn loading() -> Loading {
    Loading::new(Reaches::default(), declares_state_and_files())
}

async fn call(module: &ComponentModule, envelope: &str, lending: Lending) -> Result<String, ComponentError> {
    let calling = Calling { tenant: "t", envelope: envelope.as_bytes(), header: None, lending, files: module_component::FilesLending::not_lent("records.list"), limits: module_component::RequestLimits::NotCounted, lent: None };
    module.call_with(calling).await.map(|answer| String::from_utf8(answer).unwrap())
}

const ENDED: &str = "this call has ended";

#[test]
fn a_component_that_keeps_state_says_so_and_one_that_does_not_does_not() {
    let (keeper_wasm, hello_wasm) = (keeper_wasm(), hello_wasm());
    on_listen_fire_runtime(async {
        assert!(ComponentModule::load(&keeper_wasm, loading()).unwrap().capabilities().call_handle);
        assert!(!ComponentModule::load(&hello_wasm, loading()).unwrap().capabilities().call_handle);
        let bytes = std::fs::read(&keeper_wasm).unwrap();
        assert!(module_component::capabilities_of(&bytes, None).unwrap().call_handle);
    });
}

#[test]
fn a_store_that_fails_tells_the_module_only_that_it_failed_and_the_host_its_error() {
    keeper_wasm();
    on_listen_fire_runtime(async {
        let module = keeper(loading());
        let get = r#"{"op":"get","key":"k"}"#;
        let failing = Arc::new(Memory { fails: Some(StateError::Failed("could not reach 10.1.2.3:5432 for the key k".into())), ..Memory::default() });
        assert_eq!(call(&module, get, read_write(&failing, "s")).await.unwrap(), format!("err:{}", module_component::STORE_FAILED));
        assert_eq!(module_component::STORE_FAILED, "the module state store failed");
        let logged = module.take_logs();
        assert_eq!(logged, [module_component::LogLine { level: "error".into(), message: "the module state store failed: could not reach 10.1.2.3:5432 for the key k".into() }]);
        // A refusal is the module's to read, as the store wrote it, and nothing is logged.
        let refusing = Arc::new(Memory { fails: Some(StateError::Refused("this state would hold too much".into())), ..Memory::default() });
        assert_eq!(call(&module, get, read_write(&refusing, "s")).await.unwrap(), "err:this state would hold too much");
        assert_eq!(module.take_logs(), []);
    });
}

#[test]
fn two_calls_at_once_each_reach_only_their_own_state() {
    keeper_wasm();
    on_listen_fire_runtime(async {
        let store = Arc::new(Memory::default());
        let module = keeper(loading());
        let caller = |state: &'static str| {
            let (module, store) = (module.clone(), store.clone());
            let envelope = format!(r#"{{"op":"set-get","key":"k","value":"\"value of {state}\"","pauseMs":300}}"#);
            tokio::task::spawn_local(async move { call(&module, &envelope, read_write(&store, state)).await })
        };
        let (one, two) = (caller("one"), caller("two"));
        assert_eq!(one.await.unwrap().unwrap(), r#"ok|ok:"value of one""#);
        assert_eq!(two.await.unwrap().unwrap(), r#"ok|ok:"value of two""#);
        // Which of two calls at once writes first is not fixed, so the order they were kept in is not compared.
        let mut held = store.held();
        held.sort();
        assert_eq!(held, vec![("one".into(), "k".into(), r#""value of one""#.into()), ("two".into(), "k".into(), r#""value of two""#.into())]);
    });
}

#[test]
fn a_call_lent_state_to_read_reads_it_and_is_refused_writes_with_the_lenders_text() {
    keeper_wasm();
    on_listen_fire_runtime(async {
        let store = Arc::new(Memory::default());
        store.set(&at("r"), "k", r#""stored""#).unwrap();
        let module = keeper(loading());
        let refused = "module state is read only in a \"describe\" call";
        let reading = || Lending { state: StateAccess::Read { place: place(&store, "r"), writes_refused: refused.to_owned() }, run: None };
        assert_eq!(call(&module, r#"{"op":"get","key":"k"}"#, reading()).await.unwrap(), r#"ok:"stored""#);
        assert_eq!(call(&module, r#"{"op":"set","key":"k","value":"\"changed\""}"#, reading()).await.unwrap(), format!("err:{refused}"));
        // A write the module could make by any other method is refused alike, and changes nothing.
        assert_eq!(call(&module, r#"{"op":"delete","key":"k"}"#, reading()).await.unwrap(), format!("err:{refused}"));
        let swap = r#"{"op":"cas","key":"k","expected":"\"stored\"","value":"\"swapped\""}"#;
        assert_eq!(call(&module, swap, reading()).await.unwrap(), format!("err:{refused}"));
        assert_eq!(store.held(), vec![("r".into(), "k".into(), r#""stored""#.into())]);
        // The same swap under a lending that writes goes through: the refusal above is the access, not the call.
        assert_eq!(call(&module, swap, read_write(&store, "r")).await.unwrap(), "ok:true");
        assert_eq!(store.held(), vec![("r".into(), "k".into(), r#""swapped""#.into())]);
    });
}

#[test]
fn a_call_lent_no_state_is_answered_the_lenders_text() {
    keeper_wasm();
    on_listen_fire_runtime(async {
        let module = keeper(loading());
        let refused = "module state is not lent to a \"checkInbound\" call";
        assert_eq!(call(&module, r#"{"op":"get","key":"k"}"#, Lending::refusing(refused)).await.unwrap(), format!("err:{refused}"));
        assert_eq!(module.call("t", br#"{"op":"get","key":"k"}"#).await.unwrap(), b"err:this call lends no module state");
    });
}

#[test]
fn a_call_may_make_a_thousand_writes_and_no_more() {
    keeper_wasm();
    on_listen_fire_runtime(async {
        let store = Arc::new(Memory::default());
        let module = keeper(loading());
        let answer = call(&module, r#"{"op":"writes","n":1001}"#, read_write(&store, "w")).await.unwrap();
        assert_eq!(answer, "wrote 1000|err:this call made 1000 writes to module state, the most one call may");
        assert_eq!(store.held().len(), 1000);
    });
}

#[test]
fn a_call_past_its_deadline_writes_nothing_after_it() {
    keeper_wasm();
    on_listen_fire_runtime(async {
        let store = Arc::new(Memory::default());
        let module = keeper(Loading { call_deadline: Duration::from_secs(1), ..loading() });
        let late = r#"{"op":"late-set","key":"late","afterMs":1500,"answerAfterMs":3000}"#;
        assert_eq!(call(&module, late, read_write(&store, "l")).await, Err(ComponentError::TimedOut(Duration::from_secs(1))));
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert_eq!(store.held(), vec![]);
        // Its copy was stopped at the deadline (E17), so the late write never ran.
        let logs = module.take_logs();
        assert!(!logs.iter().any(|line| line.message.starts_with("late-set late")), "{logs:?}");
    });
}

/// E18: two calls run past their deadline while a neighbour is in flight on the same copy. The copy takes
/// no new call but is left to its neighbour: the first late call's code wakes during that drain and runs,
/// and its write is refused because its call has ended. The neighbour answers, the copy is stopped as it
/// does, and the second late call's code, due after that, never runs.
#[test]
fn a_late_write_during_the_drain_is_refused_and_none_runs_after_the_copy_is_stopped() {
    keeper_wasm();
    on_listen_fire_runtime(async {
        let store = Arc::new(Memory::default());
        let module = keeper(Loading { call_deadline: Duration::from_secs(3), ..loading() });
        call(&module, r#"{"op":"echo"}"#, read_write(&store, "w")).await.unwrap();
        let started = Instant::now();
        let spawn = |envelope: &'static str, state: &'static str| {
            let (module, store) = (module.clone(), store.clone());
            tokio::task::spawn_local(async move { call(&module, envelope, read_write(&store, state)).await })
        };
        // Due during the drain, 0.45 s past its call's deadline and about 0.45 s before the neighbour answers
        // (about 3.9 s in, 0.6 s within its own deadline); and after the copy is stopped.
        let late = spawn(r#"{"op":"late-set","key":"late","afterMs":3450,"answerAfterMs":8000}"#, "l");
        let later = spawn(r#"{"op":"late-set","key":"later","afterMs":6000,"answerAfterMs":8000}"#, "l");
        tokio::time::sleep(Duration::from_millis(1_500)).await;
        let neighbour = spawn(r#"{"op":"set-get","key":"n","value":"1","pauseMs":2400}"#, "n");
        assert_eq!(late.await.unwrap(), Err(ComponentError::TimedOut(Duration::from_secs(3))));
        assert_eq!(later.await.unwrap(), Err(ComponentError::TimedOut(Duration::from_secs(3))));
        assert_eq!(neighbour.await.unwrap().unwrap(), "ok|ok:1", "the neighbour was left to answer");
        let drained = started.elapsed();
        tokio::time::sleep(Duration::from_secs(8).saturating_sub(started.elapsed()) + Duration::from_millis(300)).await;
        let logs: Vec<String> = module.take_logs().into_iter().map(|line| line.message).filter(|message| message.starts_with("late-set")).collect();
        eprintln!("the neighbour answered {drained:?} in; late lines: {logs:?}; alive: {:?}", module.instances());
        assert_eq!(logs, vec![format!("late-set late: err:{ENDED}")], "the late write due during the drain ran and was refused; the one due after never ran");
        assert_eq!(store.held(), vec![("n".into(), "n".into(), "1".into())]);
        assert_eq!(module.instances().alive, 0, "the copy was stopped as its last call ended");
    });
}

#[test]
fn a_handle_used_after_its_call_answered_is_refused() {
    keeper_wasm();
    on_listen_fire_runtime(async {
        let store = Arc::new(Memory::default());
        let module = keeper(loading());
        let late = r#"{"op":"late-set","key":"late","afterMs":300}"#;
        assert_eq!(call(&module, late, read_write(&store, "l")).await.unwrap(), "answered");
        tokio::time::sleep(Duration::from_millis(800)).await;
        assert_eq!(store.held(), vec![]);
        let logs = module.take_logs();
        assert!(logs.iter().any(|line| line.message == format!("late-set late: err:{ENDED}")), "{logs:?}");
    });
}

#[test]
fn a_slow_store_delays_only_the_call_that_reads_through_it() {
    keeper_wasm();
    on_listen_fire_runtime(async {
        let slow = Arc::new(Memory::slow(Duration::from_secs(2)));
        let (module, other) = (keeper(loading()), keeper(loading()));
        for second in [module.clone(), other] {
            let reading = {
                let (module, slow) = (module.clone(), slow.clone());
                tokio::task::spawn_local(async move { call(&module, r#"{"op":"get","key":"k"}"#, read_write(&slow, "s")).await })
            };
            // Timed from here: a store holding the runtime's thread would hold this pause too.
            let started = Instant::now();
            // The slow read is under way before the second call starts.
            tokio::time::sleep(Duration::from_millis(200)).await;
            assert_eq!(call(&second, r#"{"op":"echo"}"#, Lending::refusing("none")).await.unwrap(), "echo");
            assert!(started.elapsed() < Duration::from_secs(1), "the second call took {:?}", started.elapsed());
            assert_eq!(reading.await.unwrap().unwrap(), "ok:(unset)");
        }
    });
}

#[test]
fn a_kept_handle_meets_the_hosts_check_and_never_reaches_a_later_calls_state() {
    keeper_wasm();
    on_listen_fire_runtime(async {
        let store = Arc::new(Memory::default());
        let module = keeper(loading());
        assert_eq!(call(&module, r#"{"op":"keep"}"#, read_write(&store, "kept")).await.unwrap(), "kept");
        let refused = format!("err:{ENDED}|err:{ENDED}");
        assert_eq!(call(&module, r#"{"op":"use-kept"}"#, read_write(&store, "two")).await.unwrap(), refused);
        assert_eq!(store.held(), vec![]);
        // A third call is open while the kept handle is used again.
        let third = {
            let (module, store) = (module.clone(), store.clone());
            let envelope = r#"{"op":"set-get","key":"k","value":"\"value of three\"","pauseMs":300}"#;
            tokio::task::spawn_local(async move { call(&module, envelope, read_write(&store, "three")).await })
        };
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(call(&module, r#"{"op":"use-kept"}"#, Lending::refusing("none")).await.unwrap(), refused);
        assert_eq!(third.await.unwrap().unwrap(), r#"ok|ok:"value of three""#);
        assert_eq!(store.held(), vec![("three".into(), "k".into(), r#""value of three""#.into())]);
    });
}

#[test]
fn an_oversize_key_or_value_is_refused_before_the_store_is_asked() {
    keeper_wasm();
    on_listen_fire_runtime(async {
        let store = Arc::new(Memory::default());
        let module = keeper(loading());
        let key = "k".repeat(513);
        let get = format!(r#"{{"op":"get","key":"{key}"}}"#);
        assert_eq!(call(&module, &get, read_write(&store, "o")).await.unwrap(), "err:a module state key is 1 to 512 bytes; this one is 513");
        // A JSON text of 262,145 bytes: the quotes and 262,143 letters.
        let value = format!(r#"\"{}\""#, "v".repeat(262_143));
        let set = format!(r#"{{"op":"set","key":"big","value":"{value}"}}"#);
        assert_eq!(
            call(&module, &set, read_write(&store, "o")).await.unwrap(),
            "err:the value of \"big\" is 262145 bytes; a module state value may be at most 262144 bytes"
        );
        let swap = format!(r#"{{"op":"cas","key":"big","expected":"{value}","value":"1"}}"#);
        assert_eq!(
            call(&module, &swap, read_write(&store, "o")).await.unwrap(),
            "err:the expected value of \"big\" is 262145 bytes; a module state value may be at most 262144 bytes"
        );
        assert_eq!(store.asked.load(Ordering::SeqCst), 0);
    });
}

#[test]
fn a_call_may_make_ten_thousand_reads_and_no_more() {
    keeper_wasm();
    on_listen_fire_runtime(async {
        let store = Arc::new(Memory::default());
        let module = keeper(loading());
        let answer = call(&module, r#"{"op":"reads","n":10001}"#, read_write(&store, "r")).await.unwrap();
        assert_eq!(answer, "read 10000|err:this call made 10000 reads of module state, the most one call may");
        assert_eq!(store.asked.load(Ordering::SeqCst), 10_000);
    });
}

#[test]
fn forty_reads_started_at_once_take_turns_in_the_store() {
    keeper_wasm();
    on_listen_fire_runtime(async {
        let slow = Arc::new(Memory::slow(Duration::from_millis(50)));
        let module = keeper(loading());
        let answer = call(&module, r#"{"op":"at-once","n":40,"key":"k"}"#, read_write(&slow, "a")).await.unwrap();
        assert_eq!(answer, vec!["ok:(unset)"; 40].join(","));
        assert_eq!(slow.asked.load(Ordering::SeqCst), 40);
        let most = slow.most_in_store.load(Ordering::SeqCst);
        assert!(most > 1, "the reads never overlapped, so nothing here waited its turn");
        assert!(most <= module_component::IN_FLIGHT_PER_CALL as u64, "{most} in the store at once");
        // The process's own cap on module state calls in the blocking pool is the lower one.
        assert!(most <= module_component::BLOCKING_AT_ONCE as u64, "{most} in the store at once");
    });
}

#[test]
fn a_call_with_more_than_256_reads_waiting_is_refused_at_once_and_leaks_no_place() {
    keeper_wasm();
    on_listen_fire_runtime(async {
        let slow = Arc::new(Memory::slow(Duration::from_millis(20)));
        let module = keeper(Loading { call_deadline: Duration::from_secs(60), ..loading() });
        let waiting = module_component::WAITING_PER_CALL;
        let started = module_component::IN_FLIGHT_PER_CALL + waiting + 5;
        let at_once = format!(r#"{{"op":"at-once","n":{started},"key":"k"}}"#);
        let answer = call(&module, &at_once, read_write(&slow, "w")).await.unwrap();
        let answers: Vec<&str> = answer.split(',').collect();
        let refused = "err:more than 256 module state calls are waiting in this call";
        assert_eq!(answers.iter().filter(|answer| **answer == refused).count(), 5);
        assert_eq!(answers.iter().filter(|answer| **answer == "ok:(unset)").count(), started - 5);
        assert_eq!(slow.asked.load(Ordering::SeqCst) as usize, started - 5);
        // A place leaked by a refused or finished call would refuse this one.
        let again = format!(r#"{{"op":"at-once","n":{},"key":"k"}}"#, module_component::IN_FLIGHT_PER_CALL + waiting);
        let answer = call(&module, &again, read_write(&slow, "w2")).await.unwrap();
        assert_eq!(answer, vec!["ok:(unset)"; module_component::IN_FLIGHT_PER_CALL + waiting].join(","));
    });
}

#[test]
fn reads_waiting_their_turn_when_the_call_ends_never_reach_the_store() {
    keeper_wasm();
    on_listen_fire_runtime(async {
        let slow = Arc::new(Memory::slow(Duration::from_millis(1500)));
        let module = keeper(Loading { call_deadline: Duration::from_secs(1), ..loading() });
        let at_once = r#"{"op":"at-once","n":40,"key":"k"}"#;
        assert_eq!(call(&module, at_once, read_write(&slow, "t")).await, Err(ComponentError::TimedOut(Duration::from_secs(1))));
        // Each read holds the store for longer than the call's time limit, so
        // the reads in the store now are the first the process let in.
        let at_limit = slow.asked.load(Ordering::SeqCst);
        assert!(at_limit <= module_component::BLOCKING_AT_ONCE as u64, "{at_limit} reads in the store at once");
        // Long enough for every read that had begun to end, and for any that waited to be let in.
        tokio::time::sleep(Duration::from_secs(5)).await;
        let after = slow.asked.load(Ordering::SeqCst) - at_limit;
        assert_eq!(after, 0, "{after} reads reached the store after the call ended");
        assert_eq!(slow.in_store.load(Ordering::SeqCst), 0);
    });
}

#[test]
fn the_adapter_export_a_component_offers_is_read_from_its_bytes() {
    let hello = std::fs::read(hello_wasm()).unwrap();
    assert_eq!(module_component::adapter_export_of(&hello, None).unwrap(), Some("lf:module/adapter@0.1.0"));
    let keeper = std::fs::read(keeper_wasm()).unwrap();
    assert_eq!(module_component::adapter_export_of(&keeper, None).unwrap(), Some("lf:module/scoped-adapter@0.1.0"));
    assert!(module_component::adapter_export_of(b"not wasm", None).is_err());
}

/// The package declares state and files: each call is lent what its lending carries.
fn declares_state_and_files() -> module_component::Declared {
    module_component::Declared { state: module_component::Declaration::Declared, files: module_component::Declaration::Declared }
}
