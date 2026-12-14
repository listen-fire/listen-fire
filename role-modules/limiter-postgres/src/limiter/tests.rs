use std::pin::pin;

use futures::future::{Either, join, select};
use tokio::io::AsyncReadExt;

use super::*;
use crate::sizing::{Limit, Rate};
use crate::tests::played::Server;

fn acquire_of(params: Value) -> Result<LimitRequest, Refused> {
    acquire_request(&params)
}

fn tables() -> Tables {
    Tables::of("lf_postgres_limiter").unwrap()
}

// ── the statements, pinned to the trial's files ─────────────────────────────

/// A file's text without its last line break.
fn file(text: &str) -> &str {
    text.strip_suffix('\n').unwrap()
}

/// setup.sql's statements in its order, its comments taken out, the lock timeout put in.
fn setup_file_statements() -> Vec<String> {
    let text = include_str!("../../sql/setup.sql").replace("{lock_timeout}", "500ms");
    let lines: Vec<&str> = text.lines().map(|line| line.split_once("--").map_or(line, |(code, _)| code).trim_end()).filter(|line| !line.is_empty()).collect();
    lines.join("\n").split(';').map(str::trim).filter(|statement| !statement.is_empty()).map(str::to_string).collect()
}

const SETUP_IN_ORDER: [&str; 11] =
    [SET_STATEMENT_TIMEOUT, SET_LOCK_TIMEOUT, READY, BEGIN, SETUP_LOCK_TIMEOUT, SETUP_LOCK, READY_UNDER_LOCK, CREATE_SCHEMA, CREATE_LIMITS, CREATE_THROTTLES, COMMIT];

#[test]
fn acquire_is_the_trials_acquire_sql_word_for_word() {
    assert_eq!(ACQUIRE, file(include_str!("../../sql/acquire.sql")));
}

#[test]
fn the_insert_is_the_trials_acquire_insert_sql_word_for_word() {
    assert_eq!(INSERT, file(include_str!("../../sql/acquire-insert.sql")));
}

#[test]
fn release_is_the_trials_release_sql_word_for_word() {
    assert_eq!(RELEASE, file(include_str!("../../sql/release.sql")));
}

#[test]
fn throttle_is_the_trials_throttle_sql_word_for_word() {
    assert_eq!(THROTTLE, file(include_str!("../../sql/throttle.sql")));
}

#[test]
fn setup_and_the_connection_settings_are_the_trials_setup_sql_statement_for_statement() {
    assert_eq!(SETUP_IN_ORDER.map(str::to_string).to_vec(), setup_file_statements());
    assert_eq!(SET_LOCK_TIMEOUT, format!("set lock_timeout = '{LOCK_TIMEOUT_MS}ms'"), "the refusal after a lock timeout waits what the setting says");
}

#[test]
fn the_clock_read_after_a_lock_timeout_is_the_clock_the_statements_read() {
    let clock = CLOCK.strip_prefix("select ").unwrap();
    assert!(ACQUIRE.contains(clock) && INSERT.contains(clock));
}

#[test]
fn no_statement_touches_the_node_limiters_tables_or_alters_or_drops_a_table() {
    for statement in SETUP_IN_ORDER.into_iter().chain([ACQUIRE, INSERT, RELEASE, THROTTLE, CLOCK]) {
        for word in ["buckets", ".calls", "permits", "alter ", "drop ", "truncate", "delete "] {
            assert!(!statement.contains(word), "{statement:?} holds {word:?}");
        }
    }
}

#[test]
fn a_statements_schema_is_the_quoted_setting_and_the_lock_key_names_it_bare() {
    let tables = tables();
    assert_eq!(tables.sql(CREATE_SCHEMA), r#"create schema if not exists "lf_postgres_limiter""#);
    assert!(tables.sql(ACQUIRE).contains(r#"from "lf_postgres_limiter".limits"#));
    assert!(!tables.sql(ACQUIRE).contains("{s}"));
    assert_eq!(tables.setup_lock_key(), "lf-postgres-limiter:lf_postgres_limiter");
}

// ── reading limiter.acquire ──────────────────────────────────────────────────

#[test]
fn an_acquire_is_read_with_each_limits_rate_burst_and_concurrency() {
    let request = acquire_of(json!({ "key": "k", "cost": 2, "limits": [{ "key": "r", "calls": 900, "perMs": 60000, "burst": 200 }, { "key": "c", "concurrent": 1 }], "holdMs": 60000 })).unwrap();
    assert_eq!(
        request,
        LimitRequest {
            key: "k".into(),
            cost: 2.0,
            limits: vec![
                Limit { key: "r".into(), rate: Some(Rate { calls: 900, per_ms: 60_000, burst: Some(200) }), concurrent: None },
                Limit { key: "c".into(), rate: None, concurrent: Some(1.0) },
            ],
            hold_ms: 60_000.0,
        }
    );
    let nulls = acquire_of(json!({ "key": "k", "cost": 1, "limits": [{ "key": "r", "calls": null, "perMs": null, "concurrent": null, "burst": null }], "holdMs": 1 })).unwrap();
    assert_eq!(nulls.limits, [Limit { key: "r".into(), rate: None, concurrent: None }], "a null is absent");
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
}

/// The contract's case on whole numbers, request for request, with listen-fire's texts.
#[test]
fn a_number_a_limiter_counts_is_a_whole_number_from_1_within_the_safe_integers_and_a_rate_is_given_whole() {
    let unsafe_integer = 9_007_199_254_740_992u64;
    let rate = |calls: Value, per_ms: Value| json!({ "key": "k", "cost": 1, "holdMs": 1, "limits": [{ "key": "n", "calls": calls, "perMs": per_ms }] });
    let concurrent = |n: Value| json!({ "key": "k", "cost": 1, "holdMs": 1, "limits": [{ "key": "n", "concurrent": n }] });
    let cost = |n: Value| json!({ "key": "k", "cost": n, "holdMs": 1, "limits": [] });
    let whole = "expected a whole number from 1 to 9007199254740991";
    let mut cases = Vec::new();
    for n in [json!(0), json!(-1), json!(1.5), json!(unsafe_integer)] {
        cases.push((rate(n.clone(), json!(60000)), format!("limits[0].calls: {whole}")));
        cases.push((rate(json!(20), n.clone()), format!("limits[0].perMs: {whole}")));
        cases.push((cost(n.clone()), format!("cost: {whole}")));
        if n != json!(unsafe_integer) {
            cases.push((concurrent(n), format!("limits[0].concurrent: {whole}")));
        }
    }
    cases.push((json!({ "key": "k", "cost": 1, "holdMs": 1, "limits": [{ "key": "n", "calls": 20 }] }), "limits[0]: calls and perMs go together".into()));
    cases.push((json!({ "key": "k", "cost": 1, "holdMs": 1, "limits": [{ "key": "n", "perMs": 60000 }] }), "limits[0]: calls and perMs go together".into()));
    assert_eq!(cases.len(), 17, "the contract's seventeen");
    for (request, said) in cases {
        let refused = acquire_of(request.clone()).unwrap_err();
        assert_eq!((refused.code, refused.message), ("bad_request", format!("limiter.acquire: {said}")), "{request}");
    }
}

/// As both built in limiters refuse it, with their text. The statement could not grant it: it
/// counts one locked row per key, so against Postgres 16 it answers `missing` before and after
/// the insert, and the call would fail.
#[test]
fn a_limit_named_twice_is_refused_as_the_built_in_limiters_refuse_it() {
    let refused = acquire_of(json!({ "key": "k", "cost": 1, "limits": [{ "key": "b", "concurrent": 1 }, { "key": "b", "concurrent": 1 }], "holdMs": 1 })).unwrap_err();
    assert_eq!((refused.code, refused.message.as_str()), ("bad_request", r#"limiter.acquire: limits[1].key: "b" is named twice"#));
}

#[test]
fn every_burst_in_the_shared_table_is_refused_by_the_request_reader_as_the_table_says() {
    let table: Value = serde_json::from_str(include_str!("../../../../packages/engine-contracts/conformance/limiter-buckets.json")).unwrap();
    for case in table["bursts"].as_array().unwrap() {
        let refused = case["refused"].as_bool().unwrap();
        let read = acquire_of(json!({ "key": "k", "cost": 1, "holdMs": 1000, "limits": [{ "key": "b", "calls": case["calls"], "perMs": 60000, "burst": case["burst"] }] }));
        match read {
            Ok(read) => assert!(!refused && read.limits[0].rate.unwrap().burst == case["burst"].as_u64(), "{case}"),
            Err(error) => assert!(refused && error.code == "bad_request", "{case}: {error:?}"),
        }
    }
    let message = |limit: Value| acquire_of(json!({ "key": "k", "cost": 1, "holdMs": 1000, "limits": [limit] })).unwrap_err().message;
    assert_eq!(
        message(json!({ "key": "b", "calls": 900, "perMs": 60000, "burst": 855 })),
        "limiter.acquire: limits[0].burst: 855 is above 854, the most a limit of 900 calls takes (95% of calls, less one)"
    );
    assert_eq!(message(json!({ "key": "b", "calls": 2, "perMs": 60000, "burst": 1 })), "limiter.acquire: limits[0].burst: a limit of 1 or 2 calls takes no burst, and this one has 2");
    assert_eq!(message(json!({ "key": "b", "calls": 900, "perMs": 60000, "burst": 1.5 })), "limiter.acquire: limits[0].burst: expected a whole number above 0, got 1.5");
    assert_eq!(message(json!({ "key": "b", "concurrent": 1, "burst": 3 })), "limiter.acquire: limits[0].burst: goes with `calls` and `per`");
}

#[test]
fn each_limit_is_sent_as_its_bucket_its_rate_per_ms_its_concurrency_and_its_window() {
    let request = acquire_of(json!({ "key": "k", "cost": 1, "holdMs": 1000, "limits": [
        { "key": "r", "calls": 900, "perMs": 60000 },
        { "key": "b", "calls": 900, "perMs": 60000, "burst": 200, "concurrent": 3 },
        { "key": "c", "concurrent": 2 },
    ] }))
    .unwrap();
    let sent = Sent::of(&request);
    assert_eq!(sent.keys, ["r", "b", "c"]);
    assert_eq!(sent.buckets, [Some(213.75), Some(200.0), None]);
    assert_eq!(sent.rates, [Some(641.25 / 60_000.0), Some(655.0 / 60_000.0), None]);
    assert_eq!(sent.concurrents, [None, Some(3.0), Some(2.0)]);
    assert_eq!(sent.pers, [Some(60_000.0), Some(60_000.0), None]);
}

// ── reading the acquire's answer ─────────────────────────────────────────────

#[test]
fn the_acquires_row_is_a_grant_a_refusal_or_a_missing_row_and_missing_wins() {
    const NOW: f64 = 1_000_000.0;
    assert_eq!(verdict_of(None, false, NOW), Verdict::Granted);
    assert_eq!(verdict_of(Some(NOW + 400.2), false, NOW), Verdict::Refused(Refusal { earliest: NOW + 400.2, now: NOW }));
    assert_eq!(verdict_of(None, true, NOW), Verdict::Missing);
    assert_eq!(verdict_of(Some(NOW + 400.2), true, NOW), Verdict::Missing, "a statement that found a row missing wrote nothing");
}

// ── a server played over a pipe ──────────────────────────────────────────────

/// Runs `work` on a client of a Postgres server that `serve` plays; both answers. The server
/// outlives `serve`, so its end closing is never what ends the call.
fn played<T, S>(serve: impl AsyncFnOnce(&mut Server) -> S, work: impl AsyncFnOnce(&Client) -> T) -> (T, S) {
    let config: tokio_postgres::Config = "postgres://alice@db.example.com/x?sslmode=disable".parse().unwrap();
    let (client_end, server_end) = tokio::io::duplex(1 << 16);
    let mut server = Server(server_end);
    futures::executor::block_on(async {
        let handshake = async {
            server.startup().await;
            server.send(b'R', &0i32.to_be_bytes()).await;
            server.send(b'Z', b"I").await;
        };
        let (connected, ()) = join(config.connect_raw(client_end, tokio_postgres::NoTls), handshake).await;
        let (client, connection) = connected.unwrap();
        let done = join(work(&client), serve(&mut server));
        match select(pin!(done), pin!(connection)).await {
            Either::Left((answers, _)) => answers,
            Either::Right(..) => panic!("the connection ended before the call did"),
        }
    })
}

async fn tagged(server: &mut Server) -> (u8, Vec<u8>) {
    let tag = server.0.read_u8().await.unwrap();
    let length = server.0.read_i32().await.unwrap();
    let mut body = vec![0; usize::try_from(length).unwrap() - 4];
    server.0.read_exact(&mut body).await.unwrap();
    (tag, body)
}

/// A statement the client sent: a simple query's text, or a typed one's text and its
/// parameters' type oids (Parse, Bind, Describe, Execute, Sync, as tokio-postgres sends them).
#[derive(Debug, PartialEq)]
enum Seen {
    Simple(String),
    Typed(String, Vec<u32>),
}

impl Seen {
    fn text(&self) -> &str {
        match self {
            Seen::Simple(text) | Seen::Typed(text, _) => text,
        }
    }
}

async fn statement(server: &mut Server) -> Seen {
    bound(server).await.0
}

/// A parameter's value as Bind carried it, read by the type Parse declared for it.
#[derive(Debug, PartialEq)]
enum Param {
    Null,
    Text(String),
    Float8(f64),
    Texts(Vec<Option<String>>),
    Float8s(Vec<Option<f64>>),
}

fn text_param(text: &str) -> Param {
    Param::Text(text.to_string())
}

/// A statement the client sent, with the values Bind gave its parameters, in their order.
async fn bound(server: &mut Server) -> (Seen, Vec<Param>) {
    let (tag, body) = tagged(server).await;
    let text_at = |body: &[u8], from: usize| {
        let end = from + body[from..].iter().position(|b| *b == 0).unwrap();
        (String::from_utf8(body[from..end].to_vec()).unwrap(), end + 1)
    };
    match tag {
        b'Q' => (Seen::Simple(text_at(&body, 0).0), Vec::new()),
        b'P' => {
            let (_, after_name) = text_at(&body, 0);
            let (text, at) = text_at(&body, after_name);
            let count = usize::try_from(i16::from_be_bytes([body[at], body[at + 1]])).unwrap();
            let oids: Vec<u32> = (0..count).map(|i| u32::from_be_bytes(body[at + 2 + 4 * i..at + 6 + 4 * i].try_into().unwrap())).collect();
            let (tag, bind) = tagged(server).await;
            assert_eq!(tag, b'B');
            let params = bind_values(&bind).into_iter().zip(&oids).map(|(value, oid)| param_of(*oid, value.as_deref())).collect();
            for then in [b'D', b'E', b'S'] {
                assert_eq!(tagged(server).await.0, then);
            }
            (Seen::Typed(text, oids), params)
        }
        other => panic!("a message {}", other as char),
    }
}

/// Bind's parameter values: after the portal's and the statement's names and the formats (every
/// one binary, as tokio-postgres sends them).
fn bind_values(body: &[u8]) -> Vec<Option<Vec<u8>>> {
    let mut at = 0;
    for _ in 0..2 {
        at += body[at..].iter().position(|b| *b == 0).unwrap() + 1;
    }
    let i16_at = |at: &mut usize| {
        let n = i16::from_be_bytes([body[*at], body[*at + 1]]);
        *at += 2;
        n
    };
    let formats = i16_at(&mut at);
    for _ in 0..formats {
        assert_eq!(i16_at(&mut at), 1, "a parameter sent as text");
    }
    let count = i16_at(&mut at);
    (0..count)
        .map(|_| {
            let length = i32::from_be_bytes(body[at..at + 4].try_into().unwrap());
            at += 4;
            let length = usize::try_from(length).ok()?;
            at += length;
            Some(body[at - length..at].to_vec())
        })
        .collect()
}

fn param_of(oid: u32, value: Option<&[u8]>) -> Param {
    let Some(bytes) = value else { return Param::Null };
    let text = |bytes: &[u8]| String::from_utf8(bytes.to_vec()).unwrap();
    let float8 = |bytes: &[u8]| f64::from_be_bytes(bytes.try_into().unwrap());
    match oid {
        oid if oid == Type::TEXT.oid() => Param::Text(text(bytes)),
        oid if oid == Type::FLOAT8.oid() => Param::Float8(float8(bytes)),
        oid if oid == Type::TEXT_ARRAY.oid() => Param::Texts(array_elements(bytes).into_iter().map(|e| e.map(text)).collect()),
        oid if oid == Type::FLOAT8_ARRAY.oid() => Param::Float8s(array_elements(bytes).into_iter().map(|e| e.map(float8)).collect()),
        other => panic!("a parameter of type {other}"),
    }
}

/// A one dimensional array's elements, in Postgres's binary array format.
fn array_elements(bytes: &[u8]) -> Vec<Option<&[u8]>> {
    let word = |at: usize| i32::from_be_bytes(bytes[at..at + 4].try_into().unwrap());
    let dimensions = word(0);
    if dimensions == 0 {
        return Vec::new();
    }
    assert_eq!(dimensions, 1);
    let mut at = 20;
    (0..word(12))
        .map(|_| {
            let length = word(at);
            at += 4;
            let length = usize::try_from(length).ok()?;
            at += length;
            Some(&bytes[at - length..at])
        })
        .collect()
}

async fn done(server: &mut Server, tag: &str, status: &[u8]) {
    server.send(b'C', format!("{tag}\0").as_bytes()).await;
    server.send(b'Z', status).await;
}

/// The answer to a typed statement: its columns (name, type) and one row of binary values, or
/// no columns and no row; then ReadyForQuery with `status` (`I` idle, `T` in a transaction).
async fn answer_in(server: &mut Server, columns: &[(&str, Type)], row: Option<Vec<Option<Vec<u8>>>>, tag: &str, status: &[u8]) {
    answer_rows(server, columns, row.into_iter().collect(), tag, status).await;
}

/// `answer_in` with any number of rows.
async fn answer_rows(server: &mut Server, columns: &[(&str, Type)], rows: Vec<Vec<Option<Vec<u8>>>>, tag: &str, status: &[u8]) {
    server.send(b'1', b"").await;
    server.send(b'2', b"").await;
    server.send(b't', &0i16.to_be_bytes()).await;
    if columns.is_empty() {
        server.send(b'n', b"").await;
    } else {
        let mut description = i16::try_from(columns.len()).unwrap().to_be_bytes().to_vec();
        for (name, ty) in columns {
            description.extend_from_slice(format!("{name}\0").as_bytes());
            description.extend_from_slice(&0i32.to_be_bytes());
            description.extend_from_slice(&0i16.to_be_bytes());
            description.extend_from_slice(&ty.oid().to_be_bytes());
            description.extend_from_slice(&(-1i16).to_be_bytes());
            description.extend_from_slice(&(-1i32).to_be_bytes());
            description.extend_from_slice(&1i16.to_be_bytes());
        }
        server.send(b'T', &description).await;
    }
    for values in rows {
        let mut data = i16::try_from(values.len()).unwrap().to_be_bytes().to_vec();
        for value in values {
            match value {
                Some(bytes) => {
                    data.extend_from_slice(&i32::try_from(bytes.len()).unwrap().to_be_bytes());
                    data.extend_from_slice(&bytes);
                }
                None => data.extend_from_slice(&(-1i32).to_be_bytes()),
            }
        }
        server.send(b'D', &data).await;
    }
    done(server, tag, status).await;
}

async fn answer(server: &mut Server, columns: &[(&str, Type)], row: Option<Vec<Option<Vec<u8>>>>, tag: &str) {
    answer_in(server, columns, row, tag, b"I").await;
}

async fn acquire_answers(server: &mut Server, retry_at: Option<f64>, missing: bool, now: f64) {
    let row = vec![retry_at.map(|at| at.to_be_bytes().to_vec()), Some(vec![u8::from(missing)]), Some(now.to_be_bytes().to_vec())];
    answer(server, &[("retry_at", Type::FLOAT8), ("missing", Type::BOOL), ("now", Type::FLOAT8)], Some(row), "SELECT 1").await;
}

async fn refuses(server: &mut Server, code: &str, message: &str) {
    let mut body = Vec::new();
    for (field, value) in [(b'S', "ERROR"), (b'V', "ERROR"), (b'C', code), (b'M', message), (b'D', "the server at pg-zq7x.internal:5432, user velma")] {
        body.push(field);
        body.extend_from_slice(format!("{value}\0").as_bytes());
    }
    body.push(0);
    server.send(b'E', &body).await;
    server.send(b'Z', b"I").await;
}

const NOW: f64 = 1_000_000.25;

fn request() -> LimitRequest {
    acquire_of(json!({ "key": "k", "cost": 1, "holdMs": 60000, "limits": [{ "key": "r", "calls": 900, "perMs": 60000 }, { "key": "c", "concurrent": 2 }] })).unwrap()
}

fn acquiring(request: &LimitRequest, random: f64) -> Acquiring<'_> {
    Acquiring { request, permit: PERMIT.into(), random }
}

/// The acquire's answer, the server played by `serve`.
fn acquire_played(random: f64, serve: impl AsyncFnOnce(&mut Server)) -> Result<Value, Refused> {
    let tables = tables();
    let request = request();
    let acquiring = acquiring(&request, random);
    played(async |server| serve(server).await, async |db| acquire(db, &tables, &acquiring).await).0
}

fn acquire_types() -> Vec<u32> {
    [Type::TEXT_ARRAY, Type::FLOAT8_ARRAY, Type::FLOAT8_ARRAY, Type::FLOAT8_ARRAY, Type::FLOAT8, Type::TEXT, Type::TEXT, Type::FLOAT8, Type::FLOAT8_ARRAY].map(|t| t.oid()).to_vec()
}

fn insert_types() -> Vec<u32> {
    [Type::TEXT_ARRAY, Type::FLOAT8_ARRAY, Type::FLOAT8_ARRAY, Type::TEXT].map(|t| t.oid()).to_vec()
}

#[test]
fn a_grant_answers_the_permit_and_the_acquire_goes_once_with_its_types() {
    let answer = acquire_played(0.0, async |server| {
        assert_eq!(statement(server).await, Seen::Typed(tables().sql(ACQUIRE), acquire_types()));
        acquire_answers(server, None, false, NOW).await;
    });
    assert_eq!(answer, Ok(json!({ "granted": true, "permit": "0123456789abcdef0123456789abcdef" })));
}

#[test]
fn a_refusal_names_the_statements_instant_rounded_up_and_spread_by_the_random_number() {
    for (random, retry_at) in [(0.0, "1970-01-01T00:16:40.401Z"), (0.5, "1970-01-01T00:16:40.421Z")] {
        let answer = acquire_played(random, async |server| {
            statement(server).await;
            acquire_answers(server, Some(1_000_400.2), false, NOW).await;
        });
        assert_eq!(answer, Ok(json!({ "granted": false, "retryAt": retry_at })), "random {random}");
    }
    // The bucket short by a rounding error: never the instant asked.
    let answer = acquire_played(0.0, async |server| {
        statement(server).await;
        acquire_answers(server, Some(NOW), false, NOW).await;
    });
    assert_eq!(answer, Ok(json!({ "granted": false, "retryAt": "1970-01-01T00:16:40.002Z" })), "1,000,000.25 + 1, rounded up");
}

#[test]
fn a_missing_row_is_made_by_the_insert_and_the_acquire_runs_once_more() {
    for first_retry_at in [None, Some(NOW + 5.0)] {
        let answer = acquire_played(0.0, async |server| {
            statement(server).await;
            acquire_answers(server, first_retry_at, true, NOW).await;
            assert_eq!(statement(server).await, Seen::Typed(tables().sql(INSERT), insert_types()));
            answer(server, &[], None, "INSERT 0 2").await;
            assert_eq!(statement(server).await, Seen::Typed(tables().sql(ACQUIRE), acquire_types()));
            acquire_answers(server, None, false, NOW).await;
        });
        assert_eq!(answer.unwrap()["granted"], true);
    }
}

#[test]
fn a_row_missing_again_after_the_insert_is_an_error_not_a_loop() {
    let answer = acquire_played(0.0, async |server| {
        statement(server).await;
        acquire_answers(server, None, true, NOW).await;
        statement(server).await;
        answer(server, &[], None, "INSERT 0 2").await;
        statement(server).await;
        acquire_answers(server, None, true, NOW).await;
    });
    let refused = answer.unwrap_err();
    assert_eq!((refused.code, refused.message.as_str()), ("module_error", "a limit's row was missing again after this module made it"));
}

/// Hides an address and a user in what the server says: none of it may reach the answer.
const SERVER_SAYS: &str = "canceling statement on pg-zq7x.internal:5432 for velma";

fn quotes_the_server(text: &str) -> Option<String> {
    ["zq7x", "velma", "5432"].into_iter().find_map(|said| crate::a_run_of_three(text, said))
}

#[test]
fn a_lock_timeout_on_the_acquire_or_the_insert_is_a_refusal_half_a_second_on_by_the_databases_clock() {
    let clock = async |server: &mut Server| {
        assert_eq!(statement(server).await, Seen::Typed(CLOCK.to_string(), Vec::new()));
        answer(server, &[("float8", Type::FLOAT8)], Some(vec![Some(NOW.to_be_bytes().to_vec())]), "SELECT 1").await;
    };
    let on_acquire = acquire_played(0.0, async |server| {
        statement(server).await;
        refuses(server, "55P03", SERVER_SAYS).await;
        clock(server).await;
    });
    let on_insert = acquire_played(0.0, async |server| {
        statement(server).await;
        acquire_answers(server, None, true, NOW).await;
        statement(server).await;
        refuses(server, "55P03", SERVER_SAYS).await;
        clock(server).await;
    });
    for answer in [on_acquire, on_insert] {
        let answer = answer.unwrap();
        assert_eq!(answer, json!({ "granted": false, "retryAt": "1970-01-01T00:16:40.501Z" }));
        assert_eq!(quotes_the_server(&answer.to_string()), None);
    }
}

#[test]
fn a_statement_timeout_is_an_error_said_by_its_sqlstate_alone() {
    let answer = acquire_played(0.0, async |server| {
        statement(server).await;
        refuses(server, "57014", SERVER_SAYS).await;
    });
    let refused = answer.unwrap_err();
    assert_eq!(refused.code, "module_error");
    assert_eq!(refused.message, "the database refused a statement: the statement ran past this module's 10 s limit, or was cancelled (SQLSTATE 57014)");
    assert_eq!(quotes_the_server(&refused.message), None);
}

#[test]
fn any_other_refusal_of_the_server_is_said_by_its_sqlstate_and_quotes_nothing_the_server_said() {
    for code in ["42P01", "40P01", "XX000"] {
        let answer = acquire_played(0.0, async |server| {
            statement(server).await;
            refuses(server, code, SERVER_SAYS).await;
        });
        let refused = answer.unwrap_err();
        assert_eq!((refused.code, refused.message.clone()), ("module_error", format!("the database refused a statement: SQLSTATE {code}")));
        assert_eq!(quotes_the_server(&refused.message), None);
    }
}

// ── what each statement is bound to ───────────────────────────────────────────

const PERMIT: &str = "0123456789abcdef0123456789abcdef";

/// `request()`'s limits, in its order: "r" 900 a minute (bucket 213.75, refill 641.25 a minute),
/// "c" two at once.
fn request_arrays() -> (Param, Param, Param) {
    (
        Param::Texts(vec![Some("r".into()), Some("c".into())]),
        Param::Float8s(vec![Some(213.75), None]),
        Param::Float8s(vec![Some(641.25 / 60_000.0), None]),
    )
}

#[test]
fn the_acquire_and_the_insert_are_bound_to_the_requests_values_in_their_places() {
    let (keys, buckets, rates) = request_arrays();
    let acquire_values = vec![
        keys,
        buckets,
        rates,
        Param::Float8s(vec![None, Some(2.0)]),
        Param::Float8(1.0),
        text_param("k"),
        text_param(PERMIT),
        Param::Float8(60_000.0),
        Param::Float8s(vec![Some(60_000.0), None]),
    ];
    let (keys, buckets, rates) = request_arrays();
    let insert_values = vec![keys, buckets, rates, text_param("k")];
    let answer = acquire_played(0.0, async |server| {
        assert_eq!(bound(server).await.1, acquire_values, "the acquire");
        acquire_answers(server, None, true, NOW).await;
        assert_eq!(bound(server).await.1, insert_values, "the insert");
        answer(server, &[], None, "INSERT 0 2").await;
        assert_eq!(bound(server).await.1, acquire_values, "the acquire again");
        acquire_answers(server, None, false, NOW).await;
    });
    assert_eq!(answer.unwrap()["granted"], true);
}

#[test]
fn a_release_is_bound_to_its_permit_and_a_throttle_to_its_key_and_instant() {
    let tables = tables();
    let (released, seen) = played(
        async |server| {
            let seen = bound(server).await;
            answer(server, &[], None, "UPDATE 0").await;
            seen
        },
        async |db| release(db, &tables, PERMIT).await,
    );
    released.unwrap();
    assert_eq!(seen, (Seen::Typed(tables.sql(RELEASE), vec![Type::TEXT.oid()]), vec![text_param(PERMIT)]));

    let (throttled, seen) = played(
        async |server| {
            let seen = bound(server).await;
            answer(server, &[], None, "INSERT 0 1").await;
            seen
        },
        async |db| throttle(db, &tables, "k", 1_893_456_000_001.0).await,
    );
    throttled.unwrap();
    assert_eq!(seen, (Seen::Typed(tables.sql(THROTTLE), vec![Type::TEXT.oid(), Type::FLOAT8.oid()]), vec![text_param("k"), Param::Float8(1_893_456_000_001.0)]));
}

#[test]
fn setups_lock_and_recheck_are_bound_to_the_lock_key_and_the_bare_schema() {
    let (answer, seen) = setup_played_bound(false, false);
    answer.unwrap();
    let values_of = |text: &str| seen.iter().find(|(sent, _)| sent.text() == text).map(|(_, values)| values).unwrap();
    assert_eq!(values_of(SETUP_LOCK), &vec![text_param("lf-postgres-limiter:lf_postgres_limiter")]);
    // $1 is sent and unread; $2 is the schema as the catalog names it, not quoted.
    assert_eq!(values_of(READY_UNDER_LOCK), &vec![text_param("lf-postgres-limiter:lf_postgres_limiter"), text_param("lf_postgres_limiter")]);
}

#[test]
fn an_acquire_answered_with_no_row_two_rows_or_a_null_it_reads_is_an_error_never_a_grant() {
    let columns = [("retry_at", Type::FLOAT8), ("missing", Type::BOOL), ("now", Type::FLOAT8)];
    let granting = || vec![None, Some(vec![0]), Some(NOW.to_be_bytes().to_vec())];
    let cases: [(Vec<Vec<Option<Vec<u8>>>>, &str); 4] = [
        (Vec::new(), "the database answered an acquire with 0 rows, where it answers one"),
        (vec![granting(), granting()], "the database answered an acquire with 2 rows, where it answers one"),
        (vec![vec![None, None, Some(NOW.to_be_bytes().to_vec())]], "the database's answer has no missing this module reads"),
        (vec![vec![None, Some(vec![0]), None]], "the database's answer has no now this module reads"),
    ];
    for (rows, said) in cases {
        let tag = format!("SELECT {}", rows.len());
        let answer = acquire_played(0.0, async |server| {
            statement(server).await;
            answer_rows(server, &columns, rows, &tag, b"I").await;
        });
        let refused = answer.unwrap_err();
        assert_eq!((refused.code, refused.message.as_str()), ("module_error", said));
    }
}

// ── setup, as the server sees it ─────────────────────────────────────────────

/// What `session_settings` then `setup` send, the server answering setup's two checks with
/// `ready` and `ready_under_lock`.
fn setup_played(ready: bool, ready_under_lock: bool) -> (Result<(), Refused>, Vec<Seen>) {
    let (answer, seen) = setup_played_bound(ready, ready_under_lock);
    (answer, seen.into_iter().map(|(sent, _)| sent).collect())
}

/// `setup_played`, with the values each statement was bound to.
fn setup_played_bound(ready: bool, ready_under_lock: bool) -> (Result<(), Refused>, Vec<(Seen, Vec<Param>)>) {
    let tables = tables();
    played(
        async |server| {
            let mut seen = Vec::new();
            let mut in_transaction = false;
            loop {
                let sent = bound(server).await;
                let text = sent.0.text().to_string();
                seen.push(sent);
                let status: &[u8] = if in_transaction { b"T" } else { b"I" };
                match text.as_str() {
                    BEGIN => {
                        in_transaction = true;
                        done(server, "BEGIN", b"T").await;
                    }
                    COMMIT => {
                        done(server, "COMMIT", b"I").await;
                        return seen;
                    }
                    SETUP_LOCK => answer_in(server, &[("pg_advisory_xact_lock", Type::VOID)], Some(vec![Some(Vec::new())]), "SELECT 1", status).await,
                    READY_UNDER_LOCK => answer_in(server, &[("ready", Type::BOOL)], Some(vec![Some(vec![u8::from(ready_under_lock)])]), "SELECT 1", status).await,
                    text if text == tables.sql(READY) => {
                        answer_in(server, &[("ready", Type::BOOL)], Some(vec![Some(vec![u8::from(ready)])]), "SELECT 1", status).await;
                        if ready {
                            return seen;
                        }
                    }
                    _ => done(server, "SET", status).await,
                }
            }
        },
        async |db| {
            session_settings(db).await?;
            setup(db, &tables).await
        },
    )
}

#[test]
fn a_fresh_schema_is_set_up_by_the_trials_setup_sql_in_its_order() {
    let (answer, seen) = setup_played(false, false);
    answer.unwrap();
    let tables = tables();
    assert_eq!(seen.iter().map(Seen::text).collect::<Vec<_>>(), setup_file_statements().iter().map(|s| tables.sql(s)).collect::<Vec<_>>());
    let typed: Vec<&Seen> = seen.iter().filter(|sent| matches!(sent, Seen::Typed(..))).collect();
    assert_eq!(
        typed,
        [
            &Seen::Typed(tables.sql(READY), Vec::new()),
            &Seen::Typed(SETUP_LOCK.into(), vec![Type::TEXT.oid()]),
            &Seen::Typed(READY_UNDER_LOCK.into(), vec![Type::TEXT.oid(), Type::TEXT.oid()]),
        ]
    );
}

#[test]
fn a_schema_already_set_up_runs_no_ddl_and_takes_no_lock() {
    let (answer, seen) = setup_played(true, false);
    answer.unwrap();
    assert_eq!(seen.iter().map(Seen::text).collect::<Vec<_>>(), [SET_STATEMENT_TIMEOUT.to_string(), SET_LOCK_TIMEOUT.to_string(), tables().sql(READY)]);
}

#[test]
fn a_schema_another_host_set_up_while_this_one_waited_for_the_lock_runs_no_ddl() {
    let (answer, seen) = setup_played(false, true);
    answer.unwrap();
    let texts: Vec<&str> = seen.iter().map(Seen::text).collect();
    assert_eq!(&texts[3..], [BEGIN, SETUP_LOCK_TIMEOUT, SETUP_LOCK, READY_UNDER_LOCK, COMMIT]);
}

// ── what stays from before ───────────────────────────────────────────────────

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

/// A client connected to a server played over a pipe: it answers `begin` and fails `rollback`.
#[test]
fn a_rollback_that_fails_makes_the_call_fail_as_transport_which_lets_the_client_go() {
    let (answer, ()) = played(
        async |server| {
            assert_eq!(server.message().await, b"begin\0");
            server.send(b'C', b"BEGIN\0").await;
            server.send(b'Z', b"T").await;
            assert_eq!(server.message().await, b"rollback\0");
            server.send(b'E', b"SERROR\0C40001\0Mzq9x7wvk\0\0").await;
            server.send(b'Z', b"T").await;
        },
        async |db| transaction(db, async |_| Err::<(), _>(Refused::module_error("the body failed"))).await,
    );
    let refused = answer.unwrap_err();
    assert_eq!(refused.code, "transport");
    assert!(refused.lost_connection(), "the pool lets a client whose rollback failed go");
    assert!(refused.message.starts_with("the body failed; then the rollback failed"), "{refused:?}");
    assert_eq!(crate::a_run_of_three(&refused.message, "zq9x7wvk"), None, "{refused:?}");
}
