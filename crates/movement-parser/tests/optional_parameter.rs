//! `name?: <T>` on a function's, a closure's or a function type's last
//! parameter: the caller may leave it out.
//!
//!   cargo test -p listen-fire-parser --test optional_parameter

use serde::Deserialize;
use serde_json::{Value, json};

fn statements(source: &str) -> Value {
    let program = movement_parser::stmt::parse_program(source, false).unwrap_or_else(|e| panic!("{source}: {}", e.message));
    serde_json::to_value(&program.statements).unwrap()
}

fn refused(source: &str) -> String {
    match movement_parser::stmt::parse_program(source, false) {
        Ok(_) => panic!("{source} parsed"),
        Err(refusal) => refusal.message,
    }
}

fn optional_flags(params: &Value) -> Vec<bool> {
    params.as_array().unwrap().iter().map(|p| p.get("optional") == Some(&json!(true))).collect()
}

#[test]
fn a_function_s_last_parameter_may_be_optional() {
    let tree = statements("function f(a: <text>, o?: <{ k?: text }>) {\n  return a\n}\n");
    assert_eq!(optional_flags(&tree[0]["params"]), [false, true], "{}", tree[0]);
    assert_eq!(tree[0]["params"][1]["type"]["kind"], "record");
}

#[test]
fn a_closure_s_last_parameter_may_be_optional() {
    let tree = statements("g = (x, y?) => x\n");
    let closure = &tree[0]["value"]["closure"];
    assert_eq!(optional_flags(&closure["params"]), [false, true], "{}", tree[0]);
    assert!(closure["params"][1].get("type").is_none());
}

#[test]
fn a_function_type_s_last_parameter_may_be_optional() {
    let tree = statements("function f(g: <(t: <text>, o?: <number>) => <text>>) {\n  return g\n}\n");
    let closure = &tree[0]["params"][0]["type"];
    assert_eq!(closure["kind"], "closure", "{}", tree[0]);
    assert_eq!(optional_flags(&closure["params"]), [false, true]);
}

#[test]
fn only_the_last_parameter_may_be_optional() {
    assert_eq!(
        refused("function f(a?: <text>, b: <text>) {\n  return a\n}\n"),
        "Only the last parameter may be optional ('?'): 'a' comes before 'b'"
    );
    assert_eq!(refused("g = (a?, b?) => 1\n"), "Only the last parameter may be optional ('?'): 'a' comes before 'b'");
}

#[test]
fn a_question_mark_in_a_parenthesised_expression_is_not_a_parameter() {
    statements("h = (a ?? b)\n");
}

#[derive(Deserialize)]
struct Record {
    source: String,
}

/// The flag is written only where it is set, so a program with no `?`
/// serialises as it did before the flag existed.
#[test]
fn a_program_with_no_question_mark_has_no_optional_flag_anywhere() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/programs_v5.json");
    let text = std::fs::read_to_string(path).unwrap();
    let mut params_seen = 0usize;
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let record: Record = serde_json::from_str(line).unwrap();
        let program = movement_parser::parse_program(&record.source).unwrap();
        params_seen += count_params_without_flag(&serde_json::to_value(&program).unwrap());
    }
    assert!(params_seen > 100, "only {params_seen} parameters seen");
}

fn count_params_without_flag(value: &Value) -> usize {
    match value {
        Value::Object(map) => map
            .iter()
            .map(|(key, v)| {
                let own = match (key.as_str(), v) {
                    ("params", Value::Array(items)) => {
                        assert!(items.iter().all(|p| p.get("optional").is_none()), "{v}");
                        items.len()
                    }
                    _ => 0,
                };
                own + count_params_without_flag(v)
            })
            .sum(),
        Value::Array(items) => items.iter().map(count_params_without_flag).sum(),
        _ => 0,
    }
}

fn closure_of(source: &str) -> Value {
    let tree = statements(source);
    tree[0]["value"]["closure"].clone()
}

#[test]
fn a_closure_s_typed_last_parameter_may_be_optional() {
    let closure = closure_of("g = (a: <text>, o?: <number>) => { return 1 }\n");
    assert_eq!(optional_flags(&closure["params"]), [false, true], "{closure}");
    assert_eq!(closure["params"][1]["type"]["graph"], "number", "{closure}");
}

#[test]
fn a_closure_s_optional_parameter_may_be_a_record_type() {
    let closure = closure_of("g = (a: <text>, o?: <{ k?: text }>) => { return 1 }\n");
    assert_eq!(optional_flags(&closure["params"]), [false, true], "{closure}");
    assert_eq!(closure["params"][1]["type"]["kind"], "record", "{closure}");
}

#[test]
fn a_typed_optional_closure_handed_in_place_as_an_argument() {
    let source = "ys = map(xs, (x: <number>, o?: <number>) => x)\n";
    let tree = statements(source);
    assert!(tree.to_string().contains("\"optional\":true"), "{tree}");
}

#[test]
fn a_typed_closure_refuses_an_optional_parameter_that_is_not_last() {
    assert_eq!(
        refused("g = (a?: <text>, b: <text>) => 1\n"),
        "Only the last parameter may be optional ('?'): 'a' comes before 'b'"
    );
}

#[test]
fn the_set_if_empty_marker_in_a_write_is_still_read() {
    let tree = statements("function f(c: <text>) {\n  write deduped-[:companies]-> { name: c, website ?: c }\n}\n");
    assert!(tree.to_string().contains("fill") || tree.to_string().contains("Fill") || tree.to_string().contains("?:"), "{tree}");
}

#[test]
fn the_set_if_empty_marker_is_refused_in_expression_text_and_a_graph_literal() {
    assert!(refused("h = (a ?: b)\n").contains("set-if-empty"));
    assert!(refused("h = graph<G> { a ?: 1 }\n").contains("merges into"));
}

#[test]
fn a_choice_and_a_fallback_before_an_arrow_are_not_parameters() {
    statements("h = (a ?? b)\n");
    statements("h = (x ? y : z)\n");
    statements("h = map(xs, (x) => (x ? 1 : 2))\n");
    statements("h = map(xs, (x) => x ?? 2)\n");
}

// A closure inside expression text is read by the expression grammar, not the
// statement grammar: the same `?` must mean the same there.

fn expression(text: &str) -> Value {
    movement_parser::parse_expression(text).unwrap_or_else(|e| panic!("{text}: {}", e["message"]))
}

fn expression_refusal(text: &str) -> String {
    match movement_parser::parse_expression(text) {
        Ok(tree) => panic!("{text} parsed: {tree}"),
        Err(refusal) => refusal["message"].as_str().unwrap().to_string(),
    }
}

fn closure_params(tree: &Value) -> Value {
    fn find(value: &Value) -> Option<Value> {
        match value {
            Value::Object(map) => {
                if map.get("kind") == Some(&json!("closure")) {
                    return map.get("params").cloned();
                }
                map.values().find_map(find)
            }
            Value::Array(items) => items.iter().find_map(find),
            _ => None,
        }
    }
    find(tree).unwrap_or_else(|| panic!("no closure in {tree}"))
}

#[test]
fn plain_closures_parse_in_expression_text_as_a_control() {
    for text in ["len(map(xs, (x, o) => x))", "len(map(xs, (x: <number>, o: <number>) => x))"] {
        let tree = expression(text);
        assert_eq!(closure_params(&tree).as_array().unwrap().len(), 2, "{tree}");
    }
}

#[test]
fn an_untyped_optional_last_parameter_parses_in_expression_text() {
    let tree = expression("len(map(xs, (x, o?) => x))");
    assert_eq!(optional_flags(&closure_params(&tree)), [false, true], "{tree}");
}

#[test]
fn a_typed_optional_last_parameter_parses_in_expression_text() {
    let tree = expression("len(map(xs, (x: <number>, o?: <number>) => x))");
    assert_eq!(optional_flags(&closure_params(&tree)), [false, true], "{tree}");
    assert!(closure_params(&tree)[1].get("type").is_some(), "{tree}");
}

#[test]
fn an_optional_parameter_that_is_not_last_is_refused_in_expression_text() {
    assert_eq!(
        expression_refusal("len(map(xs, (a?, b) => a))"),
        "Only the last parameter may be optional ('?'): 'a' comes before 'b'"
    );
}

#[test]
fn the_write_marker_spelled_before_an_arrow_is_still_refused() {
    refused("h = (a ?: b) => 1\n");
}

#[test]
fn a_closure_with_an_optional_parameter_nested_in_a_statement_s_expression_parses() {
    for source in ["n = len(map(xs, (x, o?) => x))\n", "n = len(map(xs, (x: <number>, o?: <number>) => x))\n"] {
        let tree = statements(source);
        assert!(tree.to_string().contains("\"optional\":true"), "{source}: {tree}");
    }
}
