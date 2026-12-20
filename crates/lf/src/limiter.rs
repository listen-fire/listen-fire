//! The limiter slot (plans/cloud-native-2026-10-06/22_everywhere_plan.md,
//! Henry 2026-10-18): what keeps listen-fire's calls to modules and models inside
//! the provider's limits. The engine knows nothing of limits; listen-fire asks the
//! slot before each call to a module (crate::credential_calls) and each
//! call to the models role's module (crate::remote_slots), and holds the call until it is granted.
//! A module that declares `hostLimits` asks instead, before each request to
//! its provider, at the limits door (crate::limits_door).
//!
//! The contract (docs/contracts/limiter-slot.md) never waits: `acquire`
//! answers granted (with a permit to release) or refused (with when to ask
//! again), so a limiter shared by many hosts is just another module filling
//! the slot. Every request carries the limits it is under, so no limiter
//! reads a manifest. listen-fire's built-in, `limiter=@builtin/memory`, keeps them in
//! process (MemoryLimiter); a module, run as a process or installed, is crate::limiter_module.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use tokio::sync::Notify;

use crate::json::Js;
use crate::limiter_module::ModuleLimiter;

/// What a declared limit is counted per (protocol.ts `LIMIT_SCOPES`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Credential,
    Module,
    Install,
    Team,
}

impl Scope {
    fn of(name: &str) -> Option<Scope> {
        match name {
            "credential" => Some(Scope::Credential),
            "module" => Some(Scope::Module),
            "install" => Some(Scope::Install),
            "team" => Some(Scope::Team),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Scope::Credential => "credential",
            Scope::Module => "module",
            Scope::Install => "install",
            Scope::Team => "team",
        }
    }
}

/// One limit a module's manifest declares (`WireDeclaredLimit`), or a
/// built-in core module carries.
#[derive(Debug, Clone, PartialEq)]
pub struct DeclaredLimit {
    pub scope: Scope,
    pub rate: Option<Rate>,
    pub concurrent: Option<u64>,
}

/// At most `calls` in any `per_ms`, kept by a token bucket (`bucket_of`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rate {
    pub calls: u64,
    pub per_ms: u64,
    /// The bucket's size in calls, where the module declared one (`burst_bound`).
    pub burst: Option<u64>,
}

/// What a module's manifest says about its limits: the limits, and whether
/// it asks the host before each request to its provider (`hostLimits`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ModuleLimits {
    pub declared: Vec<DeclaredLimit>,
    /// Counted per provider request at the limits door (crate::limits_door)
    /// on a call listen-fire hands the door; per call otherwise.
    pub per_request: bool,
}

/// A manifest answer's `limits` and `hostLimits`.
pub fn module_limits_of(manifest: &Js) -> Result<ModuleLimits, String> {
    let per_request = match manifest.get("hostLimits") {
        None => false,
        Some(Js::Bool(asks)) => *asks,
        Some(_) => return Err("hostLimits: expected true or false".into()),
    };
    Ok(ModuleLimits { declared: limits_of(manifest)?, per_request })
}

/// A manifest answer's `limits`, held to `WireDeclaredLimit` and to the most a module may declare.
pub fn limits_of(manifest: &Js) -> Result<Vec<DeclaredLimit>, String> {
    limits_within(manifest, crate::request_gate::settings().most_declared_limits)
}

/// `limits_of`, refusing more than `most` limits: each is a bucket per credential, install and tenant.
pub(crate) fn limits_within(manifest: &Js, most: u64) -> Result<Vec<DeclaredLimit>, String> {
    let Some(limits) = manifest.get("limits") else { return Ok(Vec::new()) };
    let limits = limits.as_array().ok_or("limits: expected a list")?;
    if limits.len() as u64 > most {
        return Err(format!("limits: {} limits are declared, and a module may declare at most {most} ({})", limits.len(), crate::request_gate::DECLARED_LIMITS_ENV));
    }
    limits
        .iter()
        .enumerate()
        .map(|(i, limit)| {
            let at = |m: &str| format!("limits.{i}: {m}");
            let scope = limit.get("scope").and_then(Js::as_str).and_then(Scope::of).ok_or_else(|| at("scope: expected credential, module, install or team"))?;
            let whole = |key: &str| match limit.get(key) {
                None => Ok(None),
                Some(Js::Num(n)) => n.as_u64().filter(|n| *n > 0).map(Some).ok_or_else(|| at(&format!("{key}: expected a whole number above 0"))),
                Some(_) => Err(at(&format!("{key}: expected a whole number above 0"))),
            };
            let per = match limit.get("per") {
                None => None,
                Some(per) => Some(per.as_str().and_then(duration_ms).ok_or_else(|| at("per: expected a duration (500ms, 10s, 1m, 1h, 1d)"))?),
            };
            let calls = whole("calls")?;
            let burst = burst_of(calls, limit.get("burst")).map_err(|m| at(&m))?;
            let rate = match (calls, per) {
                (Some(calls), Some(per_ms)) => Some(Rate { calls, per_ms, burst }),
                (None, None) => None,
                _ => return Err(at("`calls` and `per` go together")),
            };
            let concurrent = whole("concurrent")?;
            if rate.is_none() && concurrent.is_none() {
                return Err(at("a limit declares `calls` and `per`, or `concurrent`, or both"));
            }
            Ok(DeclaredLimit { scope, rate, concurrent })
        })
        .collect()
}

/// A limit's `burst` as written beside its `calls`, held to `burst_bound`:
/// the reading of `burstRefusal` (engine-contracts), with its texts.
pub fn burst_of(calls: Option<u64>, burst: Option<&Js>) -> Result<Option<u64>, String> {
    let burst = match burst {
        None | Some(Js::Null) => return Ok(None),
        Some(burst) => burst,
    };
    let Some(calls) = calls else { return Err("burst: goes with `calls` and `per`".into()) };
    let whole = match burst {
        Js::Num(n) => n.as_u64(),
        _ => None,
    };
    let burst = whole.ok_or_else(|| format!("burst: expected a whole number above 0, got {}", burst.to_json()))?;
    burst_bound(calls, burst)?;
    Ok(Some(burst))
}

/// A `burst` leaves at least one call of refill in a window: at most 95% of
/// `calls` less one, reckoned in whole numbers so every limiter agrees at the
/// edge (`burstRefusal` in engine-contracts).
pub fn burst_bound(calls: u64, burst: u64) -> Result<(), String> {
    if burst < 1 {
        return Err(format!("burst: expected a whole number above 0, got {burst}"));
    }
    let most = (95 * u128::from(calls)).saturating_sub(100) / 100;
    if most < 1 {
        return Err(format!("burst: a limit of 1 or 2 calls takes no burst, and this one has {calls}"));
    }
    if u128::from(burst) > most {
        return Err(format!("burst: {burst} is above {most}, the most a limit of {calls} calls takes (95% of calls, less one)"));
    }
    Ok(())
}

/// `500ms`, `10s`, `1m`, `1h`, `1d` (`WireLimitDuration`).
pub fn duration_ms(text: &str) -> Option<u64> {
    let split = text.find(|c: char| !c.is_ascii_digit())?;
    let (digits, unit) = text.split_at(split);
    if digits.starts_with('0') {
        return None;
    }
    let n: u64 = digits.parse().ok()?;
    let unit_ms = match unit {
        "ms" => 1,
        "s" => 1_000,
        "m" => 60_000,
        "h" => 3_600_000,
        "d" => 86_400_000,
        _ => return None,
    };
    n.checked_mul(unit_ms)
}

/// Who a call is made as: what each scope counts it by.
pub struct Caller<'a> {
    pub module: &'a str,
    /// The install's entry; None where the module has none of its own.
    pub install: Option<&'a str>,
    /// The credential the call is made as, if any.
    pub credential: Option<&'a str>,
    pub team: &'a str,
}

/// A call's own provider holds no longer than a segment runs (the wall
/// clock's default): a permit its holder never released lapses then.
pub const HOLD_MS: u64 = 900_000;

impl Caller<'_> {
    /// Where a provider's throttle lands: the credential the call is made
    /// as, else its install, else the module.
    pub fn throttle_key(&self) -> String {
        format!("{}|throttle|{}", self.module, self.credential.or(self.install).unwrap_or(""))
    }

    fn value(&self, scope: Scope) -> &str {
        match scope {
            Scope::Module => "",
            Scope::Team => self.team,
            // Counted by the narrower thing when the call has it, else the wider.
            Scope::Install => self.install.unwrap_or(""),
            Scope::Credential => self.credential.or(self.install).unwrap_or(""),
        }
    }

    /// The request for one call under `limits`, costing one.
    pub fn request(&self, limits: &[DeclaredLimit]) -> Acquire {
        let limits = limits
            .iter()
            .enumerate()
            .map(|(i, limit)| Bucket {
                // The index keeps two limits on one scope (per minute, per day) apart.
                key: format!("{}|{}|{}|{i}", self.module, limit.scope.name(), self.value(limit.scope)),
                rate: limit.rate,
                concurrent: limit.concurrent,
            })
            .collect();
        Acquire { key: self.throttle_key(), cost: 1, limits, hold_ms: HOLD_MS }
    }
}

/// One limit a request is under, resolved to the bucket it counts in.
#[derive(Debug, Clone, PartialEq)]
pub struct Bucket {
    pub key: String,
    pub rate: Option<Rate>,
    pub concurrent: Option<u64>,
}

/// The numbers a limiter counts in are whole numbers a float holds exactly,
/// above 0: a `calls` of 0 would grant one a window, a `per_ms` of 0 never
/// refuse, a negative `cost` refill the bucket. The texts are the TypeScript
/// limiter's (`readRequest`).
pub const WHOLE_NUMBER: &str = "expected a whole number from 1 to 9007199254740991";
const MOST_COUNTED: u64 = 9_007_199_254_740_991;

pub fn is_counted(n: u64) -> bool {
    (1..=MOST_COUNTED).contains(&n)
}

/// Refused unless the request is one a limiter can keep: a cost and every
/// `calls`, `per_ms` and `concurrent` a whole number above 0, each bucket named
/// once, and each `burst` within `burst_bound` (the TypeScript `readRequest`).
pub fn check_request(request: &Acquire) -> Result<(), String> {
    if !is_counted(request.cost) {
        return Err(format!("cost: {WHOLE_NUMBER}"));
    }
    for (i, limit) in request.limits.iter().enumerate() {
        if request.limits[..i].iter().any(|earlier| earlier.key == limit.key) {
            return Err(format!("limits[{i}].key: {} is named twice", Js::str(&limit.key).to_json()));
        }
        if let Some(rate) = &limit.rate {
            if !is_counted(rate.calls) {
                return Err(format!("limits[{i}].calls: {WHOLE_NUMBER}"));
            }
            if !is_counted(rate.per_ms) {
                return Err(format!("limits[{i}].perMs: {WHOLE_NUMBER}"));
            }
        }
        if limit.concurrent.is_some_and(|concurrent| !is_counted(concurrent)) {
            return Err(format!("limits[{i}].concurrent: {WHOLE_NUMBER}"));
        }
        if let Some(Rate { calls, burst: Some(burst), .. }) = limit.rate {
            burst_bound(calls, burst).map_err(|m| format!("limits[{i}].{m}"))?;
        }
    }
    Ok(())
}

/// `limiter.acquire`'s request: granted only when every bucket has room and
/// `key` is not throttled, and then counted in all of them at once, so a
/// refused call spends nothing anywhere.
#[derive(Debug, Clone, PartialEq)]
pub struct Acquire {
    pub key: String,
    pub cost: u64,
    pub limits: Vec<Bucket>,
    /// A permit never released lapses after this long.
    pub hold_ms: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Grant {
    Granted { permit: String },
    /// Ask again at this instant (epoch milliseconds).
    Refused { retry_at_ms: i64 },
}

/// Why a limiter did not answer a call.
#[derive(Debug, Clone, PartialEq)]
pub enum LimiterError {
    /// The request is not one a limiter keeps (the slot's `bad_request`): asking again is no use.
    BadRequest(String),
    /// The limiter failed; asking again may serve.
    Failed(String),
}

impl std::fmt::Display for LimiterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LimiterError::BadRequest(message) | LimiterError::Failed(message) => f.write_str(message),
        }
    }
}

impl From<LimiterError> for String {
    fn from(error: LimiterError) -> String {
        error.to_string()
    }
}

/// The slot's contract. No method waits: a refusal says when to ask again.
pub trait Limiter: Send + Sync {
    fn acquire(&self, request: &Acquire) -> Result<Grant, LimiterError>;
    fn release(&self, permit: &str) -> Result<(), LimiterError>;
    /// The provider asked for no call on `key` before `until_ms`.
    fn throttle(&self, key: &str, until_ms: i64) -> Result<(), LimiterError>;
    /// Notified when a permit is released, for a limiter in this process: a
    /// waiter then asks again before its `retry_at`.
    fn released(&self) -> Option<&Notify> {
        None
    }
    /// `acquire` for a caller on a runtime: a limiter that answers from another thread or process
    /// is awaited, so the runtime's other tasks run meanwhile. One in this process answers at once.
    fn acquire_awaited<'a>(&'a self, request: &'a Acquire) -> Awaited<'a, Grant> {
        Box::pin(std::future::ready(self.acquire(request)))
    }
    fn release_awaited<'a>(&'a self, permit: &'a str) -> Awaited<'a, ()> {
        Box::pin(std::future::ready(self.release(permit)))
    }
    fn throttle_awaited<'a>(&'a self, key: &'a str, until_ms: i64) -> Awaited<'a, ()> {
        Box::pin(std::future::ready(self.throttle(key, until_ms)))
    }
    /// For a limiter outside this process: its name, and the longest its client waits for an
    /// answer. A release still on its way when listen-fire exits is waited for that long.
    fn reached(&self) -> Option<Reached> {
        None
    }
}

/// A limiter outside this process, as `releases_sent` names and waits for it.
#[derive(Debug, Clone, PartialEq)]
pub struct Reached {
    pub name: String,
    pub within: Duration,
}

/// A limiter's answer, awaited.
pub type Awaited<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = Result<T, LimiterError>> + Send + 'a>>;

pub fn now_ms() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

/// What a vendor reports of its own budget on a success.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VendorBudget {
    pub remaining: u64,
    /// Epoch ms when the vendor's window resets.
    pub reset_at_ms: i64,
}

/// Each family of success headers: the remaining count, then its reset.
const BUDGET_FAMILIES: [(&str, &str); 4] = [
    ("anthropic-ratelimit-requests-remaining", "anthropic-ratelimit-requests-reset"),
    ("anthropic-ratelimit-tokens-remaining", "anthropic-ratelimit-tokens-reset"),
    ("x-ratelimit-remaining-requests", "x-ratelimit-reset-requests"),
    ("x-ratelimit-remaining-tokens", "x-ratelimit-reset-tokens"),
];

/// The longest a wait named by a vendor or a module holds a key: the bound
/// `vendorWaitMs` holds a wait to (module-runtime/vendor_wait.ts), so a
/// hostile or absurd value can hold neither a caller nor its fleet for long.
pub const MOST_WAIT_MS: i64 = 120_000;

/// The shortest such wait, `vendorWaitMs`'s too, so an asked wait of nothing does not spin.
/// Both bounds are in engine-contracts' vendor-wait.json, which both languages' tests read.
pub const LEAST_WAIT_MS: i64 = 1_000;

/// A wait of `ms` named by a vendor or a module, held to `LEAST_WAIT_MS` and `MOST_WAIT_MS`.
pub fn held_wait_ms(ms: f64) -> i64 {
    // Clamped first, so the cast is exact.
    ms.round().clamp(LEAST_WAIT_MS as f64, MOST_WAIT_MS as f64) as i64
}

/// A wait a vendor or a module names, as it names it. A member that is absent is `None`: whatever
/// arrived is read by `named_wait_ms`.
#[derive(Debug, Clone, Copy)]
pub enum NamedWait<'a> {
    /// Milliseconds: the limits door's `retryAfterMs`.
    Ms(Option<&'a Js>),
    /// Seconds: a module answer's `retryAfter`.
    Seconds(Option<&'a Js>),
    /// A vendor's `Retry-After` header: seconds, or an HTTP date.
    Header(Option<&'a str>),
}

/// What a named wait is: a length of time held to its bounds, no wait named (absent or null), or
/// not a wait at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NamedRead {
    Wait(i64),
    None,
    Unreadable,
}

/// Every wait a vendor or a module names is read here: a number of at least 0, whole or not, or
/// for a header a date (one already past is the least wait), held to `LEAST_WAIT_MS` and
/// `MOST_WAIT_MS`. Absent or null names no wait. Anything else (a negative number, text that is
/// not a number, a header that is neither seconds nor a date, an object) is unreadable: the limits
/// door answers a bad request, and where nobody can be told (`named_wait_or_least_ms`) it is logged
/// and taken as the least wait. The cases are vendor-wait.json's, which the TypeScript `namedWait`
/// is held to as well.
pub fn named_wait_ms(named: NamedWait<'_>, now_ms: i64) -> NamedRead {
    static HTTP_DATE: jiff::fmt::rfc2822::DateTimeParser = jiff::fmt::rfc2822::DateTimeParser::new();
    let number = |value: Option<&Js>, unit: f64| match value {
        None | Some(Js::Null) => NamedRead::None,
        Some(Js::Num(n)) => match n.as_f64().filter(|n| n.is_finite() && *n >= 0.0) {
            Some(n) => NamedRead::Wait(held_wait_ms(n * unit)),
            None => NamedRead::Unreadable,
        },
        Some(_) => NamedRead::Unreadable,
    };
    match named {
        NamedWait::Ms(value) => number(value, 1.0),
        NamedWait::Seconds(value) => number(value, 1000.0),
        NamedWait::Header(None) => NamedRead::None,
        NamedWait::Header(Some(text)) => {
            let text = text.trim();
            let (whole, fraction) = text.split_once('.').unwrap_or((text, "0"));
            let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
            let ms = if digits(whole) && digits(fraction) {
                text.parse::<f64>().ok().map(|seconds| seconds * 1000.0)
            } else {
                HTTP_DATE.parse_timestamp(text).ok().map(|at| at.as_millisecond().saturating_sub(now_ms) as f64)
            };
            ms.map_or(NamedRead::Unreadable, |ms| NamedRead::Wait(held_wait_ms(ms)))
        }
    }
}

/// How `named_wait_or_least_ms` reads a wait: from when, and what it says of one it cannot read.
pub struct ReadingWait<Say: FnOnce()> {
    pub now_ms: i64,
    pub say: Say,
}

/// A named wait where nobody can be told it is not readable: `say` is called, and the least wait
/// is taken, since the other side did ask for one. None when no wait was named.
pub fn named_wait_or_least_ms<Say: FnOnce()>(named: NamedWait<'_>, reading: ReadingWait<Say>) -> Option<i64> {
    let ReadingWait { now_ms, say } = reading;
    match named_wait_ms(named, now_ms) {
        NamedRead::Wait(ms) => Some(ms),
        NamedRead::None => None,
        NamedRead::Unreadable => {
            say();
            Some(LEAST_WAIT_MS)
        }
    }
}

/// The instant a wait of `wait_ms`, named by a vendor or a module, ends from
/// `now_ms`, the wait held to its bounds (`held_wait_ms`): every such wait
/// enters listen-fire here.
pub fn wait_ends(now_ms: i64, wait_ms: u64) -> i64 {
    now_ms.saturating_add(held_wait_ms(wait_ms as f64))
}

/// OpenAI's reset form: a Go-style duration, `"1s"`, `"6m0s"`, `"20ms"`.
fn go_duration_ms(text: &str) -> Option<f64> {
    let (mut rest, mut total) = (text, 0.0);
    while !rest.is_empty() {
        let digits = rest.find(|c: char| !(c.is_ascii_digit() || c == '.')).filter(|at| *at > 0)?;
        let amount: f64 = rest[..digits].parse().ok()?;
        let (unit_ms, unit_len) = [("ms", 1.0), ("h", 3_600_000.0), ("m", 60_000.0), ("s", 1_000.0)].into_iter().find_map(|(unit, ms)| rest[digits..].starts_with(unit).then_some((ms, unit.len())))?;
        total += amount * unit_ms;
        rest = &rest[digits + unit_len..];
    }
    Some(total)
}

/// A reset as epoch ms: an ISO timestamp (Anthropic), seconds from now, or a
/// duration from now (OpenAI).
fn reset_instant(value: &str, now_ms: i64) -> Option<i64> {
    let text = value.trim();
    // A float cast to i64 saturates; the sum must too.
    if let Ok(seconds) = text.parse::<f64>() {
        return (seconds.is_finite() && seconds >= 0.0).then(|| now_ms.saturating_add((seconds * 1000.0).round() as i64));
    }
    if let Some(ms) = go_duration_ms(text) {
        return Some(now_ms.saturating_add(ms.round() as i64));
    }
    text.parse::<jiff::Timestamp>().ok().map(|at| at.as_millisecond())
}

/// The budget a vendor reported on a success, from its rate-limit headers
/// (`header` looks one up by lowercase name): Anthropic's
/// `anthropic-ratelimit-{requests,tokens}-{remaining,reset}` and OpenAI's
/// `x-ratelimit-{remaining,reset}-{requests,tokens}`. Where several report,
/// the one that binds: an exhausted one (latest reset), else the least
/// remaining. The same reading as `vendorBudget` in TypeScript.
pub fn vendor_budget(header: &dyn Fn(&str) -> Option<String>, now_ms: i64) -> Option<VendorBudget> {
    let reports: Vec<VendorBudget> = BUDGET_FAMILIES
        .iter()
        .filter_map(|(remaining, reset)| {
            let remaining = header(remaining)?.trim().parse::<u64>().ok()?;
            // A reset is when a budget refills, not a wait asked for: held to the most only, as `vendorBudget` holds it.
            let reset_after_ms = reset_instant(&header(reset)?, now_ms)?.saturating_sub(now_ms).clamp(0, MOST_WAIT_MS);
            let reset_at_ms = now_ms.saturating_add(reset_after_ms);
            Some(VendorBudget { remaining, reset_at_ms })
        })
        .collect();
    let exhausted = reports.iter().filter(|report| report.remaining == 0).max_by_key(|report| report.reset_at_ms);
    exhausted.or_else(|| reports.iter().min_by_key(|report| report.remaining)).copied()
}

/// A vendor's reported budget, taken early: spent (`remaining` 0), it closes
/// `key` until the reset as the vendor's 429 would. Anything left changes
/// nothing: the bucket the limiter keeps is the module's declared budget, set
/// on purpose, and the vendor's count is advisory (shared with the key's other
/// clients, stale when read), so it never reshapes that bucket.
pub async fn budget_after(limiter: &dyn Limiter, key: &str, budget: Option<VendorBudget>, now_ms: i64) -> Result<(), String> {
    match budget {
        Some(budget) if budget.remaining == 0 && budget.reset_at_ms > now_ms => Ok(limiter.throttle_awaited(key, budget.reset_at_ms).await?),
        _ => Ok(()),
    }
}

/// A granted call: released when dropped.
pub struct Held {
    limiter: Arc<dyn Limiter>,
    permit: String,
}

impl Drop for Held {
    fn drop(&mut self) {
        release_dropped(self.limiter.clone(), std::mem::take(&mut self.permit), |message| eprintln!("listen-fire: the limiter did not release a permit: {message}"));
    }
}

/// Releases `permit` for a drop, which cannot await. A limiter in this process answers at once,
/// so it is asked here, and its waiters wake before the drop returns. Any other is handed to the
/// runtime to send: against a silent limiter the dropping thread would otherwise stand still for
/// the limiter's time limit. Such a release is counted in `SENDING` until it is answered, and
/// every way out of the process waits for it (`releases_sent`): a one shot command ends right
/// after its last call, and a release left unsent holds its place until the place's `holdMs`.
/// A release that fails is only logged, since the permit's place lapses then anyway. With no
/// runtime at hand, it is asked on this thread, under the limiter's own time limit.
pub fn release_dropped(limiter: Arc<dyn Limiter>, permit: String, failed: impl FnOnce(LimiterError) + Send + 'static) {
    SENDING.release_dropped(limiter, permit, failed);
}

/// Counts a release to `limiter` in `SENDING` until the guard is dropped, so every way out of the
/// process waits for it. Taken before the release exists where a permit may still be granted: the
/// limits door's acquire, whose asker may be gone when its grant arrives (crate::limits_door).
pub fn on_its_way(limiter: &dyn Limiter) -> OnItsWay {
    SENDING.on_its_way(limiter)
}

/// The releases handed to the runtime and not yet answered, each with the limiter it goes to.
#[derive(Default)]
struct Sending {
    next: u64,
    pending: HashMap<u64, Reached>,
}

/// The table of releases on their way, with the means to wait for it to empty. One table serves
/// the process (`SENDING`); a test makes its own, so releases of other tests are not waited for.
#[derive(Default)]
pub(crate) struct Table {
    sending: Mutex<Sending>,
    /// Told each time a release is answered: `wait` awaits it, `wait_blocking` waits on it.
    answered: Notify,
    answered_blocking: std::sync::Condvar,
}

static SENDING: std::sync::LazyLock<Arc<Table>> = std::sync::LazyLock::new(Arc::default);

impl Table {
    /// `release_dropped`, counted in this table.
    pub(crate) fn release_dropped(self: &Arc<Self>, limiter: Arc<dyn Limiter>, permit: String, failed: impl FnOnce(LimiterError) + Send + 'static) {
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) if limiter.released().is_none() => {
                let sending = self.on_its_way(limiter.as_ref());
                runtime.spawn(async move {
                    let released = limiter.release_awaited(&permit).await;
                    if let Err(error) = released {
                        failed(error);
                    }
                    drop(sending);
                });
            }
            _ => {
                if let Err(error) = limiter.release(&permit) {
                    failed(error);
                }
            }
        }
    }

    fn on_its_way(self: &Arc<Self>, limiter: &dyn Limiter) -> OnItsWay {
        let reached = limiter.reached().unwrap_or_else(|| Reached { name: "the limiter".into(), within: crate::role_contract::LIMITER.host_waits() });
        self.start(reached)
    }

    /// `releases_sent` for the releases counted in this table.
    pub(crate) async fn releases_sent(&self) {
        let Some(bound) = self.bound().map(exit_bound_now) else { return };
        for line in self.wait(bound).await {
            eprintln!("{line}");
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Sending> {
        self.sending.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn start(self: &Arc<Self>, reached: Reached) -> OnItsWay {
        let mut sending = self.lock();
        sending.next += 1;
        let id = sending.next;
        sending.pending.insert(id, reached);
        OnItsWay { table: self.clone(), id }
    }

    /// How long the exit waits: the longest client limit among the limiters sent to when it begins.
    fn bound(&self) -> Option<Duration> {
        self.lock().pending.values().map(|reached| reached.within).max()
    }

    /// Waits until no release is on its way at the moment it looks, which it does again after each
    /// is answered, so one handed over meanwhile is waited for too; or until `bound`, taken once by
    /// the caller, ends. Then one line per limiter that still has releases on their way.
    async fn wait(&self, bound: Duration) -> Vec<String> {
        let deadline = tokio::time::Instant::now() + bound;
        loop {
            let answered = self.answered.notified();
            tokio::pin!(answered);
            answered.as_mut().enable();
            if self.lock().pending.is_empty() {
                return Vec::new();
            }
            if tokio::time::timeout_at(deadline, answered).await.is_err() {
                return self.lock().unsent_lines(bound);
            }
        }
    }

    /// `wait` for a thread that is not the runtime's.
    fn wait_blocking(&self, bound: Duration) -> Vec<String> {
        let deadline = std::time::Instant::now() + bound;
        let mut sending = self.lock();
        while !sending.pending.is_empty() {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                return sending.unsent_lines(bound);
            }
            sending = self.answered_blocking.wait_timeout(sending, left).unwrap_or_else(|p| p.into_inner()).0;
        }
        Vec::new()
    }
}

impl Sending {
    /// One line per limiter that still has releases on their way.
    fn unsent_lines(&self, waited: Duration) -> Vec<String> {
        let mut unsent: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
        for reached in self.pending.values() {
            *unsent.entry(&reached.name).or_default() += 1;
        }
        unsent.into_iter().map(|(name, count)| unsent_line(name, count, waited)).collect()
    }
}

/// One release in a `Table`, until dropped: when it is answered, or when the runtime sending it
/// goes and drops its task, since such a release is never sent and nothing should wait for it.
pub struct OnItsWay {
    table: Arc<Table>,
    id: u64,
}

impl Drop for OnItsWay {
    fn drop(&mut self) {
        self.table.lock().pending.remove(&self.id);
        self.table.answered.notify_waiters();
        self.table.answered_blocking.notify_all();
    }
}

fn unsent_line(limiter: &str, count: usize, waited: Duration) -> String {
    let releases = if count == 1 { "1 release".to_string() } else { format!("{count} releases") };
    format!("listen-fire: {releases} to {limiter} not answered within {waited:?}, so not sent before listen-fire exits; the place each holds lapses at its holdMs")
}

/// Waits until every release handed to the runtime is answered, at most the longest client limit
/// among their limiters; then names each limiter whose releases were not sent, and how many.
/// Awaited on the runtime that sends them, so it drives them meanwhile. The client's own limit ends
/// each release first, so the bound is a backstop.
pub async fn releases_sent() {
    SENDING.releases_sent().await;
}

/// The least the waits at exit may be given, whatever a deadline leaves: a release that is sent and
/// answered takes a moment.
const LEAST_EXIT_WAIT: Duration = Duration::from_secs(3);

static EXIT_DEADLINE: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

/// A process with a time to be gone by (`listen-fire serve`'s stop, which fits the 30 s a host gives
/// before it kills the process) says so: the waits at exit then end at `deadline`, but never give less
/// than `LEAST_EXIT_WAIT`. Without it they wait their limiters' own limits, which can pass 30 s.
pub fn end_exit_waits_by(deadline: std::time::Instant) {
    let _ = EXIT_DEADLINE.set(deadline);
}

fn exit_bound_now(bound: Duration) -> Duration {
    exit_bound(bound, EXIT_DEADLINE.get().copied(), std::time::Instant::now())
}

fn exit_bound(bound: Duration, deadline: Option<std::time::Instant>, now: std::time::Instant) -> Duration {
    match deadline {
        None => bound,
        Some(deadline) => bound.min(deadline.saturating_duration_since(now).max(LEAST_EXIT_WAIT)),
    }
}

/// Every way out of the process: the places the limits door holds for calls still in flight are
/// released, then every release on its way is waited for (`releases_sent`).
pub async fn on_the_way_out() {
    crate::limits_door::release_open_at_exit();
    releases_sent().await;
}

/// `on_the_way_out` for a thread that is not the runtime's (`releases_sent_blocking`).
pub fn on_the_way_out_blocking() {
    crate::limits_door::release_open_at_exit();
    releases_sent_blocking();
}

/// `releases_sent` for a thread that is not the runtime's, which goes on sending meanwhile: never
/// call it on the runtime's own thread, whose tasks would then stand still for the whole bound.
pub fn releases_sent_blocking() {
    let Some(bound) = SENDING.bound().map(exit_bound_now) else { return };
    for line in SENDING.wait_blocking(bound) {
        eprintln!("{line}");
    }
}

/// A wait for a place longer than this is said, once per wait.
pub const SAID_WAIT: Duration = Duration::from_secs(5);

/// The line a call that waits `wait` for a place under `request` says, if the wait is long enough to say.
pub fn wait_line(request: &Acquire, wait: Duration) -> Option<String> {
    if wait <= SAID_WAIT {
        return None;
    }
    let limits: Vec<String> = request
        .limits
        .iter()
        .map(|bucket| {
            let rate = bucket.rate.map(|rate| format!("{} calls per {}ms", rate.calls, rate.per_ms));
            let concurrent = bucket.concurrent.map(|n| format!("{n} at once"));
            format!("\"{}\" ({})", bucket.key, [rate, concurrent].into_iter().flatten().collect::<Vec<_>>().join(", "))
        })
        .collect();
    let under = if limits.is_empty() { format!("the hold on \"{}\"", request.key) } else { limits.join(" and ") };
    Some(format!("listen-fire: the limiter asks a call to wait {:.1}s for a place under {under}", wait.as_secs_f64()))
}

/// Acquire `request` from `limiter`, waiting in process while it is refused.
pub async fn acquire(limiter: &Arc<dyn Limiter>, request: &Acquire) -> Result<Held, String> {
    let mut said = false;
    loop {
        // Listening before asking, so a release between the refusal and the
        // wait still wakes it.
        let mut released = limiter.released().map(|n| Box::pin(n.notified()));
        if let Some(released) = released.as_mut() {
            released.as_mut().enable();
        }
        let retry_at_ms = match limiter.acquire_awaited(request).await? {
            Grant::Granted { permit } => return Ok(Held { limiter: limiter.clone(), permit }),
            Grant::Refused { retry_at_ms } => retry_at_ms,
        };
        // THE PAUSE SEAM (CONCERNS.md, r-limits): a host that parks a segment
        // on a limit (park reason `limit`, woken at `retry_at_ms`) would hand
        // the run back here instead of holding it in process. Today listen-fire waits.
        // A limiter's own wait has no cap (a limit of so many a month has long waits by right): only
        // its sum with this host's clock is held from wrapping.
        let wait = Duration::from_millis(u64::try_from(retry_at_ms.saturating_sub(now_ms())).unwrap_or(0));
        if !said && let Some(line) = wait_line(request, wait) {
            eprintln!("{line}");
            said = true;
        }
        match released {
            Some(released) => {
                let _ = tokio::time::timeout(wait, released).await;
            }
            None => tokio::time::sleep(wait).await,
        }
    }
}

// ── The slot listen-fire's calls ask ─────────────────────────────────────────────────

static SLOT: RwLock<Option<Arc<dyn Limiter>>> = RwLock::new(None);

/// The limiter the project's slot names, set as its session opens; the
/// built-in until then. One process serves one project, as the model
/// requests' slots did before the limiter slot.
pub fn slot() -> Arc<dyn Limiter> {
    if let Some(limiter) = SLOT.read().unwrap_or_else(|p| p.into_inner()).as_ref() {
        return limiter.clone();
    }
    let mut slot = SLOT.write().unwrap_or_else(|p| p.into_inner());
    slot.get_or_insert_with(|| Arc::new(MemoryLimiter::default())).clone()
}

pub fn install(limiter: Arc<dyn Limiter>) {
    *SLOT.write().unwrap_or_else(|p| p.into_inner()) = Some(limiter);
}

/// The limiter the project's slot names, opened with its settings.
pub fn of_project(project: &crate::project::Project, credentials: &crate::secrets::Credentials) -> Result<Arc<dyn Limiter>, String> {
    let module = &project.core.limiter;
    match &module.fills {
        crate::core::Fills::Process(process) => {
            let settings = crate::core::settings_of(credentials, module)?;
            Ok(Arc::new(ModuleLimiter::reach(ModuleLimiter::process_client(&module.name, process, &settings)?)))
        }
        // Compiled now, so a file that does not load fails the command's open; its manifest is read, and the
        // addresses its settings give are lent, at the first call (crate::slot_client).
        crate::core::Fills::Installed(role) => {
            let settings = crate::core::settings_of(credentials, module)?;
            let lends = crate::core::Lends::AfterManifest { project_root: project.root.clone() };
            let installing = crate::core::Installing { settings: &settings, entry: crate::core::InstallEntry::of(credentials, module), lends };
            Ok(Arc::new(ModuleLimiter::reach(ModuleLimiter::kept_client(crate::core::reach_installed(role, installing)?))))
        }
        crate::core::Fills::BuiltIn => Ok(Arc::new(MemoryLimiter::default())),
    }
}

// ── The token bucket ────────────────────────────────────────────────────────

/// The share of a declared `calls` left unused: margin for the vendor's clock
/// and the network's delay.
pub const HEADROOM: f64 = 0.05;
/// The share of the usable calls that may go at once, where a limit declares no `burst`.
pub const BURST_SHARE: f64 = 0.25;
/// A refusal's `retry_at` comes up to this share of its wait later, at
/// random, so the callers it refused do not all ask again at one instant.
pub const RETRY_SPREAD: f64 = 0.1;

/// A declared rate's bucket: what may go at once, what refills over one window, and so how fast.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BucketSize {
    pub bucket: f64,
    pub refill: f64,
    pub rate_per_ms: f64,
}

/// The bucket of "`calls` per `per_ms`" (docs/contracts/limiter-slot.md), the
/// same in every limiter (`bucketOf` in TypeScript): 95% of `calls` are
/// usable; the bucket is `burst`, else a quarter of them, and at least one
/// token, or a call costing one could never pass; the rest refill over each
/// `per_ms`, at least one, so a limit always refills. A window of `per_ms` then
/// passes fewer than the bucket plus the refill, which is never more than
/// `calls`. Fractions are kept.
pub fn bucket_of(rate: &Rate) -> BucketSize {
    let calls = rate.calls as f64;
    let usable = calls - calls * HEADROOM;
    let bucket = rate.burst.map_or_else(|| (usable * BURST_SHARE).max(1.0), |burst| burst as f64);
    let refill = (usable - bucket).max(1.0);
    BucketSize { bucket, refill, rate_per_ms: refill / rate.per_ms as f64 }
}

/// The instant a refusal names: the earliest a grant could come, moved later
/// by `random` (in [0, 1)) of RETRY_SPREAD of the wait, rounded up to the
/// millisecond so it is never early, and at least a millisecond on: a token
/// short by a rounding error would otherwise name the instant it was asked,
/// and its caller would ask again at once, for ever on a clock that stands still.
fn spread_retry_at(Refusal { earliest, now }: Refusal, random: f64) -> i64 {
    let spread = earliest + random * RETRY_SPREAD * (earliest - now as f64).max(0.0);
    (spread.ceil() as i64).max(now + 1)
}

/// A refusal reckoned at `now`: the earliest instant a grant could come.
struct Refusal {
    earliest: f64,
    now: i64,
}

/// What a bucket holds when its key's hold has ended: at most one token, and what a steady
/// refill since the hold's end has made, so the one retry the vendor invited goes at once and
/// the rest at the steady rate. A minimum with what the bucket holds anyway, so a hold never
/// creates a token. The same as the TypeScript limiter's `capAfterHold`.
fn cap_after_hold(tokens: f64, rate_per_ms: f64, until: Option<i64>, now: i64) -> f64 {
    match until {
        Some(until) if until <= now => tokens.min(1.0 + rate_per_ms * (now - until) as f64),
        _ => tokens,
    }
}

// ── limiter=@builtin/memory ────────────────────────────────────────────────

/// A hold is kept this long after it ends, then forgotten, so a process that sees many keys
/// held over its life does not keep them all. The cap fades once a bucket has refilled from one
/// token, which a week covers for every limit but a bucket nearly the size of `calls` refilling
/// over days; a bucket's size is not known where holds are kept, so a fixed time stands in.
pub const FORGET_HOLD_MS: i64 = 7 * 86_400_000;

/// How soon a call refused for concurrency asks again, if no release wakes
/// it first (a permit lapsing frees a slot with no release).
const CONCURRENCY_RECHECK_MS: i64 = 1_000;

/// The limits kept in this process: each `calls`/`per` limit's token bucket,
/// a count of held permits per `concurrent` one, and the throttles providers
/// reported.
pub struct MemoryLimiter {
    state: Mutex<State>,
    released: Notify,
    /// A number in [0, 1): how far into RETRY_SPREAD a refusal's `retry_at` goes.
    random: Box<dyn Fn() -> f64 + Send + Sync>,
}

impl Default for MemoryLimiter {
    fn default() -> MemoryLimiter {
        MemoryLimiter::with_random(random_unit)
    }
}

/// A number in [0, 1) from the operating system; 0 (no spread) if it gives none.
fn random_unit() -> f64 {
    match crate::http_out::random_bytes(8) {
        Ok(bytes) => {
            let mut word = [0u8; 8];
            word.copy_from_slice(&bytes);
            (u64::from_le_bytes(word) >> 11) as f64 / (1u64 << 53) as f64
        }
        Err(why) => {
            // Every refusal would say it again; the person needs to read it once.
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| eprintln!("listen-fire: the limiter adds no random delay to the instants it names, because {why}."));
            0.0
        }
    }
}

#[derive(Default)]
struct State {
    buckets: HashMap<String, BucketState>,
    permits: HashMap<String, PermitState>,
    throttles: HashMap<String, i64>,
    next_permit: u64,
}

struct BucketState {
    /// A rate's tokens as of `at`; none until the first grant under a rate, when the bucket is full.
    tokens: Option<f64>,
    /// The latest instant the tokens were reckoned at: a clock gone back refills nothing.
    at: i64,
    held: u64,
}

struct PermitState {
    /// The concurrency buckets it holds a place in.
    holds: Vec<String>,
    lapses_at_ms: i64,
}

impl State {
    fn lapse_permits(&mut self, now: i64) {
        let lapsed: Vec<String> = self.permits.iter().filter(|(_, p)| p.lapses_at_ms <= now).map(|(id, _)| id.clone()).collect();
        for id in lapsed {
            self.free(&id);
        }
    }

    fn free(&mut self, permit: &str) -> bool {
        let Some(permit) = self.permits.remove(permit) else { return false };
        for key in permit.holds {
            if let Some(bucket) = self.buckets.get_mut(&key) {
                bucket.held = bucket.held.saturating_sub(1);
            }
        }
        true
    }

    /// The soonest lapse of a permit holding a place in `key`'s bucket.
    fn soonest_lapse(&self, key: &str) -> i64 {
        self.permits.values().filter(|p| p.holds.iter().any(|held| held == key)).map(|p| p.lapses_at_ms).min().unwrap_or(i64::MAX)
    }
}

impl MemoryLimiter {
    pub fn with_random(random: impl Fn() -> f64 + Send + Sync + 'static) -> MemoryLimiter {
        MemoryLimiter { state: Mutex::default(), released: Notify::new(), random: Box::new(random) }
    }

    fn acquire_at(&self, request: &Acquire, now: i64) -> Grant {
        let mut guard = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let state = &mut *guard;
        state.lapse_permits(now);
        let mut earliest: Option<f64> = None;
        let mut later = |at: f64| earliest = Some(earliest.map_or(at, |e| e.max(at)));
        state.throttles.retain(|_, until| until.saturating_add(FORGET_HOLD_MS) > now);
        // Kept after it ends, until forgotten: the next acquire caps each bucket (`cap_after_hold`).
        let until = state.throttles.get(&request.key).copied();
        if let Some(until) = until.filter(|until| *until > now) {
            later(until as f64);
        }
        // Each rate's tokens after this call and the instant they are reckoned at.
        let mut spends: Vec<(&str, f64, i64)> = Vec::new();
        for limit in &request.limits {
            let bucket = state.buckets.entry(limit.key.clone()).or_insert(BucketState { tokens: None, at: now, held: 0 });
            if let Some(rate) = &limit.rate {
                let sized = bucket_of(rate);
                let at = bucket.at.max(now);
                let refilled = sized.bucket.min(bucket.tokens.unwrap_or(sized.bucket) + sized.rate_per_ms * (now - bucket.at).max(0) as f64);
                let tokens = cap_after_hold(refilled, sized.rate_per_ms, until, now);
                // A call costing more than the bucket waits for a full one, and empties it.
                let need = (request.cost as f64).min(sized.bucket);
                if tokens < need {
                    later(at as f64 + (need - tokens) / sized.rate_per_ms);
                }
                spends.push((&limit.key, tokens - need, at));
            }
            if limit.concurrent.is_some_and(|most| bucket.held >= most) {
                later(state.soonest_lapse(&limit.key).min(now + CONCURRENCY_RECHECK_MS) as f64);
            }
        }
        if let Some(earliest) = earliest {
            return Grant::Refused { retry_at_ms: spread_retry_at(Refusal { earliest, now }, (self.random)()) };
        }
        for (key, tokens, at) in spends {
            let bucket = state.buckets.get_mut(key).expect("each bucket was made above");
            bucket.tokens = Some(tokens);
            bucket.at = at;
        }
        let mut holds = Vec::new();
        for limit in &request.limits {
            if limit.concurrent.is_some() {
                state.buckets.get_mut(&limit.key).expect("each bucket was made above").held += 1;
                holds.push(limit.key.clone());
            }
        }
        state.next_permit += 1;
        let permit = format!("p{}", state.next_permit);
        if !holds.is_empty() {
            let lapses_at_ms = now.saturating_add(i64::try_from(request.hold_ms).unwrap_or(i64::MAX));
            state.permits.insert(permit.clone(), PermitState { holds, lapses_at_ms });
        }
        Grant::Granted { permit }
    }
}

impl Limiter for MemoryLimiter {
    fn acquire(&self, request: &Acquire) -> Result<Grant, LimiterError> {
        check_request(request).map_err(LimiterError::BadRequest)?;
        Ok(self.acquire_at(request, now_ms()))
    }

    fn release(&self, permit: &str) -> Result<(), LimiterError> {
        let freed = self.state.lock().unwrap_or_else(|p| p.into_inner()).free(permit);
        if freed {
            self.released.notify_waiters();
        }
        Ok(())
    }

    fn throttle(&self, key: &str, until_ms: i64) -> Result<(), LimiterError> {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let until = state.throttles.entry(key.to_string()).or_insert(until_ms);
        *until = (*until).max(until_ms);
        Ok(())
    }

    fn released(&self) -> Option<&Notify> {
        Some(&self.released)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caller() -> Caller<'static> {
        Caller { module: "@acme/crm", install: Some("crm"), credential: Some("alice_crm"), team: "local" }
    }

    fn headers(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |name| pairs.iter().find(|(key, _)| *key == name).map(|(_, value)| value.to_string())
    }

    const NOW: i64 = 1_792_584_000_000; // 2026-10-21T12:00:00Z

    #[test]
    fn a_vendors_budget_is_read_from_either_family_and_either_reset_form() {
        let anthropic = headers(&[("anthropic-ratelimit-requests-remaining", "0"), ("anthropic-ratelimit-requests-reset", "2026-10-21T12:00:20Z")]);
        assert_eq!(vendor_budget(&anthropic, NOW), Some(VendorBudget { remaining: 0, reset_at_ms: NOW + 20_000 }));
        let openai = headers(&[("x-ratelimit-remaining-requests", "0"), ("x-ratelimit-reset-requests", "1m2.5s")]);
        assert_eq!(vendor_budget(&openai, NOW), Some(VendorBudget { remaining: 0, reset_at_ms: NOW + 62_500 }));
        let millis = headers(&[("x-ratelimit-remaining-tokens", "3"), ("x-ratelimit-reset-tokens", "20ms")]);
        assert_eq!(vendor_budget(&millis, NOW), Some(VendorBudget { remaining: 3, reset_at_ms: NOW + 20 }));
        let seconds = headers(&[("x-ratelimit-remaining-requests", "0"), ("x-ratelimit-reset-requests", "12")]);
        assert_eq!(vendor_budget(&seconds, NOW), Some(VendorBudget { remaining: 0, reset_at_ms: NOW + 12_000 }));
    }

    #[test]
    fn the_binding_limit_wins_and_a_far_reset_is_clamped() {
        let both = headers(&[
            ("anthropic-ratelimit-requests-remaining", "50"),
            ("anthropic-ratelimit-requests-reset", "2026-10-21T12:00:05Z"),
            ("anthropic-ratelimit-tokens-remaining", "0"),
            ("anthropic-ratelimit-tokens-reset", "2026-10-21T12:00:30Z"),
        ]);
        assert_eq!(vendor_budget(&both, NOW), Some(VendorBudget { remaining: 0, reset_at_ms: NOW + 30_000 }));
        let least = headers(&[
            ("anthropic-ratelimit-requests-remaining", "50"),
            ("anthropic-ratelimit-requests-reset", "2026-10-21T12:00:05Z"),
            ("anthropic-ratelimit-tokens-remaining", "9"),
            ("anthropic-ratelimit-tokens-reset", "2026-10-21T12:00:30Z"),
        ]);
        assert_eq!(vendor_budget(&least, NOW), Some(VendorBudget { remaining: 9, reset_at_ms: NOW + 30_000 }));
        let far = headers(&[("anthropic-ratelimit-requests-remaining", "0"), ("anthropic-ratelimit-requests-reset", "2026-10-21T13:00:00Z")]);
        assert_eq!(vendor_budget(&far, NOW), Some(VendorBudget { remaining: 0, reset_at_ms: NOW + 120_000 }));
    }

    /// The clamp to 120 s held before ruling A; what this guards is the sum before it, which
    /// overflowed (a panic, and an abort in the release profile) on a reset past what an i64 holds.
    #[test]
    fn a_reset_past_what_an_instant_holds_overflows_nothing_and_ends_within_120_s() {
        for absurd in ["1e300", "99999999999999999999h"] {
            let pairs: &'static [(&str, &str)] = Box::leak(Box::new([("x-ratelimit-remaining-requests", "0"), ("x-ratelimit-reset-requests", absurd)]));
            assert_eq!(vendor_budget(&headers(pairs), NOW), Some(VendorBudget { remaining: 0, reset_at_ms: NOW + 120_000 }), "{absurd}");
        }
    }

    #[test]
    fn a_wait_a_vendor_or_a_module_names_ends_within_120_s() {
        assert_eq!(wait_ends(NOW, 5_000), NOW + 5_000);
        assert_eq!(wait_ends(NOW, 120_001), NOW + 120_000);
        assert_eq!(wait_ends(NOW, u64::MAX), NOW + 120_000);
        assert_eq!(wait_ends(i64::MAX - 1, 5_000), i64::MAX);
    }

    /// One rule for a wait a vendor or a module names, in both languages: under the least it is the
    /// least, over the most it is the most (vendor-wait.json, which the engine's tests read too).
    #[test]
    fn a_wait_a_vendor_or_a_module_names_is_held_to_the_bounds_both_languages_read() {
        let bounds = Js::parse(include_bytes!("../../../packages/engine-contracts/conformance/vendor-wait.json")).unwrap();
        let bound = |name: &str| match bounds.get(name) {
            Some(Js::Num(ms)) => ms.as_i64().unwrap(),
            other => panic!("{name}: {other:?}"),
        };
        let (least, most) = (bound("leastMs"), bound("mostMs"));
        assert_eq!((LEAST_WAIT_MS, MOST_WAIT_MS), (least, most));
        assert_eq!(wait_ends(NOW, 1), NOW + least, "the door's least, as the kit's");
        assert_eq!(wait_ends(NOW, u64::MAX), NOW + most);
    }

    /// The rows the TypeScript `namedWaitMs` is held to as well: a wait the door, a module's answer
    /// or a vendor's header names, each read the same way at its edges.
    #[test]
    fn every_named_wait_in_the_shared_table_is_read_as_the_table_says() {
        let table = Js::parse(include_bytes!("../../../packages/engine-contracts/conformance/vendor-wait.json")).unwrap();
        let now = match table.get("nowMs") {
            Some(Js::Num(ms)) => ms.as_i64().unwrap(),
            other => panic!("nowMs: {other:?}"),
        };
        let rows = table.get("named").and_then(Js::as_array).unwrap();
        assert!(rows.len() > 30, "{} rows", rows.len());
        for row in rows {
            let named = match (row.get("absent").and_then(Js::as_str), row.get("ms"), row.get("seconds"), row.get("header")) {
                (Some("ms"), None, None, None) => NamedWait::Ms(None),
                (Some("seconds"), None, None, None) => NamedWait::Seconds(None),
                (Some("header"), None, None, None) => NamedWait::Header(None),
                (None, Some(ms), None, None) => NamedWait::Ms(Some(ms)),
                (None, None, Some(seconds), None) => NamedWait::Seconds(Some(seconds)),
                (None, None, None, Some(Js::Null)) => NamedWait::Header(None),
                (None, None, None, Some(header)) => NamedWait::Header(Some(header.as_str().unwrap())),
                _ => panic!("a row names one form: {}", row.to_json()),
            };
            let expected = match (row.get("waitMs"), row.get("outcome").and_then(Js::as_str)) {
                (Some(Js::Num(ms)), None) => NamedRead::Wait(ms.as_i64().unwrap()),
                (None, Some("none")) => NamedRead::None,
                (None, Some("unreadable")) => NamedRead::Unreadable,
                other => panic!("a row says one outcome: {other:?}"),
            };
            assert_eq!(named_wait_ms(named, now), expected, "{}", row.to_json());
        }
    }

    #[test]
    fn missing_half_given_or_unreadable_budget_headers_are_no_budget() {
        for pairs in [
            &[][..],
            &[("anthropic-ratelimit-requests-remaining", "0")][..],
            &[("anthropic-ratelimit-requests-reset", "2026-10-21T12:00:20Z")][..],
            &[("x-ratelimit-remaining-requests", "lots"), ("x-ratelimit-reset-requests", "1s")][..],
            &[("x-ratelimit-remaining-requests", "0"), ("x-ratelimit-reset-requests", "soon")][..],
        ] {
            assert_eq!(vendor_budget(&headers(pairs), NOW), None, "{pairs:?}");
        }
    }

    #[test]
    fn a_spent_budget_closes_the_key_until_the_reset_and_anything_left_changes_nothing() {
        let limiter = MemoryLimiter::with_random(|| 0.0);
        let key = caller().throttle_key();
        let ask = || limiter.acquire(&caller().request(&[])).unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let budget_after = |key: &str, budget: Option<VendorBudget>| runtime.block_on(budget_after(&limiter, key, budget, now_ms()));
        let (spent, left) = (Some(VendorBudget { remaining: 0, reset_at_ms: now_ms() + 60_000 }), Some(VendorBudget { remaining: 3, reset_at_ms: now_ms() + 60_000 }));
        for nothing in [left, None, Some(VendorBudget { remaining: 0, reset_at_ms: now_ms() - 1 })] {
            budget_after(&key, nothing).unwrap();
            assert!(matches!(ask(), Grant::Granted { .. }));
        }
        budget_after(&key, spent).unwrap();
        assert!(matches!(ask(), Grant::Refused { retry_at_ms } if retry_at_ms == spent.unwrap().reset_at_ms));
    }

    fn concurrent(n: u64) -> DeclaredLimit {
        DeclaredLimit { scope: Scope::Module, rate: None, concurrent: Some(n) }
    }

    fn per(calls: u64, per_ms: u64) -> Rate {
        Rate { calls, per_ms, burst: None }
    }

    #[test]
    fn a_manifests_limits_are_read_and_held_to_their_shape() {
        let manifest = Js::parse(br#"{"limits":[{"scope":"credential","calls":100,"per":"10s"},{"scope":"module","concurrent":4},{"scope":"install","calls":900,"per":"1m","burst":854}]}"#).unwrap();
        assert_eq!(
            limits_of(&manifest).unwrap(),
            [
                DeclaredLimit { scope: Scope::Credential, rate: Some(per(100, 10_000)), concurrent: None },
                DeclaredLimit { scope: Scope::Module, rate: None, concurrent: Some(4) },
                DeclaredLimit { scope: Scope::Install, rate: Some(Rate { calls: 900, per_ms: 60_000, burst: Some(854) }), concurrent: None },
            ]
        );
        for bad in [
            r#"[{"scope":"user","concurrent":1}]"#,
            r#"[{"scope":"team","calls":5}]"#,
            r#"[{"scope":"team"}]"#,
            r#"[{"scope":"team","calls":1,"per":"1w"}]"#,
            r#"[{"scope":"team","concurrent":1,"burst":1}]"#,
            r#"[{"scope":"team","calls":900,"per":"1m","burst":0}]"#,
            r#"[{"scope":"team","calls":900,"per":"1m","burst":"200"}]"#,
        ] {
            let manifest = Js::parse(format!(r#"{{"limits":{bad}}}"#).as_bytes()).unwrap();
            assert!(limits_of(&manifest).is_err(), "{bad}");
        }
        let too_big = Js::parse(br#"{"limits":[{"scope":"team","calls":900,"per":"1m","burst":855}]}"#).unwrap();
        assert_eq!(limits_of(&too_big).unwrap_err(), "limits.0: burst: 855 is above 854, the most a limit of 900 calls takes (95% of calls, less one)");
        assert_eq!(limits_of(&Js::parse(b"{}").unwrap()).unwrap(), []);
        assert_eq!((duration_ms("500ms"), duration_ms("1d"), duration_ms("05s"), duration_ms("s")), (Some(500), Some(86_400_000), None, None));
    }

    /// The table every limiter sizes its buckets by, which the TypeScript
    /// limiter's tests read too.
    fn shared_sizes() -> Js {
        Js::parse(include_str!("../../../packages/engine-contracts/conformance/limiter-buckets.json").as_bytes()).unwrap()
    }

    fn number(js: &Js, key: &str) -> f64 {
        match js.get(key) {
            Some(Js::Num(n)) => n.as_f64().unwrap(),
            other => panic!("{key}: {other:?}"),
        }
    }

    #[test]
    fn every_bucket_in_the_shared_table_is_sized_as_the_table_says() {
        let table = shared_sizes();
        assert_eq!((number(&table, "headroom"), number(&table, "burstShare")), (HEADROOM, BURST_SHARE));
        let sizes = table.get("sizes").and_then(Js::as_array).unwrap();
        assert!(sizes.len() >= 10);
        for size in sizes {
            let whole = |key: &str| size.get(key).and_then(|js| if let Js::Num(n) = js { n.as_u64() } else { None });
            let rate = Rate { calls: whole("calls").unwrap(), per_ms: whole("perMs").unwrap(), burst: whole("burst") };
            let sized = bucket_of(&rate);
            assert!((sized.bucket - number(size, "bucket")).abs() < 1e-9, "{rate:?}: bucket {}", sized.bucket);
            assert!((sized.refill - number(size, "refill")).abs() < 1e-9, "{rate:?}: refill {}", sized.refill);
            assert!((sized.rate_per_ms - sized.refill / rate.per_ms as f64).abs() < 1e-15, "{rate:?}");
            assert_eq!((sized.bucket + sized.refill).ceil() - 1.0, number(size, "mostInWindow"), "{rate:?}");
        }
    }

    #[test]
    fn every_burst_in_the_shared_table_is_refused_as_the_table_says_by_the_reader_the_wire_and_the_limiter() {
        for case in shared_sizes().get("bursts").and_then(Js::as_array).unwrap() {
            let calls = number(case, "calls") as u64;
            let refused = matches!(case.get("refused"), Some(Js::Bool(true)));
            let burst = case.get("burst").unwrap();
            assert_eq!(burst_of(Some(calls), Some(burst)).is_err(), refused, "{}", case.to_json());
            let manifest = Js::parse(format!(r#"{{"limits":[{{"scope":"module","calls":{calls},"per":"1m","burst":{}}}]}}"#, burst.to_json()).as_bytes()).unwrap();
            assert_eq!(limits_of(&manifest).is_err(), refused, "{}", case.to_json());
            let wire = Js::parse(format!(r#"{{"key":"k","cost":1,"holdMs":1000,"limits":[{{"key":"b","calls":{calls},"perMs":60000,"burst":{}}}]}}"#, burst.to_json()).as_bytes()).unwrap();
            assert_eq!(crate::limiter_module::acquire_of(&wire).is_err(), refused, "{}", case.to_json());
            if let Js::Num(whole) = burst
                && let Some(whole) = whole.as_u64()
            {
                let request = Acquire { key: "k".into(), cost: 1, hold_ms: 1_000, limits: vec![Bucket { key: "b".into(), rate: Some(Rate { calls, per_ms: 60_000, burst: Some(whole) }), concurrent: None }] };
                assert_eq!(MemoryLimiter::default().acquire(&request).is_err(), refused, "{}", case.to_json());
            }
        }
    }

    #[test]
    fn the_limiter_refuses_a_bucket_named_twice() {
        let bucket = Bucket { key: "b".into(), rate: None, concurrent: Some(1) };
        let request = Acquire { key: "k".into(), cost: 1, hold_ms: 1_000, limits: vec![bucket.clone(), bucket] };
        assert_eq!(MemoryLimiter::default().acquire(&request).unwrap_err().to_string(), r#"limits[1].key: "b" is named twice"#);
    }

    #[test]
    fn every_request_the_shared_table_refuses_is_refused_by_the_wire_reader_with_its_text() {
        let table = Js::parse(include_bytes!("../../../packages/engine-contracts/conformance/limiter-buckets.json")).unwrap();
        let refused = table.get("refusedRequests").and_then(Js::as_array).unwrap();
        assert!(refused.len() >= 26, "{} refused requests", refused.len());
        for case in refused {
            let read = crate::limiter_module::acquire_of(case.get("params").unwrap()).map(|_| ());
            let said = case.get("refusal").and_then(Js::as_str).unwrap().to_string();
            assert_eq!(read, Err(said), "{}", case.get("what").unwrap().to_json());
        }
    }

    #[test]
    fn a_number_that_is_not_a_whole_number_above_0_is_refused_by_the_limiter_in_the_wire_readers_words() {
        let read = |limit: &str| crate::limiter_module::acquire_of(&Js::parse(format!(r#"{{"key":"k","cost":1,"holdMs":1000,"limits":[{limit}]}}"#).as_bytes()).unwrap()).map(|_| ());
        assert!(read(r#"{"key":"b","calls":20,"perMs":60000,"burst":null,"concurrent":null}"#).is_ok(), "a null is an absent field");
        let at = |rate: Option<Rate>, concurrent: Option<u64>, cost: u64| MemoryLimiter::default().acquire(&ask(Ask { rate, concurrent, cost })).unwrap_err().to_string();
        assert_eq!(at(Some(per(0, 60_000)), None, 1), format!("limits[0].calls: {WHOLE_NUMBER}"));
        assert_eq!(at(Some(per(20, 0)), None, 1), format!("limits[0].perMs: {WHOLE_NUMBER}"));
        assert_eq!(at(None, Some(0), 1), format!("limits[0].concurrent: {WHOLE_NUMBER}"));
        assert_eq!(at(Some(per(20, 60_000)), None, 0), format!("cost: {WHOLE_NUMBER}"));
    }

    #[test]
    fn seventeen_limits_are_refused_by_name() {
        let declaring = |n: usize| Js::parse(format!(r#"{{"limits":[{}]}}"#, vec![r#"{"scope":"credential","concurrent":4}"#; n].join(",")).as_bytes()).unwrap();
        assert_eq!(limits_of(&declaring(16)).unwrap().len(), 16);
        assert_eq!(limits_of(&declaring(17)).unwrap_err(), "limits: 17 limits are declared, and a module may declare at most 16 (LF_MODULE_DECLARED_LIMITS)");
        assert!(module_limits_of(&declaring(17)).is_err(), "the manifest's reading refuses it too");
    }

    #[test]
    fn a_module_that_asks_per_request_says_so_in_its_manifest() {
        let read = |text: &str| module_limits_of(&Js::parse(text.as_bytes()).unwrap());
        assert!(read(r#"{"hostLimits":true,"limits":[{"scope":"module","concurrent":1}]}"#).unwrap().per_request);
        assert!(!read(r#"{"limits":[{"scope":"module","concurrent":1}]}"#).unwrap().per_request);
        assert!(read(r#"{"hostLimits":"yes"}"#).is_err());
    }

    #[test]
    fn each_scope_counts_by_its_own_value() {
        let limits = [DeclaredLimit { scope: Scope::Credential, rate: Some(per(1, 60_000)), concurrent: None }];
        let alice = caller().request(&limits);
        let bob = Caller { credential: Some("bob_crm"), ..caller() }.request(&limits);
        assert_ne!(alice.limits[0].key, bob.limits[0].key);
        let module = [concurrent(1)];
        assert_eq!(caller().request(&module).limits[0].key, Caller { credential: Some("bob_crm"), ..caller() }.request(&module).limits[0].key);
    }

    #[test]
    fn a_concurrency_limit_holds_until_a_release() {
        let limiter = MemoryLimiter::default();
        let request = caller().request(&[concurrent(2)]);
        let Grant::Granted { permit } = limiter.acquire(&request).unwrap() else { panic!("first") };
        assert!(matches!(limiter.acquire(&request).unwrap(), Grant::Granted { .. }));
        let Grant::Refused { retry_at_ms } = limiter.acquire(&request).unwrap() else { panic!("third is refused") };
        assert!(retry_at_ms > now_ms());
        limiter.release(&permit).unwrap();
        assert!(matches!(limiter.acquire(&request).unwrap(), Grant::Granted { .. }));
    }

    /// What a call asks of its one limit: a rate, a concurrency, a cost.
    struct Ask {
        rate: Option<Rate>,
        concurrent: Option<u64>,
        cost: u64,
    }

    /// A call costing one under no limit.
    const CALL: Ask = Ask { rate: None, concurrent: None, cost: 1 };

    /// One call as "caller" under one limit, "bucket".
    fn ask(Ask { rate, concurrent, cost }: Ask) -> Acquire {
        Acquire { key: "caller".into(), cost, hold_ms: 900_000, limits: vec![Bucket { key: "bucket".into(), rate, concurrent }] }
    }

    fn unspread() -> MemoryLimiter {
        MemoryLimiter::with_random(|| 0.0)
    }

    fn granted(grant: &Grant) -> bool {
        matches!(grant, Grant::Granted { .. })
    }

    #[test]
    fn the_first_calls_go_at_once_up_to_the_bucket_then_a_refusal_waits_for_a_token() {
        let limiter = unspread();
        // 900 a minute: a bucket of 213.75, refilled 641.25 a minute.
        let request = ask(Ask { rate: Some(per(900, 60_000)), ..CALL });
        for i in 0..213 {
            assert!(granted(&limiter.acquire_at(&request, 0)), "call {i}");
        }
        // Three quarters of a token are left; the last quarter takes 0.25 / (641.25 / 60,000) = 23.4 ms, rounded up.
        assert_eq!(limiter.acquire_at(&request, 0), Grant::Refused { retry_at_ms: 24 });
    }

    #[test]
    fn ten_per_two_seconds_passes_at_most_nine_in_any_window_and_the_bucket_plus_the_refill_over_ten_windows_with_callers_retrying() {
        for random in [0.0, 0.5, 0.999] {
            let limiter = MemoryLimiter::with_random(move || random);
            let rate = per(10, 2_000);
            let sized = bucket_of(&rate);
            let mut callers = [0i64; 3];
            let mut grants: Vec<i64> = Vec::new();
            loop {
                let next = *callers.iter().min().unwrap();
                if next >= 10 * 2_000 {
                    break;
                }
                let caller = callers.iter().position(|at| *at == next).unwrap();
                let request = Acquire { key: format!("caller{caller}"), ..ask(Ask { rate: Some(rate), ..CALL }) };
                match limiter.acquire_at(&request, next) {
                    Grant::Granted { .. } => grants.push(next),
                    Grant::Refused { retry_at_ms } => callers[caller] = retry_at_ms,
                }
            }
            let fullest = grants.iter().map(|from| grants.iter().filter(|at| *at >= from && *at < &(from + 2_000)).count()).max().unwrap();
            assert!(fullest <= 9, "random {random}: {fullest} in one window");
            let owed = sized.bucket + sized.refill * 10.0;
            assert!(grants.len() as f64 >= owed - 1.0 && grants.len() as f64 <= owed, "random {random}: {} grants, owed {owed}", grants.len());
        }
    }

    #[test]
    fn a_call_costing_more_than_the_bucket_waits_for_a_full_bucket_and_empties_it() {
        let limiter = unspread();
        // 20 per 6 s: a bucket of 4.75, one token back every 421.05 ms.
        let rate = Some(per(20, 6_000));
        assert!(granted(&limiter.acquire_at(&ask(Ask { rate, ..CALL }), 0)));
        assert_eq!(limiter.acquire_at(&ask(Ask { rate, cost: 50, ..CALL }), 0), Grant::Refused { retry_at_ms: 422 });
        assert!(granted(&limiter.acquire_at(&ask(Ask { rate, cost: 50, ..CALL }), 422)));
        assert_eq!(limiter.acquire_at(&ask(Ask { rate, ..CALL }), 422), Grant::Refused { retry_at_ms: 844 });
    }

    #[test]
    fn a_limit_with_a_rate_and_a_concurrency_part_spends_no_token_on_a_refusal_for_the_place() {
        let limiter = unspread();
        // 10 a minute and one at once: a bucket of 2.375, refilled 7.125 a minute.
        let both = ask(Ask { rate: Some(per(10, 60_000)), concurrent: Some(1), ..CALL });
        let Grant::Granted { permit } = limiter.acquire_at(&both, 0) else { panic!("first") };
        assert_eq!(limiter.acquire_at(&both, 0), Grant::Refused { retry_at_ms: 1_000 });
        limiter.release(&permit).unwrap();
        let Grant::Granted { permit } = limiter.acquire_at(&both, 0) else { panic!("second: the refusal spent a token") };
        limiter.release(&permit).unwrap();
        // 0.625 of a token short: 0.625 / (7.125 / 60,000) = 5,263.2 ms.
        assert_eq!(limiter.acquire_at(&both, 0), Grant::Refused { retry_at_ms: 5_264 });
    }

    #[test]
    fn a_hold_set_while_the_bucket_is_nearly_empty_still_lets_one_call_through_at_its_end_for_the_bucket_refilled_meanwhile() {
        let limiter = unspread();
        // 20 per 6 s: a bucket of 4.75; four calls leave 0.75, and a token refills every 421.05 ms.
        let rate = ask(Ask { rate: Some(per(20, 6_000)), ..CALL });
        for _ in 0..4 {
            assert!(granted(&limiter.acquire_at(&rate, 0)));
        }
        limiter.throttle("caller", 3_000).unwrap();
        assert_eq!(limiter.acquire_at(&rate, 1_000), Grant::Refused { retry_at_ms: 3_000 });
        // At the hold's end the bucket has refilled to 4.75, and the hold caps it at 1 + 0.
        assert!(granted(&limiter.acquire_at(&rate, 3_000)));
        assert_eq!(limiter.acquire_at(&rate, 3_000), Grant::Refused { retry_at_ms: 3_422 });
    }

    #[test]
    fn an_idle_full_bucket_and_then_a_short_hold_grants_one_call_at_the_holds_end_not_zero() {
        let limiter = unspread();
        // "10 a second": a bucket of 2.375, 7.125 refilled a second. Two calls leave 0.375, then ten idle seconds.
        let rate = ask(Ask { rate: Some(per(10, 1_000)), ..CALL });
        for _ in 0..2 {
            assert!(granted(&limiter.acquire_at(&rate, 0)));
        }
        limiter.throttle("caller", 10_050).unwrap();
        assert_eq!(limiter.acquire_at(&rate, 10_000), Grant::Refused { retry_at_ms: 10_050 });
        assert!(granted(&limiter.acquire_at(&rate, 10_050)));
        // One token, and 7.125 a second from then: the next one is 140.35 ms on.
        assert_eq!(limiter.acquire_at(&rate, 10_050), Grant::Refused { retry_at_ms: 10_191 });
    }

    #[test]
    fn holds_every_100_ms_for_3_s_on_10_a_second_with_no_grant_between_leave_a_grant_possible_at_the_end() {
        let limiter = unspread();
        let rate = ask(Ask { rate: Some(per(10, 1_000)), ..CALL });
        for _ in 0..2 {
            assert!(granted(&limiter.acquire_at(&rate, 0)));
        }
        for at in (0..3_000).step_by(100) {
            limiter.throttle("caller", at + 100).unwrap();
            assert_eq!(limiter.acquire_at(&rate, at), Grant::Refused { retry_at_ms: at + 100 });
        }
        assert!(granted(&limiter.acquire_at(&rate, 3_000)));
        assert!(!granted(&limiter.acquire_at(&rate, 3_000)));
    }

    #[test]
    fn a_shared_bucket_after_as_hold_ends_and_b_is_granted_once_a_asks_as_fast_as_it_can_and_gets_one_plus_the_refill_not_the_bucket() {
        let limiter = unspread();
        // One bucket of "900 a minute" (213.75, 10.6875 a second) named by two callers.
        let named = |key: &str| Acquire { key: key.into(), ..ask(Ask { rate: Some(per(900, 60_000)), ..CALL }) };
        for _ in 0..50 {
            assert!(granted(&limiter.acquire_at(&named("B"), 0)));
        }
        limiter.throttle("A", 60_000).unwrap();
        assert!(granted(&limiter.acquire_at(&named("B"), 60_000)));
        let a = named("A");
        let grants = greedy(Greedy { limiter: &limiter, request: &a, from: 60_000, to: 120_000, callers: 8 });
        assert_eq!(grants.first(), Some(&60_000));
        assert_eq!(grants.iter().filter(|at| **at < 61_000).count(), 11);
        assert_eq!(grants.len(), 642);
    }

    #[test]
    fn a_hold_never_raises_the_tokens_a_bucket_holds_the_answer_at_its_end_is_the_one_it_would_give_with_no_hold() {
        let held = unspread();
        let free = unspread();
        // 20 per 6 s: four calls leave 0.75; at 100 ms the bucket holds 0.9875, short of a token.
        let rate = ask(Ask { rate: Some(per(20, 6_000)), ..CALL });
        for limiter in [&held, &free] {
            for _ in 0..4 {
                assert!(granted(&limiter.acquire_at(&rate, 0)));
            }
        }
        held.throttle("caller", 100).unwrap();
        assert_eq!(held.acquire_at(&rate, 100), Grant::Refused { retry_at_ms: 106 });
        assert_eq!(free.acquire_at(&rate, 100), Grant::Refused { retry_at_ms: 106 });
    }

    #[test]
    fn a_hold_long_past_changes_nothing_the_bucket_is_whole_again_pins_the_bound_only_and_passes_without_the_cap() {
        let limiter = unspread();
        let request = ask(Ask { rate: Some(per(900, 60_000)), ..CALL });
        limiter.throttle("caller", 0).unwrap();
        let mut grants = 0;
        while granted(&limiter.acquire_at(&request, 60_000)) {
            grants += 1;
        }
        assert_eq!(grants, 213);
    }

    #[test]
    fn a_hold_is_forgotten_a_week_after_it_ends_and_not_before() {
        let limiter = unspread();
        let request = ask(Ask { rate: Some(per(900, 60_000)), ..CALL });
        limiter.throttle("caller", 1_000).unwrap();
        limiter.throttle("other", 2_000).unwrap();
        let kept = || limiter.state.lock().unwrap().throttles.len();
        limiter.acquire_at(&request, 1_000 + FORGET_HOLD_MS - 1);
        assert_eq!(kept(), 2);
        limiter.acquire_at(&request, 1_000 + FORGET_HOLD_MS);
        assert_eq!(kept(), 1);
        limiter.acquire_at(&request, 2_000 + FORGET_HOLD_MS);
        assert_eq!(kept(), 0);
    }

    /// Callers asking as fast as each refusal allows, from `from` until `to`: the instants granted.
    struct Greedy<'a> {
        limiter: &'a MemoryLimiter,
        request: &'a Acquire,
        from: i64,
        to: i64,
        callers: usize,
    }

    fn greedy(Greedy { limiter, request, from, to, callers }: Greedy) -> Vec<i64> {
        let mut callers = vec![from; callers];
        let mut grants = Vec::new();
        loop {
            let next = *callers.iter().min().unwrap();
            if next >= to {
                return grants;
            }
            let caller = callers.iter().position(|at| *at == next).unwrap();
            match limiter.acquire_at(request, next) {
                Grant::Granted { .. } => grants.push(next),
                Grant::Refused { retry_at_ms } => callers[caller] = retry_at_ms,
            }
        }
    }

    #[test]
    fn after_a_hold_on_900_a_minute_ends_the_first_second_grants_one_plus_a_second_of_refill_not_the_bucket() {
        let limiter = unspread();
        // 900 a minute: a bucket of 213.75, refilled 641.25 a minute, 10.6875 a second.
        let request = ask(Ask { rate: Some(per(900, 60_000)), ..CALL });
        for _ in 0..50 {
            assert!(granted(&limiter.acquire_at(&request, 0)));
        }
        limiter.throttle("caller", 60_000).unwrap();
        let grants = greedy(Greedy { limiter: &limiter, request: &request, from: 1_000, to: 120_000, callers: 8 });
        assert_eq!(grants.first(), Some(&60_000));
        // One token at the end of the hold, then one every 93.57 ms: 1 + 10.6875 in the first second, so 11.
        assert_eq!(grants.iter().filter(|at| **at < 61_000).count(), 11);
        // And the first minute: 1 + 641.25, so 642.
        assert_eq!(grants.len(), 642);
    }

    #[test]
    fn many_short_holds_in_a_row_never_raise_the_total_over_any_windows_bound_pins_the_bound_only_and_passes_without_the_cap() {
        for random in [0.0, 0.5] {
            let limiter = MemoryLimiter::with_random(move || random);
            // "10 per 2 s": a bucket of 2.375, refilled 7.125 every 2 s; no 2 s may pass 9.
            let rate = per(10, 2_000);
            let sized = bucket_of(&rate);
            let request = ask(Ask { rate: Some(rate), ..CALL });
            let mut callers = [0i64; 3];
            let mut grants: Vec<i64> = Vec::new();
            let mut next_hold = 0i64;
            loop {
                let next = (*callers.iter().min().unwrap()).min(next_hold);
                if next >= 20 * 2_000 {
                    break;
                }
                if next == next_hold {
                    // A hold of 1 to 60 ms, set every 50 to 350 ms, some ending in the past when they are set.
                    limiter.throttle("caller", next + (next * 7) % 120 - 60).unwrap();
                    next_hold = next + 50 + (next * 13) % 300;
                    continue;
                }
                let caller = callers.iter().position(|at| *at == next).unwrap();
                match limiter.acquire_at(&request, next) {
                    Grant::Granted { .. } => grants.push(next),
                    Grant::Refused { retry_at_ms } => callers[caller] = retry_at_ms,
                }
            }
            let fullest = grants.iter().map(|from| grants.iter().filter(|at| *at >= from && *at < &(from + 2_000)).count()).max().unwrap();
            assert!(fullest <= 9, "random {random}: {fullest} in one window");
            assert!(grants.len() as f64 <= sized.bucket + sized.refill * 20.0, "random {random}: {} grants", grants.len());
        }
    }

    #[test]
    fn a_hold_on_a_key_with_only_a_concurrency_part_changes_nothing_at_its_end_pins_that_only_and_passes_without_the_cap() {
        let limiter = unspread();
        let request = ask(Ask { concurrent: Some(2), ..CALL });
        limiter.throttle("caller", 1_000).unwrap();
        assert_eq!(limiter.acquire_at(&request, 0), Grant::Refused { retry_at_ms: 1_000 });
        assert!(granted(&limiter.acquire_at(&request, 1_000)));
        assert!(granted(&limiter.acquire_at(&request, 1_000)));
        assert!(!granted(&limiter.acquire_at(&request, 1_000)));
    }

    #[test]
    fn a_clock_gone_backwards_refills_nothing_and_the_refusal_counts_from_the_latest_instant_seen() {
        let limiter = unspread();
        let rate = ask(Ask { rate: Some(per(20, 6_000)), ..CALL });
        for _ in 0..4 {
            assert!(granted(&limiter.acquire_at(&rate, 10_000)));
        }
        // A quarter of a token short of one: 0.25 / (14.25 / 6,000) = 105.3 ms after 10,000.
        assert_eq!(limiter.acquire_at(&rate, 5_000), Grant::Refused { retry_at_ms: 10_106 });
        assert!(granted(&limiter.acquire_at(&rate, 10_106)));
    }

    #[test]
    fn a_refusals_retry_at_gains_up_to_a_tenth_of_its_wait_from_the_limiters_own_random_source() {
        // 20 a minute: after four, the fifth is 0.25 of a token short, 1,052.6 ms.
        let fifth = |random: f64| {
            let limiter = MemoryLimiter::with_random(move || random);
            let rate = ask(Ask { rate: Some(per(20, 60_000)), ..CALL });
            for _ in 0..4 {
                limiter.acquire_at(&rate, 0);
            }
            limiter.acquire_at(&rate, 0)
        };
        assert_eq!([fifth(0.0), fifth(0.5), fifth(0.999)], [1_053, 1_106, 1_158].map(|retry_at_ms| Grant::Refused { retry_at_ms }));
    }

    #[test]
    fn a_wait_for_a_place_over_five_seconds_is_said_naming_the_limit_and_the_wait() {
        let request = caller().request(&[DeclaredLimit { scope: Scope::Module, rate: Some(per(20, 60_000)), concurrent: Some(1) }]);
        assert_eq!(wait_line(&request, Duration::from_secs(5)), None);
        let line = wait_line(&request, Duration::from_millis(899_400)).unwrap();
        assert_eq!(line, format!("listen-fire: the limiter asks a call to wait 899.4s for a place under \"{}\" (20 calls per 60000ms, 1 at once)", request.limits[0].key));
        let held = Acquire { limits: Vec::new(), ..request.clone() };
        assert_eq!(wait_line(&held, Duration::from_secs(30)).unwrap(), format!("listen-fire: the limiter asks a call to wait 30.0s for a place under the hold on \"{}\"", held.key));
    }

    #[test]
    fn the_line_for_releases_not_sent_names_the_limiter_and_how_many() {
        assert_eq!(
            unsent_line("the limiter module acme_limits", 2, Duration::from_secs(30)),
            "listen-fire: 2 releases to the limiter module acme_limits not answered within 30s, so not sent before listen-fire exits; the place each holds lapses at its holdMs"
        );
    }

    /// The waits at exit end at the deadline a stop gives them, never under three seconds, and never
    /// past the limiters' own limit.
    #[test]
    fn the_waits_at_exit_are_given_what_the_deadline_leaves_and_at_least_three_seconds() {
        let now = std::time::Instant::now();
        let secs = Duration::from_secs;
        assert_eq!(exit_bound(secs(35), None, now), secs(35), "no deadline: the limiters' limit");
        assert_eq!(exit_bound(secs(35), Some(now + secs(5)), now), secs(5));
        assert_eq!(exit_bound(secs(35), Some(now + secs(1)), now), secs(3), "never under three seconds");
        assert_eq!(exit_bound(secs(35), Some(now), now), secs(3), "a deadline reached");
        assert_eq!(exit_bound(secs(4), Some(now + secs(20)), now), secs(4), "never past the limiters' limit");
    }

    fn on_its_way(table: &Arc<Table>, limiter: &str) -> OnItsWay {
        table.start(Reached { name: limiter.to_string(), within: Duration::from_secs(30) })
    }

    /// The exit's own bound, a backstop behind the client's limit: a release that never finishes
    /// is given up at the bound passed in, with the line that names it.
    #[tokio::test]
    async fn the_wait_on_the_way_out_ends_at_its_bound_with_a_line_for_a_release_that_never_finishes() {
        let table = Arc::new(Table::default());
        let _never = on_its_way(&table, "the limiter module acme_limits");
        let bound = Duration::from_millis(60);
        let from = std::time::Instant::now();
        let lines = table.wait(bound).await;
        assert!(from.elapsed() >= bound && from.elapsed() < Duration::from_secs(5), "{:?}", from.elapsed());
        assert_eq!(lines, [unsent_line("the limiter module acme_limits", 1, bound)]);
    }

    #[test]
    fn the_blocking_wait_ends_at_its_bound_with_the_same_line() {
        let table = Arc::new(Table::default());
        let _never = on_its_way(&table, "the limiter module acme_limits");
        let bound = Duration::from_millis(60);
        let from = std::time::Instant::now();
        let lines = table.wait_blocking(bound);
        assert!(from.elapsed() >= bound && from.elapsed() < Duration::from_secs(5), "{:?}", from.elapsed());
        assert_eq!(lines, [unsent_line("the limiter module acme_limits", 1, bound)]);
    }

    /// A release handed over while the wait waits on another is waited for too, and nothing is said.
    #[tokio::test]
    async fn a_release_handed_over_after_the_wait_began_is_waited_for_too() {
        let table = Arc::new(Table::default());
        let first = on_its_way(&table, "the limiter module acme_limits");
        let from = std::time::Instant::now();
        let ((lines, ended), _) = tokio::join!(
            async { (table.wait(Duration::from_secs(20)).await, from.elapsed()) },
            async {
                tokio::time::sleep(Duration::from_millis(30)).await;
                let second = on_its_way(&table, "the limiter module acme_limits");
                tokio::time::sleep(Duration::from_millis(30)).await;
                drop(first);
                tokio::time::sleep(Duration::from_millis(60)).await;
                drop(second);
            }
        );
        assert_eq!(lines, Vec::<String>::new());
        assert!(ended >= Duration::from_millis(110), "ended at {ended:?}, before the release handed over later was answered");
    }

    #[tokio::test]
    async fn a_waiter_is_granted_as_soon_as_a_permit_is_released() {
        let limiter: Arc<dyn Limiter> = Arc::new(MemoryLimiter::default());
        let request = caller().request(&[concurrent(1)]);
        let first = acquire(&limiter, &request).await.unwrap();
        let started = std::time::Instant::now();
        let (_, second) = tokio::join!(
            async {
                tokio::time::sleep(Duration::from_millis(30)).await;
                drop(first);
            },
            acquire(&limiter, &request)
        );
        second.unwrap();
        assert!(started.elapsed() < Duration::from_millis(500), "woken by the release, not the recheck");
    }
}
