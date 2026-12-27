//! A draw at random is fixed by the run's seed and the place of the
//! evaluation: the running statement's address (the path of calls, members
//! and branches that led to it) and the draw's order among the draws that
//! statement makes. No count crosses a park, so a statement the engine
//! suspends in the middle and runs again draws as it did, and members that
//! finish in another order draw as they would in order. Through the segment
//! wire, the host answering each request.

use serde_json::{Value as Json, json};

use crate::executor::{PendingRequest, Step};

const SEED: u64 = 42;

/// The generator as a host would write it from the contract: FNV-1a over
/// the address's bytes, mixed into the seed, gives the place's stream by
/// SplitMix64; the draw's order picks its output, and that output's own
/// SplitMix64 outputs are the call's numbers.
fn splitmix(seed: u64, n: u64) -> u64 {
    let mut z = seed.wrapping_add((n + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15));
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

fn drawn(address: &str, draw: u64, max: f64) -> Json {
    let hashed = address.bytes().fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| (hash ^ byte as u64).wrapping_mul(0x0000_0100_0000_01b3));
    let stream = splitmix(SEED ^ hashed, draw);
    let fraction = (splitmix(stream, 0) >> 11) as f64 / (1u64 << 53) as f64;
    json!((fraction * max).floor() as i64)
}

/// A returned value as plain JSON: the wire's tagged lists and dicts
/// unwrapped, a whole number as one.
fn plain(value: &Json) -> Json {
    match value {
        Json::Array(tagged) => match tagged.as_slice() {
            [Json::String(tag), Json::Array(items)] if tag == "l" => Json::Array(items.iter().map(plain).collect()),
            [Json::String(tag), Json::Array(entries)] if tag == "o" => Json::Object(
                entries.iter().filter_map(|entry| Some((entry.get(0)?.as_str()?.to_string(), plain(entry.get(1)?)))).collect(),
            ),
            _ => value.clone(),
        },
        Json::Number(n) => match n.as_f64() {
            Some(f) if f.fract() == 0.0 => json!(f as i64),
            _ => value.clone(),
        },
        _ => value.clone(),
    }
}

fn catalog(priced: bool) -> Json {
    json!({ "adapters": {}, "credentials": {}, "plugins": { "fetch_url": {
        "args": ["url"], "requiredArgs": ["url"], "priced": priced, "output": { "kind": "value", "type": "text" },
    } } })
}

fn input(source: &str, priced: bool) -> Json {
    json!({
        "entry": "segment", "source": source, "languageVersion": movement_parser::version::LANGUAGE_VERSION, "segmentId": "g1",
        "serves": ["park.sink.commitSuspension", "park.sink.commitLimitPause"],
        "now": "2026-12-26T12:00:00.000Z", "event": null, "movementName": "Go", "recordsReturned": true, "args": [],
        "recording": { "level": "none" }, "catalog": catalog(priced), "seed": SEED,
    })
}

/// How the host answers what is in flight together: in the order asked, or
/// the last asked first.
#[derive(Clone, Copy)]
enum Order {
    AsAsked,
    LastFirst,
}

/// A segment of `input` driven to its end: its `done`, the urls fetched in
/// the order answered, and the suspension it committed, if any.
fn drive(input: Json, order: Order) -> (Json, Vec<String>, Option<Json>) {
    let mut segment = crate::begin(&input.to_string()).unwrap();
    let mut step = segment.start().unwrap();
    let mut outstanding: std::collections::VecDeque<PendingRequest> = std::collections::VecDeque::new();
    let (mut fetched, mut suspended) = (Vec::new(), None);
    loop {
        match step {
            Step::Done(done) => return (done, fetched, suspended),
            Step::Pending(pending) => {
                outstanding.extend(pending);
                let request = match order {
                    Order::AsAsked => outstanding.pop_front(),
                    Order::LastFirst => outstanding.pop_back(),
                }
                .expect("a request to answer");
                let value = match (request.family, request.method.as_str()) {
                    ("check", "program") => json!({ "value": { "diagnostics": [], "stamps": [] } }),
                    ("control.cancel", _) => json!({ "value": false }),
                    ("trace", "append") => json!({}),
                    ("clock", "now") => json!({ "value": { "nowIso": "2026-12-26T12:00:00.000Z" } }),
                    ("llm.transforms", "invoke") => {
                        let config = crate::env::json_of_js(&crate::env::decode(&request.args["config"]).unwrap());
                        let url = config["url"].as_str().unwrap().to_string();
                        fetched.push(url.clone());
                        let answer = json!({ "text": format!("got-{url}"), "cost": [{ "source": "service:test.fetch", "microdollars": 1_000_000 }] });
                        json!({ "value": crate::env::encode_plain(&crate::env::js_of_json(&answer)) })
                    }
                    ("park.sink", "commitLimitPause") => json!({}),
                    ("park.sink", "commitSuspension") => {
                        suspended = Some(json!({ "address": request.args["address"], "state": request.args["state"] }));
                        json!({})
                    }
                    other => panic!("unexpected {other:?}"),
                };
                step = segment.answer(request.id, crate::read_answer(&value.to_string()).unwrap()).unwrap();
            }
        }
    }
}

fn returned(done: &Json) -> Json {
    match done["result"].get("returned") {
        Some(value) => plain(value),
        None => panic!("the run returned nothing: {done}"),
    }
}

const PLACES: &str = "function twice() {
  return Number.random(1000000)
}

function Go() {
  same = [Number.random(1000000), Number.random(1000000)]
  here = twice()
  there = twice()
  each = map([1, 2, 3], (n) => Number.random(1000000))
  return { same: same, here: here, there: there, each: each }
}
";

#[test]
fn two_draws_on_one_line_differ_and_a_function_draws_by_where_it_is_called_and_by_member() {
    let (done, _, _) = drive(input(PLACES, false), Order::AsAsked);
    let answer = returned(&done);
    assert_eq!(
        answer,
        json!({
            "same": [drawn("s0", 0, 1e6), drawn("s0", 1, 1e6)],
            "here": drawn("s1.c0.s0", 0, 1e6),
            "there": drawn("s2.c0.s0", 0, 1e6),
            "each": [drawn("s3.c0.i0.s0", 0, 1e6), drawn("s3.c0.i1.s0", 0, 1e6), drawn("s3.c0.i2.s0", 0, 1e6)],
        }),
        "{done}"
    );
    let mut all = vec![answer["same"][0].clone(), answer["same"][1].clone(), answer["here"].clone(), answer["there"].clone()];
    all.extend(answer["each"].as_array().unwrap().iter().cloned());
    let distinct: std::collections::BTreeSet<String> = all.iter().map(Json::to_string).collect();
    assert_eq!(distinct.len(), all.len(), "every place draws its own number: {all:?}");
}

const CAPPED: &str = "import { fetchUrl } from plugins

function Go() {
  page = fetchUrl(\"a\")
  more = { n: Number.random(1000000), page: fetchUrl(\"b\") }
  return more.n
}
";

/// The cost cap is met in the middle of a statement that has already drawn:
/// the run suspends before the statement and its resume runs it again.
#[test]
fn a_statement_suspended_at_the_cap_after_it_drew_draws_the_same_number_when_it_runs_again() {
    let spend = |prior: f64, cap: f64| json!({ "priorMicrodollars": prior, "capBaselineMicrodollars": prior, "capMicrodollars": cap });
    let mut never = input(CAPPED, true);
    never["spend"] = spend(0.0, 1e12);
    let (done, fetched, suspended) = drive(never, Order::AsAsked);
    assert_eq!((fetched, suspended), (vec!["a".to_string(), "b".to_string()], None));
    let straight = returned(&done);
    assert_eq!(straight, drawn("s1", 0, 1e6));

    let mut capped = input(CAPPED, true);
    capped["spend"] = spend(0.0, 1_000_000.0);
    let (done, fetched, suspended) = drive(capped, Order::AsAsked);
    assert_eq!(done["result"]["parked"], json!(true), "{done}");
    assert_eq!(fetched, ["a"]);
    let suspended = suspended.expect("the run suspends at the cap");
    assert_eq!(suspended["address"], json!("s1"));
    let state = crate::env::json_of_js(&crate::env::decode(&suspended["state"]).unwrap());
    assert_eq!((state.get("randomSeed"), state.get("randomDraws")), (Some(&json!(SEED)), None), "the park keeps the seed alone: {state}");

    let mut resumed = input(CAPPED, true);
    resumed["spend"] = spend(1_000_000.0, 1_000_000.0);
    resumed["resume"] = json!({ "state": suspended["state"], "reenter": true });
    let (done, fetched, _) = drive(resumed, Order::AsAsked);
    assert_eq!(fetched, ["b"]);
    assert_eq!(returned(&done), straight, "{done}");
}

const MEMBERS: &str = "import { fetchUrl } from plugins

function Go() {
  each = map([\"a\", \"b\", \"c\"], (u) => {
    page = fetchUrl(u)
    return Number.random(1000000)
  }, { concurrency: 3 })
  return each
}
";

#[test]
fn members_that_finish_in_another_order_draw_as_they_do_in_order() {
    let (done, fetched, _) = drive(input(MEMBERS, false), Order::AsAsked);
    assert_eq!(fetched, ["a", "b", "c"]);
    let in_order = returned(&done);
    assert_eq!(in_order, json!([drawn("s0.c0.i0.s1", 0, 1e6), drawn("s0.c0.i1.s1", 0, 1e6), drawn("s0.c0.i2.s1", 0, 1e6)]));
    let (done, fetched, _) = drive(input(MEMBERS, false), Order::LastFirst);
    assert_eq!(fetched, ["c", "b", "a"], "the last member is answered first");
    assert_eq!(returned(&done), in_order, "{done}");
}
