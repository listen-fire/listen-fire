//! A function the program declares, called in a walk's WHERE or ORDER BY:
//! its body runs once per record, inside the reading of the walk, wherever
//! a walk's head is read (a block, a walk bound to a name, a count, an
//! `EXISTS`, a pick). Nothing parks inside it: a cost cap met there pauses
//! the walk's statement, a cancel ends the run, and a wait or a suspension
//! address there fails the run, named. Through the segment wire, against a
//! fake CRM that applies no WHERE and no ORDER BY itself. The checker's word
//! is not asked here (the host answers the check with no findings).

use std::cell::RefCell;

use serde_json::{Value as Json, json};

use crate::env;
use crate::executor::{PendingRequest, Step};
use crate::js::Js;

const SEED: u64 = 7;

const CATALOG: &str = r#"{"adapters":{"crm":{"constructionArgs":[],"schemas":{"":{
    "positions":{
        "Deal":{"properties":{"Name":"text","Stage":"text","Amount":"number","Value":"number"},"edges":{"Values":{"target":"Value"}}},
        "Value":{"properties":{"Amount":"number"},"edges":{}}
    },
    "collections":{"Deals":{"target":"Deal"}},
    "writableRoots":{}}}}},"credentials":{},
    "plugins":{"fetch_url":{"args":["url"],"requiredArgs":["url"],"priced":true,"effects":{"ai":true},"output":{"kind":"value","type":"text"}}}}"#;

/// Four deals; `Amount * Value` orders them beta, gamma, alpha, delta.
const DEALS: [(&str, f64, f64); 4] = [("alpha", 100.0, 1.0), ("beta", 40.0, 5.0), ("gamma", 60.0, 2.0), ("delta", 10.0, 9.0)];

const HEADER: &str = "import { crm } from adapters\nimport { fetchUrl } from plugins\nsrc = crm()\n\nfunction score(d: <src-[:Deals]->>) {\n  return d.Amount * d.Value\n}\n\n";

fn record(record_type: &str, id: &str, fields: Vec<(&str, Js)>) -> Js {
    let identity = env::object_of(vec![("kind", Js::str("stable")), ("recordId", Js::str(id)), ("data", env::object_of(fields))]);
    env::object_of(vec![("adapterType", Js::str("crm")), ("recordType", Js::str(record_type)), ("identity", identity)])
}

/// What the fake CRM answers: `deals` in the order given, each deal's id
/// its place in `DEALS` (a deal `DEALS` does not hold is `d9`), so a deal
/// keeps its id whatever order it is answered in.
fn related(field: &str, from: &str, deals: &[(&str, f64, f64)]) -> Vec<Js> {
    match field {
        "Deals" => deals
            .iter()
            .map(|(name, amount, value)| {
                let fields = vec![("Name", Js::str(*name)), ("Stage", Js::str("Open")), ("Amount", Js::Number(*amount)), ("Value", Js::Number(*value))];
                let id = DEALS.iter().position(|(known, _, _)| known == name).unwrap_or(9);
                record("Deal", &format!("d{id}"), fields)
            })
            .collect(),
        // Each deal has two values, of 1 and of its index.
        "Values" => {
            let index: f64 = from.trim_start_matches('d').parse().unwrap();
            [1.0, index].iter().enumerate().map(|(k, amount)| record("Value", &format!("{from}v{k}"), vec![("Amount", Js::Number(*amount))])).collect()
        }
        other => panic!("no edge {other}"),
    }
}

fn input(program: &str) -> Json {
    json!({
        "entry": "segment", "source": format!("{HEADER}{program}"), "languageVersion": movement_parser::version::LANGUAGE_VERSION, "segmentId": "g1",
        "serves": ["park.sink.commitSuspension", "park.sink.commitLimitPause", "park.sink.commitTimerPark"],
        "now": "2026-12-27T12:00:00.000Z", "event": null, "movementName": "Go", "recordsReturned": true, "args": [],
        "recording": { "level": "none" }, "catalog": serde_json::from_str::<Json>(CATALOG).unwrap(), "seed": SEED,
    })
}

/// `input`, checked by the engine itself: a plugin's call in an expression
/// is the check's to name.
fn checked_input(program: &str) -> Json {
    let mut checked = input(program);
    checked["nativeCheck"] = json!(true);
    checked["source"] = json!(checked["source"].as_str().unwrap().replace("src = crm()", "src = connect crm"));
    checked
}

/// A segment driven to its end.
#[derive(Default)]
struct Driven {
    done: Json,
    /// Each `getRelated`, by the edge it read.
    fetched: Vec<String>,
    /// Each url a priced plugin call fetched.
    paid: Vec<String>,
    /// What the run committed, by the park sink method.
    committed: Vec<(String, Json)>,
    /// Each field read, in order.
    field_reads: Vec<String>,
}

/// `input` run to its end; `cancel_at` stamps the cancel once the host has
/// answered that many field reads.
fn drive(input: &Json, cancel_at: Option<usize>) -> Driven {
    drive_as(input, Fake { cancel_at, deals: &DEALS, newest_first: false })
}

/// `drive`, the fake CRM answering `deals` for the walk's read.
fn drive_over(input: &Json, deals: &[(&str, f64, f64)]) -> Driven {
    drive_as(input, Fake { cancel_at: None, deals, newest_first: false })
}

/// How the fake host answers: when it stamps the cancel, the deals its CRM
/// answers, and whether it answers the newest request in flight first.
struct Fake<'d> {
    cancel_at: Option<usize>,
    deals: &'d [(&'d str, f64, f64)],
    newest_first: bool,
}

fn drive_as(input: &Json, Fake { cancel_at, deals, newest_first }: Fake<'_>) -> Driven {
    let driven = RefCell::new(Driven::default());
    let reads = std::cell::Cell::new(0);
    let positions: RefCell<std::collections::BTreeMap<u64, Js>> = RefCell::default();
    let serve = |request: &PendingRequest| match (request.family, request.method.as_str()) {
        ("check", "program") => json!({ "value": { "diagnostics": [], "stamps": [] } }),
        ("adapters", "resolve") => json!({ "value": { "instance": "i1", "adapterType": "crm", "methods": ["getRelated", "getFieldValue"] } }),
        ("control.cancel", _) => json!({ "value": cancel_at.is_some_and(|at| reads.get() >= at) }),
        ("trace", "append") => json!({}),
        ("clock", "now") => json!({ "value": { "nowIso": "2026-12-27T12:00:00.000Z" } }),
        ("llm.transforms", "invoke") => {
            let config = env::json_of_js(&env::decode(&request.args["config"]).unwrap());
            let url = config["url"].as_str().unwrap().to_string();
            driven.borrow_mut().paid.push(url.clone());
            let answer = json!({ "text": format!("page {url}"), "cost": [{ "source": "service:test.fetch", "microdollars": 1_000_000 }] });
            json!({ "value": env::encode_plain(&env::js_of_json(&answer)) })
        }
        ("park.sink", method) => {
            let args = request.args.clone();
            driven.borrow_mut().committed.push((method.to_string(), args));
            json!({})
        }
        ("adapters", "call") => {
            let handle = request.args["positionRef"].as_u64().unwrap();
            if let Some(position) = request.args.get("position") {
                positions.borrow_mut().insert(handle, env::decode(position).unwrap());
            }
            let position = positions.borrow()[&handle].clone();
            let args = env::decode(&request.args["args"]).unwrap();
            let field = crate::unique::get(&args, "fieldId").to_js_string();
            let result = match request.args["method"].as_str().unwrap() {
                "getRelated" => {
                    driven.borrow_mut().fetched.push(field.clone());
                    let from = crate::traverse::record_id(&position).to_js_string();
                    Js::array(related(&field, &from, deals).into_iter().map(|p| env::object_of(vec![("position", p)])).collect())
                }
                "getFieldValue" => {
                    reads.set(reads.get() + 1);
                    driven.borrow_mut().field_reads.push(field.clone());
                    crate::unique::get(&crate::traverse::position_data(&position), &field)
                }
                other => panic!("unexpected {other}"),
            };
            json!({ "value": { "result": env::encode_plain(&result) } })
        }
        other => panic!("unexpected {other:?}"),
    };
    let mut segment = crate::begin(&input.to_string()).unwrap();
    let mut step = segment.start().unwrap();
    let mut outstanding = std::collections::VecDeque::new();
    let done = loop {
        match step {
            Step::Done(done) => break done,
            Step::Pending(pending) => {
                outstanding.extend(pending);
                let request = if newest_first { outstanding.pop_back() } else { outstanding.pop_front() }.expect("a request to answer");
                let answer = crate::read_answer(&serve(&request).to_string()).unwrap();
                step = segment.answer(request.id, answer).unwrap();
            }
        }
    };
    let mut driven = driven.into_inner();
    driven.done = done;
    driven
}

/// A returned value as plain JSON: the wire's tagged lists and dicts
/// unwrapped, a whole number as one.
fn plain(value: &Json) -> Json {
    match value {
        Json::Array(tagged) => match tagged.as_slice() {
            [Json::String(tag), Json::Array(items)] if tag == "l" => Json::Array(items.iter().map(plain).collect()),
            [Json::String(tag), Json::Array(entries)] if tag == "o" => {
                Json::Object(entries.iter().filter_map(|entry| Some((entry.get(0)?.as_str()?.to_string(), plain(entry.get(1)?)))).collect())
            }
            _ => value.clone(),
        },
        Json::Number(n) => match n.as_f64() {
            Some(f) if f.fract() == 0.0 => json!(f as i64),
            _ => value.clone(),
        },
        _ => value.clone(),
    }
}

fn returned(done: &Json) -> Json {
    match done["result"].get("returned") {
        Some(value) => plain(value),
        None => panic!("the run returned nothing: {done}"),
    }
}

fn failure(done: &Json) -> String {
    done["failed"]["error"].to_string() + &done["thrown"].to_string()
}

const EVERY_READING: &str = "function Go() {
  ordered = src-[d:Deals ORDER BY score(d) DESC]-> {
    return d.Name
  }
  kept = src-[d:Deals WHERE score(d) > 110 ORDER BY d.Name]-> {
    return d.Name
  }
  top = src-[d:Deals ORDER BY score(d) DESC LIMIT 3]-> {
    return d.Name
  }
  bound = src-[d:Deals WHERE score(d) > 110]->
  n = COUNT(src-[d:Deals WHERE score(d) > 110]->)
  some = EXISTS(src-[d:Deals WHERE score(d) > 150]->)
  none = EXISTS(src-[d:Deals WHERE score(d) > 500]->)
  best = FIRST(src-[d:Deals ORDER BY score(d) DESC]->)
  return { ordered: ordered, kept: kept, top: top, bound: map(bound, (b) => b.Name), n: n, some: some, none: none, best: best.Name }
}
";

/// Every place a walk's head is read takes the call, and answers as
/// sorting or filtering by the function after the walk would.
#[test]
fn a_walks_where_and_order_by_run_the_programs_function_once_per_record_wherever_the_walk_is_read() {
    let driven = drive(&input(EVERY_READING), None);
    assert_eq!(
        returned(&driven.done),
        json!({
            "ordered": ["beta", "gamma", "alpha", "delta"],
            "kept": ["beta", "gamma"],
            // The top three of all four: the module is sent no LIMIT, as
            // it is sent no key it cannot compute.
            "top": ["beta", "gamma", "alpha"],
            "bound": ["beta", "gamma"],
            "n": 2,
            "some": true,
            "none": false,
            "best": "beta",
        }),
        "{}",
        driven.done
    );
}

/// The function reads a record related to the deal and calls another function.
#[test]
fn the_function_may_read_a_related_record_and_call_another_function() {
    let program = "function bonus(d: <src-[:Deals]->>) {
  return d.Amount
}

function owed(d: <src-[:Deals]->>) {
  values = d-[v:Values]-> {
    return v.Amount
  }
  return Number.sum(values) * 1000 + bonus(d)
}

function Go() {
  ordered = src-[d:Deals ORDER BY owed(d) DESC]-> {
    return d.Name
  }
  return ordered
}
";
    let driven = drive(&input(program), None);
    // Values sum to 1 + the deal's index; ties none.
    assert_eq!(returned(&driven.done), json!(["delta", "gamma", "beta", "alpha"]), "{}", driven.done);
    assert_eq!(driven.fetched.iter().filter(|f| *f == "Values").count(), 4, "each deal's values read once: {:?}", driven.fetched);
}

fn splitmix(seed: u64, n: u64) -> u64 {
    let mut z = seed.wrapping_add((n + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15));
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// The draw the contract gives the place `address`, its `draw`-th.
fn drawn(address: &str, draw: u64, max: f64) -> f64 {
    let hashed = address.bytes().fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| (hash ^ byte as u64).wrapping_mul(0x0000_0100_0000_01b3));
    let stream = splitmix(SEED ^ hashed, draw);
    let fraction = (splitmix(stream, 0) >> 11) as f64 / (1u64 << 53) as f64;
    (fraction * max).floor()
}

/// Each record's call is the walk statement's next call, in the walk's
/// order, so each draws at its own place: the same seed gives the same
/// order of records.
#[test]
fn a_random_draw_in_the_function_draws_at_the_calls_place_so_one_seed_gives_one_order() {
    let program = "function luck(d: <src-[:Deals]->>) {
  return Number.random(1000000)
}

function Go() {
  ordered = src-[d:Deals ORDER BY luck(d)]-> {
    return d.Name
  }
  return ordered
}
";
    let first = returned(&drive(&input(program), None).done);
    let again = returned(&drive(&input(program), None).done);
    assert_eq!(first, again);
    let mut expected: Vec<(f64, &str)> = DEALS.iter().enumerate().map(|(i, (name, _, _))| (drawn(&format!("s0.c{i}.s0"), 0, 1e6), *name)).collect();
    expected.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert_eq!(first, json!(expected.iter().map(|(_, name)| *name).collect::<Vec<_>>()));
}

/// A cancel stamped while the head's calls run: the next statement of a
/// body finds it, and the run ends cancelled.
#[test]
fn a_cancel_stamped_while_the_heads_calls_run_ends_the_run_cancelled() {
    let mut cancelled = input("function Go() {\n  ordered = src-[d:Deals ORDER BY score(d) DESC]-> {\n    return d.Name\n  }\n  return ordered\n}\n");
    cancelled["cancelCheckEvery"] = json!(1);
    let driven = drive(&cancelled, Some(2));
    assert_eq!(driven.done["result"]["cancelled"], json!(true), "{}", driven.done);
}

/// A park in the walk's block, after a head whose function ran: the other
/// records run on in the walk's order, and the resume finishes the parked
/// one without reading the head again, so no function of the head runs a
/// second time.
#[test]
fn a_park_in_the_block_resumes_without_reading_the_head_again() {
    let program = "function Go() {
  src-[d:Deals ORDER BY score(d) DESC]-> {
    if d.Name == \"gamma\" {
      await sleep(1h)
    }
    page = fetchUrl(d.Name)
  }
  return 1
}
";
    let parked = drive(&input(program), None);
    assert_eq!(parked.done["result"]["parked"], json!(true), "{}", parked.done);
    assert_eq!(parked.paid, ["beta", "alpha", "delta"], "the walk's order, gamma parked");
    let (_, park) = parked.committed.iter().find(|(method, _)| method == "commitTimerPark").expect("a timer park");
    let mut resumed = input(program);
    resumed["resume"] = json!({ "state": park["state"] });
    let woken = drive(&resumed, None);
    // The leaf's segment ends with its branch: the fan-out's join, and what
    // the other records returned, are the host's to keep.
    assert!(woken.done.get("failed").is_none() && woken.done.get("thrown").is_none(), "{}", woken.done);
    assert_eq!(woken.fetched, Vec::<String>::new(), "the head is not read again");
    assert!(!woken.field_reads.iter().any(|field| field == "Amount" || field == "Value"), "the head's function is not run again: {:?}", woken.field_reads);
}

/// The engine's last line: a function that waits, which the check refuses
/// there, fails the run where it would park, and nothing is committed.
#[test]
fn a_function_that_waits_in_a_walks_order_by_fails_the_run_naming_why() {
    let program = "function later(d: <src-[:Deals]->>) {
  await sleep(1h)
  return d.Amount
}

function Go() {
  ordered = src-[d:Deals ORDER BY later(d)]-> {
    return d.Name
  }
  return ordered
}
";
    let driven = drive(&input(program), None);
    assert!(failure(&driven.done).contains("inside a function a walk's WHERE or ORDER BY calls, where a wait has no place to come back to"), "{}", driven.done);
    assert_eq!(driven.committed, Vec::<(String, Json)>::new());
}

/// A host's suspension address inside such a body, or at the head's own
/// call, is a place the run cannot park: answered as anywhere it cannot.
#[test]
fn a_suspension_address_inside_the_heads_function_is_nowhere_to_park() {
    for address in ["s0.c1.s0", "s0.c1"] {
        let mut suspended = input("function Go() {\n  ordered = src-[d:Deals ORDER BY score(d) DESC]-> {\n    return d.Name\n  }\n  return ordered\n}\n");
        suspended["suspendAt"] = json!([address]);
        let driven = drive(&suspended, None);
        assert!(failure(&driven.done).contains("has nowhere durable to park"), "{address}: {}", driven.done);
        assert_eq!(driven.committed, Vec::<(String, Json)>::new(), "{address}");
    }
}

const PRICED: &str = "function priced(d: <src-[:Deals]->>) {
  page = fetchUrl(d.Name)
  return d.Amount * d.Value
}

function Go() {
  ordered = src-[d:Deals ORDER BY priced(d) DESC]-> {
    return d.Name
  }
  return ordered
}
";

/// The cost cap met by a priced call inside the head's function: as a
/// priced read in a walk's head does, the walk's statement pauses; resumed
/// with more budget it runs again, its finished calls handed back rather
/// than made again, and finishes in the right order.
#[test]
fn a_cost_cap_met_inside_the_heads_function_pauses_the_walks_statement_and_its_resume_finishes() {
    let spend = |prior: f64, cap: f64| json!({ "priorMicrodollars": prior, "capBaselineMicrodollars": prior, "capMicrodollars": cap });
    let mut capped = input(PRICED);
    capped["spend"] = spend(0.0, 2_000_000.0);
    let paused = drive(&capped, None);
    assert_eq!(paused.done["result"]["parked"], json!(true), "{}", paused.done);
    assert_eq!(paused.paid, ["alpha", "beta"]);
    let (_, suspension) = paused.committed.iter().find(|(method, _)| method == "commitSuspension").expect("a suspension");
    assert_eq!(suspension["address"], json!("s0"), "the walk's statement");

    let mut resumed = input(PRICED);
    resumed["spend"] = spend(2_000_000.0, 10_000_000.0);
    resumed["resume"] = json!({ "state": suspension["state"], "reenter": true });
    let finished = drive(&resumed, None);
    assert_eq!(finished.paid, ["gamma", "delta"], "the finished calls are handed back");
    assert_eq!(returned(&finished.done), json!(["beta", "gamma", "alpha", "delta"]), "{}", finished.done);
}

/// `PRICED` paused at its cost cap over `DEALS` (alpha and beta paid), then
/// resumed with more budget while the fake CRM answers `deals`.
fn paused_then_resumed_over(deals: &[(&str, f64, f64)]) -> Driven {
    let spend = |prior: f64, cap: f64| json!({ "priorMicrodollars": prior, "capBaselineMicrodollars": prior, "capMicrodollars": cap });
    let mut capped = input(PRICED);
    capped["spend"] = spend(0.0, 2_000_000.0);
    let paused = drive(&capped, None);
    assert_eq!(paused.paid, ["alpha", "beta"]);
    let (_, suspension) = paused.committed.iter().find(|(method, _)| method == "commitSuspension").expect("a suspension");
    let mut resumed = input(PRICED);
    resumed["spend"] = spend(2_000_000.0, 20_000_000.0);
    resumed["resume"] = json!({ "state": suspension["state"], "reenter": true });
    drive_over(&resumed, deals)
}

/// The walk's read is asked of the module again on the comeback, and the
/// module may answer it in another order: each finished answer goes back
/// to the record it was made for, not to the record now in its place.
#[test]
fn after_a_cost_cap_pause_a_heads_finished_answer_is_used_only_for_its_own_record() {
    let reversed = [DEALS[3], DEALS[2], DEALS[1], DEALS[0]];
    let finished = paused_then_resumed_over(&reversed);
    assert_eq!(finished.fetched.first().map(String::as_str), Some("Deals"), "the walk's read is asked again");
    assert_eq!(finished.paid, ["delta", "gamma"], "alpha's and beta's answers are handed back, to alpha and beta");
    assert_eq!(returned(&finished.done), json!(["beta", "gamma", "alpha", "delta"]), "{}", finished.done);
}

/// A record new since the pause has its call made; a finished answer whose
/// record is gone is used for no other.
#[test]
fn after_a_cost_cap_pause_a_new_record_is_called_and_a_gone_records_answer_is_dropped() {
    let changed = [("epsilon", 1000.0, 1.0), DEALS[1], DEALS[2], DEALS[3]];
    let finished = paused_then_resumed_over(&changed);
    assert_eq!(finished.paid, ["epsilon", "gamma", "delta"], "beta's answer is handed back; alpha's is used for no other");
    assert_eq!(returned(&finished.done), json!(["epsilon", "beta", "gamma", "delta"]), "{}", finished.done);
}

/// A comeback that pauses again keeps every answer still unused for its
/// record: the third segment pays only for the one deal no segment did.
#[test]
fn a_comeback_that_pauses_again_keeps_the_answers_it_did_not_reach() {
    let spend = |prior: f64, cap: f64| json!({ "priorMicrodollars": prior, "capBaselineMicrodollars": prior, "capMicrodollars": cap });
    let mut capped = input(PRICED);
    capped["spend"] = spend(0.0, 2_000_000.0);
    let first = drive(&capped, None);
    let suspension = |driven: &Driven| driven.committed.iter().find(|(method, _)| method == "commitSuspension").expect("a suspension").1["state"].clone();
    let mut again = input(PRICED);
    again["spend"] = spend(2_000_000.0, 1_000_000.0);
    again["resume"] = json!({ "state": suspension(&first), "reenter": true });
    let second = drive_over(&again, &[DEALS[3], DEALS[2], DEALS[1], DEALS[0]]);
    assert_eq!(second.paid, ["delta"]);
    assert_eq!(second.done["result"]["parked"], json!(true), "{}", second.done);
    let mut last = input(PRICED);
    last["spend"] = spend(3_000_000.0, 20_000_000.0);
    last["resume"] = json!({ "state": suspension(&second), "reenter": true });
    let finished = drive(&last, None);
    assert_eq!(finished.paid, ["gamma"]);
    assert_eq!(returned(&finished.done), json!(["beta", "gamma", "alpha", "delta"]), "{}", finished.done);
}

/// A function named in camel case is called in a walk's head by its name.
#[test]
fn a_function_named_in_camel_case_is_called_in_a_walks_order_by() {
    let program = "function scoreOf(d: <src-[:Deals]->>) {
  return d.Amount * d.Value
}

function Go() {
  ordered = src-[d:Deals ORDER BY scoreOf(d) DESC]-> {
    return d.Name
  }
  return ordered
}
";
    let driven = drive(&input(program), None);
    assert_eq!(returned(&driven.done), json!(["beta", "gamma", "alpha", "delta"]), "{}", driven.done);
}

const BY_PLUGIN: &str = "function Go() {
  ordered = src-[d:Deals ORDER BY fetchUrl(d.Name) DESC]-> {
    return d.Name
  }
  return ordered
}
";

/// A plugin in a walk's ORDER BY is called as a declared function is: one
/// record at a time in the walk's order, so the calls go out in that order
/// whatever order the host answers in.
#[test]
fn a_plugin_in_a_walks_order_by_is_called_one_record_at_a_time_in_the_walks_order() {
    let driven = drive_as(&checked_input(BY_PLUGIN), Fake { cancel_at: None, deals: &DEALS, newest_first: true });
    assert_eq!(driven.paid, ["alpha", "beta", "gamma", "delta"]);
    assert_eq!(returned(&driven.done), json!(["gamma", "delta", "beta", "alpha"]), "{}", driven.done);
}

/// A plugin's finished calls in a walk's head are kept as a function's are:
/// a comeback after the cost cap pays only for the records not yet called.
#[test]
fn after_a_cost_cap_pause_a_plugin_in_a_walks_head_is_not_paid_again_for_a_finished_call() {
    let spend = |prior: f64, cap: f64| json!({ "priorMicrodollars": prior, "capBaselineMicrodollars": prior, "capMicrodollars": cap });
    let mut capped = checked_input(BY_PLUGIN);
    capped["spend"] = spend(0.0, 2_000_000.0);
    let paused = drive(&capped, None);
    assert_eq!(paused.done["result"]["parked"], json!(true), "{}", paused.done);
    assert_eq!(paused.paid, ["alpha", "beta"]);
    let (_, suspension) = paused.committed.iter().find(|(method, _)| method == "commitSuspension").expect("a suspension");
    let mut resumed = checked_input(BY_PLUGIN);
    resumed["spend"] = spend(2_000_000.0, 20_000_000.0);
    resumed["resume"] = json!({ "state": suspension["state"], "reenter": true });
    let finished = drive_over(&resumed, &[DEALS[3], DEALS[2], DEALS[1], DEALS[0]]);
    assert_eq!(finished.paid, ["delta", "gamma"]);
    assert_eq!(returned(&finished.done), json!(["gamma", "delta", "beta", "alpha"]), "{}", finished.done);
}

/// The run's call depth holds inside the body.
#[test]
fn the_call_depth_limit_holds_inside_the_heads_function() {
    let program = "function deeper(d: <src-[:Deals]->>) {
  n = deeper(d)
  return n
}

function Go() {
  ordered = src-[d:Deals ORDER BY deeper(d)]-> {
    return d.Name
  }
  return ordered
}
";
    let mut limited = input(program);
    limited["maxCallDepth"] = json!(3);
    let driven = drive(&limited, None);
    assert!(failure(&driven.done).contains("CallDepthExceeded"), "{}", driven.done);
}
