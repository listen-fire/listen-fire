//! The limiter's own run (the design's section 2.5). A limiter keeps its count in a database the person who runs the kit
//! gives, by `--setting <the setting its manifest marks as an address>=…?sslmode=disable`; the kit never finds or chooses
//! one. The module is connected through the kit's relay (`relay`), so the kit can make the database go away and fall silent.
//! Without a database only section 2.0 is judged, every other case is named not judged, and the run exits 2: no verdict.
//!
//! The limiter contract's 17 cases are those of movement-engine `services/limiter/contract.ts`, case for case and by the
//! same names, sent through the tool's bridge (`--contract-limiter-slot`) as a run reaches the module. Every key a case
//! sends is new for the run (`kit-<run>-…`), so rows an earlier run left never count; the kit drops nothing.

use std::time::Duration;

use serde_json::{json, Value};

use crate::core::Slot;
use crate::json::Js;

use super::facts::Facts;
use super::relay::{Mode, Relay};
use super::report::{Covered, Left, Report, RestsOn, RoleJudged, Used};
use super::roles::{shortened, Found, Itself, Lending, SecretValues, SetUp, Withheld};
use super::tool::{Answered, Caller, Tool};
use super::{report_path, reported_hiding, KitOptions, Stop};

/// The limiter contract's cases, by the names `contract.ts` gives them.
pub const CONTRACT: [&str; 17] = [
    "a call under no limit is granted, and releasing a permit twice, or one never given, changes nothing",
    "a concurrency limit grants that many at once; a release frees a place",
    "a rate limit grants its bucket at once, then refuses until one token refills, and says when",
    "no window of a rate limit passes more than its calls, and callers retrying get the bucket plus the refill",
    "a call costing more counts for more against a rate limit",
    "a call costing more than the bucket waits for a full bucket, and empties it",
    "a throttle refuses its key until then, and no other key",
    "after a hold ends, calls resume at the steady rate: at most one token at its end, refilled from then",
    "a bucket that refilled before a short hold grants one call at the hold's end",
    "a shared bucket is capped when the held caller asks, whatever another caller did since the hold ended",
    "a refused call spends nothing in its other limits",
    "a limit with a rate and a concurrency part holds a call to both, and a refusal for one spends nothing of the other",
    "a declared burst sizes the bucket, and a burst the limit cannot hold is refused as bad_request",
    "a burst of null is read as no burst",
    "a number that is not a whole number above 0, within the safe integers, is refused as bad_request, and so is a rate half given, a key named twice, a key that is not a text, a holdMs below 1 and a burst the contract refuses",
    "limits on different buckets are counted apart",
    "a permit never released lapses after its hold",
];

/// Every case of the limiter's own, each of which needs a database: the contract's, then the kit's.
pub const CASES: [&str; 22] = [
    CONTRACT[0], CONTRACT[1], CONTRACT[2], CONTRACT[3], CONTRACT[4], CONTRACT[5], CONTRACT[6], CONTRACT[7], CONTRACT[8], CONTRACT[9],
    CONTRACT[10], CONTRACT[11], CONTRACT[12], CONTRACT[13], CONTRACT[14], CONTRACT[15], CONTRACT[16],
    REFUSED_REQUESTS, BUCKET_SIZES, TWO_CALLERS, GOES_AWAY, NEVER_ANSWERS,
];

const REFUSED_REQUESTS: &str = "the 35 refused requests";
const BUCKET_SIZES: &str = "the bucket sizes";
const TWO_CALLERS: &str = "two callers at once";
const GOES_AWAY: &str = "the database goes away";
const NEVER_ANSWERS: &str = "the database never answers";

/// limiter-buckets.json of engine-contracts, which the TypeScript limiter's tests and the Rust host's read; a copy in the
/// crate, so a released tool carries it, held equal to the original by a test.
const BUCKETS: &str = include_str!("../../data/kit/limiter-buckets.json");

/// What a call holds a permit for, as `contract.ts` sends (`HOLD_MS`).
const HOLD_MS: u64 = crate::limiter::HOLD_MS;

/// The role's own bound on one call (docs/contracts/limiter-slot.md): a call to a database that never answers is refused within it.
const ROLE_CALL_WITHIN: Duration = Duration::from_secs(30);

/// How long the relay passes nothing in "the database never answers".
const SILENT_FOR: Duration = Duration::from_secs(15);

/// The most one call through the bridge may take before the kit stops waiting: past the role's bound, so a call the host or
/// module bounds answers first.
const CALL_WAITED: Duration = Duration::from_secs(60);

/// The database the person gave, read from the setting the module's manifest marks as an address.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Database {
    /// The setting's name, `url`.
    pub setting: String,
    url: url::Url,
    host: String,
    port: u16,
}

impl Database {
    /// Its address as the report says it: scheme, host, port and path; never the user, the password or the query.
    pub fn shown(&self) -> String {
        format!("{}://…@{}:{}{}", self.url.scheme(), self.url.host_str().unwrap_or_default(), self.port, self.url.path())
    }

    /// The address with the relay's host and port in place of the database's: what the module is connected with.
    fn through(&self, relay: &Relay) -> Result<String, Stop> {
        let mut url = self.url.clone();
        let refused = || Stop::Kit(format!("the kit could not write the address in {} with its relay's host and port", self.setting));
        url.set_host(Some(&relay.host)).map_err(|_| refused())?;
        url.set_port(Some(relay.port)).map_err(|()| refused())?;
        Ok(url.to_string())
    }
}

/// What the kit was given for the database.
#[derive(Debug, PartialEq)]
pub(super) enum Given {
    Database(Database),
    /// None, under the setting that would give it (None when the manifest marks no setting as an address).
    Nothing { setting: Option<String> },
}

/// The database the person gave, or nothing. Refused by name: a manifest that marks more than one setting as an address, a
/// block that gives the address, an address that is not a URL with a host, and an address that asks for TLS.
pub(super) fn database_of(manifest: Option<&Js>, block: &[(String, String)], given: &[(String, String)]) -> Result<Given, Stop> {
    let declared: Vec<&Js> = manifest.and_then(|m| m.get("settings")).and_then(Js::as_array).into_iter().flatten().filter(|setting| setting.get("address").is_some_and(|a| !matches!(a, Js::Null))).collect();
    let names: Vec<&str> = declared.iter().filter_map(|setting| setting.get("name").and_then(Js::as_str)).collect();
    let setting = match names.as_slice() {
        [] => return Ok(Given::Nothing { setting: None }),
        [one] => (*one).to_string(),
        many => return Err(Stop::Kit(format!("the manifest marks {} settings as addresses ({}): the kit gives a limiter one database, and cannot tell which setting is its address", many.len(), many.join(", ")))),
    };
    if block.iter().any(|(name, _)| *name == setting) {
        return Err(Stop::Kit(format!("lf.kit.settings gives {setting}, the database address: the kit never has a default database; give one with --setting {setting}=…")));
    }
    let Some((_, value)) = given.iter().rev().find(|(name, _)| *name == setting) else { return Ok(Given::Nothing { setting: Some(setting) }) };
    // The value is never shown: it carries the database's password.
    let not_an_address = || Stop::Kit(format!("--setting {setting} is not a URL with a host (postgres://user:password@host:port/database?sslmode=disable); the value is not shown"));
    let url = url::Url::parse(value).map_err(|_| not_an_address())?;
    let host = url.host_str().filter(|host| !host.is_empty()).ok_or_else(not_an_address)?.trim_start_matches('[').trim_end_matches(']').to_string();
    let sslmode = url.query_pairs().filter(|(key, _)| key == "sslmode").map(|(_, mode)| mode.into_owned()).last();
    if sslmode.as_deref() != Some("disable") {
        let asked = sslmode.map_or("no sslmode, which asks for TLS".to_string(), |mode| format!("sslmode={mode}"));
        return Err(Stop::Kit(format!(
            "--setting {setting} asks for TLS ({asked}): the kit connects the module through its relay on 127.0.0.1, which a certificate check refuses; give a throwaway database with ?sslmode=disable"
        )));
    }
    let default_port = declared.iter().find(|s| s.get("name").and_then(Js::as_str) == Some(setting.as_str())).and_then(|s| s.get("address")).and_then(|a| a.get("defaultPort")).and_then(as_u64).unwrap_or(5432);
    let port = url.port().unwrap_or(u16::try_from(default_port).unwrap_or(5432));
    Ok(Given::Database(Database { setting, url, host, port }))
}

fn as_u64(value: &Js) -> Option<u64> {
    match value {
        Js::Num(n) => n.as_u64(),
        _ => None,
    }
}

/// The cases left when no database was given, and why.
fn left_without(setting: Option<&str>) -> Left {
    let why = match setting {
        Some(setting) => format!("no database (give one with --setting {setting}=postgres://…?sslmode=disable)"),
        None => "no database (the module's manifest marks no setting as the database's address, so none can be given)".to_string(),
    };
    Left { why, verdict: format!("{} judgments need a database, and none was given", CASES.len()), database_setting: setting.filter(|name| crate::core::is_setting_name(name)).map(str::to_string) }
}

/// The run: section 2.0 asked of the module itself, then, with a database, the module connected through the relay and the
/// limiter's own cases through its bridge.
pub(super) async fn tested(facts: &Facts, options: &KitOptions) -> Result<i32, Stop> {
    let mut hidden = SecretValues::default();
    run(facts, options, &mut hidden).await.map_err(|stop| hidden.hide_in_stop(stop))
}

/// `hidden` is filled as soon as the module's manifest says which settings are secret.
async fn run(facts: &Facts, options: &KitOptions, hidden: &mut SecretValues) -> Result<i32, Stop> {
    let role = Slot::Limiter;
    // Until the manifest says which settings are secret, every value given is hidden: an error before then may show any of them.
    *hidden = SecretValues::of_all_given(&super::tool::settings_of(facts, &options.settings));
    let written = crate::module_name::ModuleName { role: Some(role), ..crate::module_name::ModuleName::parse(&facts.module).map_err(|refusal| Stop::Kit(refusal.to_string()))? }.written();
    let mut tool = Tool::in_temp_project(facts)?;
    tool.hiding_settings(super::tool::settings_of(facts, &options.settings).into_iter().map(|(name, _)| name).collect());
    super::roles::prepared(&tool, facts, role).await?;
    let log = tool.dir().join(crate::externals::KIT_WITHHELD_LOG);
    // Which setting is the address is the manifest's to say: asked under the block's settings alone, before anything is given.
    let first = Itself::load(facts, Lending { role, base_url: None, settings: &[], log: &log, relay: None })?;
    let manifest = match first.ask_now("manifest", &Js::Obj(crate::json::Obj::new())).await {
        Answered::Result(manifest) => Some(manifest),
        Answered::Refused { .. } | Answered::Unreadable(_) | Answered::Unrecorded(_) => None,
    };
    // Narrowed only by a manifest that was read: a module whose manifest is refused still has every value given hidden.
    if manifest.is_some() {
        *hidden = SecretValues::of_manifest(manifest.as_ref(), &super::tool::settings_of(facts, &options.settings));
        tool.hiding_settings(super::roles::secret_names(manifest.as_ref()));
    }
    let given = database_of(manifest.as_ref(), &facts.settings, &options.settings)?;
    let mut withheld = Withheld::new(log.clone(), &written, role, false);
    let lent = Used { declared: "reaches", label: "hosts lent", says: format!("none: a module that fills the limiter role reaches no vendor{}", if matches!(given, Given::Database(_)) { "; one connection, to the kit's database relay" } else { "" }) };

    let Given::Database(database) = given else {
        let Given::Nothing { setting } = given else { unreachable!("matched above") };
        let itself = Itself::load(facts, Lending { role, base_url: None, settings: &options.settings, log: &log, relay: None })?;
        let (judgments, _) = super::roles::every_role_s(&itself, role, &mut withheld).await?;
        let database = Used { declared: "--setting", label: "database", says: "none given".into() };
        let coverage = Covered::Role(RoleJudged { role, judgments, left: Some(left_without(setting.as_deref())) });
        return reported_hiding(Report { module: written, written_to: report_path(facts), rests_on: RestsOn::NoVendor, coverage, messages: None, passes: Vec::new(), delivered: Vec::new(), refused: Vec::new(), used: vec![lent, database] }, options, hidden);
    };

    let relay = Relay::start((database.host.clone(), database.port)).await.map_err(Stop::Kit)?;
    let relay_address = module_component::Address { host: relay.host.clone(), port: relay.port };
    let lent_file = log.with_file_name(crate::externals::KIT_LENT_CONNECTIONS_FILE);
    std::fs::write(&lent_file, format!("{}:{}\n", relay.host, relay.port)).map_err(|e| Stop::Kit(format!("cannot write {}: {e}", lent_file.display())))?;
    let through = database.through(&relay)?;
    let settings: Vec<(String, String)> = options.settings.iter().filter(|(name, _)| *name != database.setting).cloned().chain([(database.setting.clone(), through)]).collect();
    let itself = Itself::load(facts, Lending { role, base_url: None, settings: &settings, log: &log, relay: Some(relay_address) })?;
    let (mut judgments, _) = super::roles::every_role_s(&itself, role, &mut withheld).await?;
    super::roles::connected(&tool, facts, &SetUp { role, base_url: None, settings: &settings }).await?;
    let bridge = tool.bridge(role.name()).await?;
    let run = uuid::Uuid::new_v4().simple().to_string()[..8].to_string();
    let asking = Asking { caller: bridge.caller(), run: run.clone() };
    for (at, name) in CONTRACT.iter().enumerate() {
        let found = contract_case(at, &asking).await?;
        judgments.push(withheld.judged(name, found)?);
    }
    judgments.push(withheld.judged(REFUSED_REQUESTS, refused_requests(&itself).await)?);
    judgments.push(withheld.judged(BUCKET_SIZES, judged_of(bucket_sizes(&asking).await)?)?);
    let second = tool.bridge(role.name()).await?;
    judgments.push(withheld.judged(TWO_CALLERS, judged_of(two_callers(&asking, &second.caller()).await)?)?);
    drop(second);
    judgments.push(withheld.judged(GOES_AWAY, judged_of(goes_away(&asking, &relay).await)?)?);
    judgments.push(withheld.judged(NEVER_ANSWERS, judged_of(never_answers(&asking, &relay).await)?)?);
    drop(bridge);
    let used = vec![lent, Used { declared: "--setting", label: "database", says: format!("{} through the kit's relay", database.shown()) }];
    let coverage = Covered::Role(RoleJudged { role, judgments, left: None });
    reported_hiding(Report { module: written, written_to: report_path(facts), rests_on: RestsOn::NoVendor, coverage, messages: None, passes: Vec::new(), delivered: Vec::new(), refused: Vec::new(), used }, options, hidden)
}

/// Why a case failed: what the module did, or the kit's own trouble, which stops the run.
enum Fail {
    Case(String),
    Kit(Stop),
}

impl From<Stop> for Fail {
    fn from(stop: Stop) -> Fail {
        Fail::Kit(stop)
    }
}

type Ran = Result<String, Fail>;

/// A case's outcome as a judgment: passed, or one failure; the kit's own trouble stops the run.
fn judged_of(ran: Ran) -> Result<Found, Stop> {
    match ran {
        Ok(says) => Ok(Ok(says)),
        Err(Fail::Case(why)) => Ok(Err(vec![why])),
        Err(Fail::Kit(stop)) => Err(stop),
    }
}

macro_rules! fail {
    ($($text:tt)*) => { return Err(Fail::Case(format!($($text)*))) };
}

macro_rules! ensure {
    ($holds:expr, $($text:tt)*) => { if !$holds { fail!($($text)*); } };
}

/// Epoch milliseconds, as fractions.
fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |since| since.as_secs_f64() * 1000.0)
}

async fn sleep_ms(ms: f64) {
    tokio::time::sleep(Duration::from_secs_f64((ms.max(0.0)) / 1000.0)).await;
}

/// What a limiter answered an acquire.
enum Got {
    Granted(String),
    /// Refused until an instant between `from` and `to`: the wait it said, after the request was sent and after it was answered.
    Refused { from: f64, to: f64 },
}

/// The calls the cases make through one bridge, each key new for this run.
struct Asking {
    caller: Caller,
    run: String,
}

/// A declared rate: calls per perMs, and its burst.
struct Rate {
    calls: f64,
    per_ms: f64,
    burst: Option<f64>,
}

/// The bucket every limiter sizes for `rate` (docs/contracts/limiter-slot.md; `bucketOf` in TypeScript): (bucket, refill, rate per ms).
fn bucket_of(rate: &Rate) -> (f64, f64, f64) {
    let usable = rate.calls - rate.calls * crate::limiter::HEADROOM;
    let bucket = rate.burst.unwrap_or_else(|| (usable * crate::limiter::BURST_SHARE).max(1.0));
    let refill = (usable - bucket).max(1.0);
    (bucket, refill, refill / rate.per_ms)
}

fn token_ms(rate: &Rate) -> f64 {
    1.0 / bucket_of(rate).2
}

fn js(value: &Value) -> Result<Js, Stop> {
    Js::parse(value.to_string().as_bytes()).map_err(Stop::Kit)
}

impl Asking {
    fn key(&self, name: &str) -> String {
        format!("kit-{}-{name}-{}", self.run, &uuid::Uuid::new_v4().simple().to_string()[..12])
    }

    /// A request as `contract.ts` writes one: a caller key of its own, cost 1, the hold of a run.
    fn request(&self, limits: Value) -> Value {
        json!({ "key": self.key("caller"), "cost": 1, "limits": limits, "holdMs": HOLD_MS })
    }

    async fn call(&self, method: &str, params: &Value) -> Result<Answered, Fail> {
        match tokio::time::timeout(CALL_WAITED, self.caller.call(method, js(params)?, crate::protocol::PROTOCOL_VERSION)).await {
            Ok(answered) => Ok(answered?),
            Err(_) => fail!("{method} did not answer within {} s", CALL_WAITED.as_secs()),
        }
    }

    async fn acquire(&self, request: &Value) -> Result<Got, Fail> {
        let before = now();
        let answered = self.call("limiter.acquire", request).await?;
        let after = now();
        match answered {
            Answered::Result(grant) => match grant.get("granted") {
                Some(Js::Bool(true)) => Ok(Got::Granted(grant.get("permit").and_then(Js::as_str).unwrap_or_default().to_string())),
                Some(Js::Bool(false)) => match grant.get("retryAfterMs") {
                    Some(Js::Num(wait)) if wait.as_f64().is_some_and(|wait| wait >= 0.0) => {
                        let wait = wait.as_f64().unwrap_or_default();
                        Ok(Got::Refused { from: before + wait, to: after + wait })
                    }
                    _ => fail!("limiter.acquire refused with no retryAfterMs the host could read: {}", shortened(&grant.to_json())),
                },
                _ => fail!("limiter.acquire answered no grant the host could read: {}", shortened(&grant.to_json())),
            },
            other => fail!("limiter.acquire {}", not_answered(&other)),
        }
    }

    async fn granted(&self, request: &Value) -> Result<(f64, f64, String), Fail> {
        let before = now();
        match self.acquire(request).await? {
            Got::Granted(permit) => Ok((before, now(), permit)),
            Got::Refused { from, .. } => fail!("expected a grant of {}, got a refusal for {} ms", limits_said(request), (from - before).round()),
        }
    }

    async fn permit(&self, request: &Value) -> Result<String, Fail> {
        Ok(self.granted(request).await?.2)
    }

    /// Refused: the instants between which it says to ask again.
    async fn refused(&self, request: &Value) -> Result<(f64, f64), Fail> {
        match self.acquire(request).await? {
            Got::Refused { from, to } => Ok((from, to)),
            Got::Granted(_) => fail!("expected a refusal of {}, got a grant", limits_said(request)),
        }
    }

    async fn release(&self, permit: &str) -> Result<(), Fail> {
        match self.call("limiter.release", &json!({ "permit": permit })).await? {
            Answered::Result(_) => Ok(()),
            other => fail!("limiter.release {}", not_answered(&other)),
        }
    }

    async fn throttle(&self, key: &str, for_ms: f64) -> Result<(), Fail> {
        match self.call("limiter.throttle", &json!({ "key": key, "forMs": for_ms.max(1.0).round() as u64 })).await? {
            Answered::Result(_) => Ok(()),
            other => fail!("limiter.throttle {}", not_answered(&other)),
        }
    }

    async fn refused_as_bad_request(&self, request: &Value, what: &str) -> Result<(), Fail> {
        match self.call("limiter.acquire", request).await? {
            Answered::Refused { code, .. } if code == "bad_request" => Ok(()),
            other => fail!("{what}: expected the code bad_request, got {}", answered_said(&other)),
        }
    }
}

fn limits_said(request: &Value) -> String {
    shortened(&request["limits"].to_string())
}

fn not_answered(answered: &Answered) -> String {
    format!("was not answered: {}", answered_said(answered))
}

fn answered_said(answered: &Answered) -> String {
    match answered {
        Answered::Result(result) => format!("an answer, {}", shortened(&result.to_json())),
        Answered::Refused { code, message } => format!("a refusal as {code} ({})", shortened(message)),
        Answered::Unreadable(said) => format!("an answer the host could not read ({})", shortened(said)),
        Answered::Unrecorded(said) => shortened(said),
    }
}

/// A refusal's instant lies no earlier than the earliest grant (between `earliest.0` and `earliest.1`) and no later than that
/// plus the spread the contract allows, each a millisecond either way, widened by the time the refusal took to come back.
fn retry_at_holds(retry: (f64, f64), earliest: (f64, f64), asked: f64, message: &str) -> Result<(), Fail> {
    let latest = earliest.1 + crate::limiter::RETRY_SPREAD * (earliest.1 - asked).max(0.0);
    let (lowest, highest) = (earliest.0.floor() - 1.0, latest.ceil() + 1.0);
    ensure!(retry.1 >= lowest && retry.0 <= highest, "{message}: the refusal says to ask again {} to {} ms after the request, expected {} to {} ms", (retry.0 - asked).round(), (retry.1 - asked).round(), (lowest - asked).round(), (highest - asked).round());
    Ok(())
}

/// Callers asking as fast as they may, each asking again at the instant a refusal names, until `end`: the instants either
/// side of each grant. Three at once, as `contract.ts` runs them. They stop once `most` grants are made between them, more
/// than the case allows: a limiter that grants everything is failed by then, and is not asked thousands of times more.
async fn callers(asking: &Asking, request: impl Fn() -> Value, end: f64, most: usize) -> Result<Vec<(f64, f64)>, Fail> {
    let made = std::cell::Cell::new(0usize);
    let one = || async {
        let mut grants = Vec::new();
        let at = request();
        while now() < end && made.get() < most {
            let before = now();
            match asking.acquire(&at).await? {
                Got::Granted(_) => {
                    grants.push((before, now()));
                    made.set(made.get() + 1);
                }
                Got::Refused { to, .. } => sleep_ms(to.min(end) - now()).await,
            }
        }
        Ok::<_, Fail>(grants)
    };
    let (a, b, c) = tokio::join!(one(), one(), one());
    let mut grants: Vec<(f64, f64)> = [a?, b?, c?].concat();
    grants.sort_by(|x, y| x.0.total_cmp(&y.0));
    Ok(grants)
}

/// One case of `CONTRACT`, by its place: passed, or what failed.
async fn contract_case(at: usize, asking: &Asking) -> Result<Found, Stop> {
    let ran = match at {
        0 => no_limit(asking).await,
        1 => concurrency(asking).await,
        2 => rate_refills(asking).await,
        3 => windows(asking).await,
        4 => costing_more(asking).await,
        5 => more_than_the_bucket(asking).await,
        6 => throttle(asking).await,
        7 => after_a_hold(asking).await,
        8 => refilled_before_a_hold(asking).await,
        9 => shared_bucket(asking).await,
        10 => refused_spends_nothing(asking).await,
        11 => rate_and_concurrency(asking).await,
        12 => bursts(asking).await,
        13 => null_burst(asking).await,
        14 => whole_numbers(asking).await,
        15 => apart(asking).await,
        16 => lapses(asking).await,
        _ => Err(Fail::Kit(Stop::Kit(format!("the kit has no limiter contract case {at}")))),
    };
    judged_of(ran)
}

const PASSED: &str = "as the limiter contract says";

async fn no_limit(a: &Asking) -> Ran {
    let permit = a.permit(&a.request(json!([]))).await?;
    a.release(&permit).await?;
    a.release(&permit).await?;
    a.release("not-a-permit").await?;
    Ok(PASSED.into())
}

async fn concurrency(a: &Asking) -> Ran {
    let at = a.request(json!([{ "key": a.key("concurrent"), "concurrent": 2 }]));
    let first = a.permit(&at).await?;
    a.permit(&at).await?;
    let before = now();
    let (_, until) = a.refused(&at).await?;
    ensure!(until > before, "the refusal names an instant that is not later than the request");
    a.release(&first).await?;
    a.permit(&at).await?;
    Ok(PASSED.into())
}

async fn rate_refills(a: &Asking) -> Ran {
    let rate = Rate { calls: 20.0, per_ms: 60_000.0, burst: None };
    let at = a.request(json!([{ "key": a.key("rate"), "calls": 20, "perMs": 60000 }]));
    let (before, after, _) = a.granted(&at).await?;
    for _ in 0..3 {
        a.granted(&at).await?;
    }
    let asked = now();
    let retry = a.refused(&at).await?;
    let quarter = token_ms(&rate) / 4.0;
    retry_at_holds(retry, (before + quarter, after + quarter), asked, "refused until one token is back")?;
    sleep_ms(retry.1 - now() + 20.0).await;
    a.granted(&at).await?;
    a.refused(&at).await?;
    Ok(PASSED.into())
}

async fn windows(a: &Asking) -> Ran {
    let rate = Rate { calls: 10.0, per_ms: 2_000.0, burst: None };
    let (bucket, refill, _) = bucket_of(&rate);
    let most = (bucket + refill).ceil() as usize - 1;
    let key = a.key("windows");
    let request = || a.request(json!([{ "key": key, "calls": 10, "perMs": 2000 }]));
    let (before, after, _) = a.granted(&request()).await?;
    let end = after + 10.0 * rate.per_ms;
    let mut grants = vec![(before, after)];
    // Past the bucket and the refill to the end, a window has passed more than its calls.
    grants.extend(callers(a, request, end, (bucket + refill * 10.0).ceil() as usize + most).await?);
    grants.sort_by(|x, y| x.0.total_cmp(&y.0));
    for i in 0..grants.len().saturating_sub(most) {
        let (first, past) = (grants[i], grants[i + most]);
        ensure!(past.1 - first.0 >= rate.per_ms, "{} grants within {} ms, where a window of {} ms holds at most {most}", most + 1, (past.1 - first.0).round(), rate.per_ms);
    }
    let supplied = bucket + refill * (end - after) / rate.per_ms;
    ensure!(grants.len() as f64 >= supplied - 2.0, "{} grants in {} ms, more than two short of the bucket plus the refill to the case's end ({supplied:.2})", grants.len(), (end - after).round());
    Ok(format!("{} grants in ten windows, none holding more than {most}", grants.len()))
}

async fn costing_more(a: &Asking) -> Ran {
    let limits = json!([{ "key": a.key("rate"), "calls": 20, "perMs": 60000 }]);
    let costing = |cost: u64| json!({ "key": a.key("caller"), "cost": cost, "limits": limits, "holdMs": HOLD_MS });
    a.permit(&costing(3)).await?;
    a.refused(&costing(3)).await?;
    a.permit(&costing(1)).await?;
    a.refused(&costing(1)).await?;
    Ok(PASSED.into())
}

async fn more_than_the_bucket(a: &Asking) -> Ran {
    let rate = Rate { calls: 20.0, per_ms: 6_000.0, burst: None };
    let limits = json!([{ "key": a.key("rate"), "calls": 20, "perMs": 6000 }]);
    let costing = |cost: u64| json!({ "key": a.key("caller"), "cost": cost, "limits": limits, "holdMs": HOLD_MS });
    let (before, after, _) = a.granted(&costing(1)).await?;
    let asked = now();
    let retry = a.refused(&costing(50)).await?;
    let full = token_ms(&rate);
    retry_at_holds(retry, (before + full, after + full), asked, "refused until the bucket is full again")?;
    sleep_ms(retry.1 - now() + 20.0).await;
    a.permit(&costing(50)).await?;
    a.refused(&costing(1)).await?;
    Ok(PASSED.into())
}

async fn throttle(a: &Asking) -> Ran {
    let throttled = a.request(json!([]));
    let key = throttled["key"].as_str().unwrap_or_default().to_string();
    let until = now() + 3_000.0;
    a.throttle(&key, until - now()).await?;
    let (_, refused_until) = a.refused(&throttled).await?;
    ensure!(refused_until >= until - 1.0 - 50.0, "refused until {} ms before the throttle ends", (until - refused_until).round());
    a.permit(&a.request(json!([]))).await?;
    sleep_ms(until - now() + 30.0).await;
    a.permit(&throttled).await?;
    Ok(PASSED.into())
}

async fn after_a_hold(a: &Asking) -> Ran {
    let rate = Rate { calls: 20.0, per_ms: 2_000.0, burst: None };
    let limits = json!([{ "key": a.key("after-hold"), "calls": 20, "perMs": 2000 }]);
    let caller = a.key("held");
    let request = || json!({ "key": caller, "cost": 1, "limits": limits, "holdMs": HOLD_MS });
    a.permit(&request()).await?;
    let until = now() + 2_000.0;
    a.throttle(&caller, until - now()).await?;
    let end = until + rate.per_ms;
    let (_, refill, _) = bucket_of(&rate);
    let grants = callers(a, request, end, (1.0 + refill).floor() as usize + 3).await?;
    let early = grants.iter().filter(|(_, after)| *after < until).count();
    ensure!(early == 0, "{early} grants before the hold ended");
    let first_token = grants.iter().filter(|(_, after)| *after < until + token_ms(&rate)).count();
    ensure!(first_token <= 2, "{first_token} grants within {} ms of the hold's end, where one token and one refilled allow 2", token_ms(&rate).round());
    let first_window = grants.iter().filter(|(_, after)| *after < until + rate.per_ms).count();
    ensure!(first_window as f64 <= (1.0 + refill).floor(), "{first_window} grants within {} ms of the hold's end, where one token and the refill allow {}", rate.per_ms, (1.0 + refill).floor());
    ensure!(first_window as f64 >= refill.floor() - 2.0, "{first_window} grants within {} ms of the hold's end: the steady rate did not resume", rate.per_ms);
    Ok(format!("{first_window} grants in the window after the hold"))
}

async fn refilled_before_a_hold(a: &Asking) -> Ran {
    let limits = json!([{ "key": a.key("idle-hold"), "calls": 2, "perMs": 2000 }]);
    let caller = a.key("held");
    let request = json!({ "key": caller, "cost": 1, "limits": limits, "holdMs": HOLD_MS });
    a.permit(&request).await?;
    sleep_ms(2_200.0).await;
    let until = now() + 400.0;
    a.throttle(&caller, until - now()).await?;
    sleep_ms(until + 100.0 - now()).await;
    a.permit(&request).await?;
    Ok(PASSED.into())
}

async fn shared_bucket(a: &Asking) -> Ran {
    let rate = Rate { calls: 100.0, per_ms: 2_000.0, burst: None };
    let limits = json!([{ "key": a.key("shared"), "calls": 100, "perMs": 2000 }]);
    let (held, other) = (a.key("held"), a.key("other"));
    let as_caller = |key: &str| json!({ "key": key, "cost": 1, "limits": limits, "holdMs": HOLD_MS });
    a.permit(&as_caller(&held)).await?;
    let until = now() + 1_500.0;
    a.throttle(&held, until - now()).await?;
    sleep_ms(until + 20.0 - now()).await;
    a.permit(&as_caller(&other)).await?;
    let window_end = until + 500.0;
    let most = (1.0 + bucket_of(&rate).2 * 520.0).floor() as usize + 1;
    let grants = callers(a, || as_caller(&held), window_end, most + 1).await?;
    let in_window = grants.iter().filter(|(_, after)| *after < window_end).count();
    ensure!(in_window <= most, "{in_window} grants in the 0.5 s after the hold's end, where one token and the refill allow {}", most - 1);
    ensure!(in_window >= 1, "no grant after the hold ended");
    Ok(format!("{in_window} grants in the 0.5 s after the hold"))
}

async fn refused_spends_nothing(a: &Asking) -> Ran {
    let rate = json!({ "key": a.key("rate"), "calls": 10, "perMs": 60000 });
    let one = json!({ "key": a.key("concurrent"), "concurrent": 1 });
    let first = a.permit(&a.request(json!([rate, one]))).await?;
    a.refused(&a.request(json!([rate, one]))).await?;
    a.release(&first).await?;
    a.permit(&a.request(json!([rate, one]))).await?;
    a.refused(&a.request(json!([rate]))).await?;
    Ok(PASSED.into())
}

async fn rate_and_concurrency(a: &Asking) -> Ran {
    let rate = Rate { calls: 10.0, per_ms: 60_000.0, burst: None };
    let both = json!([{ "key": a.key("both"), "calls": 10, "perMs": 60000, "concurrent": 1 }]);
    let (before, after, first) = a.granted(&a.request(both.clone())).await?;
    a.refused(&a.request(both.clone())).await?;
    a.release(&first).await?;
    let second = a.permit(&a.request(both.clone())).await?;
    a.release(&second).await?;
    let asked = now();
    let retry = a.refused(&a.request(both)).await?;
    let lacking = 0.625 * token_ms(&rate);
    retry_at_holds(retry, (before + lacking, after + lacking), asked, "refused for the rate, not the place")?;
    Ok(PASSED.into())
}

async fn bursts(a: &Asking) -> Ran {
    let with = |calls: u64, burst: Value| a.request(json!([{ "key": a.key("burst"), "calls": calls, "perMs": 60000, "burst": burst }]));
    a.refused_as_bad_request(&with(900, json!(855)), "burst 855 of 900").await?;
    a.permit(&with(900, json!(854))).await?;
    a.refused_as_bad_request(&with(900, json!(0)), "burst 0").await?;
    a.refused_as_bad_request(&with(900, json!(1.5)), "burst 1.5").await?;
    a.refused_as_bad_request(&with(2, json!(1)), "burst on 2 calls").await?;
    a.refused_as_bad_request(&a.request(json!([{ "key": a.key("burst"), "concurrent": 1, "burst": 1 }])), "burst without calls").await?;
    let at = with(20, json!(18));
    for _ in 0..18 {
        a.permit(&at).await?;
    }
    a.refused(&at).await?;
    Ok(PASSED.into())
}

async fn null_burst(a: &Asking) -> Ran {
    let at = a.request(json!([{ "key": a.key("burst"), "calls": 20, "perMs": 60000, "burst": null }]));
    for _ in 0..4 {
        a.permit(&at).await?;
    }
    a.refused(&at).await?;
    Ok(PASSED.into())
}

/// The table's refused requests: as written, or with keys of this run's own (`run`), a key named twice still named twice.
fn refused_rows(run: Option<&str>) -> Result<Vec<(String, Value, String)>, Stop> {
    let table: Value = serde_json::from_str(BUCKETS).map_err(|e| Stop::Kit(format!("the kit's copy of limiter-buckets.json is not JSON: {e}")))?;
    let rows = table["refusedRequests"].as_array().cloned().unwrap_or_default();
    let own = |key: &str| format!("kit-{}-{key}", run.unwrap_or_default());
    Ok(rows
        .into_iter()
        .map(|row| {
            let mut params = row["params"].clone();
            if run.is_none() {
                return (row["what"].as_str().unwrap_or_default().to_string(), params, row["refusal"].as_str().unwrap_or_default().to_string());
            }
            if let Some(key) = params["key"].as_str().map(own) {
                params["key"] = Value::String(key);
            }
            if let Some(limits) = params["limits"].as_array_mut() {
                for limit in limits {
                    if let Some(key) = limit["key"].as_str().map(own) {
                        limit["key"] = Value::String(key);
                    }
                }
            }
            (row["what"].as_str().unwrap_or_default().to_string(), params, row["refusal"].as_str().unwrap_or_default().to_string())
        })
        .collect())
}

async fn whole_numbers(a: &Asking) -> Ran {
    for (what, params, _) in refused_rows(Some(&a.run))? {
        a.refused_as_bad_request(&params, &what).await?;
    }
    Ok(PASSED.into())
}

async fn apart(a: &Asking) -> Ran {
    a.permit(&a.request(json!([{ "key": a.key("a"), "concurrent": 1 }]))).await?;
    a.permit(&a.request(json!([{ "key": a.key("b"), "concurrent": 1 }]))).await?;
    Ok(PASSED.into())
}

async fn lapses(a: &Asking) -> Ran {
    let at = json!({ "key": a.key("caller"), "cost": 1, "limits": [{ "key": a.key("concurrent"), "concurrent": 1 }], "holdMs": 300 });
    a.permit(&at).await?;
    a.refused(&at).await?;
    sleep_ms(400.0).await;
    a.permit(&at).await?;
    Ok(PASSED.into())
}

/// The table's 35 refused requests, asked of the module itself (the bridge's own reader would refuse them first): each
/// refused as bad_request with the table's text after `limiter.acquire: `. Sent with the table's own keys, which a text may
/// quote: a refused request counts nothing, so its keys need not be the run's.
async fn refused_requests(itself: &Itself) -> Found {
    let rows = refused_rows(None).map_err(|stop| vec![stopped(&stop).to_string()])?;
    let mut failures = Vec::new();
    for (what, params, refusal) in &rows {
        // As the host shows a module's text: control characters taken out, a long one shortened.
        let expected = crate::installed::shown(&format!("limiter.acquire: {refusal}"));
        let Ok(params) = js(params) else { continue };
        match itself.ask_now("limiter.acquire", &params).await {
            Answered::Refused { code, message } if code == "bad_request" && message == expected => {}
            other => failures.push(format!("{what}: expected a refusal as bad_request with \"{expected}\", got {}", answered_said(&other))),
        }
    }
    if failures.is_empty() { Ok(format!("each of {} refused as bad_request with the table's text", rows.len())) } else { Err(failures) }
}

fn stopped(stop: &Stop) -> &str {
    match stop {
        Stop::Kit(why) | Stop::Module(why) => why,
    }
}

/// Each row of the table's `sizes`, measured: callers asking as fast as they may are granted the bucket at once, and no
/// window passes more than the row's most (`mostInWindow`).
async fn bucket_sizes(a: &Asking) -> Ran {
    let table: Value = serde_json::from_str(BUCKETS).map_err(|e| Stop::Kit(format!("the kit's copy of limiter-buckets.json is not JSON: {e}")))?;
    let rows = table["sizes"].as_array().cloned().unwrap_or_default();
    for row in &rows {
        let (calls, per_ms) = (row["calls"].as_f64().unwrap_or(1.0), row["perMs"].as_f64().unwrap_or(1.0));
        let most = row["mostInWindow"].as_u64().unwrap_or(0) as usize;
        let rate = Rate { calls, per_ms, burst: row["burst"].as_f64() };
        let (bucket, _, per_ms_rate) = bucket_of(&rate);
        let mut limit = json!({ "key": a.key("size"), "calls": row["calls"], "perMs": row["perMs"] });
        if !row["burst"].is_null() {
            limit["burst"] = row["burst"].clone();
        }
        let at = a.request(json!([limit]));
        let said = |n: usize| format!("{} per {} ms{}: {n}", row["calls"], row["perMs"], row["burst"].as_u64().map_or(String::new(), |burst| format!(" with a burst of {burst}")));
        let started = now();
        let mut granted = 0usize;
        loop {
            match a.acquire(&at).await? {
                Got::Granted(_) => granted += 1,
                Got::Refused { .. } => break,
            }
            ensure!(granted <= most, "{} grants at once, where a window of {per_ms} ms passes at most {most}", said(granted));
        }
        let spent = now() - started;
        ensure!(granted as f64 >= bucket.floor(), "{} grants at once, where its bucket holds {bucket}", said(granted));
        let could = (bucket + per_ms_rate * spent).floor() as usize + 1;
        ensure!(granted <= could, "{} grants in {} ms, where the bucket and its refill allow {could}", said(granted), spent.round());
    }
    Ok(format!("each of {} rows: the bucket at once, and no more than a window's most", rows.len()))
}

/// Two bridges, each its own process and connection to the database, send 40 acquires at once on one limit of 5 at once.
async fn two_callers(a: &Asking, second: &Caller) -> Ran {
    let limit = json!([{ "key": a.key("two-callers"), "concurrent": 5 }]);
    let mut tasks = tokio::task::JoinSet::new();
    for at in 0..40 {
        let caller = if at % 2 == 0 { a.caller.clone() } else { second.clone() };
        let request = js(&a.request(limit.clone()))?;
        tasks.spawn(async move { tokio::time::timeout(CALL_WAITED, caller.call("limiter.acquire", request, crate::protocol::PROTOCOL_VERSION)).await });
    }
    let mut permits = Vec::new();
    let mut refused = 0usize;
    let mut other = Vec::new();
    while let Some(done) = tasks.join_next().await {
        match done {
            Ok(Ok(Ok(Answered::Result(grant)))) if matches!(grant.get("granted"), Some(Js::Bool(true))) => permits.push(grant.get("permit").and_then(Js::as_str).unwrap_or_default().to_string()),
            Ok(Ok(Ok(Answered::Result(grant)))) if matches!(grant.get("granted"), Some(Js::Bool(false))) => refused += 1,
            Ok(Ok(Ok(answered))) => other.push(answered_said(&answered)),
            Ok(Ok(Err(stop))) => return Err(Fail::Kit(stop)),
            Ok(Err(_)) => other.push(format!("no answer within {} s", CALL_WAITED.as_secs())),
            Err(e) => return Err(Fail::Kit(Stop::Kit(format!("a call of the kit's own ended: {e}")))),
        }
    }
    for permit in &permits {
        a.release(permit).await?;
    }
    ensure!(other.is_empty(), "{} of 40 acquires were not answered as a grant or a refusal: {}", other.len(), other.first().cloned().unwrap_or_default());
    ensure!(permits.len() == 5, "{} of 40 acquires from two callers at once were granted on a limit of 5 at once ({refused} refused): every caller counts in the one database", permits.len());
    Ok(format!("5 of 40 granted, {refused} refused"))
}

/// The database goes away and comes back: refused while away, naming the database, never granted; granted again on a new
/// connection, and the permit held before still counts.
async fn goes_away(a: &Asking, relay: &Relay) -> Ran {
    let one = json!([{ "key": a.key("away"), "concurrent": 1 }]);
    let held = a.permit(&a.request(one.clone())).await?;
    relay.set(Mode::Cut);
    let away = a.call("limiter.acquire", &a.request(json!([]))).await;
    relay.set(Mode::Passes);
    match away? {
        Answered::Refused { message, .. } if message.to_lowercase().contains("database") => {}
        Answered::Refused { code, message } => fail!("while the database was away the call was refused as {code} ({}): a refusal names the database", shortened(&message)),
        other => fail!("while the database was away the call came back as {}: a call the database cannot count is refused, never granted", answered_said(&other)),
    }
    match a.acquire(&a.request(json!([]))).await {
        Ok(Got::Granted(_)) => {}
        Ok(Got::Refused { .. }) => fail!("once the database was back, a call under no limit was refused"),
        Err(Fail::Case(why)) => fail!("once the database was back, the next call failed: {why}"),
        Err(kit) => return Err(kit),
    }
    match a.acquire(&a.request(one)).await? {
        Got::Refused { .. } => {}
        Got::Granted(_) => fail!("once the database was back, a second caller was granted a limit of 1 at once while the permit taken before it went away was held: that permit no longer counts"),
    }
    a.release(&held).await?;
    Ok("refused while away, naming the database; granted once back, the permit held before still counted".into())
}

/// The database falls silent: the relay takes connections and passes nothing for 15 seconds. The call is refused within the
/// role's 30 seconds, naming the database, and is no grant.
async fn never_answers(a: &Asking, relay: &Relay) -> Ran {
    relay.set(Mode::Silent);
    let started = std::time::Instant::now();
    let request = a.request(json!([]));
    let asked = a.call("limiter.acquire", &request);
    let back = async {
        tokio::time::sleep(SILENT_FOR).await;
        relay.set(Mode::Passes);
    };
    let (answered, ()) = tokio::join!(asked, back);
    let took = started.elapsed();
    let answered = answered?;
    ensure!(took <= ROLE_CALL_WITHIN + Duration::from_secs(2), "the call took {} s while the database never answered: a call is refused within the role's {} s", took.as_secs(), ROLE_CALL_WITHIN.as_secs());
    match answered {
        Answered::Refused { message, .. } if message.to_lowercase().contains("database") => Ok(format!("refused after {} s, naming the database", took.as_secs())),
        Answered::Refused { code, message } => fail!("while the database never answered the call was refused as {code} ({}): a refusal names the database", shortened(&message)),
        other => fail!("while the database never answered the call came back as {}: a call the database did not count is refused, never granted", answered_said(&other)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::report::RoleJudgment;

    fn manifest(settings: Value) -> Js {
        js(&json!({ "slot": "limiter", "settings": settings })).unwrap()
    }

    fn url_setting() -> Value {
        json!([{ "name": "url", "secret": true, "address": { "defaultPort": 5432 } }, { "name": "schema" }])
    }

    fn given(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect()
    }

    fn kit_said(result: Result<Given, Stop>) -> String {
        match result {
            Err(Stop::Kit(why)) => why,
            other => panic!("expected the kit's refusal, got {other:?}"),
        }
    }

    #[test]
    fn a_limiter_run_without_a_database_names_what_it_did_not_judge_and_exits_2() {
        let without = database_of(Some(&manifest(url_setting())), &[], &given(&[("schema", "kit")])).unwrap();
        assert_eq!(without, Given::Nothing { setting: Some("url".into()) });
        let judged = |name: &'static str| RoleJudgment::of(name, Ok("said".into()));
        let general: Vec<RoleJudgment> = super::super::roles::required_cases(Slot::Limiter).into_iter().filter(|name| !CASES.contains(name)).map(judged).collect();
        assert_eq!(general.len(), 3, "section 2.0 is judged without a database");
        let report = Report {
            module: "limiter=@lf/postgres".into(),
            written_to: "kit-report.json".into(),
            rests_on: RestsOn::NoVendor,
            coverage: Covered::Role(RoleJudged { role: Slot::Limiter, judgments: general, left: Some(left_without(Some("url"))) }),
            messages: None,
            passes: vec![],
            delivered: vec![],
            refused: vec![],
            used: vec![],
        };
        assert_eq!(report.exit_code(), 2, "no database: no verdict on the module, and no pass");
        let text = report.to_text();
        assert!(text.contains(&format!("\nnot judged                  no database (give one with --setting url=postgres://…?sslmode=disable): {}\n", CASES.join("; "))), "{text}");
        assert!(text.ends_with("\nthe kit's own error, not a verdict on the module: 22 judgments need a database, and none was given. Report written to kit-report.json\n"), "{text}");
        assert_eq!(report.to_json().get("coverage").and_then(|c| c.get("notJudgedBecause")).and_then(Js::as_str), Some("no database (give one with --setting url=postgres://…?sslmode=disable)"));

        let mut failed = report;
        if let Covered::Role(judged) = &mut failed.coverage {
            judged.judgments[0] = RoleJudgment::of("manifest", Err(vec!["the manifest names no role".into()]));
        }
        assert_eq!(failed.exit_code(), 1, "a failure is a verdict, whatever was left");
    }

    #[test]
    fn the_report_names_the_setting_a_database_is_given_through_only_when_the_run_was_left_for_the_want_of_one() {
        let report_of = |left: Option<Left>| Report {
            module: "limiter=@lf/postgres".into(),
            written_to: "kit-report.json".into(),
            rests_on: RestsOn::NoVendor,
            coverage: Covered::Role(RoleJudged { role: Slot::Limiter, judgments: Vec::new(), left }),
            messages: None,
            passes: vec![],
            delivered: vec![],
            refused: vec![],
            used: vec![],
        };
        let coverage = |report: Report| report.to_json().get("coverage").cloned().expect("a coverage");
        let without = coverage(report_of(Some(left_without(Some("url")))));
        assert_eq!(without.get("databaseSetting").and_then(Js::as_str), Some("url"));
        assert!(without.get("notJudgedBecause").and_then(Js::as_str).is_some_and(|why| why.contains("--setting url=")), "the sentence stays");
        for odd in ["my address", "a\"b", "$(id)", "x;y", "line\nbreak", "", &"n".repeat(65)] {
            let odd = coverage(report_of(Some(left_without(Some(odd)))));
            assert!(odd.get("databaseSetting").is_none(), "a name the host would not take as a setting name is not written: {odd:?}");
            assert!(odd.get("notJudgedBecause").and_then(Js::as_str).is_some_and(|why| why.starts_with("no database (give one with --setting ")), "the sentence stays");
        }
        for other in [report_of(None), report_of(Some(left_without(None)))] {
            assert!(coverage(other).get("databaseSetting").is_none(), "present only when a setting can be named");
        }
    }

    #[test]
    fn the_database_is_read_from_the_setting_the_manifest_marks_and_refused_by_name_when_it_cannot_be_used() {
        let address = "postgres://lf:pw-not-shown@127.0.0.1:9532/lf_kit?sslmode=disable";
        let Given::Database(database) = database_of(Some(&manifest(url_setting())), &[], &given(&[("url", address)])).unwrap() else { panic!("a database") };
        assert_eq!((database.setting.as_str(), database.host.as_str(), database.port), ("url", "127.0.0.1", 9532));
        assert_eq!(database.shown(), "postgres://…@127.0.0.1:9532/lf_kit", "the password never shown");
        let Given::Database(default) = database_of(Some(&manifest(url_setting())), &[], &given(&[("url", "postgres://lf@db.test/x?sslmode=disable")])).unwrap() else { panic!() };
        assert_eq!(default.port, 5432, "the manifest's default port");

        let in_block = kit_said(database_of(Some(&manifest(url_setting())), &given(&[("url", address)]), &[]));
        assert_eq!(in_block, "lf.kit.settings gives url, the database address: the kit never has a default database; give one with --setting url=…");
        for tls in ["postgres://lf:pw-not-shown@127.0.0.1/x", "postgres://lf:pw-not-shown@127.0.0.1/x?sslmode=require"] {
            let refused = kit_said(database_of(Some(&manifest(url_setting())), &[], &given(&[("url", tls)])));
            assert!(refused.starts_with("--setting url asks for TLS ("), "{refused}");
            assert!(!refused.contains("pw-not-shown"), "{refused}");
        }
        let unreadable = kit_said(database_of(Some(&manifest(url_setting())), &[], &given(&[("url", "pw-not-shown")])));
        assert!(unreadable.contains("is not a URL with a host") && !unreadable.contains("pw-not-shown"), "{unreadable}");
        let two = json!([{ "name": "url", "address": {} }, { "name": "replica", "address": {} }]);
        assert_eq!(kit_said(database_of(Some(&manifest(two)), &[], &[])), "the manifest marks 2 settings as addresses (url, replica): the kit gives a limiter one database, and cannot tell which setting is its address");
        assert_eq!(database_of(Some(&manifest(json!([{ "name": "schema" }]))), &[], &given(&[("url", address)])).unwrap(), Given::Nothing { setting: None });
    }

    #[test]
    fn the_kit_s_copy_of_the_bucket_table_is_the_table_typescript_reads() {
        assert_eq!(BUCKETS, include_str!("../../../../packages/engine-contracts/conformance/limiter-buckets.json"));
        let rows = refused_rows(Some("r1")).unwrap();
        assert_eq!(rows.len(), 35);
        assert!(rows.iter().all(|(_, params, _)| params["key"].as_str().is_some_and(|key| key.starts_with("kit-r1-"))), "every key is the run's own");
        assert_eq!(refused_rows(None).unwrap()[0].1["key"], json!("k"), "or the table's, as written");
    }

    #[test]
    fn every_case_of_the_limiter_needs_a_database_and_is_required() {
        let required = super::super::roles::required_cases(Slot::Limiter);
        assert!(CASES.iter().all(|case| required.contains(case)));
        assert_eq!(CASES.len(), 22);
    }
}
