//! A package's member (`web.ping`) is a function's name where a function
//! is handed: an arm of a combinator, and the function a list operation
//! runs, in a statement and inside an expression.
//!
//!   cargo test -p listen-fire-parser --test package_member_arm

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

fn arm_names(combinator: &Value) -> Vec<Value> {
    combinator["arms"]["arms"].as_array().unwrap().iter().map(|arm| arm.get("name").cloned().unwrap_or(Value::Null)).collect()
}

#[test]
fn a_package_member_is_a_combinators_arm() {
    let tree = statements("r = all(web.ping)\n");
    assert_eq!(arm_names(&tree[0]["value"]["combinator"]), [json!("web.ping")], "{}", tree[0]);
    let tree = statements("r = race(web.ping, () => { return 1 }, f)\n");
    assert_eq!(arm_names(&tree[0]["value"]["combinator"]), [json!("web.ping"), Value::Null, json!("f")], "{}", tree[0]);
    let tree = statements("r = await all(web.ping)\nall(web.ping)\n");
    assert_eq!(arm_names(&tree[0]["value"]["await"]["source"]["combinator"]), [json!("web.ping")], "{}", tree[0]);
    assert_eq!(arm_names(&tree[1]["combinator"]), [json!("web.ping")], "{}", tree[1]);
    let tree = statements("r = all([web.ping, f])\n");
    assert_eq!(arm_names(&tree[0]["value"]["combinator"]), [json!("web.ping"), json!("f")], "{}", tree[0]);
}

#[test]
fn an_arm_that_calls_its_package_member_is_told_to_hand_the_function() {
    assert_eq!(
        refused("r = all(web.ping())\n"),
        "'web.ping(…)' CALLS the function here; 'all' is given the function itself, so it can call it. Write 'web.ping', or wrap the call: `() => { web.ping(…) }`"
    );
}

#[test]
fn an_arm_is_one_member_deep() {
    assert!(refused("r = all(web.ping.more)\n").starts_with("Expected ',' between arms"), "{}", refused("r = all(web.ping.more)\n"));
}

#[test]
fn a_package_member_is_a_list_operations_function_in_a_statement_and_inside_an_expression() {
    let tree = statements("m = map(xs, web.fetchUrl)\nn = count(map(xs, web.fetchUrl))\n");
    assert_eq!(tree[0]["value"]["call"]["args"][1]["expr"]["raw"], json!("web.fetchUrl"), "{}", tree[0]);
    assert!(tree[1]["value"].to_string().contains("map(xs, web.fetchUrl)"), "{}", tree[1]);
}
