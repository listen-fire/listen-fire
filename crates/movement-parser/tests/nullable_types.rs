//! `<number | null>`: a declared type that says the value may be absent, on
//! a parameter, a return (of a function or a closure) and a typed variable.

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

#[test]
fn a_function_s_parameter_and_return_may_say_or_absent() {
    let tree = statements("function f(n: <number | null>, s: <Thesis | null>, c: <crm-[:Companies]-> | null>): <number | null> {\n  return n\n}\n");
    let function = &tree[0];
    for at in 0..3 {
        assert_eq!(function["params"][at]["type"]["nullable"], json!(true), "{function}");
    }
    assert_eq!(function["params"][0]["type"]["graph"], "number");
    assert_eq!(function["params"][1]["type"]["graph"], "Thesis");
    assert_eq!(
        (function["params"][2]["type"]["graph"].as_str(), function["params"][2]["type"]["hopsRaw"].as_str()),
        (Some("crm"), Some("-[:Companies]->"))
    );
    assert_eq!(function["returnType"]["nullable"], json!(true), "{function}");
    let record_return = statements("function g(): <crm-[:Companies]-> | null> {\n  return null\n}\n");
    assert_eq!(record_return[0]["returnType"]["nullable"], json!(true));
}

#[test]
fn a_closure_s_parameter_and_return_may_say_or_absent() {
    let tree = statements("ys = map(xs, (x: <number | null>): <Thesis | null> => x)\n");
    let text = tree.to_string();
    let closure = find_closure(&tree[0]).unwrap_or_else(|| panic!("no closure in {text}"));
    assert_eq!(closure["params"][0]["type"]["nullable"], json!(true), "{closure}");
    assert_eq!(closure["returnType"]["nullable"], json!(true), "{closure}");
}

fn find_closure(value: &Value) -> Option<&Value> {
    if value.get("params").is_some() && value.get("body").is_some() {
        return Some(value);
    }
    match value {
        Value::Object(map) => map.values().find_map(find_closure),
        Value::Array(items) => items.iter().find_map(find_closure),
        _ => None,
    }
}

#[test]
fn a_typed_variable_may_say_or_absent() {
    let tree = statements("s: <Thesis | null> = null\nw: <crm-[:Companies]-> | null> = x\nt: <crm-[:Company]->.Stage | null> = y\n");
    assert_eq!(tree[0]["type"]["nullable"], json!(true), "{tree}");
    assert_eq!(tree[1]["type"]["nullable"], json!(true), "{tree}");
    assert_eq!(tree[2]["type"]["nullable"], json!(true), "{tree}");
    assert_eq!(tree[2]["type"]["field"], "Stage");
}

/// A type without the bar serialises as it did before: no `nullable` member.
#[test]
fn a_type_without_the_bar_has_no_nullable_member() {
    let tree = statements("function f(n: <number>, c: <crm-[:Companies]->>): <text> {\n  return \"a\"\n}\ns: <crm-[:Company]->.Stage> = y\n");
    assert!(tree[0]["params"][0]["type"].get("nullable").is_none(), "{tree}");
    assert!(tree[0]["params"][1]["type"].get("nullable").is_none(), "{tree}");
    assert!(tree[0]["returnType"].get("nullable").is_none(), "{tree}");
    assert!(tree[1]["type"].get("nullable").is_none(), "{tree}");
}

#[test]
fn a_list_is_never_absent() {
    for source in ["function f(xs: <text[] | null>) {\n}\n", "s: <text[] | null> = []\n", "function f(): <Thesis[] | null> {\n  return []\n}\n"] {
        let message = refused(source);
        assert!(message.contains("A list is never absent") && message.contains("empty list"), "{source}: {message}");
    }
}

#[test]
fn an_inline_record_a_brand_and_a_closure_type_do_not_take_or_absent() {
    let record = refused("function f(r: <{ a: text } | null>) {\n}\n");
    assert!(record.contains("not in this release") && record.contains("key?:") && record.contains("<crm-[:Companies]-> | null>"), "{record}");
    let branded = refused("function f(r: <text & Brand<\"email\"> | null>) {\n}\n");
    assert!(branded.contains("not in this release"), "{branded}");
    let closure = refused("function f(r: <(c: <text>) => <text> | null>) {\n}\n");
    assert!(closure.contains("not in this release"), "{closure}");
}

#[test]
fn a_union_of_records_does_not_take_or_absent() {
    let message = refused("s: <crm-[:A]-> | crm-[:B]-> | null> = x");
    assert!(message.contains("not in this release") && message.contains("<crm-[:A]-> | null>"), "{message}");
}

#[test]
fn only_null_follows_the_bar_once() {
    let alone = refused("function f(n: <null>) {\n}\n");
    assert!(alone.contains("'null' is not a type on its own") && alone.contains("<number | null>") && !alone.contains("only marks"), "{alone}");
    assert!(refused("s: <crm-[:Company]->.Stage | absent> = y\n").contains("'null' is the spelling"));
    assert!(refused("function f(n: <number | null | null>) {\n}\n").contains("one '| null'"));
}

/// Where a type is written outside the three places, `| null` stays refused.
#[test]
fn a_listen_target_still_refuses_or_absent() {
    let message = refused("listen to hooks-[:Requests]-><Payment | null> fire f\n");
    assert!(message.contains("| null"), "{message}");
}

#[test]
fn a_bar_inside_a_record_type_says_to_write_a_key_that_may_be_left_out() {
    let message = refused("function f(x: <{ a: number | null }>) {\n}\n");
    assert!(message.contains("a?: …"), "{message}");
}

#[test]
fn undefined_after_the_bar_says_absent_is_written_null() {
    for source in ["function f(n: <number | undefined>) {\n}\n", "s: <crm-[:Company]->.Stage | undefined> = y\n", "function f(n: <crm-[:A]-> | undefined>) {\n}\n"] {
        let message = refused(source);
        assert!(message.contains("'null' is the spelling") && message.contains("undefined"), "{source}: {message}");
    }
}
