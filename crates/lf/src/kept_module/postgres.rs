//! limiter=@lf/postgres (role-modules/limiter-postgres), the built WebAssembly module, kept by this
//! process and called from many tasks at once against a real Postgres: one instance, one pool of 8
//! connections, which `--contract-limiter-slot` never fills (it asks one call at a time).
//!
//! Each test returns at once, saying so, unless `LF_TEST_POSTGRES_URL` names a throwaway Postgres
//! 16 and the module is built (`node role-modules/limiter-postgres/build.mjs`). psql only holds a
//! row and reads `pg_stat_activity`, as the trial did.

use std::io::Write;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::*;
use crate::core::Slot;
use crate::json::Js;
use crate::limiter::{Acquire, Bucket, Rate};

const APPLICATION: &str = "listen-fire limiter=@lf/postgres";
const HOLDER: &str = "lf-kept-module-postgres-holder";

fn database() -> Option<String> {
    let url = std::env::var("LF_TEST_POSTGRES_URL").ok().filter(|url| !url.is_empty());
    if url.is_none() {
        eprintln!("skipped: LF_TEST_POSTGRES_URL is not set (a throwaway Postgres 16)");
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

/// The module, kept as `listen-fire` keeps an installed limiter, lent the address of `url`.
fn kept_postgres(url: &str, schema: &str) -> Option<SlotClient> {
    let wasm = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../role-modules/limiter-postgres/limiter-postgres.wasm");
    let Ok(bytes) = std::fs::read(&wasm) else {
        eprintln!("skipped: {} is not built (node role-modules/limiter-postgres/build.mjs)", wasm.display());
        return None;
    };
    let ready = crate::installed::Ready {
        wasm: PathBuf::from("limiter-postgres.wasm"),
        reaches: Vec::new(),
        capabilities: vec![crate::capabilities::Capability::Connect],
        checked: crate::installed::Checked { bytes, checksum: String::new() },
    };
    let kept = KeptModule::start(Keeping {
        written: "limiter=@lf/postgres",
        ready,
        contract: crate::role_contract::runs(Slot::Limiter).unwrap(),
        connecting: Connecting::Refused(LENDS_NO_CONNECTIONS.to_owned()),
        cache_dir: None,
    })
    .unwrap();
    let module = crate::module_name::ModuleName::parse("limiter=@lf/postgres").unwrap();
    let fields: BTreeMap<String, String> = [("url", url), ("schema", schema)].into_iter().map(|(k, v)| (k.to_owned(), v.to_owned())).collect();
    let lends = Lends::AfterManifest { project_root: PathBuf::from("/") };
    Some(SlotClient::kept(crate::slot_client::KeptReaching { module: &module, slot: Slot::Limiter, kept, fields: &fields, lends }).unwrap())
}

fn fresh_schema() -> String {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos();
    format!("lf_limiter_test_kept_{}_{nanos}", std::process::id())
}

fn acquire_on(limit: &Bucket) -> Acquire {
    Acquire { key: "caller".into(), cost: 1, limits: vec![limit.clone()], hold_ms: 60_000 }
}

#[derive(Debug)]
enum Answer {
    Granted,
    RefusedUntil(Instant),
    Failed(String),
}

async fn acquire(client: &SlotClient, request: &Acquire) -> Answer {
    let answer = match client.call_async("limiter.acquire", crate::limiter_module::acquire_params(request)).await {
        Ok(answer) => answer,
        Err(error) => return Answer::Failed(error),
    };
    match (answer.get("granted"), answer.get("retryAt").and_then(Js::as_str).and_then(crate::units::ms_of)) {
        (Some(Js::Bool(true)), _) => Answer::Granted,
        (Some(Js::Bool(false)), Some(at)) => {
            let wait = u64::try_from(at - crate::limiter::now_ms()).unwrap_or(0);
            Answer::RefusedUntil(Instant::now() + Duration::from_millis(wait))
        }
        _ => Answer::Failed(format!("not a grant: {}", answer.to_json())),
    }
}

#[derive(Default)]
struct Seen {
    answers: usize,
    granted: usize,
    failed: Vec<String>,
    longest: Duration,
}

/// One caller: asks until `end`, and after a refusal waits for the instant it names, as
/// listen-fire's own callers do.
struct Caller<'a> {
    client: &'a SlotClient,
    request: Acquire,
    seen: &'a Mutex<Seen>,
    end: Instant,
}

async fn keep_asking(Caller { client, request, seen, end }: Caller<'_>) {
    while Instant::now() < end {
        let asked = Instant::now();
        let answer = acquire(client, &request).await;
        let took = asked.elapsed();
        let until = {
            let mut seen = seen.lock().unwrap();
            seen.answers += 1;
            seen.longest = seen.longest.max(took);
            match answer {
                Answer::Granted => {
                    seen.granted += 1;
                    None
                }
                Answer::RefusedUntil(until) => Some(until.min(end)),
                Answer::Failed(error) => {
                    seen.failed.push(error);
                    None
                }
            }
        };
        if let Some(until) = until {
            tokio::time::sleep_until(until.into()).await;
        }
    }
}

/// Every caller at once, on this thread.
async fn all(mut callers: Vec<std::pin::Pin<Box<dyn std::future::Future<Output = ()> + '_>>>) {
    std::future::poll_fn(|cx| {
        callers.retain_mut(|caller| caller.as_mut().poll(cx).is_pending());
        if callers.is_empty() { std::task::Poll::Ready(()) } else { std::task::Poll::Pending }
    })
    .await
}

/// Two callers at once on one kept instance, each on a limit of its own, nothing held: every
/// acquire answered, none failed.
#[test]
#[ignore = "fails: the second call waits on the first's opening lock, a Rust waker across two component-model tasks, which wit-bindgen 0.57.1 panics on (plans/host-role-modules-2026-12-13/reports/token-bucket-task-5-report.md, The trap on overlapping calls)"]
fn two_callers_at_once_on_one_instance_are_each_answered_needs_lf_test_postgres_url() {
    let Some(url) = database() else { return };
    let schema = fresh_schema();
    let Some(client) = kept_postgres(&url, &schema) else { return };
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let limits: Vec<Bucket> = ["one", "two"].map(|key| Bucket { key: key.into(), rate: Some(Rate { calls: 1_000, per_ms: 1_000, burst: None }), concurrent: None }).into();
    let seen = Mutex::new(Seen::default());
    let end = Instant::now() + Duration::from_secs(2);
    let callers: Vec<std::pin::Pin<Box<dyn std::future::Future<Output = ()> + '_>>> =
        limits.iter().map(|limit| Box::pin(keep_asking(Caller { client: &client, request: acquire_on(limit), seen: &seen, end })) as _).collect();
    runtime.block_on(all(callers));
    drop(client);
    psql(&url, &format!(r#"drop schema if exists "{schema}" cascade"#));
    let seen = seen.into_inner().unwrap();
    eprintln!("two callers: {} answers, {} granted, {} failed, first failure {:?}", seen.answers, seen.granted, seen.failed.len(), seen.failed.first());
    assert!(seen.failed.is_empty(), "failed: {:?}", seen.failed.first());
    assert!(seen.granted > 2, "granted {}", seen.granted);
}

/// The trial's case 4: a test session holds one limit's row; one instance, its pool of 8 filled by 8
/// callers on that limit, serves a ninth caller on another limit. Every acquire on the held row is
/// refused within two lock waits and 100 ms, none in error; the other limit is granted within 1 s
/// each time; no session of the module waits on a lock after the commit.
#[test]
#[ignore = "fails: callers wait on each other's pool place and opening lock, Rust wakers across component-model tasks, which wit-bindgen 0.57.1 panics on (plans/host-role-modules-2026-12-13/reports/token-bucket-task-5-report.md, The trap on overlapping calls)"]
fn case_4_eight_callers_on_a_held_row_fill_one_instances_pool_and_a_ninth_on_another_limit_is_still_served_needs_lf_test_postgres_url() {
    let Some(url) = database() else { return };
    let schema = fresh_schema();
    let Some(client) = kept_postgres(&url, &schema) else { return };
    let held = Bucket { key: "held".into(), rate: Some(Rate { calls: 600, per_ms: 60_000, burst: None }), concurrent: None };
    let free = Bucket { key: "free".into(), rate: Some(Rate { calls: 10, per_ms: 1_000, burst: None }), concurrent: None };
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    for limit in [&held, &free] {
        let first = runtime.block_on(acquire(&client, &acquire_on(limit)));
        assert!(matches!(first, Answer::Granted), "the first acquire on {}: {first:?}", limit.key);
    }

    let holder = Holder::hold(&url, &format!(r#"select 1 from "{schema}".limits where key = 'held' for update;"#));
    let (on_held, on_free) = (Mutex::new(Seen::default()), Mutex::new(Seen::default()));
    let (most_sessions, most_waiting) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let holding = AtomicBool::new(true);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            while holding.load(Ordering::SeqCst) {
                let [sessions, waiting] = [String::new(), " and wait_event_type = 'Lock'".to_owned()].map(|more| psql_count(&url, &format!("application_name = '{APPLICATION}'{more}")));
                most_sessions.fetch_max(sessions, Ordering::SeqCst);
                most_waiting.fetch_max(waiting, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        let end = Instant::now() + Duration::from_secs(6);
        let mut callers: Vec<std::pin::Pin<Box<dyn std::future::Future<Output = ()> + '_>>> = Vec::new();
        for _ in 0..8 {
            callers.push(Box::pin(keep_asking(Caller { client: &client, request: acquire_on(&held), seen: &on_held, end })));
        }
        callers.push(Box::pin(keep_asking(Caller { client: &client, request: acquire_on(&free), seen: &on_free, end })));
        runtime.block_on(all(callers));
        holding.store(false, Ordering::SeqCst);
    });
    holder.commit();
    std::thread::sleep(Duration::from_millis(300));
    let waiting_after = psql_count(&url, &format!("application_name = '{APPLICATION}' and wait_event_type = 'Lock'"));
    drop(client);
    psql(&url, &format!(r#"drop schema if exists "{schema}" cascade"#));

    let (on_held, on_free) = (on_held.into_inner().unwrap(), on_free.into_inner().unwrap());
    let (most_sessions, most_waiting) = (most_sessions.into_inner(), most_waiting.into_inner());
    eprintln!(
        "case 4, one instance: held row {} answers, {} granted, {} failed, longest {:?}; other limit {} answers, {} granted, {} failed, longest {:?}; the module's sessions at most {most_sessions}, waiting on a lock at most {most_waiting}; waiting after the commit {waiting_after}",
        on_held.answers, on_held.granted, on_held.failed.len(), on_held.longest, on_free.answers, on_free.granted, on_free.failed.len(), on_free.longest
    );
    assert!(on_held.failed.is_empty() && on_free.failed.is_empty(), "failed: {:?} {:?}", on_held.failed.first(), on_free.failed.first());
    assert_eq!(most_sessions, 8, "the instance's pool of 8 filled, and no more");
    assert!(on_held.answers > 0 && on_held.granted == 0 && on_held.failed.is_empty(), "every acquire on the held row was refused: {:?}", on_held.failed);
    assert!(on_held.longest <= Duration::from_millis(2 * 500 + 100), "an acquire on the held row took {:?} (bound 1,100 ms)", on_held.longest);
    assert!(on_free.granted > 0 && on_free.failed.is_empty(), "the other limit: {} granted, failed {:?}", on_free.granted, on_free.failed);
    assert!(on_free.longest <= Duration::from_secs(1), "an acquire on the other limit took {:?} (bound 1 s)", on_free.longest);
    assert_eq!(waiting_after, 0, "no session of the module waits on a lock after the commit");
}
