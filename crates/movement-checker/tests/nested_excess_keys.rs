//! A key the declared record type does not name is refused only on a record
//! WRITTEN IN PLACE, at any depth of what is written (a member of a record or
//! of a list written in place), as TypeScript's excess property check refuses
//! a fresh literal. A record that reaches the place through a name is never
//! refused for such a key, at any depth, handed whole or placed as a member of
//! something written in place: it is judged by its type, which must still
//! hold every required key, each of a fitting type. 0.18.0 refused a named
//! record's extra key below the top only because it compared nested values by
//! exact equality. An open record takes any keys. A list of lists of records
//! fits member by member.

#[path = "support/sides.rs"]
mod sides;

use movement_checker::{CheckOptions, check_source};
use movement_parser::catalog::types::CatalogSnapshot;
use serde_json::json;

fn catalog() -> CatalogSnapshot {
    let shaped = |shape: serde_json::Value| json!({ "kind": "dict", "of": "json", "shape": shape });
    let pure = |name: &str, arg: serde_json::Value| {
        json!({ "args": ["r"], "priced": false, "requiredArgs": ["r"], "argTypes": { "r": arg }, "effects": {}, "output": { "kind": "value", "type": "number" }, "package": "@acme/rules", "name": name, "pure": true })
    };
    let catalog = json!({
        "adapters": {},
        "credentials": {},
        "plugins": {
            "@acme/rules/place": pure("place", shaped(json!({ "at": shaped(json!({ "qty": "number" })) }))),
            "@acme/rules/open": pure("open", json!({ "kind": "dict", "of": "json" })),
            "@acme/rules/meta": pure("meta", shaped(json!({ "meta": { "kind": "dict", "of": "json" } }))),
            "@acme/rules/either": pure("either", shaped(json!({ "at": { "kind": "union", "of": [shaped(json!({ "x": "number" })), shaped(json!({ "z": "number" }))] } }))),
            "@acme/rules/pick": pure("pick", json!({ "kind": "union", "of": [shaped(json!({ "x": "number" })), shaped(json!({ "z": "number" }))] })),
            "@acme/rules/bag": pure("bag", json!({ "kind": "dict", "of": shaped(json!({ "qty": "number" })) }))
        }
    });
    CatalogSnapshot::load(&catalog.to_string()).unwrap()
}

/// The errors `source` is told, each as its code and its words.
fn errors(source: &str) -> Vec<String> {
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    let found = check_source(source, &catalog(), options).unwrap_or_else(|e| panic!("{source}: {e:?}"));
    found
        .into_iter()
        .filter(|d| d.is_error())
        .inspect(|d| sides::sides_differ(&d.code, &d.message))
        .map(|d| format!("{} {}", d.code, d.message))
        .collect()
}

const PRELUDE: &str = "import { `@acme/rules` as r } from plugins\n";

/// `value` handed to `f(v: <ty>)` three ways: written in the call, bound to
/// a name first, and given to a typed variable.
fn three_ways(ty: &str, value: &str) -> [Vec<String>; 3] {
    let f = format!("function f(v: {ty}): <number> {{\n  return 1\n}}\n");
    [
        errors(&format!("{PRELUDE}{f}function g(n: <number>): <number> {{\n  return f({value})\n}}\n")),
        errors(&format!("{PRELUDE}{f}function g(n: <number>): <number> {{\n  x = {value}\n  return f(x)\n}}\n")),
        errors(&format!("{PRELUDE}function g(n: <number>): <number> {{\n  x: {ty} = {value}\n  return 1\n}}\n")),
    ]
}

fn clean_three_ways(ty: &str, value: &str) {
    let none: [Vec<String>; 3] = Default::default();
    assert_eq!(three_ways(ty, value), none, "{value} for {ty}");
}

/// Written in the call and given to a typed variable, `value` is told one
/// refusal ending with `ends`, under the place's code; bound to a name
/// first, it is taken.
fn refused_in_place(ty: &str, value: &str, ends: &str) {
    let [in_place, named, typed] = three_ways(ty, value);
    for (told, code, this) in [(&in_place, "MOV_CALL_ARG_TYPE", "this argument"), (&typed, "MOV_BINDING_TYPE", "this")] {
        assert_eq!(told.len(), 1, "{value} for {ty}: {told:?}");
        assert!(told[0].starts_with(code), "{told:?}");
        let ends = ends.replace("{this}", this);
        assert!(told[0].ends_with(&ends), "{value} for {ty}: {told:?}, wanted the end {ends}");
    }
    assert_eq!(named, Vec::<String>::new(), "{value} for {ty}, bound to a name");
}

/// The one refusal `source`'s body is told, under `MOV_CALL_ARG_TYPE`.
fn one_refusal(told: Vec<String>) -> String {
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].starts_with("MOV_CALL_ARG_TYPE"), "{told:?}");
    told.into_iter().next().unwrap_or_default()
}

fn body(body: &str) -> Vec<String> {
    errors(&format!("{PRELUDE}function g(n: <number>): <number> {{\n{body}\n}}\n"))
}

const AT: &str = "function f(v: <{ at: { qty: number } }>): <number> {\n  return 1\n}\n";

#[test]
fn a_record_in_a_record_is_refused_for_a_key_its_type_lacks() {
    let ty = "<{ at: { qty: number } }>";
    refused_in_place(ty, "{ at: { qty: 1, qtty: 2 } }", ", and the record at '.at' in {this} has no key 'qtty' — did you mean 'qty'?");
    clean_three_ways(ty, "{ at: { qty: 1 } }");
}

#[test]
fn a_record_in_a_list_in_a_record_is_refused_for_a_key_its_type_lacks() {
    let ty = "<{ items: { sku: text, qty: number }[] }>";
    refused_in_place(ty, "{ items: [{ sku: \"a\", qty: 1, qtty: 2 }] }", ", and the record at '.items[…]' in {this} has no key 'qtty' — did you mean 'qty'?");
    refused_in_place(ty, "{ items: [{ sku: \"a\", qty: 1 }, { sku: \"b\", qty: 2, note: \"x\" }] }", ", and the record at '.items[…]' in {this} has no key 'note'");
    clean_three_ways(ty, "{ items: [{ sku: \"a\", qty: 1 }, { sku: \"b\", qty: n }] }");
}

#[test]
fn three_levels_down_a_key_the_type_lacks_is_refused() {
    let ty = "<{ a: { b: { c: number } } }>";
    refused_in_place(ty, "{ a: { b: { c: 1, cc: 2 } } }", ", and the record at '.a.b' in {this} has no key 'cc' — did you mean 'c'?");
    clean_three_ways(ty, "{ a: { b: { c: 1 } } }");
    let ty = "<{ a: { b: { c: number }[] }[] }>";
    refused_in_place(ty, "{ a: [{ b: [{ c: 1, d: 2 }] }] }", ", and the record at '.a[…].b[…]' in {this} has no key 'd' — did you mean 'c'?");
    clean_three_ways(ty, "{ a: [{ b: [{ c: 1 }] }] }");
}

// The four ways a record reaches the place through a name, each with one
// key its declared type does not name, are taken. 0.18.0 took A and refused
// B, C and D, because it compared a value below the top by exact equality.

#[test]
fn a_named_record_handed_whole_is_taken_with_a_key_its_type_lacks() {
    let ty = "<{ qty: number }>";
    let [in_place, named, typed] = three_ways(ty, "{ qty: 1, qtty: 2 }");
    assert_eq!(in_place.len(), 1, "{in_place:?}");
    assert!(in_place[0].ends_with("(argument 1), which has no key 'qtty' — did you mean 'qty'?"), "{in_place:?}");
    assert_eq!(named, Vec::<String>::new());
    assert_eq!(typed.len(), 1, "{typed:?}");
}

#[test]
fn a_named_record_whose_member_holds_a_key_its_type_lacks_is_taken() {
    let f = AT;
    assert_eq!(errors(&format!("{PRELUDE}{f}function g(n: <number>): <number> {{\n  o = {{ at: {{ qty: 1, qtty: 2 }} }}\n  return f(o)\n}}\n")), Vec::<String>::new());
}

#[test]
fn a_named_record_placed_in_a_record_written_in_place_is_taken_with_a_key_its_type_lacks() {
    let f = AT;
    assert_eq!(errors(&format!("{PRELUDE}{f}function g(n: <number>): <number> {{\n  at = {{ qty: 1, qtty: 2 }}\n  return f({{ at: at }})\n}}\n")), Vec::<String>::new());
}

#[test]
fn a_named_value_must_still_hold_every_required_key_of_a_fitting_type() {
    let f = AT;
    let call = |bind: &str, call: &str| errors(&format!("{PRELUDE}{f}function g(n: <number>): <number> {{\n  {bind}\n  return f({call})\n}}\n"));
    // B: the named record's member is missing 'qty', or holds it as text.
    for (bind, given) in [("o = { at: { qtty: 2 } }", "{ qtty: number }"), ("o = { at: { qty: \"1\", qtty: 2 } }", "{ qty: text, qtty: number }")] {
        let told = one_refusal(call(bind, "o"));
        assert!(told.ends_with(&format!(", and its key 'at' takes {{ qty: number }}, but the value given for it is {given}")), "{told}");
    }
    // D: the same, the named record placed in a record written in place.
    for (bind, given) in [("at = { qtty: 2 }", "{ qtty: number }"), ("at = { qty: \"1\", qtty: 2 }", "{ qty: text, qtty: number }")] {
        let told = one_refusal(call(bind, "{ at: at }"));
        assert!(told.ends_with(&format!(", and its key 'at' takes {{ qty: number }}, but the value given for it is {given}")), "{told}");
    }
    // A: the named record handed whole.
    let q = "function q(v: <{ qty: number }>): <number> {\n  return 1\n}\n";
    let whole = |bind: &str| errors(&format!("{PRELUDE}{q}function g(n: <number>): <number> {{\n  {bind}\n  return q(x)\n}}\n"));
    assert!(one_refusal(whole("x = { qtty: 2 }")).ends_with("(argument 1), but this argument is missing the key 'qty'"));
    assert!(one_refusal(whole("x = { qty: \"1\", qtty: 2 }")).ends_with(", and its key 'qty' takes number, but the value given for it is text"));
}

#[test]
fn a_conditional_or_a_call_as_a_member_of_a_record_written_in_place_is_judged_by_its_type() {
    let h = "function h(n: <number>): <{ qty: number, qtty: number }> {\n  return { qty: n, qtty: n }\n}\n";
    let f = AT;
    let call = |member: &str| errors(&format!("{PRELUDE}{f}{h}function g(n: <number>): <number> {{\n  return f({{ at: {member} }})\n}}\n"));
    assert_eq!(call("h(n)"), Vec::<String>::new());
    // A record written in a branch is walked (below); a conditional's type
    // alone must still give 'qty' a number.
    assert!(!call("n > 0 ? { qtty: 2 } : { qty: 2 }").is_empty());
}

#[test]
fn a_list_of_lists_of_records_fits_member_by_member() {
    let ty = "<{ sku: text, qty: number }[][]>";
    clean_three_ways(ty, "[[{ sku: \"a\", qty: 1 }], [{ sku: \"b\", qty: n }]]");
    clean_three_ways(ty, "[[{ sku: \"a\", qty: 1 }], []]");
    let [in_place, named, typed] = three_ways(ty, "[[{ sku: \"a\", qty: 1 }], [], [{ sku: \"b\", qty: \"2\" }]]");
    for told in [&in_place, &named, &typed] {
        assert_eq!(told.len(), 1, "{told:?}");
        assert!(told[0].ends_with("and a member's key 'qty' takes number, but the value given for it is text"), "{told:?}");
    }
    refused_in_place(ty, "[[{ sku: \"a\", qty: 1, qtty: 2 }]]", ", whose members have no key 'qtty' — did you mean 'qty'?");
}

#[test]
fn an_open_record_takes_any_keys_at_any_depth() {
    let body = |call: &str| errors(&format!("{PRELUDE}function g(n: <number>): <number> {{\n  return {call}\n}}\n"));
    for call in ["r.open({ a: { b: 1, c: { d: 2, e: [{ f: 3 }] } } })", "r.meta({ meta: { a: 1, b: { c: [{ d: 2 }] } } })"] {
        assert_eq!(body(call), Vec::<String>::new(), "{call}");
    }
    let f = "function j(v: <{ meta: json }>): <number> {\n  return 1\n}\n";
    assert_eq!(errors(&format!("{PRELUDE}{f}function g(n: <number>): <number> {{\n  return j({{ meta: {{ a: {{ b: 1, c: 2 }} }} }})\n}}\n")), Vec::<String>::new());
}

#[test]
fn a_plugin_s_record_input_is_refused_in_the_same_words_and_takes_a_named_member() {
    let told = one_refusal(body("  return r.place({ at: { qty: 1, qtty: 2 } })"));
    assert!(told.ends_with(", and the record at '.at' in this argument has no key 'qtty' — did you mean 'qty'?"), "{told}");
    for named in ["  x = { at: { qty: 1, qtty: 2 } }\n  return r.place(x)", "  at = { qty: 1, qtty: 2 }\n  return r.place({ at: at })", "  return r.place({ at: { qty: 1 } })"] {
        assert_eq!(body(named), Vec::<String>::new(), "{named}");
    }
}

#[test]
fn a_list_of_lists_as_a_member_of_a_record_is_walked_where_written_in_place() {
    let ty = "<{ rows: { c: number }[][] }>";
    refused_in_place(ty, "{ rows: [[{ c: 1 }], [{ c: 2, d: 3 }]] }", ", and the record at '.rows[…][…]' in {this} has no key 'd' — did you mean 'c'?");
    clean_three_ways(ty, "{ rows: [[{ c: 1 }], []] }");
    let f = format!("function f(v: {ty}): <number> {{\n  return 1\n}}\n");
    assert_eq!(errors(&format!("{PRELUDE}{f}function g(n: <number>): <number> {{\n  rows = [[{{ c: 1, d: 3 }}]]\n  return f({{ rows: rows }})\n}}\n")), Vec::<String>::new());
    let told = one_refusal(errors(&format!("{PRELUDE}{f}function g(n: <number>): <number> {{\n  return f({{ rows: [[{{ c: \"1\" }}]] }})\n}}\n")));
    assert!(told.contains("its key 'rows' takes"), "{told}");
}

#[test]
fn against_a_union_of_records_a_key_is_extra_when_no_member_names_it() {
    // The language declares no union of records ('| null' alone may follow
    // a type), so a plugin declares it; it reaches the fit as a union.
    let told = one_refusal(body("  return r.either({ at: { x: 1, y: 2 } })"));
    assert!(told.ends_with(", and the record at '.at' in this argument has no key 'y' — did you mean 'x'?"), "{told}");
    let told = one_refusal(body("  return r.pick({ x: 1, y: 2 })"));
    assert!(told.ends_with(", which has no key 'y' — did you mean 'x'?"), "{told}");
    for taken in [
        "  return r.either({ at: { x: 1 } })",
        "  return r.either({ at: { x: 1, z: 2 } })",
        "  at = { x: 1, y: 2 }\n  return r.either({ at: at })",
        "  o = { at: { x: 1, y: 2 } }\n  return r.either(o)",
        "  return r.pick({ z: 1 })",
        "  p = { x: 1, y: 2 }\n  return r.pick(p)",
    ] {
        assert_eq!(body(taken), Vec::<String>::new(), "{taken}");
    }
}

#[test]
fn against_a_map_of_records_each_value_written_in_place_is_walked() {
    let told = one_refusal(body("  return r.bag({ a: { qty: 1 }, b: { qty: 2, qtty: 3 } })"));
    assert!(told.ends_with(", and the record at '.b' in this argument has no key 'qtty' — did you mean 'qty'?"), "{told}");
    for taken in ["  return r.bag({ a: { qty: 1 } })", "  b = { qty: 2, qtty: 3 }\n  return r.bag({ a: b })", "  m = { b: { qty: 2, qtty: 3 } }\n  return r.bag(m)"] {
        assert_eq!(body(taken), Vec::<String>::new(), "{taken}");
    }
}

#[test]
fn a_record_written_in_a_branch_of_a_conditional_is_walked_and_a_branch_that_is_a_name_is_not() {
    let f = AT;
    let call = |bind: &str, member: &str| errors(&format!("{PRELUDE}{f}function g(n: <number>): <number> {{\n  {bind}\n  return f({{ at: {member} }})\n}}\n"));
    let told = one_refusal(call("r = { qty: 3, other: 4 }", "n > 0 ? { qty: 1, qtty: 2 } : r"));
    assert!(told.ends_with(", and the record at '.at' in this argument has no key 'qtty' — did you mean 'qty'?"), "{told}");
    let told = one_refusal(call("r = { qty: 3, other: 4 }", "n > 0 ? r : { qty: 1, qtty: 2 }"));
    assert!(told.ends_with("has no key 'qtty' — did you mean 'qty'?"), "{told}");
    assert_eq!(call("r = { qty: 3, other: 4 }", "n > 0 ? { qty: 1 } : r"), Vec::<String>::new());
    assert_eq!(call("r = { qty: 3, other: 4 }", "n > 0 ? r : r"), Vec::<String>::new());
    let nested = one_refusal(call("r = { qty: 3 }", "n > 0 ? (n > 1 ? { qty: 1, z: 2 } : r) : r"));
    assert!(nested.ends_with("has no key 'z'"), "{nested}");
}

#[test]
fn a_list_written_in_a_branch_of_a_conditional_is_walked() {
    let ty = "<{ items: { qty: number }[] }>";
    let f = format!("function f(v: {ty}): <number> {{\n  return 1\n}}\n");
    let told = one_refusal(errors(&format!("{PRELUDE}{f}function g(n: <number>): <number> {{\n  return f({{ items: n > 0 ? [{{ qty: 1, z: 2 }}] : [] }})\n}}\n")));
    assert!(told.ends_with("has no key 'z'"), "{told}");
}

#[test]
fn a_spread_inside_a_record_written_in_place_keeps_its_keys_unchecked_and_the_written_keys_checked() {
    let f = "function q(v: <{ qty: number }>): <number> {\n  return 1\n}\n";
    let call = |member: &str| errors(&format!("{PRELUDE}{f}function g(n: <number>): <number> {{\n  s = {{ qty: 1, extra: 2 }}\n  return q({member})\n}}\n"));
    assert_eq!(call("{ ...s }"), Vec::<String>::new());
    assert_eq!(call("{ ...s, qty: 2 }"), Vec::<String>::new());
    let told = one_refusal(call("{ ...s, qty: 2, bad: 3 }"));
    assert!(told.ends_with("which has no key 'bad'"), "{told}");
}

#[test]
fn a_parenthesised_record_is_walked_as_a_written_one() {
    refused_in_place("<{ qty: number }>", "({ qty: 1, qtty: 2 })", ", which has no key 'qtty' — did you mean 'qty'?");
}

#[test]
fn a_record_written_as_the_argument_of_a_nested_call_is_judged_by_that_calls_parameter() {
    let f = "function q(v: <{ qty: number }>): <number> {\n  return 1\n}\nfunction p(v: <number>): <number> {\n  return v\n}\n";
    let told = one_refusal(errors(&format!("{PRELUDE}{f}function g(n: <number>): <number> {{\n  return p(q({{ qty: 1, more: 2 }}))\n}}\n")));
    assert!(told.ends_with("which has no key 'more'"), "{told}");
}

#[test]
fn a_record_written_in_a_return_is_refused_for_a_key_the_declared_type_lacks() {
    let told = errors(&format!("{PRELUDE}function k(n: <number>): <{{ qty: number }}> {{\n  return {{ qty: 1, qtty: 2 }}\n}}\n"));
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains("has no key 'qtty'"), "{told:?}");
}

#[test]
fn a_union_key_present_in_one_member_with_the_wrong_type_is_refused() {
    let told = body("  return r.pick({ x: \"a\" })");
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].starts_with("MOV_CALL_ARG_TYPE"), "{told:?}");
}

#[test]
fn a_record_written_on_either_side_of_a_fallback_is_walked() {
    let f = AT;
    let call = |member: &str| errors(&format!("{PRELUDE}{f}function g(n: <number>, m: <{{ qty: number }} | null>): <number> {{\n  return f({{ at: {member} }})\n}}\n"));
    let right = one_refusal(call("m ?? { qty: 1, qtty: 2 }"));
    assert!(right.ends_with(", and the record at '.at' in this argument has no key 'qtty' — did you mean 'qty'?"), "{right}");
    let left = one_refusal(call("(n > 0 ? { qty: 1, z: 2 } : m) ?? { qty: 3 }"));
    assert!(left.ends_with("has no key 'z'"), "{left}");
    let in_a_branch = one_refusal(call("n > 0 ? (m ?? { qty: 1, z: 2 }) : { qty: 3 }"));
    assert!(in_a_branch.ends_with("has no key 'z'"), "{in_a_branch}");
    assert_eq!(call("m ?? { qty: 1 }"), Vec::<String>::new());
}
