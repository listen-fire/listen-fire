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
