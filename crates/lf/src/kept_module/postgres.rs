//! limiter=@lf/postgres (role-modules/limiter-postgres), the built WebAssembly module, kept by this
//! process against a real Postgres. listen-fire sends a kept limiter one call at a time (each
//! through its client's one calling thread, slot_client.rs); the module keeps one connection, and
//! answers a call that arrives while another is in flight at once, with a fixed retryable error.
//!
//! Each test needs `LF_TEST_POSTGRES_URL` naming a throwaway Postgres 16 (its address ends
//! `?sslmode=disable`: the module sends no plain text unless the address says so) and the module
//! built (`corepack pnpm build:component` in role-modules/limiter-postgres). Without the URL it says it is skipped past the
//! test harness's capture; with the URL and no module it fails. psql holds a row, reads
//! `pg_stat_activity`, and cancels or ends the module's session.
//! The tests take turns (`take_turn`): each counts the module's sessions by application name in a
//! database they share.

use std::io::Write;
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use super::*;
use crate::core::Slot;
use crate::json::Js;
use crate::limiter::{Acquire, Bucket, Grant, Limiter, Rate};
use crate::limiter_module::ModuleLimiter;
use crate::slot_client::SlotError;

const APPLICATION: &str = "listen-fire limiter=@lf/postgres";
const HOLDER: &str = "lf-kept-module-postgres-holder";

/// The module's answer to a call that arrives while another is in flight
/// (role-modules/limiter-postgres, lib.rs).
const ONE_CALL_AT_A_TIME: &str = "limiter=@lf/postgres serves one call at a time, and another call is in flight";

static TURN: Mutex<()> = Mutex::new(());

/// A test that panicked while holding the turn must not fail the others for that.
fn take_turn() -> MutexGuard<'static, ()> {
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Written to the process's own stderr, not through `eprintln!`, which the harness captures from a
/// passing test: a run without a database must not read as a pass.
fn skipped(why: &str) {
    let _ = writeln!(std::io::stderr(), "skipped: {why}");
}

fn database() -> Option<String> {
    let url = std::env::var("LF_TEST_POSTGRES_URL").ok().filter(|url| !url.is_empty());
    if url.is_none() {
        skipped("LF_TEST_POSTGRES_URL is not set (a throwaway Postgres 16)");
    }
    url
}

fn psql(url: &str, sql: &str) -> String {
    let out = Command::new("psql").args([url, "-X", "-q", "-A", "-t", "-v", "ON_ERROR_STOP=1", "-c", sql]).output().expect("psql runs");
    assert!(out.status.success(), "psql: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// A psql session holding a row in a transaction it has not committed.
struct Holder {
    psql: Child,
}

impl Holder {
    fn hold(url: &str, row: &str) -> Holder {
        let mut psql = Command::new("psql").args([url, "-X", "-q", "-v", "ON_ERROR_STOP=1"]).env("PGAPPNAME", HOLDER).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().expect("psql runs");
        let stdin = psql.stdin.as_mut().expect("psql's stdin is piped");
        writeln!(stdin, "begin; {row}").unwrap();
        let started = Instant::now();
        while psql_count(url, &format!("application_name = '{HOLDER}' and state = 'idle in transaction'")) != 1 {
            assert!(started.elapsed() < Duration::from_secs(10), "the holder did not take the row");
            std::thread::sleep(Duration::from_millis(20));
        }
        Holder { psql }
    }

    fn commit(mut self) {
        let mut stdin = self.psql.stdin.take().expect("psql's stdin is piped");
        writeln!(stdin, "commit;").unwrap();
        drop(stdin);
        assert!(self.psql.wait().unwrap().success(), "the holder's commit");
    }
}

fn psql_count(url: &str, of_activity: &str) -> usize {
    psql(url, &format!("select count(*) from pg_stat_activity where {of_activity}")).parse().unwrap()
}

/// The backend pids of the module's sessions.
fn module_sessions(url: &str) -> Vec<String> {
    psql(url, &format!("select pid from pg_stat_activity where application_name = '{APPLICATION}' order by pid")).lines().map(str::to_owned).collect()
}

/// The module, kept as `listen-fire` keeps an installed limiter, lent the address of `url`.
fn kept_postgres(url: &str, schema: &str) -> SlotClient {
    let wasm = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../role-modules/limiter-postgres/dist/limiter-postgres.wasm");
    let bytes = std::fs::read(&wasm).unwrap_or_else(|e| panic!("{} is not built (`corepack pnpm build:component` in role-modules/limiter-postgres): {e}", wasm.display()));
    let ready = crate::installed::Ready {
        wasm: PathBuf::from("limiter-postgres.wasm"),
        reaches: Vec::new(),
        reaches_any_host: None,
        address_field: None,
        capabilities: vec![crate::capabilities::Capability::Connect],
        checked: crate::installed::Checked { bytes, checksum: String::new() },
    };
    let kept = KeptModule::start(Keeping {
        written: "limiter=@lf/postgres",
        ready,
        contract: crate::role_contract::runs(Slot::Limiter).unwrap(),
        connecting: Connecting::Refused(LENDS_NO_CONNECTIONS.to_owned()),
        cache_dir: None,
        base_url_override: None,
        asking_models: module_component::AskingModels::Refused(crate::kept_module::MODELS_NOT_LENT.to_owned()),
        withholding: None,
    })
    .unwrap();
    let module = crate::module_name::ModuleName::parse("limiter=@lf/postgres").unwrap();
    let fields: BTreeMap<String, String> = [("url", url), ("schema", schema)].into_iter().map(|(k, v)| (k.to_owned(), v.to_owned())).collect();
    let lends = Lends::AfterManifest { project_root: PathBuf::from("/") };
    SlotClient::kept(crate::slot_client::KeptReaching { module: &module, slot: Slot::Limiter, kept, fields: &fields, entry: crate::core::InstallEntry::Missing, lends, hosts: None }).unwrap()
}

fn fresh_schema() -> String {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos();
    format!("lf_limiter_test_kept_{}_{nanos}", std::process::id())
}

fn limit(key: &str, calls: u64) -> Bucket {
    Bucket { key: key.into(), rate: Some(Rate { calls, per_ms: 1_000, burst: None }), concurrent: None }
}

fn acquire_on(limit: &Bucket) -> Acquire {
    Acquire { key: "caller".into(), cost: 1, limits: vec![limit.clone()], hold_ms: 60_000 }
}

/// One acquire, sent straight to the kept copy rather than through the client's calling thread,
/// so that two can overlap.
async fn acquire_straight(client: &SlotClient, request: &Acquire) -> Result<Js, SlotError> {
    client.call_async_coded("limiter.acquire", crate::limiter_module::acquire_params(request)).await
}

fn granted(answer: &Result<Js, SlotError>) -> bool {
    matches!(answer, Ok(answer) if answer.get("granted") == Some(&Js::Bool(true)))
}

/// Two acquires forced to overlap in one kept copy: the first waits on a row a test session holds
/// (the module's lock wait is 500 ms), the second is sent 150 ms into it. The second is answered
/// at once with the fixed retryable error, the first as usual (a refusal naming when to ask again),
/// nothing traps, and the call after both is served.
#[test]
fn a_call_that_arrives_while_another_is_in_flight_is_answered_at_once_that_the_module_serves_one_at_a_time_needs_lf_test_postgres_url() {
    let _turn = take_turn();
    let Some(url) = database() else { return };
    let schema = fresh_schema();
    let client = kept_postgres(&url, &schema);
    let (held, free) = (limit("held", 600), limit("free", 1_000));
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    for limit in [&held, &free] {
        let first = runtime.block_on(acquire_straight(&client, &acquire_on(limit)));
        assert!(granted(&first), "the first acquire on {}: {first:?}", limit.key);
    }

    let sessions = module_sessions(&url);
    let holder = Holder::hold(&url, &format!(r#"select 1 from "{schema}".limits where key = 'held' for update;"#));
    let sent = Instant::now();
    let ((first, first_took), (second, second_took)) = runtime.block_on(async {
        let first = async {
            let answer = acquire_straight(&client, &acquire_on(&held)).await;
            (answer, sent.elapsed())
        };
        let second = async {
            tokio::time::sleep(Duration::from_millis(150)).await;
            let answer = acquire_straight(&client, &acquire_on(&free)).await;
            (answer, sent.elapsed())
        };
        tokio::join!(first, second)
    });
    holder.commit();
    let after = runtime.block_on(acquire_straight(&client, &acquire_on(&free)));
    let sessions_after = module_sessions(&url);
    drop(client);
    psql(&url, &format!(r#"drop schema if exists "{schema}" cascade"#));

    eprintln!("first {first:?} after {first_took:?}; second {second:?} after {second_took:?}; the call after both {after:?}");
    let first = first.expect("the first call is answered as usual");
    assert_eq!(first.get("granted"), Some(&Js::Bool(false)), "the first call waited on the held row and was refused: {}", first.to_json());
    assert!(matches!(first.get("retryAfterMs"), Some(Js::Num(_))), "the refusal names how long until it asks again: {}", first.to_json());
    let second = second.expect_err("the second call is refused");
    assert_eq!((second.code.as_str(), second.message.as_str()), ("module_error", ONE_CALL_AT_A_TIME));
    assert!(second_took < first_took, "the second call was answered while the first was in flight ({second_took:?}, the first {first_took:?})");
    assert!(granted(&after), "the call after both: {after:?}");
    assert_eq!(sessions_after, sessions, "the same database session after the first call's lock timeout");
}

/// The module's one connection is the same database session from call to call; a statement the
/// server cancels (SQLSTATE 57014, as a statement timeout ends) leaves it in use; a session the
/// server ends fails the call that meets it, and the next call opens a new one.
#[test]
fn the_one_connection_is_kept_across_calls_and_opened_again_after_it_is_lost_needs_lf_test_postgres_url() {
    let _turn = take_turn();
    let Some(url) = database() else { return };
    let schema = fresh_schema();
    let client = kept_postgres(&url, &schema);
    let (held, free) = (limit("held", 600), limit("free", 1_000));
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let ask = |limit: &Bucket| runtime.block_on(acquire_straight(&client, &acquire_on(limit)));

    let mut sessions = Vec::new();
    for limit in [&held, &free, &free] {
        let answer = ask(limit);
        assert!(granted(&answer), "{answer:?}");
        sessions.push(module_sessions(&url));
    }
    let first = sessions[0].clone();
    assert_eq!(first.len(), 1, "one session: {first:?}");
    assert!(sessions.iter().all(|seen| *seen == first), "the same session each call: {sessions:?}");

    // The acquire waits on the held row for up to 500 ms; its statement is cancelled meanwhile. A
    // cancel that lands after the wait ends is missed, and tried again.
    let mut cancelled = None;
    for _ in 0..5 {
        let holder = Holder::hold(&url, &format!(r#"select 1 from "{schema}".limits where key = 'held' for update;"#));
        let answer = std::thread::scope(|scope| {
            let asking = scope.spawn(|| ask(&held));
            let started = Instant::now();
            while started.elapsed() < Duration::from_millis(400) {
                let waiting = psql(&url, &format!("select pid from pg_stat_activity where application_name = '{APPLICATION}' and wait_event_type = 'Lock'"));
                if !waiting.is_empty() {
                    psql(&url, &format!("select pg_cancel_backend({waiting})"));
                    break;
                }
            }
            asking.join().unwrap()
        });
        holder.commit();
        if answer.is_err() {
            cancelled = Some(answer);
            break;
        }
    }
    let cancelled = cancelled.expect("a cancel landed within five tries").unwrap_err();
    eprintln!("cancelled: {} {}", cancelled.code, cancelled.message);
    assert_eq!(cancelled.code, "module_error", "{}", cancelled.message);
    assert!(cancelled.message.contains("SQLSTATE 57014"), "{}", cancelled.message);
    let answer = ask(&free);
    assert!(granted(&answer), "after the cancel: {answer:?}");
    assert_eq!(module_sessions(&url), first, "the same session after a cancelled statement");

    psql(&url, &format!("select pg_terminate_backend({})", first[0]));
    let mut met = Vec::new();
    let served = loop {
        let answer = ask(&free);
        if granted(&answer) {
            break answer;
        }
        met.push(answer);
        assert!(met.len() < 2, "the connection was not opened again: {met:?}");
    };
    let opened = module_sessions(&url);
    drop(client);
    psql(&url, &format!(r#"drop schema if exists "{schema}" cascade"#));
    eprintln!("lost: met {met:?}, then {served:?} on session {opened:?} (was {first:?})");
    // The module answers a lost connection as `transport`; the host keeps that code for its own
    // faults, so a module's arrives as `module_error` (SlotError::of_the_module). The text without
    // "refused a statement" says the module took the session as gone, not the statement as refused.
    assert!(
        met.iter().all(|answer| matches!(answer, Err(error) if error.code == "module_error" && error.message.starts_with("the database: ") && error.message.contains("SQLSTATE 57P01"))),
        "the call that met the lost session: {met:?}"
    );
    assert_eq!(opened.len(), 1, "one session: {opened:?}");
    assert_ne!(opened, first, "a new session after the old one ended");
}

/// Many acquires asked at once from many threads of one process, as a run's steps ask: they queue
/// in the host (one calling thread per client), and each is answered; none traps.
#[test]
fn many_acquires_asked_at_once_in_one_process_are_each_answered_needs_lf_test_postgres_url() {
    let _turn = take_turn();
    let Some(url) = database() else { return };
    let schema = fresh_schema();
    let limiter = ModuleLimiter::reach(kept_postgres(&url, &schema));
    let limits = [limit("one", 100), limit("two", 100_000)];
    let asking_together = std::sync::Barrier::new(8);
    let answers: Vec<Result<Grant, crate::limiter::LimiterError>> = std::thread::scope(|scope| {
        let askers: Vec<_> = (0..8).map(|n| {
            let (limiter, request, asking_together) = (&limiter, acquire_on(&limits[n % 2]), &asking_together);
            scope.spawn(move || {
                asking_together.wait();
                (0..25).map(|_| limiter.acquire(&request)).collect::<Vec<_>>()
            })
        }).collect();
        askers.into_iter().flat_map(|asker| asker.join().unwrap()).collect()
    });
    drop(limiter);
    psql(&url, &format!(r#"drop schema if exists "{schema}" cascade"#));
    let failed: Vec<&crate::limiter::LimiterError> = answers.iter().filter_map(|answer| answer.as_ref().err()).collect();
    let granted = answers.iter().filter(|answer| matches!(answer, Ok(Grant::Granted { .. }))).count();
    eprintln!("many at once: {} answers, {granted} granted, {} failed, first failure {:?}", answers.len(), failed.len(), failed.first());
    assert_eq!(answers.len(), 200);
    assert!(failed.is_empty(), "failed: {:?}", failed.first());
    assert!(granted >= 100, "every acquire on the limit of 100,000 a second is granted: {granted}");
}

/// The time one acquire takes through the client's calling thread, as a run asks it: printed, so a
/// slowdown shows. Asserts only that each is granted.
#[test]
fn one_acquire_on_a_kept_copy_takes_needs_lf_test_postgres_url() {
    let _turn = take_turn();
    let Some(url) = database() else { return };
    let schema = fresh_schema();
    let limiter = ModuleLimiter::reach(kept_postgres(&url, &schema));
    let request = acquire_on(&limit("timed", 1_000_000));
    let mut took = Vec::new();
    for asked in 0..220 {
        let started = Instant::now();
        let answer = limiter.acquire(&request);
        // The first twenty open the connection and set the schema up.
        if asked >= 20 {
            took.push(started.elapsed());
        }
        assert!(matches!(answer, Ok(Grant::Granted { .. })), "{answer:?}");
    }
    drop(limiter);
    psql(&url, &format!(r#"drop schema if exists "{schema}" cascade"#));
    took.sort();
    let mean = took.iter().sum::<Duration>() / u32::try_from(took.len()).unwrap();
    let _ = writeln!(std::io::stderr(), "one acquire over {} calls: mean {mean:?}, median {:?}, 95th {:?}, most {:?}", took.len(), took[took.len() / 2], took[took.len() * 95 / 100], took[took.len() - 1]);
}
