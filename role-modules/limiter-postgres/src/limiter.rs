//! The limiter kept in Postgres, so every host sharing the database shares one count. Each limit
//! is one row of `{schema}.limits`: its token bucket (tokens, and the instant they were reckoned
//! at, by the database's own clock), the bucket and rate it was last sent, and its live permits.
//! `{schema}.throttles` holds each throttled key's instant.
//!
//! Acquire, release and throttle run outside any transaction, so no row lock they take outlives
//! its statement: acquire locks the rows it names in one order, decides and writes in that
//! statement (and, when a row is missing, inserts it and asks again; after a lock timeout it reads
//! the clock). Setup's DDL runs under the advisory lock `lf-postgres-limiter:{schema}` in one
//! statement, so the server holds the lock for its own work alone: a worker stopped part way holds
//! nothing (LIMITER-ATTACK.md finding 4). The statements are the ones a trial ran against
//! Postgres 16, with the cap on a bucket after a vendor's hold added since (sql/; the tests below
//! pin each text here to its file). `{s}` in a text is the quoted schema, `{name}` the bare one,
//! which the schema setting's rule (settings::schema_identifier) keeps to letters, digits and `_`.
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

// Setup. The check, outside any transaction: each of the two tables the schema holds, with its
// columns from the catalog. Then, only when one is missing, one statement under the advisory lock
// the Node limiter took too, and the check again. $1 is the bare schema.
const TABLES: &str = "select c.relname::text as name, c.relkind = 'r' as is_table,
  string_agg(a.attname || ' ' || format_type(a.atttypid, a.atttypmod), ', ' order by a.attnum) as columns
from pg_class c join pg_namespace n on n.oid = c.relnamespace
  left join pg_attribute a on a.attrelid = c.oid and a.attnum > 0 and not a.attisdropped
where n.nspname = $1 and c.relname in ('limits', 'throttles')
group by c.relname, c.relkind";
// The check under the lock reads the catalog tables, as `to_regclass` and `if not exists` can
// answer from this session's cache.
const SET_UP: &str = "do $setup$
begin
  perform set_config('lock_timeout', '9s', true);
  perform pg_advisory_xact_lock(hashtext('lf-postgres-limiter:{name}'));
  if (select count(*) from pg_class c join pg_namespace n on n.oid = c.relnamespace
      where n.nspname = '{name}' and c.relname in ('limits', 'throttles') and c.relkind = 'r') < 2 then
    create schema if not exists {s};
    create table if not exists {s}.limits (key text primary key, tokens float8 not null, at float8 not null,
      bucket float8, bucket_seen float8, rate float8, rate_seen float8, held jsonb not null default '{}');
    create table if not exists {s}.throttles (key text primary key, until_at double precision not null);
  end if;
end
$setup$";
/// How long setup waits for another worker's setup of the schema: the `9s` in SET_UP, under the
/// 10 s statement limit, so that a wait that runs out is told apart from a statement that did.
const SETUP_WAIT: &str = "9 s";
/// Each table's columns as TABLES reads them, from SET_UP's `create table`.
const LIMITS_COLUMNS: &str = "key text, tokens double precision, at double precision, bucket double precision, bucket_seen double precision, rate double precision, rate_seen double precision, held jsonb";
const THROTTLES_COLUMNS: &str = "key text, until_at double precision";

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
         least(r.bucket, l.tokens + r.rate * greatest(0, c.t - l.at),
               case when th.until_at <= c.t then 1 + r.rate * (c.t - th.until_at) end) as tokens,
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
  -- After the key's hold has ended, a bucket holds at most one token and the refill since the hold's end.
  cross join lateral (select (select until_at from throttle) as until_at) th),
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

// Release and throttle wait for a row another session holds as long as the statement may run
// (`statement_timeout`, 10 s), not acquire's 500 ms: each is rare beside acquire, and losing one
// costs more than waiting (a lost throttle lets the fleet go on calling a vendor that said slow
// down; a lost release holds a place until its `holdMs` lapses; LIMITER-ATTACK.md finding 10).
// `set_config(…, true)` sets it for the statement's own transaction alone, before the statement
// locks a row, so the session keeps acquire's 500 ms.

/// $1 the permit.
const RELEASE: &str = r#"with wait as (select set_config('lock_timeout', '0', true)),
mine as (select key from {s}.limits l, wait where held ? $1 order by key collate "C" for update of l)
update {s}.limits l set held = l.held - $1 from mine where l.key = mine.key"#;

/// $1 the key, $2 how long in ms, added to the database's clock here: the host's clock is not
/// this one (LIMITER-ATTACK.md finding 2). A throttle row lives as long as the schema: acquire
/// counts a missing one as missing, so that a throttle written while it waited is seen.
const THROTTLE: &str = "insert into {s}.throttles (key, until_at)
select $1, (extract(epoch from clock_timestamp()) * 1000)::float8 + $2 from (select set_config('lock_timeout', '0', true)) wait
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
        text.replace("{s}", &self.s).replace("{name}", &self.schema)
    }
}

/// The two settings every new connection runs before its first call: a statement ends at 10 s,
/// before the host's 30 s limit on a call; a wait for a row ends at 500 ms, so one held row
/// costs a refusal rather than holding up every call after it.
pub async fn session_settings(db: &Client) -> Result<(), Refused> {
    for setting in [SET_STATEMENT_TIMEOUT, SET_LOCK_TIMEOUT] {
        db.batch_execute(setting).await.map_err(|e| Refused::of_driver(&e))?;
    }
    Ok(())
}

/// Creates the tables if they are not there. Many hosts may do this at once: the advisory lock
/// makes them take turns. A table of either name that is not this module's is refused, before
/// any DDL and after it, rather than answered as set up and failing every call
/// (LIMITER-ATTACK.md finding 9). Never an `alter table`, and nothing of the Node limiter's tables.
pub async fn setup(db: &Client, tables: &Tables) -> Result<(), Refused> {
    if both_ours(db, tables).await? {
        return Ok(());
    }
    db.batch_execute(&tables.sql(SET_UP)).await.map_err(|error| setup_refused(&error))?;
    if both_ours(db, tables).await? {
        return Ok(());
    }
    Err(Refused::module_error("setting the schema up: its tables limits and throttles are not both there after this module created them"))
}

/// Whether the schema holds both tables. A table of either name that is not this module's (a
/// view, or other columns) is refused by its name: the schema setting names the schema, so the
/// text says which setting to change.
async fn both_ours(db: &Client, tables: &Tables) -> Result<bool, Refused> {
    let rows = query(db, TABLES, &[(&tables.schema, Type::TEXT)]).await?;
    for row in &rows {
        let name: String = column(row, "name")?;
        let ours = match name.as_str() {
            "limits" => LIMITS_COLUMNS,
            "throttles" => THROTTLES_COLUMNS,
            _ => return Err(Refused::module_error("the database answered setup's check with a table it did not ask for")),
        };
        let is_table: bool = column(row, "is_table")?;
        let columns: Option<String> = column(row, "columns")?;
        if !is_table || columns.as_deref() != Some(ours) {
            return Err(Refused::bad_settings(format!(
                "the schema's {name} is not this module's table: name another schema in the schema setting, or drop that {name} (this module's has the columns {ours})"
            )));
        }
    }
    Ok(rows.len() == 2)
}

/// Setup's statement refused. A wait for another worker's setup that ran out says so.
fn setup_refused(error: &tokio_postgres::Error) -> Refused {
    if lock_timed_out(error) {
        return Refused::module_error(format!("setting the schema up: another worker was setting it up, and held it past this module's {SETUP_WAIT} wait for it (SQLSTATE 55P03)"));
    }
    let refused = Refused::of_driver(error);
    Refused { message: format!("setting the schema up: {}", refused.message), ..refused }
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
            Verdict::Refused(refusal) => return Ok(refused(sizing::retry_at(refusal, *random), refusal.now)),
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
    Ok(refused(sizing::retry_at(Refusal { earliest: now + LOCK_TIMEOUT_MS, now }, random), now))
}

/// The server gave up waiting for a row's lock (`lock_timeout`).
fn lock_timed_out(error: &tokio_postgres::Error) -> bool {
    error.code() == Some(&SqlState::LOCK_NOT_AVAILABLE)
}

pub async fn release(db: &Client, tables: &Tables, permit: &str) -> Result<(), Refused> {
    query(db, &tables.sql(RELEASE), &[(&permit, Type::TEXT)]).await.map(drop)
}

pub async fn throttle(db: &Client, tables: &Tables, key: &str, for_ms: f64) -> Result<(), Refused> {
    query(db, &tables.sql(THROTTLE), &[(&key, Type::TEXT), (&for_ms, Type::FLOAT8)]).await.map(drop)
}

async fn query(db: &Client, statement: &str, params: &[(&(dyn ToSql + Sync), Type)]) -> Result<Vec<Row>, Refused> {
    db.query_typed(statement, params).await.map_err(|e| Refused::of_driver(&e))
}

/// A column of an answer, by its name in the statement; the driver's own reason is not passed on.
fn column<'a, T: tokio_postgres::types::FromSql<'a>>(row: &'a Row, name: &str) -> Result<T, Refused> {
    row.try_get(name).map_err(|_| Refused::module_error(format!("the database's answer has no {name} this module reads")))
}

/// A refusal as the wire says it: how long from `now`, the clock that decided, until `retry_at`,
/// rounded up so it is never early. The host turns it into an instant by its own clock.
fn refused(retry_at: f64, now: f64) -> Value {
    json!({ "granted": false, "retryAfterMs": (retry_at - now).ceil().max(0.0) as u64 })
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
    let text = |value: &Value, at: &str| value.as_str().map(str::to_string).ok_or_else(|| wrong(&format!("{at}: expected a string")));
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
    let hold_ms = whole_number(&params["holdMs"]).filter(|n| *n >= 1.0).ok_or_else(|| wrong(&format!("holdMs: {WHOLE_NUMBER}")))?;
    Ok(LimitRequest { key: text(&params["key"], "key")?, cost, limits: read, hold_ms })
}

/// `limiter.throttle`'s params: `key` a text, and `forMs`, how long the hold lasts, a whole number
/// from 1. A throttle without `forMs` is the wire of before 0.18.0, never read as a hold of none.
pub fn throttle_request(params: &Value) -> Result<(String, f64), Refused> {
    let wrong = |what: String| Refused::bad_request(format!("limiter.throttle: {what}"));
    let key = params.get("key").and_then(Value::as_str).ok_or_else(|| wrong("key: expected a string".into()))?;
    let hold = params.get("forMs").ok_or_else(|| wrong("forMs: missing: the host speaks the limiter slot's wire of before 0.18.0 (until, an instant) and must be upgraded to 0.18.0".into()))?;
    let for_ms = whole_number(hold).filter(|n| *n >= 1.0).ok_or_else(|| wrong(format!("forMs: {WHOLE_NUMBER}, got {hold}")))?;
    Ok((key.to_string(), for_ms))
}

/// listen-fire's and the engine's text for a number a limiter counts.
const WHOLE_NUMBER: &str = "expected a whole number from 1 to 9007199254740991";

/// A JSON number that is a whole number, as zod's `int()` reads one (so `2.0` is 2).
fn whole_number(value: &Value) -> Option<f64> {
    value.as_f64().filter(|n| n.is_finite() && n.fract() == 0.0 && n.abs() <= 9_007_199_254_740_991.0)
}

#[cfg(test)]
mod tests;
