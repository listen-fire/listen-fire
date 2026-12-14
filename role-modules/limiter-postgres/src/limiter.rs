//! The limiter kept in Postgres, so every host sharing the database shares one count. Every
//! statement, the schema, the advisory lock's key and the meaning of a permit are those of the
//! Node limiter (`modules/postgres-limiter/limiter.ts` and `schema.ts`), so a fleet running both
//! during an upgrade shares one count. Each acquire is one transaction that locks the rows of the
//! buckets it names (in a fixed order, so two acquires cannot deadlock), reads the database's own
//! clock, decides (windowing.rs) and writes the result before any other acquire on those buckets
//! can read.
//!
//! Every parameter is sent with the type it is declared with here. The Node limiter sent its
//! values untyped and the server inferred these same types; declaring them pins what this driver
//! encodes, and the statement's text is unchanged.

use std::collections::{BTreeSet, HashMap};

use serde_json::{Value, json};
use tokio_postgres::Client;
use tokio_postgres::types::{ToSql, Type};

use crate::Refused;
use crate::settings::schema_identifier;
use crate::windowing::{Decision, Deciding, HeldState, Limit, LimitRequest, WindowCall, decide};

/// Epoch milliseconds by the database's clock: every host shares one time, so a host with a
/// drifting clock cannot hold or free capacity early.
const NOW_MS: &str = "(extract(epoch from clock_timestamp()) * 1000)::float8";

/// The tables of one schema.
pub struct Tables {
    /// The schema's name, as the advisory lock's key names it.
    schema: String,
    /// The schema's name quoted for SQL.
    s: String,
}

impl Tables {
    pub fn of(schema: &str) -> Result<Self, Refused> {
        Ok(Tables { schema: schema.to_string(), s: schema_identifier(schema)? })
    }

    /// `schemaStatements` in `schema.ts`. Every statement here can run again, and from many hosts
    /// at once.
    pub fn schema_statements(&self) -> Vec<String> {
        let s = &self.s;
        vec![
            format!("create schema if not exists {s}"),
            format!("create table if not exists {s}.buckets (key text primary key)"),
            format!("alter table {s}.buckets drop column if exists tokens, drop column if exists filled_at"),
            format!("create table if not exists {s}.calls (bucket text not null, at double precision not null, cost double precision not null)"),
            format!("create index if not exists calls_bucket_at on {s}.calls (bucket, at)"),
            format!("create table if not exists {s}.permits (permit text not null, bucket text not null, lapses_at double precision not null, primary key (permit, bucket))"),
            format!("create index if not exists permits_bucket_lapses on {s}.permits (bucket, lapses_at)"),
            format!("create table if not exists {s}.throttles (key text primary key, until_at double precision not null)"),
        ]
    }

    /// The advisory lock every setup of this schema takes, whichever limiter (this module or the
    /// Node one) sets it up.
    fn setup_lock_key(&self) -> String {
        format!("lf-postgres-limiter:{}", self.schema)
    }
}

/// Create the tables if they are not there; many hosts, and two calls of one instance, may do
/// this at once: the advisory lock makes them take turns.
pub async fn setup(db: &Client, tables: &Tables) -> Result<(), Refused> {
    transaction(db, async |db| {
        query(db, "select pg_advisory_xact_lock(hashtext($1))", &[(&tables.setup_lock_key(), Type::TEXT)]).await?;
        for statement in tables.schema_statements() {
            db.batch_execute(&statement).await.map_err(|e| Refused::of_driver(&e))?;
        }
        Ok(())
    })
    .await
}

pub async fn acquire(db: &Client, tables: &Tables, request: &LimitRequest) -> Result<Value, Refused> {
    let s = &tables.s;
    transaction(db, async |db| {
        // One row per distinct bucket, locked in key order; the upsert both creates a missing
        // bucket and takes the lock, so no read-then-write gap.
        for key in in_lock_order(request.limits.iter().map(|limit| limit.key.as_str())) {
            query(db, &format!("insert into {s}.buckets (key) values ($1) on conflict (key) do update set key = excluded.key"), &[(&key, Type::TEXT)]).await?;
        }

        // After the locks: waiting for them must not age the instant decided on.
        let now = now(db).await?;
        let throttle = query(db, &format!("select until_at from {s}.throttles where key = $1"), &[(&request.key, Type::TEXT)]).await?;
        if let Some(row) = throttle.first() {
            let until: f64 = row.try_get("until_at").map_err(|e| Refused::of_driver(&e))?;
            if until > now {
                return Ok(refused(until));
            }
            query(db, &format!("delete from {s}.throttles where key = $1 and until_at <= $2"), &[(&request.key, Type::TEXT), (&now, Type::FLOAT8)]).await?;
        }

        let concurrent: Vec<&str> = request.limits.iter().filter(|limit| limit.concurrent.is_some()).map(|limit| limit.key.as_str()).collect();
        let mut held = HashMap::new();
        if !concurrent.is_empty() {
            query(db, &format!("delete from {s}.permits where bucket = any($1::text[]) and lapses_at <= $2"), &[(&concurrent, Type::TEXT_ARRAY), (&now, Type::FLOAT8)]).await?;
            let counts = query(
                db,
                &format!("select bucket, count(*) as count, min(lapses_at) as soonest from {s}.permits where bucket = any($1::text[]) group by bucket"),
                &[(&concurrent, Type::TEXT_ARRAY)],
            )
            .await?;
            for row in counts {
                let bucket: String = row.try_get("bucket").map_err(|e| Refused::of_driver(&e))?;
                let count: i64 = row.try_get("count").map_err(|e| Refused::of_driver(&e))?;
                let soonest: f64 = row.try_get("soonest").map_err(|e| Refused::of_driver(&e))?;
                held.insert(bucket, HeldState { count: count as f64, soonest_lapse: soonest });
            }
        }

        let windows = windows(db, tables, request, now).await?;
        let (counted, holds) = match decide(Deciding { request, windows: &windows, held: &held, now }) {
            Decision::Refused { retry_at } => return Ok(refused(retry_at)),
            Decision::Granted { counted, holds } => (counted, holds),
        };

        if !counted.is_empty() {
            let buckets: Vec<&str> = counted.iter().map(|counted| counted.bucket.as_str()).collect();
            let ats: Vec<f64> = counted.iter().map(|counted| counted.call.at).collect();
            let costs: Vec<f64> = counted.iter().map(|counted| counted.call.cost).collect();
            query(
                db,
                &format!("insert into {s}.calls (bucket, at, cost) select * from unnest($1::text[], $2::float8[], $3::float8[])"),
                &[(&buckets, Type::TEXT_ARRAY), (&ats, Type::FLOAT8_ARRAY), (&costs, Type::FLOAT8_ARRAY)],
            )
            .await?;
        }
        let permit = new_permit()?;
        if !holds.is_empty() {
            let distinct: Vec<&str> = holds.iter().map(String::as_str).collect::<BTreeSet<_>>().into_iter().collect();
            let lapses_at = now + request.hold_ms;
            query(
                db,
                &format!("insert into {s}.permits (permit, bucket, lapses_at) select $1, bucket, $3 from unnest($2::text[]) as bucket"),
                &[(&permit, Type::TEXT), (&distinct, Type::TEXT_ARRAY), (&lapses_at, Type::FLOAT8)],
            )
            .await?;
        }
        Ok(json!({ "granted": true, "permit": permit }))
    })
    .await
}

pub async fn release(db: &Client, tables: &Tables, permit: &str) -> Result<(), Refused> {
    query(db, &format!("delete from {}.permits where permit = $1", tables.s), &[(&permit, Type::TEXT)]).await.map(drop)
}

pub async fn throttle(db: &Client, tables: &Tables, key: &str, until: f64) -> Result<(), Refused> {
    let s = &tables.s;
    // The later of two throttles stands; lapsed ones of other keys are swept here.
    transaction(db, async |db| {
        query(
            db,
            &format!(
                "insert into {s}.throttles (key, until_at) values ($1, $2)
         on conflict (key) do update set until_at = greatest({s}.throttles.until_at, excluded.until_at)"
            ),
            &[(&key, Type::TEXT), (&until, Type::FLOAT8)],
        )
        .await?;
        query(db, &format!("delete from {s}.throttles where until_at <= {NOW_MS}"), &[]).await?;
        Ok(())
    })
    .await
}

/// The calls in each rate limit's window at `now`, oldest first; the calls that have left those
/// windows are deleted.
async fn windows(db: &Client, tables: &Tables, request: &LimitRequest, now: f64) -> Result<HashMap<String, Vec<WindowCall>>, Refused> {
    let s = &tables.s;
    let mut windows: HashMap<String, Vec<WindowCall>> = HashMap::new();
    let rated: Vec<(&str, f64)> = request.limits.iter().filter_map(|limit| limit.rate().map(|(_, per_ms)| (limit.key.as_str(), now - per_ms))).collect();
    if rated.is_empty() {
        return Ok(windows);
    }
    let keys: Vec<&str> = rated.iter().map(|(key, _)| *key).collect();
    let sinces: Vec<f64> = rated.iter().map(|(_, since)| *since).collect();
    query(
        db,
        &format!("delete from {s}.calls c using unnest($1::text[], $2::float8[]) as w(bucket, since) where c.bucket = w.bucket and c.at <= w.since"),
        &[(&keys, Type::TEXT_ARRAY), (&sinces, Type::FLOAT8_ARRAY)],
    )
    .await?;
    let rows = query(db, &format!("select bucket, at, cost from {s}.calls where bucket = any($1::text[]) order by bucket, at"), &[(&keys, Type::TEXT_ARRAY)]).await?;
    for row in rows {
        let bucket: String = row.try_get("bucket").map_err(|e| Refused::of_driver(&e))?;
        let at: f64 = row.try_get("at").map_err(|e| Refused::of_driver(&e))?;
        let cost: f64 = row.try_get("cost").map_err(|e| Refused::of_driver(&e))?;
        windows.entry(bucket).or_default().push(WindowCall { at, cost });
    }
    Ok(windows)
}

/// Each distinct key once, in the order every acquire locks its buckets: the Node limiter's
/// `.sort()`, which compares UTF-16 code units. Two limiters sharing a database that ordered keys
/// differently could each hold one bucket and wait for the other's.
pub fn in_lock_order<'a>(keys: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
    let mut keys: Vec<&str> = keys.collect();
    keys.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    keys.dedup();
    keys
}

async fn now(db: &Client) -> Result<f64, Refused> {
    let rows = query(db, &format!("select {NOW_MS} as now"), &[]).await?;
    let row = rows.first().ok_or_else(|| Refused::module_error("the database gave no time"))?;
    row.try_get("now").map_err(|e| Refused::of_driver(&e))
}

async fn query(db: &Client, statement: &str, params: &[(&(dyn ToSql + Sync), Type)]) -> Result<Vec<tokio_postgres::Row>, Refused> {
    db.query_typed(statement, params).await.map_err(|e| Refused::of_driver(&e))
}

/// `body` between `begin` and `commit`, or `rollback` when it fails. It ends with the client
/// outside a transaction (a failed `commit` ends it too), or fails as `transport`, which lets the
/// client go (pool.rs): a client whose rollback failed may still be inside its transaction.
async fn transaction<T>(db: &Client, body: impl AsyncFnOnce(&Client) -> Result<T, Refused>) -> Result<T, Refused> {
    db.batch_execute("begin").await.map_err(|e| Refused::of_driver(&e))?;
    match body(db).await {
        Ok(answer) => {
            db.batch_execute("commit").await.map_err(|e| Refused::of_driver(&e))?;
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

/// `limiter.acquire`'s params, held to the Node limiter's schema: `key` a text, `cost` a whole
/// number from 0, each limit's `calls`, `perMs` and `concurrent` whole numbers from 1 when given,
/// and `holdMs` a whole number from 1.
pub fn acquire_request(params: &Value) -> Result<LimitRequest, Refused> {
    let wrong = |what: &str| Refused::bad_request(format!("limiter.acquire: {what}"));
    let text = |value: &Value, at: &str| value.as_str().map(str::to_string).ok_or_else(|| wrong(&format!("{at} is not a text")));
    let whole = |value: &Value, at: &str, from: f64| whole_number(value).filter(|n| *n >= from).ok_or_else(|| wrong(&format!("{at} is not a whole number from {from}")));
    let optional = |value: Option<&Value>, at: &str| value.map(|value| whole(value, at, 1.0)).transpose();
    let limits = params.get("limits").and_then(Value::as_array).ok_or_else(|| wrong("limits is not a list"))?;
    let limits = limits
        .iter()
        .enumerate()
        .map(|(i, limit)| {
            Ok(Limit {
                key: text(&limit["key"], &format!("limits[{i}].key"))?,
                calls: optional(limit.get("calls"), &format!("limits[{i}].calls"))?,
                per_ms: optional(limit.get("perMs"), &format!("limits[{i}].perMs"))?,
                concurrent: optional(limit.get("concurrent"), &format!("limits[{i}].concurrent"))?,
            })
        })
        .collect::<Result<Vec<_>, Refused>>()?;
    Ok(LimitRequest {
        key: text(&params["key"], "key")?,
        cost: whole(&params["cost"], "cost", 0.0)?,
        limits,
        hold_ms: whole(&params["holdMs"], "holdMs", 1.0)?,
    })
}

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
mod tests {
    use super::*;

    fn acquire_of(params: Value) -> Result<LimitRequest, Refused> {
        acquire_request(&params)
    }

    #[test]
    fn the_tables_are_the_node_limiters_word_for_word() {
        let tables = Tables::of("lf_postgres_limiter").unwrap();
        assert_eq!(
            tables.schema_statements(),
            [
                r#"create schema if not exists "lf_postgres_limiter""#,
                r#"create table if not exists "lf_postgres_limiter".buckets (key text primary key)"#,
                r#"alter table "lf_postgres_limiter".buckets drop column if exists tokens, drop column if exists filled_at"#,
                r#"create table if not exists "lf_postgres_limiter".calls (bucket text not null, at double precision not null, cost double precision not null)"#,
                r#"create index if not exists calls_bucket_at on "lf_postgres_limiter".calls (bucket, at)"#,
                r#"create table if not exists "lf_postgres_limiter".permits (permit text not null, bucket text not null, lapses_at double precision not null, primary key (permit, bucket))"#,
                r#"create index if not exists permits_bucket_lapses on "lf_postgres_limiter".permits (bucket, lapses_at)"#,
                r#"create table if not exists "lf_postgres_limiter".throttles (key text primary key, until_at double precision not null)"#,
            ]
        );
        assert_eq!(tables.setup_lock_key(), "lf-postgres-limiter:lf_postgres_limiter");
    }

    #[test]
    fn buckets_are_locked_in_the_node_limiters_order_utf16_code_units_not_bytes() {
        // U+1F600 is written in UTF-16 as D83D DE00, U+FF61 as FF61: the Node limiter's sort puts
        // the first first. Their UTF-8 bytes (F0 9F 98 80, EF BD A1) order them the other way.
        assert_eq!(in_lock_order(["\u{FF61}", "\u{1F600}", "\u{FF61}"].into_iter()), ["\u{1F600}", "\u{FF61}"]);
        assert_eq!(in_lock_order(["b", "a", "b"].into_iter()), ["a", "b"]);
    }

    #[test]
    fn a_permit_is_32_lower_case_hex_characters_and_two_differ() {
        let (one, two) = (new_permit().unwrap(), new_permit().unwrap());
        for permit in [&one, &two] {
            assert_eq!(permit.len(), 32, "{permit}");
            assert!(permit.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')), "{permit}");
        }
        assert_ne!(one, two);
    }

    #[test]
    fn an_instant_is_written_as_to_iso_string_writes_it() {
        assert_eq!(iso_instant(0.0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso_instant(951_782_400_000.0), "2000-02-29T00:00:00.000Z");
        assert_eq!(iso_instant(1_893_456_000_001.0), "2030-01-01T00:00:00.001Z");
        assert_eq!(iso_instant(4_102_444_799_999.0), "2099-12-31T23:59:59.999Z");
        assert_eq!(refused(1_000_000.2)["retryAt"], "1970-01-01T00:16:40.001Z", "a refusal's instant is rounded up, as Math.ceil");
        assert_eq!(refused(1_000_000.2)["granted"], false);
    }

    #[test]
    fn an_instant_is_read_as_date_parse_reads_what_to_iso_string_writes() {
        assert_eq!(instant_of("2030-01-01T00:00:00.000Z"), Some(1_893_456_000_000.0));
        assert_eq!(instant_of("2030-01-01T00:00:00.001Z"), Some(1_893_456_000_001.0));
        assert_eq!(instant_of("2030-01-01T00:00:00Z"), Some(1_893_456_000_000.0));
        assert_eq!(instant_of("2030-01-01T01:00:00+01:00"), Some(1_893_456_000_000.0));
        assert_eq!(instant_of("2029-12-31T23:00:00.000-01:00"), Some(1_893_456_000_000.0));
        assert_eq!(instant_of("2030-01-01"), Some(1_893_456_000_000.0));
        assert_eq!(instant_of("2000-02-29T12:30:15.5Z"), Some(951_827_415_500.0));
        for not in ["next tuesday", "2030-01-01T00:00:00", "2030-13-01T00:00:00Z", "2030-02-30T00:00:00Z", "", "2030-01-01T24:01:00Z"] {
            assert_eq!(instant_of(not), None, "{not}");
        }
    }

    #[test]
    fn an_acquire_is_read_as_the_node_limiters_schema_reads_it() {
        let request = acquire_of(json!({ "key": "k", "cost": 2, "limits": [{ "key": "r", "calls": 4, "perMs": 1000 }, { "key": "c", "concurrent": 1 }], "holdMs": 60000 })).unwrap();
        assert_eq!(
            request,
            LimitRequest {
                key: "k".into(),
                cost: 2.0,
                limits: vec![
                    Limit { key: "r".into(), calls: Some(4.0), per_ms: Some(1000.0), concurrent: None },
                    Limit { key: "c".into(), calls: None, per_ms: None, concurrent: Some(1.0) },
                ],
                hold_ms: 60_000.0,
            }
        );
        assert_eq!(acquire_of(json!({ "key": "k", "cost": 0, "limits": [], "holdMs": 1 })).map(|r| r.cost), Ok(0.0));
        for wrong in [
            json!({ "key": "k", "cost": -1, "limits": [], "holdMs": 1 }),
            json!({ "key": "k", "cost": 1.5, "limits": [], "holdMs": 1 }),
            json!({ "key": 3, "cost": 1, "limits": [], "holdMs": 1 }),
            json!({ "key": "k", "cost": 1, "limits": [{ "key": "r", "calls": 0 }], "holdMs": 1 }),
            json!({ "key": "k", "cost": 1, "limits": [{ "key": "r", "concurrent": 1.5 }], "holdMs": 1 }),
            json!({ "key": "k", "cost": 1, "limits": [{ "calls": 1 }], "holdMs": 1 }),
            json!({ "key": "k", "cost": 1, "limits": {}, "holdMs": 1 }),
            json!({ "key": "k", "cost": 1, "limits": [] }),
            json!({ "key": "k", "cost": 1, "limits": [], "holdMs": 0 }),
        ] {
            let refused = acquire_of(wrong.clone()).unwrap_err();
            assert_eq!(refused.code, "bad_request", "{wrong}");
        }
        assert_eq!(
            acquire_of(json!({ "key": "k", "cost": 1, "limits": [{ "key": "r", "calls": 0 }], "holdMs": 1 })).unwrap_err().message,
            "limiter.acquire: limits[0].calls is not a whole number from 1"
        );
    }

    /// A client connected to a server played over a pipe: it answers `begin` and fails `rollback`.
    #[test]
    fn a_rollback_that_fails_makes_the_call_fail_as_transport_which_lets_the_client_go() {
        use crate::tests::played::Server;
        use futures::future::{Either, join, select};

        let config: tokio_postgres::Config = "postgres://alice@db.example.com/x?sslmode=disable".parse().unwrap();
        let (client_end, server_end) = tokio::io::duplex(4096);
        let mut server = Server(server_end);
        futures::executor::block_on(async {
            let handshake = async {
                server.startup().await;
                server.send(b'R', &0i32.to_be_bytes()).await;
                server.send(b'Z', b"I").await;
            };
            let (connected, ()) = join(config.connect_raw(client_end, tokio_postgres::NoTls), handshake).await;
            let (client, connection) = connected.unwrap();
            let played = async {
                // begin
                assert_eq!(server.message().await, b"begin\0");
                server.send(b'C', b"BEGIN\0").await;
                server.send(b'Z', b"T").await;
                // rollback: refused by the server
                assert_eq!(server.message().await, b"rollback\0");
                server.send(b'E', b"SERROR\0C40001\0Mzq9x7wvk\0\0").await;
                server.send(b'Z', b"T").await;
            };
            let call = transaction(&client, async |_| Err::<(), _>(Refused::module_error("the body failed")));
            let done = join(call, played);
            let (answer, ()) = match select(std::pin::pin!(done), std::pin::pin!(connection)).await {
                Either::Left((done, _)) => done,
                Either::Right(..) => panic!("the connection ended before the call did"),
            };
            let refused = answer.unwrap_err();
            assert_eq!(refused.code, "transport");
            assert!(refused.lost_connection(), "the pool lets a client whose rollback failed go");
            assert!(refused.message.starts_with("the body failed; then the rollback failed"), "{refused:?}");
            assert_eq!(crate::a_run_of_three(&refused.message, "zq9x7wvk"), None, "{refused:?}");
        });
    }
}
