//! A limiter module listen-fire does not build in: the limiter slot filled by a
//! third-party module (crate::core), spoken to over the limiter slot's
//! methods (docs/contracts/limiter-slot.md) carried as adapter protocol 2
//! calls (crate::slot_client), opened by `limiter.open` with the module's
//! settings. A limiter shared by many hosts (Redis, a database) is such a
//! module, run as a process or installed and kept in this one
//! (crate::kept_module); listen-fire's in-process waiting
//! (crate::limiter::acquire) is unchanged by it.

use crate::json::{Js, Obj};
use crate::limiter::{Acquire, Awaited, Bucket, Grant, Limiter, LimiterError, Rate};
use crate::obj;
use crate::slot_client::SlotClient;

pub struct ModuleLimiter {
    client: SlotClient,
    /// Set once `limiter.open` has been answered, asked before the first call: a session
    /// reaches the module as it opens and starts its process with the
    /// externals', rather than waiting on it first. A failed open is not kept: the
    /// next call asks again.
    /// Concurrent first calls await the one open (`get_or_try_init`) rather than each sending one.
    opened: tokio::sync::OnceCell<()>,
}

impl ModuleLimiter {
    /// The client of a limiter run as a process, each call held to the limiter role's deadline
    /// (crate::role_contract::LIMITER): its caller's thread stands still until the answer, so a
    /// module that never answers must not stop the run for ever. An installed limiter's calls are
    /// held to the same deadline by the thread that keeps it (crate::kept_module).
    pub fn process_client(name: &str, process: &crate::core::ProcessModule, settings: &std::collections::BTreeMap<String, String>) -> Result<SlotClient, String> {
        Ok(ModuleLimiter::limiting(SlotClient::start("limiter", name, process, settings)?, crate::role_contract::LIMITER.call_deadline))
    }

    /// The client of a limiter module listen-fire keeps (crate::kept_module), whose every call the
    /// module itself ends at the limiter role's deadline. The module serves one call at a time, so the
    /// client waits past that deadline: a wait of the same length could end first, and the next call
    /// would reach the module while the last still ran there.
    pub fn kept_client(client: SlotClient) -> SlotClient {
        ModuleLimiter::limiting(client, crate::role_contract::LIMITER.host_waits())
    }

    /// After a call goes unanswered, every call, a release or a throttle too, is refused at once
    /// for as long as `within` (crate::slot_client's `answer_within`), so a silent limiter costs its
    /// callers `within` once. A release not sent lets its permit lapse at its `holdMs`; a throttle
    /// not sent leaves the vendor's hold unrecorded. Their callers log each.
    pub fn limiting(client: SlotClient, within: std::time::Duration) -> SlotClient {
        client.answering_within(within)
    }

    /// The module, opened at once (`listen-fire connect` checks it answers).
    pub fn start(client: SlotClient) -> Result<ModuleLimiter, String> {
        let limiter = ModuleLimiter::reach(client);
        limiter.open()?;
        Ok(limiter)
    }

    /// The module, opened by its first call.
    pub fn reach(client: SlotClient) -> ModuleLimiter {
        ModuleLimiter { client, opened: tokio::sync::OnceCell::new() }
    }

    async fn open_awaited(&self) -> Result<(), LimiterError> {
        let opening = || async { self.coded_awaited("limiter.open", obj! { "settings" => Js::from(self.client.settings()) }).await.map(drop) };
        self.opened.get_or_try_init(opening).await.map(drop)
    }

    async fn call_awaited(&self, method: &str, params: Obj) -> Result<Js, LimiterError> {
        self.open_awaited().await?;
        self.coded_awaited(method, params).await
    }

    async fn coded_awaited(&self, method: &str, params: Obj) -> Result<Js, LimiterError> {
        let answered = self.client.call_awaited(method, params).await;
        answered.map_err(|error| self.coded_error(method, error))
    }

    fn open(&self) -> Result<(), LimiterError> {
        if self.opened.initialized() {
            return Ok(());
        }
        self.coded("limiter.open", obj! { "settings" => Js::from(self.client.settings()) })?;
        let _ = self.opened.set(());
        Ok(())
    }

    fn call(&self, method: &str, params: Obj) -> Result<Js, LimiterError> {
        self.open()?;
        self.coded(method, params)
    }

    /// One method, the module's `bad_request` kept apart from every other failure.
    fn coded(&self, method: &str, params: Obj) -> Result<Js, LimiterError> {
        self.client.call(method, params).map_err(|error| self.coded_error(method, error))
    }

    /// A bad request goes on in the module's words, as the slot's caller would have had them. One
    /// that `limiter.open` answers is the operator's settings, not the caller's request.
    fn coded_error(&self, method: &str, error: crate::slot_client::SlotError) -> LimiterError {
        if error.code == "bad_request" && method != "limiter.open" { LimiterError::BadRequest(error.message) } else { LimiterError::Failed(self.client.text(method, error)) }
    }

    /// None for a hold already ended: nothing is sent.
    fn throttle_params(&self, key: &str, until_ms: i64) -> Result<Option<Obj>, LimiterError> {
        let for_ms = hold_for_ms(until_ms, crate::limiter::now_ms()).map_err(|m| LimiterError::BadRequest(format!("{}: limiter.throttle: {m}", self.client.label)))?;
        Ok(for_ms.map(|ms| obj! { "key" => Js::str(key), "forMs" => Js::Num(ms.into()) }))
    }

    fn granted(&self, answer: &Js) -> Result<Grant, LimiterError> {
        grant_of(answer, crate::limiter::now_ms()).map_err(|m| LimiterError::Failed(format!("{}: limiter.acquire: {m}", self.client.label)))
    }
}

impl Limiter for ModuleLimiter {
    fn acquire(&self, request: &Acquire) -> Result<Grant, LimiterError> {
        let answer = self.call("limiter.acquire", acquire_params(request))?;
        self.granted(&answer)
    }

    fn release(&self, permit: &str) -> Result<(), LimiterError> {
        self.call("limiter.release", obj! { "permit" => Js::str(permit) }).map(|_| ())
    }

    fn throttle(&self, key: &str, until_ms: i64) -> Result<(), LimiterError> {
        // Opened before the length of time is read, so an open's own wait does not lengthen it.
        self.open()?;
        match self.throttle_params(key, until_ms)? {
            Some(params) => self.coded("limiter.throttle", params).map(|_| ()),
            None => Ok(()),
        }
    }

    fn acquire_awaited<'a>(&'a self, request: &'a Acquire) -> Awaited<'a, Grant> {
        Box::pin(async move {
            let answer = self.call_awaited("limiter.acquire", acquire_params(request)).await?;
            self.granted(&answer)
        })
    }

    fn release_awaited<'a>(&'a self, permit: &'a str) -> Awaited<'a, ()> {
        Box::pin(async move { self.call_awaited("limiter.release", obj! { "permit" => Js::str(permit) }).await.map(|_| ()) })
    }

    fn reached(&self) -> Option<crate::limiter::Reached> {
        let within = self.client.within().unwrap_or(crate::role_contract::LIMITER.host_waits());
        Some(crate::limiter::Reached { name: self.client.label.clone(), within })
    }

    fn throttle_awaited<'a>(&'a self, key: &'a str, until_ms: i64) -> Awaited<'a, ()> {
        Box::pin(async move {
            self.open_awaited().await?;
            match self.throttle_params(key, until_ms)? {
                Some(params) => self.coded_awaited("limiter.throttle", params).await.map(|_| ()),
                None => Ok(()),
            }
        })
    }
}

// ── The wire's shapes, both ways (crate::contract_limiter serves them) ──────

pub fn acquire_params(request: &Acquire) -> Obj {
    let limits = request
        .limits
        .iter()
        .map(|limit| {
            let mut out = obj! { "key" => Js::str(&limit.key) };
            if let Some(Rate { calls, per_ms, burst }) = limit.rate {
                out.insert("calls".into(), Js::Num(calls.into()));
                out.insert("perMs".into(), Js::Num(per_ms.into()));
                if let Some(burst) = burst {
                    out.insert("burst".into(), Js::Num(burst.into()));
                }
            }
            if let Some(concurrent) = limit.concurrent {
                out.insert("concurrent".into(), Js::Num(concurrent.into()));
            }
            Js::from(out)
        })
        .collect();
    obj! {
        "key" => Js::str(&request.key),
        "cost" => Js::Num(request.cost.into()),
        "limits" => Js::Arr(limits),
        "holdMs" => Js::Num(request.hold_ms.into()),
    }
}

/// One numeric field of a request: `key` in `of`, named in a refusal as `at` then `key`.
struct Field<'a> {
    of: &'a Js,
    at: &'a str,
    key: &'a str,
}

/// A field absent or null is none; a number must be a whole number above 0 (`crate::limiter::WHOLE_NUMBER`).
fn whole(Field { of, at, key }: Field) -> Result<Option<u64>, String> {
    match of.get(key) {
        None | Some(Js::Null) => Ok(None),
        Some(Js::Num(n)) => n.as_u64().filter(|n| crate::limiter::is_counted(*n)).map(Some).ok_or_else(|| format!("{at}{key}: {}", crate::limiter::WHOLE_NUMBER)),
        Some(_) => Err(format!("{at}{key}: {}", crate::limiter::WHOLE_NUMBER)),
    }
}

pub fn acquire_of(params: &Js) -> Result<Acquire, String> {
    let cost = whole(Field { of: params, at: "", key: "cost" })?.ok_or_else(|| format!("cost: {}", crate::limiter::WHOLE_NUMBER))?;
    let key = params.get("key").and_then(Js::as_str).ok_or("key: expected a string")?.to_string();
    let limits = params.get("limits").and_then(Js::as_array).ok_or("limits: expected a list")?;
    let limits = limits
        .iter()
        .enumerate()
        .map(|(i, limit)| {
            let at = format!("limits[{i}].");
            let key = limit.get("key").and_then(Js::as_str).ok_or_else(|| format!("{at}key: expected a string"))?.to_string();
            let calls = whole(Field { of: limit, at: &at, key: "calls" })?;
            let per_ms = whole(Field { of: limit, at: &at, key: "perMs" })?;
            let concurrent = whole(Field { of: limit, at: &at, key: "concurrent" })?;
            let rate = match (calls, per_ms) {
                (Some(_), None) | (None, Some(_)) => return Err(format!("limits[{i}]: calls and perMs go together")),
                (calls, per_ms) => calls.zip(per_ms),
            };
            let burst = crate::limiter::burst_of(calls, limit.get("burst")).map_err(|m| format!("{at}{m}"))?;
            Ok(Bucket { key, rate: rate.map(|(calls, per_ms)| Rate { calls, per_ms, burst }), concurrent })
        })
        .collect::<Result<Vec<_>, String>>()?;
    // Absent or null is refused, as every limiter refuses it: a host always sends one.
    let hold_ms = whole(Field { of: params, at: "", key: "holdMs" })?.ok_or_else(|| format!("holdMs: {}", crate::limiter::WHOLE_NUMBER))?;
    let request = Acquire { key, cost, limits, hold_ms };
    crate::limiter::check_request(&request)?;
    Ok(request)
}

// ── Lengths of time on the wire ──────────────────────────────────────────────
//
// A limiter module may keep another clock than the host's (`limiter=@lf/postgres` reads the
// database's), and an instant read by the other side's clock moves a hold or a wait by the gap
// between the two (LIMITER-ATTACK.md finding 2). So only lengths of time cross the wire, and each
// side turns one into an instant by its own clock here and nowhere else: the host in
// `hold_for_ms` and `grant_of`, the side that serves a limiter in `hold_until` and `grant_wire`.

/// The most milliseconds a length of time on the wire holds: a whole number a float holds exactly.
const MOST_WIRE_MS: u64 = 9_007_199_254_740_991;

const OLD_LIMITER: &str = "a refusal with no retryAfterMs: the limiter speaks the limiter slot's wire of before 0.18.0 (retryAt, an instant) and must be rebuilt for 0.18.0";
const OLD_HOST: &str = "forMs: missing: the host speaks the limiter slot's wire of before 0.18.0 (until, an instant) and must be upgraded to 0.18.0";

fn wire_ms(value: &Js, least: u64) -> Option<u64> {
    match value {
        Js::Num(n) => n.as_u64().filter(|ms| (least..=MOST_WIRE_MS).contains(ms)),
        _ => None,
    }
}

/// The host's side: a hold ending at `until_ms`, as the throttle's `forMs`; None once it has
/// ended, when nothing is left to hold.
pub fn hold_for_ms(until_ms: i64, now_ms: i64) -> Result<Option<u64>, String> {
    let left = i128::from(until_ms) - i128::from(now_ms);
    if left < 1 {
        return Ok(None);
    }
    u64::try_from(left).ok().filter(|ms| *ms <= MOST_WIRE_MS).map(Some).ok_or_else(|| format!("a hold of {left} ms is past what the wire carries ({MOST_WIRE_MS} ms)"))
}

/// The host's side: an answer to `limiter.acquire`, a refusal's `retryAfterMs` read as the instant
/// it ends. A refusal without one is the wire of before 0.18.0, never a wait of none.
pub fn grant_of(answer: &Js, now_ms: i64) -> Result<Grant, String> {
    match answer.get("granted") {
        Some(Js::Bool(true)) => answer.get("permit").and_then(Js::as_str).map(|permit| Grant::Granted { permit: permit.to_string() }).ok_or_else(|| format!("answered {}, a grant with no permit", answer.to_json())),
        Some(Js::Bool(false)) => {
            let wait = answer.get("retryAfterMs").ok_or(OLD_LIMITER)?;
            let ms = wire_ms(wait, 0).ok_or_else(|| format!("retryAfterMs: expected a whole number from 0 to {MOST_WIRE_MS}, got {}", wait.to_json()))?;
            Ok(Grant::Refused { retry_at_ms: now_ms.saturating_add_unsigned(ms) })
        }
        _ => Err(format!("answered {}, not a grant", answer.to_json())),
    }
}

/// The serving side: a throttle's `forMs`, as the instant the hold ends. A throttle without one
/// is the wire of before 0.18.0, never a hold of none.
pub fn hold_until(params: &Js, now_ms: i64) -> Result<i64, String> {
    let hold = params.get("forMs").ok_or(OLD_HOST)?;
    let ms = wire_ms(hold, 1).ok_or_else(|| format!("forMs: {}, got {}", crate::limiter::WHOLE_NUMBER, hold.to_json()))?;
    Ok(now_ms.saturating_add_unsigned(ms))
}

/// The serving side: a grant as the wire says it, a refusal as how long until it may be granted.
pub fn grant_wire(grant: &Grant, now_ms: i64) -> Js {
    Js::from(match grant {
        Grant::Granted { permit } => obj! { "granted" => Js::Bool(true), "permit" => Js::str(permit) },
        Grant::Refused { retry_at_ms } => {
            let wait = u64::try_from(retry_at_ms.saturating_sub(now_ms)).unwrap_or(0).min(MOST_WIRE_MS);
            obj! { "granted" => Js::Bool(false), "retryAfterMs" => Js::Num(wait.into()) }
        }
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::core::ProcessModule;
    use std::path::PathBuf;
    #[cfg(feature = "serve")]
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    #[cfg(feature = "serve")]
    /// A limiter module at a url: each request's method and params are recorded, and `answer` says
    /// what comes back, a refusal as its code and message (`None` leaves the request unanswered for
    /// a while).
    pub(crate) fn limiter_serving(answer: impl Fn(&str) -> Option<Result<Js, (&'static str, String)>> + Send + Sync + 'static) -> (String, Arc<Mutex<Vec<(String, Js)>>>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let asked = Arc::new(Mutex::new(Vec::new()));
        let (recorded, answer) = (asked.clone(), Arc::new(answer));
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let (recorded, answer) = (recorded.clone(), answer.clone());
                std::thread::spawn(move || {
                    let mut received = Vec::new();
                    let mut chunk = [0u8; 4096];
                    let body = loop {
                        let n = stream.read(&mut chunk).unwrap_or(0);
                        received.extend_from_slice(&chunk[..n]);
                        let text = String::from_utf8_lossy(&received).to_string();
                        if let Some((head, rest)) = text.split_once("\r\n\r\n") {
                            let length = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap())).unwrap_or(0);
                            if rest.len() >= length {
                                break rest[..length].to_string();
                            }
                        }
                        if n == 0 {
                            return;
                        }
                    };
                    let request = Js::parse(body.as_bytes()).unwrap();
                    let method = request.get("method").and_then(Js::as_str).unwrap_or("").to_string();
                    let outcome = if method == "manifest" {
                        Some(Ok(crate::slot_server::manifest("acme_limits", "limiter", &["limiter.open", "limiter.acquire", "limiter.release", "limiter.throttle"])))
                    } else {
                        recorded.lock().unwrap().push((method.clone(), request.get("params").cloned().unwrap_or(Js::Null)));
                        answer(&method)
                    };
                    let envelope = match outcome {
                        Some(Ok(result)) => obj! { "ok" => Js::Bool(true), "result" => result },
                        Some(Err((code, message))) => obj! { "ok" => Js::Bool(false), "error" => Js::from(obj! { "code" => Js::str(code), "message" => Js::str(&message) }) },
                        None => {
                            std::thread::sleep(Duration::from_secs(3));
                            return;
                        }
                    };
                    let answer = Js::from(envelope).to_json();
                    let _ = write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}", answer.len());
                });
            }
        });
        (url, asked)
    }

    pub(crate) fn client_at(url: String, within: Duration) -> SlotClient {
        let process = ProcessModule { dir: PathBuf::from("."), command: Vec::new(), env: Default::default(), url: Some(url), auth_field: None, node: None, declares_models: false };
        ModuleLimiter::limiting(SlotClient::start("limiter", "acme_limits", &process, &Default::default()).unwrap(), within)
    }

    fn grant() -> Js {
        Js::from(obj! { "granted" => Js::Bool(true), "permit" => Js::str("p1") })
    }

    /// The module's own test (role-modules/limiter-postgres, lib.rs) reads these bytes as far as
    /// the connection it asks for, so a reading of the envelope the host does not send fails there.
    #[test]
    fn the_acquire_listen_fire_sends_a_limiter_module_is_the_shared_fixture() {
        let fixture = include_str!("../../../packages/engine-contracts/conformance/limiter-acquire-request.json");
        let request = Acquire {
            key: "k:alice".into(),
            cost: 1,
            limits: vec![
                Bucket { key: "rate".into(), rate: Some(Rate { calls: 900, per_ms: 60_000, burst: Some(200) }), concurrent: None },
                Bucket { key: "place".into(), rate: None, concurrent: Some(2) },
            ],
            hold_ms: 60_000,
        };
        let settings: Obj = [("schema", "lf_limiter_fixture"), ("url", "postgres://lf:lf-test@127.0.0.1:55432/postgres?sslmode=disable")].into_iter().map(|(k, v)| (k.to_string(), Js::str(v))).collect();
        let sent = crate::slot_client::request_body("limiter.acquire", acquire_params(&request), &settings);
        // The release moves with every version; the fixture names the one it was written under.
        let sent = sent.replace(&format!(r#""hostRelease":"{}""#, env!("CARGO_PKG_VERSION")), r#""hostRelease":"0.18.0""#);
        assert_eq!(sent, fixture);
    }

    #[cfg(feature = "serve")]
    #[test]
    fn an_open_that_failed_is_asked_again_by_the_next_call() {
        let opens = Arc::new(Mutex::new(0));
        let counted = opens.clone();
        let (url, _) = limiter_serving(move |method| match method {
            "limiter.open" => {
                let mut opens = counted.lock().unwrap();
                *opens += 1;
                Some(if *opens == 1 { Err(("module_error", "not ready".into())) } else { Ok(Js::from(Obj::new())) })
            }
            _ => Some(Ok(grant())),
        });
        let limiter = ModuleLimiter::reach(client_at(url, Duration::from_secs(5)));
        let request = Acquire { key: "k".into(), cost: 1, limits: Vec::new(), hold_ms: 1000 };
        assert!(limiter.acquire(&request).unwrap_err().to_string().contains("not ready"));
        assert_eq!(limiter.acquire(&request), Ok(Grant::Granted { permit: "p1".into() }));
        assert_eq!(*opens.lock().unwrap(), 2);
    }

    #[cfg(feature = "serve")]
    /// The review of ruling C: the quiet time after a silence is every call's, a release's too.
    #[test]
    fn no_call_is_sent_in_the_quiet_after_a_call_went_unanswered_a_release_included() {
        let (url, asked) = limiter_serving(|method| match method {
            "limiter.acquire" => None,
            _ => Some(Ok(Js::from(Obj::new()))),
        });
        let limiter = ModuleLimiter::reach(client_at(url, Duration::from_millis(300)));
        let request = Acquire { key: "k".into(), cost: 1, limits: Vec::new(), hold_ms: 1000 };
        assert!(limiter.acquire(&request).unwrap_err().to_string().contains("did not answer within"));
        assert!(limiter.throttle("k", crate::limiter::now_ms() + 30_000).unwrap_err().to_string().contains("so it was not asked"));
        assert!(limiter.release("p1").unwrap_err().to_string().contains("so it was not asked"));
        assert_eq!(asked.lock().unwrap().iter().map(|(method, _)| method.as_str()).collect::<Vec<_>>(), ["limiter.open", "limiter.acquire"]);
    }

    #[cfg(feature = "serve")]
    /// LIMITER-ATTACK.md finding 5: while a limiter module is silent, the caller's runtime runs its
    /// other tasks, and acquires asked together end within about one time limit.
    #[test]
    fn a_silent_limiter_module_holds_up_only_what_waits_on_it() {
        let (url, _) = limiter_serving(|method| (method == "limiter.open").then(|| Ok(Js::Null)));
        let limit = Duration::from_millis(1500);
        let limiter: Arc<dyn Limiter> = Arc::new(ModuleLimiter::reach(client_at(url, limit)));
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async {
            let started = std::time::Instant::now();
            let asking: Vec<_> = (0..10)
                .map(|_| {
                    let limiter = limiter.clone();
                    tokio::task::spawn_local(async move {
                        let request = Acquire { key: "k".into(), cost: 1, limits: Vec::new(), hold_ms: 1000 };
                        crate::limiter::acquire(&limiter, &request).await.err()
                    })
                })
                .collect();
            let other = tokio::task::spawn_local(async move {
                tokio::time::sleep(Duration::from_millis(50)).await;
                started.elapsed()
            });
            let other_ended = other.await.unwrap();
            assert!(other_ended < Duration::from_millis(500), "another task of the runtime ran meanwhile: {other_ended:?}");
            for asked in asking {
                assert!(asked.await.unwrap().is_some_and(|error| error.contains("did not answer within")));
            }
            assert!(started.elapsed() < limit * 2, "ten acquires ended within about one time limit: {:?}", started.elapsed());
        });
    }

    #[cfg(feature = "serve")]
    /// The review of ruling C: the quiet time after a silence is every call's, releases included.
    /// Ten permits let go while ten acquires are asked, against a limiter gone silent, end within
    /// about one time limit, not one for each release queued among them.
    #[test]
    fn ten_acquires_asked_while_ten_permits_are_let_go_end_within_one_time_limit_of_a_silent_limiter() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        let silent = Arc::new(AtomicBool::new(false));
        let granted = AtomicUsize::new(0);
        let (url, _) = {
            let silent = silent.clone();
            limiter_serving(move |method| match method {
                _ if silent.load(Ordering::SeqCst) => None,
                "limiter.acquire" => Some(Ok(Js::from(obj! { "granted" => Js::Bool(true), "permit" => Js::Str(format!("p{}", granted.fetch_add(1, Ordering::SeqCst))) }))),
                _ => Some(Ok(Js::Null)),
            })
        };
        let limit = Duration::from_millis(1500);
        let limiter: Arc<dyn Limiter> = Arc::new(ModuleLimiter::reach(client_at(url, limit)));
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async {
            let request = Acquire { key: "k".into(), cost: 1, limits: Vec::new(), hold_ms: 1000 };
            let mut held = Vec::new();
            for _ in 0..10 {
                held.push(crate::limiter::acquire(&limiter, &request).await.unwrap());
            }
            silent.store(true, Ordering::SeqCst);
            let started = std::time::Instant::now();
            drop(held);
            // The releases are handed to the runtime: let them take their places in the queue first.
            tokio::time::sleep(Duration::from_millis(50)).await;
            let asking: Vec<_> = (0..10)
                .map(|_| {
                    let (limiter, request) = (limiter.clone(), request.clone());
                    tokio::task::spawn_local(async move { crate::limiter::acquire(&limiter, &request).await.err() })
                })
                .collect();
            for asked in asking {
                assert!(asked.await.unwrap().is_some(), "an acquire of a silent limiter fails");
            }
            assert!(started.elapsed() < limit * 2, "ten acquires among ten releases ended within about one time limit: {:?}", started.elapsed());
        });
    }

    #[cfg(feature = "serve")]
    /// Review point 5: a limiter's own wait has no cap (a limit of so many a month has long waits
    /// by right), but the longest the wire carries neither panics nor wraps on this host's clock.
    #[test]
    fn a_refusal_of_the_longest_wait_the_wire_carries_is_waited_and_panics_nothing() {
        let longest = format!(r#"{{"granted":false,"retryAfterMs":{MOST_WIRE_MS}}}"#);
        assert_eq!(grant_of(&Js::parse(longest.as_bytes()).unwrap(), i64::MAX - 1), Ok(Grant::Refused { retry_at_ms: i64::MAX }));
        let (url, _) = limiter_serving(move |method| Some(Ok(if method == "limiter.acquire" { Js::parse(longest.as_bytes()).unwrap() } else { Js::Null })));
        let limiter: Arc<dyn Limiter> = Arc::new(ModuleLimiter::reach(client_at(url, Duration::from_secs(5))));
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let request = Acquire { key: "k".into(), cost: 1, limits: Vec::new(), hold_ms: 1000 };
        let waited = runtime.block_on(async { tokio::time::timeout(Duration::from_millis(500), crate::limiter::acquire(&limiter, &request)).await });
        assert!(waited.is_err(), "still waiting, about 285,000 years from now");
    }

    #[cfg(feature = "serve")]
    /// The review of ruling D: the operator's settings refused at `limiter.open` are not the caller's
    /// bad request, and keep the text and code they had before.
    #[test]
    fn a_bad_request_at_open_is_the_limiters_failure_not_the_callers() {
        let (url, _) = limiter_serving(|method| Some(if method == "limiter.open" { Err(("bad_request", "url: not a Postgres URL".to_string())) } else { Ok(grant()) }));
        let limiter = ModuleLimiter::reach(client_at(url, Duration::from_secs(5)));
        let request = Acquire { key: "k".into(), cost: 1, limits: Vec::new(), hold_ms: 1000 };
        assert_eq!(limiter.acquire(&request), Err(LimiterError::Failed("the limiter module acme_limits: limiter.open: url: not a Postgres URL".into())));
    }

    #[cfg(feature = "serve")]
    /// Two first calls at once: one `limiter.open` reaches the module, and both wait for it.
    #[test]
    fn concurrent_first_calls_open_the_module_once() {
        let (url, asked) = limiter_serving(|method| {
            if method == "limiter.open" {
                std::thread::sleep(Duration::from_millis(200));
            }
            Some(Ok(if method == "limiter.acquire" { grant() } else { Js::Null }))
        });
        let limiter = ModuleLimiter::reach(client_at(url, Duration::from_secs(5)));
        let request = Acquire { key: "k".into(), cost: 1, limits: Vec::new(), hold_ms: 1000 };
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let (first, second) = runtime.block_on(async { tokio::join!(limiter.acquire_awaited(&request), limiter.acquire_awaited(&request)) });
        assert!(first.is_ok() && second.is_ok(), "{first:?} {second:?}");
        let opens = asked.lock().unwrap().iter().filter(|(method, _)| method == "limiter.open").count();
        assert_eq!(opens, 1);
    }

    #[cfg(feature = "serve")]
    /// A drop cannot await: a permit released from one against a silent limiter must not hold
    /// the dropping thread for the limiter's time limit.
    #[test]
    fn dropping_a_permit_against_a_silent_limiter_module_returns_at_once() {
        let (url, asked) = limiter_serving(|method| (method != "limiter.release").then(grant).map(Ok));
        let limit = Duration::from_millis(1500);
        let limiter: Arc<dyn Limiter> = Arc::new(ModuleLimiter::reach(client_at(url, limit)));
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async {
            let request = Acquire { key: "k".into(), cost: 1, limits: Vec::new(), hold_ms: 1000 };
            let held = crate::limiter::acquire(&limiter, &request).await.unwrap();
            let dropping = std::time::Instant::now();
            drop(held);
            assert!(dropping.elapsed() < Duration::from_millis(200), "the drop returned after {:?}", dropping.elapsed());
            tokio::time::sleep(Duration::from_millis(300)).await;
        });
        assert!(asked.lock().unwrap().iter().any(|(method, params)| method == "limiter.release" && params.get("permit").and_then(Js::as_str) == Some("p1")), "the release was still sent");
    }

    #[cfg(feature = "serve")]
    /// A one shot command ends right after its last call: what it waits for on the way out.
    #[test]
    fn a_release_handed_to_the_runtime_is_sent_before_releases_sent_returns() {
        let (url, asked) = limiter_serving(|method| Some(Ok(if method == "limiter.acquire" { grant() } else { Js::Null })));
        let limiter: Arc<dyn Limiter> = Arc::new(ModuleLimiter::reach(client_at(url, Duration::from_secs(5))));
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async {
            let request = Acquire { key: "k".into(), cost: 1, limits: Vec::new(), hold_ms: 1000 };
            drop(crate::limiter::acquire(&limiter, &request).await.unwrap());
            // `releases_sent` alone, not the exit's `on_the_way_out`: that would also release the limits door's places, which other tests running beside this one hold.
            crate::limiter::releases_sent().await;
        });
        assert!(asked.lock().unwrap().iter().any(|(method, params)| method == "limiter.release" && params.get("permit").and_then(Js::as_str) == Some("p1")), "the release was sent before the wait ended");
    }

    #[cfg(feature = "serve")]
    #[test]
    fn the_wait_on_the_way_out_ends_within_the_clients_limit_against_a_limiter_that_never_answers_a_release() {
        let (url, _) = limiter_serving(|method| (method != "limiter.release").then(grant).map(Ok));
        let limit = Duration::from_millis(1500);
        let limiter: Arc<dyn Limiter> = Arc::new(ModuleLimiter::reach(client_at(url, limit)));
        // The runtime's clock is paused, so the wait is read on the clock its time limits keep and a loaded
        // machine cannot lengthen it. Nothing is acquired first: on that clock the client's own limit would
        // end an acquire before a real answer came, and a release needs only a permit's name.
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().start_paused(true).build().unwrap();
        let waited = tokio::task::LocalSet::new().block_on(&runtime, async {
            // The process's own table of releases on their way is shared with every test beside this one,
            // and the wait is as long as the longest limit among them: this test counts in a table of its own.
            let table = Arc::new(crate::limiter::Table::default());
            table.release_dropped(limiter.clone(), "p1".to_string(), |_| {});
            let started = tokio::time::Instant::now();
            table.releases_sent().await;
            started.elapsed()
        });
        assert!(waited <= limit, "the wait on the way out took {waited:?}, past the client's limit of {limit:?}");
    }

    #[cfg(feature = "serve")]
    #[test]
    fn a_throttle_past_what_the_wire_carries_is_refused_one_already_ended_is_not_sent_and_neither_panics() {
        let (url, asked) = limiter_serving(|_| Some(Ok(Js::Null)));
        let limiter = ModuleLimiter::reach(client_at(url, Duration::from_secs(5)));
        assert!(matches!(limiter.throttle("k", i64::MAX), Err(LimiterError::BadRequest(_))));
        for ended in [i64::MIN, crate::limiter::now_ms() - 1] {
            assert!(limiter.throttle("k", ended).is_ok(), "{ended}");
        }
        assert!(asked.lock().unwrap().iter().all(|(method, _)| method != "limiter.throttle"), "nothing reached the module");
    }

    #[cfg(feature = "serve")]
    #[test]
    fn a_throttle_tells_the_module_how_long() {
        let (url, asked) = limiter_serving(|_| Some(Ok(Js::Null)));
        let limiter = ModuleLimiter::reach(client_at(url, Duration::from_secs(5)));
        limiter.throttle("k", crate::limiter::now_ms() + 30_000).unwrap();
        let asked = asked.lock().unwrap();
        let (_, params) = asked.iter().find(|(method, _)| method == "limiter.throttle").unwrap();
        let Some(Js::Num(for_ms)) = params.get("forMs") else { panic!("no forMs: {}", params.to_json()) };
        let for_ms = for_ms.as_u64().unwrap();
        assert!((29_000..=30_000).contains(&for_ms), "{}", params.to_json());
        assert!(params.get("until").is_none(), "{}", params.to_json());
    }

    /// LIMITER-ATTACK.md finding 2: a host an hour behind or ahead of the limiter's clock. Each
    /// side reads a length of time by its own clock, so a 30 s hold holds 30 s and a refusal 94 ms
    /// from a token is waited 94 ms, whatever the gap.
    #[test]
    fn a_hosts_clock_an_hour_off_the_limiters_moves_neither_a_hold_nor_a_wait() {
        const HOUR: i64 = 3_600_000;
        let limiter_now = 1_792_584_000_000;
        for skew in [-HOUR, 0, HOUR] {
            let host_now = limiter_now + skew;
            let for_ms = hold_for_ms(host_now + 30_000, host_now).unwrap().unwrap();
            let sent = Js::from(obj! { "key" => Js::str("k"), "forMs" => Js::Num(for_ms.into()) });
            assert_eq!(hold_until(&sent, limiter_now), Ok(limiter_now + 30_000), "skew {skew}");
            let refusal = grant_wire(&Grant::Refused { retry_at_ms: limiter_now + 94 }, limiter_now);
            assert_eq!(refusal.to_json(), r#"{"granted":false,"retryAfterMs":94}"#);
            assert_eq!(grant_of(&refusal, host_now), Ok(Grant::Refused { retry_at_ms: host_now + 94 }), "skew {skew}");
        }
    }

    #[test]
    fn a_limiter_or_a_host_of_the_wire_before_0_18_0_is_refused_by_name_never_read_as_zero() {
        let old_refusal = Js::parse(br#"{"granted":false,"retryAt":"2026-10-21T12:00:00.094Z"}"#).unwrap();
        let refused = grant_of(&old_refusal, 0).unwrap_err();
        assert_eq!(refused, "a refusal with no retryAfterMs: the limiter speaks the limiter slot's wire of before 0.18.0 (retryAt, an instant) and must be rebuilt for 0.18.0");
        for wait in ["-1", "1.5", "1e300", r#""5""#, "null"] {
            let answer = Js::parse(format!(r#"{{"granted":false,"retryAfterMs":{wait}}}"#).as_bytes()).unwrap();
            let given = answer.get("retryAfterMs").unwrap().to_json();
            assert_eq!(grant_of(&answer, 0), Err(format!("retryAfterMs: expected a whole number from 0 to 9007199254740991, got {given}")), "{wait}");
        }
        assert_eq!(grant_of(&Js::parse(br#"{"granted":false,"retryAfterMs":0}"#).unwrap(), 5), Ok(Grant::Refused { retry_at_ms: 5 }));

        let old_throttle = Js::parse(br#"{"key":"k","until":"2026-10-21T12:00:30.000Z"}"#).unwrap();
        assert_eq!(
            hold_until(&old_throttle, 0),
            Err("forMs: missing: the host speaks the limiter slot's wire of before 0.18.0 (until, an instant) and must be upgraded to 0.18.0".to_string())
        );
        for hold in ["0", "-5", "1.5", "1e300", r#""5""#, "null"] {
            let params = Js::parse(format!(r#"{{"key":"k","forMs":{hold}}}"#).as_bytes()).unwrap();
            let given = params.get("forMs").unwrap().to_json();
            assert_eq!(hold_until(&params, 0), Err(format!("forMs: {}, got {given}", crate::limiter::WHOLE_NUMBER)), "{hold}");
        }
    }
}
