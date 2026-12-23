//! A list of records of values written in place (a call's argument, a typed
//! variable) fits a declared list of them member by member, as one record
//! written in place does, and as the same list bound to a name first does.
//! Before 0.18.1 a right one was refused in words that printed the same type
//! on both sides.

#[path = "support/sides.rs"]
mod sides;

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
    check_source(source, &catalog(), options)
        .unwrap_or_else(|e| panic!("{source}: {e:?}"))
        .into_iter()
        .filter(|d| d.is_error())
        .inspect(|d| sides::sides_differ(&d.code, &d.message))
        .map(|d| format!("{} {}", d.code, d.message))
        .collect()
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
    let [in_place, named, typed] = three_ways("<{ sku: text, note?: text }[]>", "[{ sku: \"a\" }, { sku: \"b\", note: \"x\" }]");
    assert_eq!([in_place, typed], [Vec::<String>::new(), Vec::new()]);
    assert_eq!(named.len(), 1, "{named:?}");
    assert!(named[0].ends_with("but a member of this argument is dict(text), whose keys are data — nothing says it has 'sku'"), "{named:?}");
}

#[test]
fn a_list_mixing_two_record_shapes_is_judged_member_by_member_in_place_and_whole_by_name() {
    // In place, each member meets the declared record: the second is refused for 'note'.
    let [in_place, named, typed] = three_ways("<{ sku: text }[]>", "[{ sku: \"a\" }, { sku: \"b\", note: \"x\" }]");
    for told in [&in_place, &typed] {
        assert_eq!(told.len(), 1, "{told:?}");
        assert!(told[0].ends_with(", whose members have no key 'note'"), "{told:?}");
    }
    // Bound to a name, the two shapes join into one record whose keys are data.
    assert_eq!(named.len(), 1, "{named:?}");
    assert!(named[0].ends_with("but a member of this argument is dict(text), whose keys are data — nothing says it has 'sku'"), "{named:?}");
    // Inside a record argument, in place or bound to a name, members meet the declared record one by one.
    clean_three_ways("<{ items: { sku: text, note?: text }[] }>", "{ items: [{ sku: \"a\" }, { sku: \"b\", note: \"x\" }] }");
}

#[test]
fn a_write_s_field_takes_a_list_of_records_only_as_data() {
    // A field's type is a primitive, a set of choices or a field's type by
    // path: no record type, so a list of records lands only in a 'json'
    // field, which takes any plain data, as a '<json>' parameter does.
    let node = "node Order {\n  name: <text>\n  data: <json>\n}\n";
    for (bind, value) in [("", "[{ sku: \"a\", qty: 1 }]"), ("", "[{ sku: \"a\", at: { x: [1] } }, { sku: \"b\" }]"), ("  xs = [{ sku: \"a\", qty: 1 }]\n", "xs")] {
        let told = errors(&format!("{PRELUDE}{node}function m(n: <number>) {{\n  d = node {{ orders: <Order> order by arrival }}\n{bind}  write d-[:orders]-> {{ name: \"A\", data: {value} }}\n  return 1\n}}\n"));
        assert_eq!(told, Vec::<String>::new(), "{value}");
    }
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
    // A member written in place is refused for a key the declared record
    // lacks (TypeScript's excess property check). Bound to a name, the list
    // is taken, as TypeScript takes it: 0.18.0 refused it only because it
    // compared a list by exact equality.
    let [in_place, named, typed] = three_ways(LINE, "[{ sku: \"a\", qty: 1, qtty: 2 }]");
    assert_eq!(in_place.len(), 1, "{in_place:?}");
    assert!(in_place[0].ends_with("(argument 1), whose members have no key 'qtty' — did you mean 'qty'?"), "{in_place:?}");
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
