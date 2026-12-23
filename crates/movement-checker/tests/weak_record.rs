//! A record that shares no key with a declared record whose keys are all
//! optional does not fit it, as TypeScript's weak type check refuses it
//! (`{ b: 1 }` for `{ a?: number }`). An empty record still fits; a value
//! that shares one key fits; a declared record with a required key, or with
//! no keys, is not held to this rule. The rule is the one fit of a record to
//! a declared record, so it holds at every place a record is handed over: a
//! function's argument, a plugin's (by position and in its settings), a
//! return, a typed variable, a record's member, a list's member. Handed
//! over written in place, such a record is told once, by the key its type
//! lacks; below the top, by its type.

#[path = "support/sides.rs"]
mod sides;

use movement_checker::CheckOptions;
use movement_parser::catalog::types::CatalogSnapshot;
use serde_json::json;

fn catalog() -> CatalogSnapshot {
    let weak = json!({ "kind": "dict", "of": "json", "shape": { "a": { "kind": "maybeAbsent", "of": "number" } } });
    let plugin = |name: &str, args: &[&str], required: &[&str]| {
        let arg_types: serde_json::Map<String, serde_json::Value> = args.iter().map(|arg| (arg.to_string(), if *arg == "n" { json!("number") } else { weak.clone() })).collect();
        json!({ "args": args, "priced": false, "requiredArgs": required, "argTypes": arg_types, "effects": {}, "output": { "kind": "value", "type": "number" }, "package": "@acme/rules", "name": name, "pure": true })
    };
    let catalog = json!({
        "adapters": {},
        "credentials": {},
        "plugins": {
            "@acme/rules/weak": plugin("weak", &["w"], &["w"]),
            "@acme/rules/tagged": plugin("tagged", &["n", "w"], &["n"])
        }
    });
    CatalogSnapshot::load(&catalog.to_string()).unwrap()
}

/// The errors `source` is told, each as its code and its words.
fn errors(source: &str) -> Vec<String> {
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    sides::check_source(source, &catalog(), options).unwrap_or_else(|e| panic!("{source}: {e:?}")).into_iter().filter(|d| d.is_error()).map(|d| format!("{} {}", d.code, d.message)).collect()
}

const PRELUDE: &str = "import { `@acme/rules` as r } from plugins\nfunction f(v: <{ a?: number }>): <number> {\n  return 1\n}\n";

/// What `body` is told, in a function of a number `n`.
fn body(body: &str) -> Vec<String> {
    errors(&format!("{PRELUDE}function g(n: <number>): <number> {{\n{body}\n}}\n"))
}

fn one(told: Vec<String>, code: &str) -> String {
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].starts_with(code), "{told:?}");
    told.into_iter().next().unwrap_or_default()
}

const NONE_SHARED: &str = "has none of its keys: it names only the optional key 'a', and";

#[test]
fn a_named_record_that_shares_no_key_is_refused_for_a_function_argument() {
    let told = one(body("  x = { b: 1 }\n  return f(x)"), "MOV_CALL_ARG_TYPE");
    assert!(told.ends_with(&format!("(argument 1), but this argument {NONE_SHARED} this argument has the key 'b'")), "{told}");
}

#[test]
fn the_owners_program_is_refused() {
    let told = errors(&format!("{PRELUDE}function g(n: <number>): <number> {{\n  x = {{ b: 1 }}\n  return f(x)\n}}\n"));
    assert_eq!(told.len(), 1, "{told:?}");
}

#[test]
fn written_in_place_it_is_told_once_by_the_key_its_type_lacks() {
    let told = one(body("  return f({ b: 1 })"), "MOV_CALL_ARG_TYPE");
    assert!(told.contains("(argument 1), which has no key 'b'"), "{told}");
}

#[test]
fn an_empty_record_a_record_sharing_a_key_and_other_declared_records_still_fit() {
    for line in ["  x = {}\n  return f(x)", "  return f({})", "  x = { a: 1, b: 2 }\n  return f(x)", "  x = { a: null }\n  return f(x)"] {
        assert_eq!(body(line), Vec::<String>::new(), "{line}");
    }
    // A declared record with a required key: the required key's rule speaks, as before.
    let required = "function h(v: <{ a: number, c?: number }>): <number> {\n  return 1\n}\n";
    let told = errors(&format!("{PRELUDE}{required}function g(n: <number>): <number> {{\n  x = {{ b: 1 }}\n  return h(x)\n}}\n"));
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].ends_with("but this argument is missing the key 'a'"), "{told:?}");
    // A declared record with no keys takes any record.
    let empty = "function e(v: <{}>): <number> {\n  return 1\n}\n";
    assert_eq!(errors(&format!("{PRELUDE}{empty}function g(n: <number>): <number> {{\n  x = {{ b: 1 }}\n  return e(x)\n}}\n")), Vec::<String>::new());
}

#[test]
fn a_typed_variable_and_a_return_are_held_to_it() {
    let told = one(body("  x = { b: 1 }\n  y: <{ a?: number }> = x\n  return 1"), "MOV_BINDING_TYPE");
    assert!(told.contains(NONE_SHARED), "{told}");
    let returns = "function h(n: <number>): <{ a?: number }> {\n  x = { b: 1 }\n  return x\n}\n";
    let told = one(errors(&format!("{PRELUDE}{returns}")), "MOV_RETURN_TYPE");
    assert!(told.contains(NONE_SHARED), "{told}");
}

#[test]
fn a_plugins_argument_by_position_and_in_its_settings_is_held_to_it() {
    let told = one(body("  x = { b: 1 }\n  return r.weak(x)"), "MOV_CALL_ARG_TYPE");
    assert!(told.contains(NONE_SHARED), "{told}");
    let told = one(body("  x = { b: 1 }\n  return r.tagged(n, { w: x })"), "MOV_CALL_ARG_TYPE");
    assert!(told.contains("takes { a?: number }, but the value given for it is { b: number }"), "{told}");
    assert_eq!(body("  x = { a: 1 }\n  return r.weak(x) + r.tagged(n, { w: x })"), Vec::<String>::new());
}

#[test]
fn a_record_as_a_member_of_a_record_or_of_a_list_is_held_to_it() {
    let nested = "function h(v: <{ o: { a?: number } }>): <number> {\n  return 1\n}\nfunction l(v: <{ a?: number }[]>): <number> {\n  return 1\n}\n";
    let call = |line: &str| errors(&format!("{PRELUDE}{nested}function g(n: <number>): <number> {{\n{line}\n}}\n"));
    let told = one(call("  x = { o: { b: 1 } }\n  return h(x)"), "MOV_CALL_ARG_TYPE");
    assert!(told.ends_with("and its key 'o' takes { a?: number }, but the value given for it is { b: number }"), "{told}");
    let told = one(call("  o = { b: 1 }\n  return h({ o: o })"), "MOV_CALL_ARG_TYPE");
    assert!(told.ends_with("and its key 'o' takes { a?: number }, but the value given for it is { b: number }"), "{told}");
    let told = one(call("  xs = [{ b: 1 }]\n  return l(xs)"), "MOV_CALL_ARG_TYPE");
    assert!(told.contains("has none of its keys"), "{told}");
    // Written in place below the top, a member that does not fit by type is
    // told by its type, once, and not walked for the keys its type lacks.
    let told = one(call("  return h({ o: { b: 1 } })"), "MOV_CALL_ARG_TYPE");
    assert!(told.ends_with("and its key 'o' takes { a?: number }, but the value given for it is { b: number }"), "{told}");
    for line in ["  x = { o: { a: 1, b: 2 } }\n  return h(x)", "  x = { o: {} }\n  return h(x)", "  xs = [{ a: 1 }, {}]\n  return l(xs)"] {
        assert_eq!(call(line), Vec::<String>::new(), "{line}");
    }
}
