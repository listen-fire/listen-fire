//! The list built ins that take a function, at their edges: each answer as
//! the plan's table gives it for an empty list, no match and every match.
//! The checker's word is not asked here (the host answers the check with no
//! findings), so these hold the engine alone.

use serde_json::{Value as Json, json};

use crate::executor::Step;

const CATALOG: &str = r#"{"adapters":{},"credentials":{},"plugins":{}}"#;

/// A returned value as plain JSON: the wire's tagged lists and dicts
/// (`["l", […]]`, `["o", [[key, value], …]]`) unwrapped, a whole number as one.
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

/// What `Go` answers, or the whole finished segment where it fails.
fn ran(body: &str) -> Json {
    let source = format!("function Go() {{\n  none = List.take([1], 0)\n  return {body}\n}}\n");
    let input = json!({
        "entry": "segment", "source": source, "languageVersion": movement_parser::version::LANGUAGE_VERSION, "segmentId": "g1", "serves": [],
        "now": "2026-12-23T12:00:00.000Z", "event": null, "movementName": "Go", "recordsReturned": true, "args": [],
        "recording": { "level": "none" }, "catalog": serde_json::from_str::<Json>(CATALOG).unwrap(),
    });
    let mut segment = crate::begin(&input.to_string()).unwrap();
    let mut step = segment.start().unwrap();
    let mut outstanding = std::collections::VecDeque::new();
    loop {
        match step {
            Step::Done(done) => return done["result"].get("returned").map(plain).unwrap_or(done),
            Step::Pending(pending) => {
                outstanding.extend(pending);
                let request = outstanding.pop_front().expect("a request to answer");
                let value = match (request.family, request.method.as_str()) {
                    ("check", "program") => json!({ "value": { "diagnostics": [], "stamps": [] } }),
                    ("control.cancel", _) => json!({ "value": false }),
                    ("trace", "append") => json!({}),
                    other => panic!("unexpected {other:?}"),
                };
                let answer = crate::read_answer(&value.to_string()).unwrap();
                step = segment.answer(request.id, answer).unwrap();
            }
        }
    }
}

#[test]
fn each_answers_at_its_edges() {
    for (body, answer) in [
        ("List.indexMap(none, (x, i) => i)", json!([])),
        ("List.indexMap([\"a\", \"b\"], (x, i) => i)", json!([0, 1])),
        ("List.indexFold(none, (carried, x, i) => carried + i, 3)", json!(3)),
        ("List.map2([1, 2, 3], [10, 20], (x, y) => x + y)", json!([11, 22])),
        ("List.map2([1, 2], none, (x, y) => x)", json!([])),
        ("List.mapFold([1, 2], (carried, x) => [carried + x, carried * 10], 0)", json!([3, [0, 10]])),
        ("List.reduceRight([\"a\", \"b\", \"c\"], (carried, x) => \"${carried}${x}\", \"\")", json!("cba")),
        ("List.foldUntil([1, 2, 3], (carried, x) => { return { value: carried + x, done: x == 2 } }, 0)", json!(3)),
        ("List.scan([1, 2, 3], (carried, x) => carried * x, 1)", json!([1, 2, 6])),
        ("List.takeWhile(none, (x) => true)", json!([])),
        ("List.takeWhile([1, 2], (x) => true)", json!([1, 2])),
        ("List.takeWhile([1, 2], (x) => false)", json!([])),
        ("List.dropWhile([1, 2], (x) => false)", json!([1, 2])),
        ("List.splitWhile([1, 2], (x) => true)", json!([[1, 2], []])),
        ("List.splitWhile(none, (x) => true)", json!([[], []])),
        ("List.chunk([\"a\", \"a\", \"b\", \"a\"], (x) => x)", json!([["a", "a"], ["b"], ["a"]])),
        ("List.flatMap([1, 2], (x) => x == 1 ? null : [x, x])", json!([2, 2])),
        ("List.flatMap([[1], [2, 3]], (x) => x)", json!([1, 2, 3])),
        ("reduce([4], (carried, x) => carried + x)", json!(4)),
        ("reduce([1, 2, 3], (carried, x) => carried - x)", json!(-4)),
        ("reduce(none, (carried, x) => carried + x)", json!(null)),
        ("Number.range(0, 3, (carried, n) => [...carried, n], [])", json!([0, 1, 2])),
        ("Number.range(2, -1, (carried, n) => [...carried, n], [])", json!([2, 1, 0])),
        ("Number.range(5, 5, (carried, n) => carried + 1, 0)", json!(0)),
    ] {
        assert_eq!(ran(body), answer, "{body}");
    }
}

#[test]
fn a_range_end_with_a_fraction_fails_the_run_naming_it() {
    let done = ran("Number.range(0, 1.5, (carried, n) => carried + n, 0)").to_string();
    assert!(done.contains("Number.range's to must be a whole number, and this is 1.5"), "{done}");
}

#[test]
fn a_fold_that_is_done_calls_its_function_on_no_member_after() {
    let body = "List.foldUntil([1, 2, 3], (carried, x) => {\n    if (x == 3) {\n      fail(\"called on 3\")\n    }\n    return { value: x, done: x == 2 }\n  }, 0)";
    assert_eq!(ran(body), json!(2));
    let body = "List.dropWhile([1, 2, 3], (x) => {\n    if (x == 3) {\n      fail(\"called on 3\")\n    }\n    return x < 2\n  })";
    assert_eq!(ran(body), json!([2, 3]));
}
