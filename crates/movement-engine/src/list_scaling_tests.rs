//! Work over a list grows with the list, not with its square: counted, not
//! timed. Each guard runs a program at two sizes through the segment wire
//! and holds a count the engine keeps in a test build to a bound linear in
//! the list's length.

use std::cell::RefCell;

use serde_json::{Value as Json, json};

use crate::env;
use crate::executor::{PendingRequest, Step};
use crate::js::Js;

const CATALOG: &str = r#"{"adapters":{"crm":{"constructionArgs":[],"schemas":{"":{
    "positions":{"Deal":{"properties":{"Name":"text","Amount":"number"},"edges":{}}},
    "collections":{"Deals":{"target":"Deal"}},
    "writableRoots":{}}}}},"credentials":{},"plugins":{}}"#;

fn input(body: &str) -> Json {
    json!({
        "entry": "segment", "source": format!("import {{ crm }} from adapters\nsrc = crm()\n\nfunction Go() {{\n{body}}}\n"),
        "languageVersion": movement_parser::version::LANGUAGE_VERSION, "segmentId": "g1", "serves": [],
        "now": "2026-12-27T12:00:00.000Z", "event": null, "movementName": "Go", "recordsReturned": true, "args": [],
        "recording": { "level": "none" }, "catalog": serde_json::from_str::<Json>(CATALOG).unwrap(),
    })
}

/// `deals` records on `Deals`, `Amount` falling as the index rises.
fn deal(i: usize) -> Js {
    let data = env::object_of(vec![("Name", Js::str(format!("Deal {i}"))), ("Amount", Js::Number(((i * 37) % 1000) as f64))]);
    let identity = env::object_of(vec![("kind", Js::str("stable")), ("recordId", Js::str(format!("d{i}"))), ("data", data)]);
    env::object_of(vec![("adapterType", Js::str("crm")), ("recordType", Js::str("Deal")), ("identity", identity)])
}

/// `input` run to its end against a CRM of `deals` records, every request
/// answered in the order it was sent; what the run returned.
fn run(input: &Json, deals: usize) -> Json {
    let positions: RefCell<std::collections::BTreeMap<u64, Js>> = RefCell::default();
    let serve = |request: &PendingRequest| match (request.family, request.method.as_str()) {
        ("check", "program") => json!({ "value": { "diagnostics": [], "stamps": [] } }),
        ("adapters", "resolve") => json!({ "value": { "instance": "i1", "adapterType": "crm", "methods": ["getRelated", "getFieldValue"] } }),
        ("adapters", "call") => {
            let handle = request.args["positionRef"].as_u64().unwrap();
            if let Some(position) = request.args.get("position") {
                positions.borrow_mut().insert(handle, env::decode(position).unwrap());
            }
            let args = env::decode(&request.args["args"]).unwrap();
            let field = crate::unique::get(&args, "fieldId").to_js_string();
            let result = match request.args["method"].as_str().unwrap() {
                "getRelated" => Js::array((0..deals).map(|i| env::object_of(vec![("position", deal(i))])).collect()),
                "getFieldValue" => crate::unique::get(&crate::traverse::position_data(&positions.borrow()[&handle]), &field),
                other => panic!("unexpected {other}"),
            };
            json!({ "value": { "result": env::encode_plain(&result) } })
        }
        _ => json!({}),
    };
    let mut segment = crate::begin(&input.to_string()).unwrap();
    let mut step = segment.start().unwrap();
    let mut outstanding = std::collections::VecDeque::new();
    let done = loop {
        match step {
            Step::Done(done) => break done,
            Step::Pending(pending) => {
                outstanding.extend(pending);
                let request = outstanding.pop_front().expect("a request to answer");
                step = segment.answer(request.id, crate::read_answer(&serve(&request).to_string()).unwrap()).unwrap();
            }
        }
    };
    done["result"].get("returned").cloned().unwrap_or_else(|| panic!("the run returned nothing: {done}"))
}

/// The members a program of `members` numbers works over.
fn numbers(members: usize) -> String {
    format!("  xs = List.repeat(2, {members})\n")
}

/// The earlier answers every member's start read, over a run of `call` on `members` numbers.
fn answers_read(call: &str, members: usize) -> usize {
    crate::collection::ANSWERS_READ.with(|read| read.set(0));
    run(&input(&format!("{}  return {call}\n", numbers(members))), 0);
    crate::collection::ANSWERS_READ.with(|read| read.get())
}

/// A member whose function is handed no carried value reads no other
/// member's answer: it was handed a copy of every earlier one.
#[test]
fn a_member_whose_function_is_handed_no_carried_value_reads_no_other_answer() {
    for call in [
        "map(xs, (x) => x + 1)",
        "filter(xs, (x) => x > 1)",
        "List.indexMap(xs, (x, i) => x + i)",
        "List.map2(xs, xs, (a, b) => a + b)",
        "List.takeWhile(xs, (x) => x > 1)",
        "List.dropWhile(xs, (x) => x > 1)",
        "List.splitWhile(xs, (x) => x > 1)",
        "List.chunk(xs, (x) => x)",
        "List.flatMap(xs, (x) => [x])",
        "Number.sort(xs, (x) => x)",
        "List.groupBy(xs, (x) => \"${x}\")",
        "List.keyBy(List.indexMap(xs, (x, i) => i), (x) => \"${x}\")",
    ] {
        for members in [200, 400] {
            assert_eq!(answers_read(call, members), 0, "{call} over {members}");
        }
    }
}

/// A fold's member reads the one answer before it, not a copy of every
/// earlier one.
#[test]
fn a_fold_member_reads_only_the_answer_before_it() {
    for call in [
        "reduce(xs, (c, x) => c + x, 0)",
        "reduce(xs, (c, x) => c + x)",
        "List.indexFold(xs, (c, x, i) => c + i, 0)",
        "List.mapFold(xs, (c, x) => [c + x, x], 0)",
        "List.reduceRight(xs, (c, x) => c + x, 0)",
        "List.foldUntil(xs, (c, x) => { return { value: c + x, done: false } }, 0)",
        "List.scan(xs, (c, x) => c + x, 0)",
    ] {
        for members in [200, 400] {
            assert!(answers_read(call, members) <= members, "{call} over {members}: {}", answers_read(call, members));
        }
    }
    for members in [200, 400] {
        let range = format!("Number.range(0, {members}, (c, i) => c + i, 0)");
        assert!(answers_read(&range, members) <= members, "{range}");
    }
}

/// The requests and joined futures the segment looked at while a run of
/// `body` against `deals` records ran.
fn passed_over(body: &str, deals: usize) -> usize {
    crate::executor::PASSED_OVER.with(|passed| passed.set(0));
    run(&input(body), deals);
    crate::executor::PASSED_OVER.with(|passed| passed.get())
}

/// An ORDER BY reads every record's key at once. Each answer looked at
/// every request still in flight; now the work stays in proportion to the
/// records.
#[test]
fn a_walk_with_every_read_in_flight_looks_at_each_request_a_few_times() {
    for deals in [200, 400] {
        let passed = passed_over("  return first(src-[d:Deals ORDER BY d.Amount DESC]->.Amount) ?? 0\n", deals);
        assert!(passed <= 8 * deals, "ORDER BY over {deals}: {passed}");
    }
}

/// The origin ids a union looked at to learn whether it held one, while a
/// run of `body` against `deals` records ran.
fn origins_looked_at(body: &str, deals: usize) -> usize {
    crate::env::ORIGINS_LOOKED_AT.with(|looked| looked.set(0));
    run(&input(body), deals);
    crate::env::ORIGINS_LOOKED_AT.with(|looked| looked.get())
}

/// A list read off many records cites each record's origin once. To learn
/// whether it held one already, it looked at every origin it held.
#[test]
fn a_list_read_off_many_records_looks_at_each_origin_a_few_times() {
    for body in [
        "  return first(src-[d:Deals ORDER BY d.Amount DESC]->.Amount) ?? 0\n",
        "  vs = src-[d:Deals]-> { return d.Amount }\n  return count(vs)\n",
    ] {
        for deals in [200, 400] {
            let looked = origins_looked_at(body, deals);
            assert!(looked <= 8 * deals, "{body} over {deals}: {looked}");
        }
    }
}

/// The keys and members a filing looked at, over a run of `call` on `members` numbers.
fn filed_looked_at(call: &str, members: usize) -> usize {
    crate::collection::FILED_LOOKED_AT.with(|looked| looked.set(0));
    run(&input(&format!("  xs = List.indexMap(List.repeat(2, {members}), (x, i) => i)\n  return count(Dict.keys({call}))\n")), 0);
    crate::collection::FILED_LOOKED_AT.with(|looked| looked.get())
}

/// Filing a member under its key looks the key up once. It looked through
/// every key filed before it, and a group copied all its members to take one more.
#[test]
fn filing_a_member_looks_its_key_up_once() {
    for call in ["List.groupBy(xs, (x) => \"${x}\")", "List.groupBy(xs, (x) => \"one\")", "List.keyBy(xs, (x) => \"${x}\")"] {
        for members in [200, 400] {
            let looked = filed_looked_at(call, members);
            assert!(looked <= 2 * members, "{call} over {members}: {looked}");
        }
    }
}

/// The most members' answers one op held once its members had all run,
/// over a run of `call` on `members` numbers.
fn answers_held(call: &str, members: usize) -> usize {
    crate::collection::ANSWERS_HELD.with(|held| held.set(0));
    run(&input(&format!("{}  return count([{call}])\n", numbers(members))), 0);
    crate::collection::ANSWERS_HELD.with(|held| held.get())
}

/// A fold whose answer is its last carried value holds that one value, not
/// every value carried on the way: a fold building a list held each list
/// it built.
#[test]
fn a_fold_whose_answer_is_its_last_carried_value_holds_only_that_value() {
    for call in [
        "reduce(xs, (acc, x) => List.compact(acc, x), [0])",
        "reduce(xs, (acc, x) => acc + x)",
        "List.indexFold(xs, (acc, x, i) => List.compact(acc, i), [])",
        "List.reduceRight(xs, (acc, x) => List.compact(acc, x), [])",
        "List.foldUntil(xs, (acc, x) => { return { value: List.compact(acc, x), done: false } }, [])",
        "Number.range(0, count(xs), (acc, i) => List.compact(acc, i), [])",
    ] {
        for members in [200, 400] {
            assert_eq!(answers_held(call, members), 1, "{call} over {members}");
        }
    }
}
