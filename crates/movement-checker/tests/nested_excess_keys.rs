//! A record below the value handed to a declared record type (a member of a
//! record, a member of a list, at any depth) may hold only the keys its
//! declared type names. Written in place it is refused for another key, as
//! TypeScript refuses a fresh literal; bound to a name it is refused too, as
//! 0.18.0 refused it. The record handed over itself is refused for another
//! key only where it is written in place. An open record takes any keys.
//! A list of lists of records fits member by member.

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
            "@acme/rules/meta": pure("meta", shaped(json!({ "meta": { "kind": "dict", "of": "json" } })))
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

/// Each of the three ways is told one refusal, ending with `ends`, under
/// the place's code.
fn refused_three_ways(ty: &str, value: &str, ends: &str) {
    let [in_place, named, typed] = three_ways(ty, value);
    for (told, code, this) in [(&in_place, "MOV_CALL_ARG_TYPE", "this argument"), (&named, "MOV_CALL_ARG_TYPE", "this argument"), (&typed, "MOV_BINDING_TYPE", "this")] {
        assert_eq!(told.len(), 1, "{value} for {ty}: {told:?}");
        assert!(told[0].starts_with(code), "{told:?}");
        let ends = ends.replace("{this}", this);
        assert!(told[0].ends_with(&ends), "{value} for {ty}: {told:?}, wanted the end {ends}");
    }
}

#[test]
fn a_record_in_a_record_is_refused_for_a_key_its_type_lacks() {
    let ty = "<{ at: { qty: number } }>";
    refused_three_ways(ty, "{ at: { qty: 1, qtty: 2 } }", ", and the record at '.at' in {this} has no key 'qtty' — did you mean 'qty'?");
    clean_three_ways(ty, "{ at: { qty: 1 } }");
}

#[test]
fn a_record_in_a_list_in_a_record_is_refused_for_a_key_its_type_lacks() {
    let ty = "<{ items: { sku: text, qty: number }[] }>";
    refused_three_ways(ty, "{ items: [{ sku: \"a\", qty: 1, qtty: 2 }] }", ", and the record at '.items[…]' in {this} has no key 'qtty' — did you mean 'qty'?");
    refused_three_ways(ty, "{ items: [{ sku: \"a\", qty: 1 }, { sku: \"b\", qty: 2, note: \"x\" }] }", ", and the record at '.items[…]' in {this} has no key 'note'");
    clean_three_ways(ty, "{ items: [{ sku: \"a\", qty: 1 }, { sku: \"b\", qty: n }] }");
}

#[test]
fn three_levels_down_a_key_the_type_lacks_is_refused() {
    let ty = "<{ a: { b: { c: number } } }>";
    refused_three_ways(ty, "{ a: { b: { c: 1, cc: 2 } } }", ", and the record at '.a.b' in {this} has no key 'cc' — did you mean 'c'?");
    clean_three_ways(ty, "{ a: { b: { c: 1 } } }");
    let ty = "<{ a: { b: { c: number }[] }[] }>";
    refused_three_ways(ty, "{ a: [{ b: [{ c: 1, d: 2 }] }] }", ", and the record at '.a[…].b[…]' in {this} has no key 'd' — did you mean 'c'?");
    clean_three_ways(ty, "{ a: [{ b: [{ c: 1 }] }] }");
}

#[test]
fn a_record_bound_to_a_name_inside_a_record_written_in_place_is_refused_too() {
    let f = "function f(v: <{ at: { qty: number } }>): <number> {\n  return 1\n}\n";
    let told = errors(&format!("{PRELUDE}{f}function g(n: <number>): <number> {{\n  at = {{ qty: 1, qtty: 2 }}\n  return f({{ at: at }})\n}}\n"));
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].ends_with(", and the record at '.at' in this argument has no key 'qtty' — did you mean 'qty'?"), "{told:?}");
}

#[test]
fn the_record_handed_over_is_refused_for_another_key_only_written_in_place() {
    let ty = "<{ qty: number }>";
    let [in_place, named, typed] = three_ways(ty, "{ qty: 1, qtty: 2 }");
    assert_eq!(in_place.len(), 1, "{in_place:?}");
    assert!(in_place[0].ends_with("(argument 1), which has no key 'qtty' — did you mean 'qty'?"), "{in_place:?}");
    assert_eq!(named, Vec::<String>::new());
    assert_eq!(typed.len(), 1, "{typed:?}");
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
    refused_three_ways(ty, "[[{ sku: \"a\", qty: 1, qtty: 2 }]]", ", whose members have no key 'qtty' — did you mean 'qty'?");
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
fn a_plugin_s_record_input_is_refused_in_the_same_words() {
    let body = |body: &str| errors(&format!("{PRELUDE}function g(n: <number>): <number> {{\n{body}\n}}\n"));
    for told in [body("  return r.place({ at: { qty: 1, qtty: 2 } })"), body("  x = { at: { qty: 1, qtty: 2 } }\n  return r.place(x)")] {
        assert_eq!(told.len(), 1, "{told:?}");
        assert!(told[0].ends_with(", and the record at '.at' in this argument has no key 'qtty' — did you mean 'qty'?"), "{told:?}");
    }
    assert_eq!(body("  return r.place({ at: { qty: 1 } })"), Vec::<String>::new());
}
