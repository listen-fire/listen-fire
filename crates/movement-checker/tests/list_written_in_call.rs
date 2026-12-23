//! A list of records of values written in place (a call's argument, a typed
//! variable) fits a declared list of them member by member, as one record
//! written in place does, and as the same list bound to a name first does.
//! Before 0.18.1 a right one was refused in words that printed the same type
//! on both sides.

use movement_checker::{CheckOptions, check_source};
use movement_parser::catalog::types::CatalogSnapshot;
use serde_json::json;

fn catalog() -> CatalogSnapshot {
    let pure = |name: &str, arg_types: serde_json::Value| {
        let args: Vec<String> = arg_types.as_object().unwrap().keys().cloned().collect();
        json!({ "args": args, "priced": false, "requiredArgs": args, "argTypes": arg_types, "effects": {}, "output": { "kind": "value", "type": "number" }, "package": "@acme/rules", "name": name, "pure": true })
    };
    let line = json!({ "kind": "dict", "of": "json", "shape": { "sku": "text", "qty": "number" } });
    let catalog = json!({
        "adapters": {},
        "credentials": {},
        "plugins": { "@acme/rules/lines": pure("lines", json!({ "items": { "kind": "list", "of": line } })) }
    });
    CatalogSnapshot::load(&catalog.to_string()).unwrap()
}

/// The errors `source` is told, each as its code and its words.
fn errors(source: &str) -> Vec<String> {
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    let told: Vec<String> = check_source(source, &catalog(), options).unwrap_or_else(|e| panic!("{source}: {e:?}")).into_iter().filter(|d| d.is_error()).map(|d| format!("{} {}", d.code, d.message)).collect();
    told.iter().for_each(|said| sides_differ(said));
    told
}

/// A refusal that prints the type asked for and the type given never prints
/// the same type twice.
fn sides_differ(said: &str) {
    let sides = [
        (" expects ", ", but this argument is "),
        (" is declared ", ", but this is "),
        (" takes ", ", but the value given for it is "),
    ];
    for (asked, given) in sides {
        let (Some(at), Some(then)) = (said.rfind(asked), said.rfind(given)) else { continue };
        if at > then {
            continue;
        }
        let asked_ty = said[at + asked.len()..then].split(" for '").next().unwrap_or_default().trim();
        let given_ty = said[then + given.len()..].split(" — ").next().unwrap_or_default().trim();
        assert_ne!(asked_ty, given_ty, "the same type on both sides: {said}");
    }
}

const PRELUDE: &str = "import { `@acme/rules` as r } from plugins\n";
const LINE: &str = "<{ sku: text, qty: number }[]>";

/// `value` handed to `conv(items: <ty>)` three ways: written in the call,
/// bound to a name first, and given to a typed variable.
fn three_ways(ty: &str, value: &str) -> [Vec<String>; 3] {
    let conv = format!("function conv(items: {ty}): <number> {{\n  return 1\n}}\n");
    [
        errors(&format!("{PRELUDE}{conv}function g(n: <number>): <number> {{\n  return conv({value})\n}}\n")),
        errors(&format!("{PRELUDE}{conv}function g(n: <number>): <number> {{\n  xs = {value}\n  return conv(xs)\n}}\n")),
        errors(&format!("{PRELUDE}function g(n: <number>): <number> {{\n  xs: {ty} = {value}\n  return 1\n}}\n")),
    ]
}

fn clean_three_ways(ty: &str, value: &str) {
    let none: [Vec<String>; 3] = Default::default();
    assert_eq!(three_ways(ty, value), none, "{value} for {ty}");
}

#[test]
fn a_right_list_of_records_fits_written_in_place_as_by_name() {
    clean_three_ways(LINE, "[{ sku: \"a\", qty: 1 }]");
    clean_three_ways(LINE, "[{ sku: \"a\", qty: 1 }, { sku: \"b\", qty: n }]");
    clean_three_ways("<{ sku: text, at: { x: number } }[]>", "[{ sku: \"a\", at: { x: 1 } }]");
    clean_three_ways("<{ items: { sku: text, qty: number }[] }>", "{ items: [{ sku: \"a\", qty: 1 }] }");
    clean_three_ways(LINE, "[]");
}

#[test]
fn a_list_of_plain_values_is_unchanged() {
    clean_three_ways("<number[]>", "[1, 2]");
    let [in_place, named, typed] = three_ways("<number[]>", "[1, \"a\"]");
    assert!(in_place.iter().chain(&named).chain(&typed).count() >= 3, "{in_place:?} {named:?} {typed:?}");
}

#[test]
fn a_member_may_leave_out_a_key_the_declared_record_may_go_without() {
    clean_three_ways("<{ sku: text, note?: text }[]>", "[{ sku: \"a\" }]");
    // Bound to a name, records of two shapes join into one whose keys are
    // data (`unify_value_types`), which says nothing of 'sku': not this fix's.
    let [in_place, _, typed] = three_ways("<{ sku: text, note?: text }[]>", "[{ sku: \"a\" }, { sku: \"b\", note: \"x\" }]");
    assert_eq!([in_place, typed], [Vec::<String>::new(), Vec::new()]);
}

#[test]
fn a_plugin_s_list_of_records_input_takes_it_as_a_function_does() {
    assert_eq!(errors(&format!("{PRELUDE}function g(n: <number>): <number> {{\n  return r.lines([{{ sku: \"a\", qty: 1 }}])\n}}\n")), Vec::<String>::new());
    assert_eq!(errors(&format!("{PRELUDE}function g(n: <number>): <number> {{\n  xs = [{{ sku: \"a\", qty: 1 }}]\n  return r.lines(xs)\n}}\n")), Vec::<String>::new());
}

#[test]
fn a_wrong_member_written_in_place_is_refused_by_its_key() {
    let [in_place, named, typed] = three_ways(LINE, "[{ sku: \"a\", qty: 1 }, { sku: \"b\", qty: \"2\" }]");
    for told in [&in_place, &named, &typed] {
        assert_eq!(told.len(), 1, "{told:?}");
        assert!(told[0].contains("and a member's key 'qty' takes number, but the value given for it is text"), "{told:?}");
    }
    assert!(in_place[0].starts_with("MOV_CALL_ARG_TYPE 'conv' expects { sku: text, qty: number }[] for 'items' (argument 1), and a member's key"), "{in_place:?}");
    assert!(typed[0].starts_with("MOV_BINDING_TYPE"), "{typed:?}");
}

#[test]
fn a_member_missing_a_key_or_holding_one_the_record_lacks_is_refused() {
    let [in_place, named, _] = three_ways(LINE, "[{ sku: \"a\" }]");
    for told in [&in_place, &named] {
        assert_eq!(told.len(), 1, "{told:?}");
        assert!(told[0].ends_with("but a member of this argument is missing the key 'qty'"), "{told:?}");
    }
    // TypeScript's excess property check reaches a record literal inside a list literal, not one bound to a name.
    let [in_place, named, typed] = three_ways(LINE, "[{ sku: \"a\", qty: 1, qtty: 2 }]");
    assert_eq!(in_place.len(), 1, "{in_place:?}");
    assert!(in_place[0].contains("(argument 1), whose members have no key 'qtty'"), "{in_place:?}");
    assert!(in_place[0].contains("'qty'"), "a near name is offered: {in_place:?}");
    assert_eq!(named, Vec::<String>::new());
    assert_eq!(typed.len(), 1, "{typed:?}");
}

#[test]
fn a_member_that_may_be_absent_is_refused_where_the_record_may_not_be() {
    let [in_place, named, typed] = three_ways(LINE, "[{ sku: \"a\", qty: 1 }, null]");
    for told in [&in_place, &named, &typed] {
        assert_eq!(told.len(), 1, "{told:?}");
    }
    clean_three_ways("<({ sku: text, qty: number } | null)[]>", "[{ sku: \"a\", qty: 1 }, null]");
}
