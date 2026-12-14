//! The limiter kept in Postgres, so every host sharing the database shares one count. Each limit
//! is one row of `{schema}.limits`: its token bucket (tokens, and the instant they were reckoned
//! at, by the database's own clock), the bucket and rate it was last sent, and its live permits.
//! `{schema}.throttles` holds each throttled key's instant.
//!
//! Acquire, release and throttle run outside any transaction, so no row lock they take outlives
//! its statement: acquire locks the rows it names in one order, decides and writes in that
//! statement (and, when a row is missing, inserts it and asks again; after a lock timeout it reads
//! the clock). Setup is the exception: one transaction of several statements, which holds the
//! advisory lock `lf-postgres-limiter:{schema}`, and the locks its DDL takes, until it commits or
//! rolls back. The statements are the ones a
//! trial ran against Postgres 16, with acquire's reckoning of a bucket after a vendor's hold added
//! since (sql/; the tests below pin each text here to its file). `{s}` in a text is the quoted schema.
//!
//! Every parameter is sent with the type it is declared with here, so what this driver encodes
//! is pinned too.

use serde_json::{Value, json};
use tokio_postgres::error::SqlState;
use tokio_postgres::types::{ToSql, Type};
use tokio_postgres::{Client, Row};

use crate::Refused;
use crate::settings::schema_identifier;
use crate::sizing::{self, LimitRequest, Refusal, bucket_of};

/// How long a statement waits for a row another session holds, before it gives up with
/// `55P03`. The 500 in `SET_LOCK_TIMEOUT`.
pub const LOCK_TIMEOUT_MS: f64 = 500.0;

// Every new connection, once.
pub const SET_STATEMENT_TIMEOUT: &str = "set statement_timeout = '10s'";
pub const SET_LOCK_TIMEOUT: &str = "set lock_timeout = '500ms'";

// Setup. The check, outside any transaction; then, only when it is false, one transaction under
// the advisory lock the Node limiter took too.
const READY: &str = "select to_regclass('{s}.limits') is not null and to_regclass('{s}.throttles') is not null as ready";
const BEGIN: &str = "begin";
const SETUP_LOCK_TIMEOUT: &str = "set local lock_timeout = '10s'";
const SETUP_LOCK: &str = "select pg_advisory_xact_lock(hashtext($1))";
const READY_UNDER_LOCK: &str = "select count(*) = 2 as ready from pg_class c join pg_namespace n on n.oid = c.relnamespace
 where n.nspname = $2 and c.relname in ('limits', 'throttles') and c.relkind = 'r'";
const CREATE_SCHEMA: &str = "create schema if not exists {s}";
const CREATE_LIMITS: &str = "create table if not exists {s}.limits (key text primary key, tokens float8 not null, at float8 not null,
  bucket float8, bucket_seen float8, rate float8, rate_seen float8, held jsonb not null default '{}')";
const CREATE_THROTTLES: &str = "create table if not exists {s}.throttles (key text primary key, until_at double precision not null)";
const COMMIT: &str = "commit";

/// $1 keys, $2 buckets, $3 rates (tokens per ms), $4 concurrency, $5 cost, $6 throttle key,
/// $7 permit, $8 hold ms, $9 each limit's window in ms; nulls for absent fields.
const ACQUIRE: &str = r#"with want as (
  select * from unnest($1::text[], $2::float8[], $3::float8[], $4::float8[], $9::float8[]) as w(key, bucket, rate, concurrent, per)),
locked as (
  select key, tokens, at, bucket, bucket_seen, rate, rate_seen, held from {s}.limits
  where key = any($1::text[]) order by key collate "C" for update),
clock as (
  select (extract(epoch from clock_timestamp()) * 1000)::float8 as t
  from (select count(*) from locked) after_locks),
throttle as (
  select th.until_at from {s}.throttles th, clock where th.key = $6 for share of th),
state as (
  select w.key, w.concurrent, c.t, greatest(l.at, c.t) as ts, r.bucket, r.bucket_seen, r.rate, r.rate_seen,
         least(r.bucket, f.base + r.rate * greatest(0, c.t - f.since)) as tokens,
         least($5::float8, r.bucket) as need,
         h.live, h.live_count, h.soonest
  from want w join locked l using (key) cross join clock c
  -- A smaller bucket or rate that another release of the module sent within the last window stands.
  cross join lateral (select
      l.bucket < w.bucket and c.t - l.bucket_seen < w.per as keep_bucket,
      l.rate < w.rate and c.t - l.rate_seen < w.per as keep_rate) k
  cross join lateral (select
      case when w.rate is null then null when k.keep_bucket then l.bucket else w.bucket end as bucket,
      case when k.keep_bucket then l.bucket_seen else c.t end as bucket_seen,
      case when w.rate is null then null when k.keep_rate then l.rate else w.rate end as rate,
      case when k.keep_rate then l.rate_seen else c.t end as rate_seen) r
  cross join lateral (select coalesce(jsonb_object_agg(p, v), '{}') as live, count(*) as live_count, min(v::float8) as soonest
      from jsonb_each(l.held) e(p, v) where v::float8 > c.t) h
  -- After a hold that ended since the last grant: at most one token, refilled from the hold's end.
  cross join lateral (select (select until_at from throttle) as until_at) th
  cross join lateral (select
      case when th.until_at > l.at and th.until_at <= c.t then least(1, l.tokens) else l.tokens end as base,
      case when th.until_at > l.at and th.until_at <= c.t then th.until_at else l.at end as since) f),
verdict as (
  select (select count(*) from locked) < cardinality($1::text[]) or not exists (select from throttle) as missing,
         greatest(
           (select max(case when tokens < need then ts + (need - tokens) / rate end) from state),
           (select max(case when live_count >= concurrent then least(soonest, t + 1000) end) from state),
           (select until_at from throttle, clock where until_at > clock.t)) as retry_at),
taken as (
  update {s}.limits l set
    tokens = coalesce(s.tokens - s.need, l.tokens),
    at     = case when s.rate is null then l.at else s.ts end,
    bucket = s.bucket, bucket_seen = s.bucket_seen,
    rate   = s.rate,   rate_seen   = s.rate_seen,
    held   = case when s.concurrent is null then l.held else s.live || jsonb_build_object($7::text, s.t + $8::float8) end
  from state s, verdict v
  where l.key = s.key and v.retry_at is null and not v.missing)
select v.retry_at, v.missing, (select t from clock) as now from verdict v"#;

/// Only after ACQUIRE answered `missing`. $1 keys, $2 buckets, $3 rates, $4 throttle key.
const INSERT: &str = r#"with throttle_row as (
  insert into {s}.throttles (key, until_at) values ($4, 0) on conflict (key) do nothing)
insert into {s}.limits (key, tokens, at, bucket, bucket_seen, rate, rate_seen)
select key, coalesce(bucket, 0), (extract(epoch from clock_timestamp()) * 1000)::float8, bucket, 0, rate, 0
from unnest($1::text[], $2::float8[], $3::float8[]) as w(key, bucket, rate) order by key collate "C"
on conflict (key) do nothing"#;

/// $1 the permit.
const RELEASE: &str = r#"with mine as (select key from {s}.limits where held ? $1 order by key collate "C" for update)
update {s}.limits l set held = l.held - $1 from mine where l.key = mine.key"#;

/// $1 the key, $2 the instant. A throttle row lives as long as the schema: acquire counts a
/// missing one as missing, so that a throttle written while it waited is seen.
const THROTTLE: &str = "insert into {s}.throttles (key, until_at) values ($1, $2)
on conflict (key) do update set until_at = greatest({s}.throttles.until_at, excluded.until_at)";

/// The database's clock, read after a lock timeout (DESIGN-token-bucket-3.md, section 1).
const CLOCK: &str = "select (extract(epoch from clock_timestamp()) * 1000)::float8";

/// The tables of one schema.
pub struct Tables {
    /// The schema's name, as the advisory lock's key and the catalog check name it.
    schema: String,
    /// The schema's name quoted for SQL.
    s: String,
}

impl Tables {
    pub fn of(schema: &str) -> Result<Self, Refused> {
        Ok(Tables { schema: schema.to_string(), s: schema_identifier(schema)? })
    }

    /// A statement's text with its schema put in.
    fn sql(&self, text: &str) -> String {
        text.replace("{s}", &self.s)
    }

    /// The advisory lock every setup of this schema takes, whichever limiter (this module or the
    /// Node one) sets it up.
    fn setup_lock_key(&self) -> String {
        format!("lf-postgres-limiter:{}", self.schema)
    }
}

/// The two settings every new connection runs before its first call: a statement ends at 10 s,
/// before the host's 30 s limit on a call; a wait for a row ends at 500 ms, so one held row
/// costs a refusal rather than every client of the pool.
pub async fn session_settings(db: &Client) -> Result<(), Refused> {
    for setting in [SET_STATEMENT_TIMEOUT, SET_LOCK_TIMEOUT] {
        db.batch_execute(setting).await.map_err(|e| Refused::of_driver(&e))?;
    }
    Ok(())
}

/// Creates the tables if they are not there. Many hosts, and two calls of one instance, may do
/// this at once: the advisory lock makes them take turns, and the check is made again under it
/// from the catalog tables, since `to_regclass` and `if not exists` can answer from this
/// session's cache. Never an `alter table`, and nothing of the Node limiter's tables.
pub async fn setup(db: &Client, tables: &Tables) -> Result<(), Refused> {
    if ready(db, &tables.sql(READY), &[]).await? {
        return Ok(());
    }
    let key = tables.setup_lock_key();
    transaction(db, async |db| {
        // Setup may wait for another host's setup longer than a call waits for a row.
        db.batch_execute(SETUP_LOCK_TIMEOUT).await.map_err(|e| Refused::of_driver(&e))?;
        query(db, SETUP_LOCK, &[(&key, Type::TEXT)]).await?;
        // $1 is sent though the text reads only $2: the trial's file numbers the schema $2.
        if ready(db, READY_UNDER_LOCK, &[(&key, Type::TEXT), (&tables.schema, Type::TEXT)]).await? {
            return Ok(());
        }
        for ddl in [CREATE_SCHEMA, CREATE_LIMITS, CREATE_THROTTLES] {
            db.batch_execute(&tables.sql(ddl)).await.map_err(|e| Refused::of_driver(&e))?;
        }
        Ok(())
    })
    .await
}

async fn ready(db: &Client, statement: &str, params: &[(&(dyn ToSql + Sync), Type)]) -> Result<bool, Refused> {
    let rows = query(db, statement, params).await?;
    let row = rows.first().ok_or_else(|| Refused::module_error("the database answered setup's check with no row"))?;
    column(row, "ready")
}

/// One acquire, as `limiter.acquire` asks it, with the permit it grants and a number in [0, 1)
/// for the spread of a refusal's instant.
pub struct Acquiring<'a> {
    pub request: &'a LimitRequest,
    pub permit: String,
    pub random: f64,
}

/// What ACQUIRE answered.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Verdict {
    Granted,
    Refused(Refusal),
    /// A row it needs is not there; nothing was written.
    Missing,
}

/// ACQUIRE's one row read: `missing` first, since a statement that found a row missing wrote
/// nothing whatever else it reckoned.
pub fn verdict_of(retry_at: Option<f64>, missing: bool, now: f64) -> Verdict {
    match (missing, retry_at) {
        (true, _) => Verdict::Missing,
        (false, Some(earliest)) => Verdict::Refused(Refusal { earliest, now }),
        (false, None) => Verdict::Granted,
    }
}

pub async fn acquire(db: &Client, tables: &Tables, acquiring: &Acquiring<'_>) -> Result<Value, Refused> {
    let Acquiring { request, permit, random } = acquiring;
    let sent = Sent::of(request);
    let (acquire, insert) = (tables.sql(ACQUIRE), tables.sql(INSERT));
    let acquire_params: [(&(dyn ToSql + Sync), Type); 9] = [
        (&sent.keys, Type::TEXT_ARRAY),
        (&sent.buckets, Type::FLOAT8_ARRAY),
        (&sent.rates, Type::FLOAT8_ARRAY),
        (&sent.concurrents, Type::FLOAT8_ARRAY),
        (&request.cost, Type::FLOAT8),
        (&request.key, Type::TEXT),
        (permit, Type::TEXT),
        (&request.hold_ms, Type::FLOAT8),
        (&sent.pers, Type::FLOAT8_ARRAY),
    ];
    let insert_params: [(&(dyn ToSql + Sync), Type); 4] =
        [(&sent.keys, Type::TEXT_ARRAY), (&sent.buckets, Type::FLOAT8_ARRAY), (&sent.rates, Type::FLOAT8_ARRAY), (&request.key, Type::TEXT)];

    let mut inserted = false;
    loop {
        let rows = match db.query_typed(&acquire, &acquire_params).await {
            Ok(rows) => rows,
            Err(error) if lock_timed_out(&error) => return lock_refusal(db, *random).await,
            Err(error) => return Err(Refused::of_driver(&error)),
        };
        // Two rows are never read as a grant: the statement answers one, whatever it decided.
        let [row] = rows.as_slice() else {
            return Err(Refused::module_error(format!("the database answered an acquire with {} rows, where it answers one", rows.len())));
        };
        match verdict_of(column(row, "retry_at")?, column(row, "missing")?, column(row, "now")?) {
            Verdict::Granted => return Ok(json!({ "granted": true, "permit": permit })),
            Verdict::Refused(refusal) => return Ok(refused(sizing::retry_at(refusal, *random))),
            // An operator's delete or truncate between the two: not looped on.
            Verdict::Missing if inserted => return Err(Refused::module_error("a limit's row was missing again after this module made it")),
            Verdict::Missing => {
                match db.query_typed(&insert, &insert_params).await {
                    Ok(_) => inserted = true,
                    Err(error) if lock_timed_out(&error) => return lock_refusal(db, *random).await,
                    Err(error) => return Err(Refused::of_driver(&error)),
                }
            }
        }
    }
}

/// ACQUIRE's arrays, one place per limit, as the trial's driver built them.
struct Sent<'a> {
    keys: Vec<&'a str>,
    buckets: Vec<Option<f64>>,
    rates: Vec<Option<f64>>,
    concurrents: Vec<Option<f64>>,
    pers: Vec<Option<f64>>,
}

impl<'a> Sent<'a> {
    fn of(request: &'a LimitRequest) -> Self {
        let mut sent = Sent { keys: Vec::new(), buckets: Vec::new(), rates: Vec::new(), concurrents: Vec::new(), pers: Vec::new() };
        for limit in &request.limits {
            let sized = limit.rate.as_ref().map(bucket_of);
            sent.keys.push(&limit.key);
            sent.buckets.push(sized.map(|sized| sized.bucket));
            sent.rates.push(sized.map(|sized| sized.rate_per_ms));
            sent.concurrents.push(limit.concurrent);
            sent.pers.push(limit.rate.map(|rate| rate.per_ms as f64));
        }
        sent
    }
}

/// A row held past the lock timeout: refused, to ask again once the timeout has passed, by the
/// database's clock. Never an error, since the host fails a call whose limiter errs.
async fn lock_refusal(db: &Client, random: f64) -> Result<Value, Refused> {
    let rows = query(db, CLOCK, &[]).await?;
    let row = rows.first().ok_or_else(|| Refused::module_error("the database gave no time"))?;
    let now: f64 = row.try_get(0).map_err(|_| Refused::module_error("the database gave no time"))?;
    Ok(refused(sizing::retry_at(Refusal { earliest: now + LOCK_TIMEOUT_MS, now }, random)))
}

/// The server gave up waiting for a row's lock (`lock_timeout`).
fn lock_timed_out(error: &tokio_postgres::Error) -> bool {
    error.code() == Some(&SqlState::LOCK_NOT_AVAILABLE)
}

pub async fn release(db: &Client, tables: &Tables, permit: &str) -> Result<(), Refused> {
    query(db, &tables.sql(RELEASE), &[(&permit, Type::TEXT)]).await.map(drop)
}

pub async fn throttle(db: &Client, tables: &Tables, key: &str, until: f64) -> Result<(), Refused> {
    query(db, &tables.sql(THROTTLE), &[(&key, Type::TEXT), (&until, Type::FLOAT8)]).await.map(drop)
}

async fn query(db: &Client, statement: &str, params: &[(&(dyn ToSql + Sync), Type)]) -> Result<Vec<Row>, Refused> {
    db.query_typed(statement, params).await.map_err(|e| Refused::of_driver(&e))
}

/// A column of an answer, by its name in the statement; the driver's own reason is not passed on.
fn column<'a, T: tokio_postgres::types::FromSql<'a>>(row: &'a Row, name: &str) -> Result<T, Refused> {
    row.try_get(name).map_err(|_| Refused::module_error(format!("the database's answer has no {name} this module reads")))
}

/// `body` between `begin` and `commit`, or `rollback` when it fails. It ends with the client
/// outside a transaction (a failed `commit` ends it too), or fails as `transport`, which lets the
/// client go (pool.rs): a client whose rollback failed may still be inside its transaction.
async fn transaction<T>(db: &Client, body: impl AsyncFnOnce(&Client) -> Result<T, Refused>) -> Result<T, Refused> {
    db.batch_execute(BEGIN).await.map_err(|e| Refused::of_driver(&e))?;
    match body(db).await {
        Ok(answer) => {
            db.batch_execute(COMMIT).await.map_err(|e| Refused::of_driver(&e))?;
            Ok(answer)
        }
        Err(refused) => match db.batch_execute("rollback").await {
            Ok(()) => Err(refused),
            Err(error) => Err(Refused { code: "transport", message: format!("{}; then the rollback failed: {}", refused.message, crate::described(&error)), retryable: true }),
        },
    }
}

fn refused(retry_at: f64) -> Value {
    json!({ "granted": false, "retryAt": iso_instant(retry_at.ceil()) })
}

/// A permit: 32 lower case hex characters, from the system's random source.
pub fn new_permit() -> Result<String, Refused> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| Refused::module_error(format!("no random bytes for a permit: {e}")))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// `limiter.acquire`'s params, as every limiter reads them (the contract's `limiterContractCases`,
/// with listen-fire's texts): `key` a text; `cost`, and each limit's `calls`, `perMs` and
/// `concurrent` when given, whole numbers from 1 within the safe integers, a null read as absent;
/// `calls` and `perMs` together; `burst` held to the contract (`sizing::burst_of`); no limit's key
/// named twice; and `holdMs` a whole number from 1.
pub fn acquire_request(params: &Value) -> Result<LimitRequest, Refused> {
    let wrong = |what: &str| Refused::bad_request(format!("limiter.acquire: {what}"));
    let text = |value: &Value, at: &str| value.as_str().map(str::to_string).ok_or_else(|| wrong(&format!("{at} is not a text")));
    let counted = |value: Option<&Value>, at: &str| match value {
        None | Some(Value::Null) => Ok(None),
        Some(value) => whole_number(value).filter(|n| *n >= 1.0).map(Some).ok_or_else(|| wrong(&format!("{at}: {WHOLE_NUMBER}"))),
    };
    let limits = params.get("limits").and_then(Value::as_array).ok_or_else(|| wrong("limits is not a list"))?;
    let cost = counted(params.get("cost"), "cost")?.ok_or_else(|| wrong(&format!("cost: {WHOLE_NUMBER}")))?;
    let mut read: Vec<sizing::Limit> = Vec::with_capacity(limits.len());
    for (i, limit) in limits.iter().enumerate() {
        let key = text(&limit["key"], &format!("limits[{i}].key"))?;
        if read.iter().any(|earlier| earlier.key == key) {
            return Err(wrong(&format!("limits[{i}].key: {} is named twice", Value::from(key))));
        }
        let calls = counted(limit.get("calls"), &format!("limits[{i}].calls"))?.map(|calls| calls as u64);
        let per_ms = counted(limit.get("perMs"), &format!("limits[{i}].perMs"))?.map(|per_ms| per_ms as u64);
        let concurrent = counted(limit.get("concurrent"), &format!("limits[{i}].concurrent"))?;
        if calls.is_some() != per_ms.is_some() {
            return Err(wrong(&format!("limits[{i}]: calls and perMs go together")));
        }
        let burst = sizing::burst_of(calls, limit.get("burst")).map_err(|m| wrong(&format!("limits[{i}].{m}")))?;
        let rate = calls.zip(per_ms).map(|(calls, per_ms)| sizing::Rate { calls, per_ms, burst });
        read.push(sizing::Limit { key, rate, concurrent });
    }
    let hold_ms = whole_number(&params["holdMs"]).filter(|n| *n >= 1.0).ok_or_else(|| wrong("holdMs is not a whole number from 1"))?;
    Ok(LimitRequest { key: text(&params["key"], "key")?, cost, limits: read, hold_ms })
}

/// listen-fire's and the engine's text for a number a limiter counts.
const WHOLE_NUMBER: &str = "expected a whole number from 1 to 9007199254740991";

/// A JSON number that is a whole number, as zod's `int()` reads one (so `2.0` is 2).
fn whole_number(value: &Value) -> Option<f64> {
    value.as_f64().filter(|n| n.is_finite() && n.fract() == 0.0 && n.abs() <= 9_007_199_254_740_991.0)
}

const MS_PER_DAY: i64 = 86_400_000;

/// `new Date(ms).toISOString()`.
pub fn iso_instant(ms: f64) -> String {
    let ms = ms as i64;
    let (days, of_day) = (ms.div_euclid(MS_PER_DAY), ms.rem_euclid(MS_PER_DAY));
    let (year, month, day) = civil_of_days(days);
    let year = if (0..=9999).contains(&year) { format!("{year:04}") } else { format!("{}{:06}", if year < 0 { '-' } else { '+' }, year.abs()) };
    let (hour, minute, second, milli) = (of_day / 3_600_000, of_day / 60_000 % 60, of_day / 1_000 % 60, of_day % 1_000);
    format!("{year}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{milli:03}Z")
}

/// The epoch milliseconds of an ISO 8601 instant, as `Date.parse` reads the forms
/// `Date.toISOString` writes: a date, or a date and time with `Z` or an offset.
pub fn instant_of(text: &str) -> Option<f64> {
    let digits = |part: &str, count: usize| (part.len() == count && part.bytes().all(|b| b.is_ascii_digit())).then(|| part.parse::<i64>().ok()).flatten();
    let (date, time) = match text.split_once('T') {
        Some((date, time)) => (date, Some(time)),
        None => (text, None),
    };
    let mut parts = date.split('-');
    let (year, month, day) = (digits(parts.next()?, 4)?, digits(parts.next()?, 2)?, digits(parts.next()?, 2)?);
    if parts.next().is_some() || !(1..=12).contains(&month) || day < 1 || day > days_in_month(year, month) {
        return None;
    }
    let days = days_of_civil(year, month, day);
    let Some(time) = time else { return Some((days * MS_PER_DAY) as f64) };
    // A date and time with no offset is local time to `Date.parse`; a module has no local time.
    let (clock, offset_minutes) = if let Some(clock) = time.strip_suffix('Z') {
        (clock, 0)
    } else {
        let at = time.rfind(['+', '-'])?;
        let (clock, offset) = time.split_at(at);
        let (hours, minutes) = offset[1..].split_once(':')?;
        let (hours, minutes) = (digits(hours, 2)?, digits(minutes, 2)?);
        if hours > 23 || minutes > 59 {
            return None;
        }
        let sign = if offset.starts_with('-') { -1 } else { 1 };
        (clock, sign * (hours * 60 + minutes))
    };
    let (clock, milli) = match clock.split_once('.') {
        Some((clock, fraction)) if (1..=9).contains(&fraction.len()) && fraction.bytes().all(|b| b.is_ascii_digit()) => {
            (clock, format!("{fraction:0<3}")[..3].parse::<i64>().ok()?)
        }
        Some(_) => return None,
        None => (clock, 0),
    };
    let mut fields = clock.split(':');
    let (hour, minute) = (digits(fields.next()?, 2)?, digits(fields.next()?, 2)?);
    let second = match fields.next() {
        Some(second) => digits(second, 2)?,
        None => 0,
    };
    if fields.next().is_some() || minute > 59 || second > 59 || hour > 24 || (hour == 24 && (minute, second, milli) != (0, 0, 0)) {
        return None;
    }
    let ms = days * MS_PER_DAY + ((hour * 60 + minute - offset_minutes) * 60 + second) * 1_000 + milli;
    Some(ms as f64)
}

fn is_leap(year: i64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        2 if is_leap(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Days since 1970-01-01 of a date in the proleptic Gregorian calendar (Howard Hinnant's
/// `days_from_civil`).
fn days_of_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let day_of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The date `days` after 1970-01-01 (`civil_from_days`).
fn civil_of_days(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days - era * 146_097;
    let year_of_era = (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 { shifted_month + 3 } else { shifted_month - 9 };
    (year_of_era + era * 400 + i64::from(month <= 2), month, day)
}

#[cfg(test)]
mod tests;
