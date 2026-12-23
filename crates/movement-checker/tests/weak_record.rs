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
    let declared = |name: &str, arg: serde_json::Value| json!({ "args": ["w"], "priced": false, "requiredArgs": ["w"], "argTypes": { "w": arg }, "effects": {}, "output": { "kind": "value", "type": "number" }, "package": "@acme/rules", "name": name, "pure": true });
    let catalog = json!({
        "adapters": {},
        "credentials": {},
        "plugins": {
            "@acme/rules/weak": plugin("weak", &["w"], &["w"]),
            "@acme/rules/tagged": plugin("tagged", &["n", "w"], &["n"]),
            "@acme/rules/loose": declared("loose", json!({ "kind": "dict", "of": "json", "shape": { "a": { "kind": "union", "of": ["absent", "number"] }, "c": { "kind": "union", "of": ["absent", "number"] } } })),
            "@acme/rules/branded": declared("branded", json!({ "kind": "dict", "of": "json", "shape": { "e": { "kind": "branded", "of": "text", "brands": ["claim:email/address"] } } })),
            "@acme/rules/pick": declared("pick", json!({ "kind": "union", "of": [weak.clone(), { "kind": "dict", "of": "json", "shape": { "c": "number" } }] }))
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

const NONE_SHARED: &str = "has none of its keys: it names only the key 'a', which may be left out, and";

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


#[test]
fn keys_declared_nullable_may_be_left_out_and_are_told_so_as_optional_keys_are() {
    let told = one(body("  x = { b: 1 }\n  return r.loose(x)"), "MOV_CALL_ARG_TYPE");
    assert!(told.contains("it names only the keys 'a', 'c', each of which may be left out, and"), "{told}");
    assert!(told.ends_with("this argument has the key 'b'"), "{told}");
    assert_eq!(body("  x = { c: 1 }\n  return r.loose(x)"), Vec::<String>::new());
}

#[test]
fn a_value_that_is_a_union_of_records_is_refused_naming_the_member_that_shares_no_key() {
    let told = one(body("  x = n > 1 ? { b: 1 } : { a: 1 }\n  return f(x)"), "MOV_CALL_ARG_TYPE");
    assert!(told.ends_with(&format!("but the member {{ b: number }} of this argument {NONE_SHARED} the member {{ b: number }} of this argument has the key 'b'")), "{told}");
    assert_eq!(body("  x = n > 1 ? { a: 1 } : { a: 2 }\n  return f(x)"), Vec::<String>::new());
}

#[test]
fn a_value_that_is_a_union_of_records_fits_when_each_member_fits() {
    for line in [
        "  x = n > 1 ? { a: 1 } : { a: 1, b: 2 }\n  return f(x)",
        "  x = n > 1 ? {} : { a: 1 }\n  return f(x)",
        "  x = n > 1 ? { a: 1 } : { a: 1, b: 2 }\n  return r.weak(x)",
        "  x = n > 1 ? { a: 1 } : { a: 1, b: 2 }\n  return r.tagged(n, { w: x })",
        "  x = n > 1 ? { a: 1 } : { a: 1, b: 2 }\n  y: <{ a?: number }> = x\n  return 1",
    ] {
        assert_eq!(body(line), Vec::<String>::new(), "{line}");
    }
    let returns = "function h(n: <number>): <{ a?: number }> {\n  x = n > 1 ? { a: 1 } : { a: 1, b: 2 }\n  return x\n}\n";
    assert_eq!(errors(&format!("{PRELUDE}{returns}")), Vec::<String>::new());
}

#[test]
fn a_union_of_records_is_refused_by_the_member_that_fails_at_every_place() {
    let told = one(body("  x = n > 1 ? { b: 1 } : { a: 1 }\n  return r.weak(x)"), "MOV_CALL_ARG_TYPE");
    assert!(told.contains("the member { b: number } of this argument has none of its keys"), "{told}");
    // A plugin's settings meet a record's member by its type: the union is named whole.
    let told = one(body("  x = n > 1 ? { b: 1 } : { a: 1 }\n  return r.tagged(n, { w: x })"), "MOV_CALL_ARG_TYPE");
    assert!(told.contains("the value given for it is { a: number } | { b: number }"), "{told}");
    let returns = "function h(n: <number>): <{ a?: number }> {\n  x = n > 1 ? { b: 1 } : { a: 1 }\n  return x\n}\n";
    let told = one(errors(&format!("{PRELUDE}{returns}")), "MOV_RETURN_TYPE");
    assert!(told.contains("the member { b: number }"), "{told}");
}

#[test]
fn a_union_of_records_is_judged_member_by_member_on_required_keys_and_key_types() {
    let declared = "function k(v: <{ a: number }>): <number> {\n  return 1\n}\n";
    let call = |line: &str| errors(&format!("{PRELUDE}{declared}function g(n: <number>): <number> {{\n{line}\n}}\n"));
    let told = one(call("  x = n > 1 ? { a: 1 } : { b: 2 }\n  return k(x)"), "MOV_CALL_ARG_TYPE");
    assert!(told.contains("the member { b: number } of this argument is missing the key 'a'"), "{told}");
    let told = one(call("  x = n > 1 ? { a: 1 } : { a: \"t\" }\n  return k(x)"), "MOV_CALL_ARG_TYPE");
    assert!(told.contains("the key 'a' of the member { a: text } of this argument takes number"), "{told}");
}

#[test]
fn a_union_with_a_member_that_is_no_record_is_refused_as_before() {
    let told = one(body("  x = n > 1 ? { a: 1 } : \"t\"\n  return f(x)"), "MOV_CALL_ARG_TYPE");
    assert!(told.ends_with("but this argument is text | { a: number }"), "{told}");
}

/// A function `name` of one argument declared as `declared`, called by `g` with `line` in its body.
fn declared_call(declared: &str, line: &str) -> Vec<String> {
    errors(&format!("{PRELUDE}function k(v: <{declared}>): <number> {{\n  return 1\n}}\nfunction g(n: <number>): <number> {{\n{line}\n}}\n"))
}

#[test]
fn a_union_of_records_fits_a_declared_record_with_a_required_key_when_each_member_has_it() {
    assert_eq!(declared_call("{ a: number }", "  x = n > 1 ? { a: 1 } : { a: 2, b: 3 }\n  return k(x)"), Vec::<String>::new());
}

#[test]
fn a_union_with_a_member_that_may_be_absent_is_held_to_whether_the_declared_record_may_be() {
    let told = one(declared_call("{ a: number }", "  x = n > 1 ? { a: 1 } : null\n  return k(x)"), "MOV_CALL_ARG_TYPE");
    assert!(told.contains("null") || told.contains("absent"), "{told}");
    assert_eq!(declared_call("{ a: number } | null", "  x = n > 1 ? { a: 1 } : null\n  return k(x)"), Vec::<String>::new());
}

#[test]
fn a_union_of_records_whose_member_lacks_a_brand_the_declared_key_asks_is_refused() {
    let told = body("  x = n > 1 ? { e: \"a\" } : { e: \"b\" }\n  return r.branded(x)");
    assert!(!told.is_empty() && told.iter().all(|line| line.starts_with("MOV_BRAND_REQUIRED")), "{told:?}");
}

#[test]
fn a_union_of_records_held_in_a_list_is_judged_member_by_member() {
    let declared = "{ a: number }[]";
    assert_eq!(declared_call(declared, "  xs = [{ a: 1 }, { a: 1, b: 2 }]\n  return k(xs)"), Vec::<String>::new());
    one(declared_call(declared, "  xs = [{ a: 1 }, { b: 2 }]\n  return k(xs)"), "MOV_CALL_ARG_TYPE");
}

/// A union is declared of records only, so of declared nodes, not of record
/// values (`<{ a: number } | { b: text }>` is refused where it is written).
/// A record that fits one member fits the union, as TypeScript takes it.
#[test]
fn a_record_or_a_union_of_records_against_a_declared_union_of_nodes_fits_where_each_fits_a_member() {
    let nodes = "node A {\n  a: <number>\n}\nnode B {\n  b: <text>\n}\ntype AB = <A | B>\nfunction k(v: <AB>): <number> {\n  return 1\n}\n";
    let call = |line: &str| errors(&format!("{PRELUDE}{nodes}function g(n: <number>): <number> {{\n{line}\n}}\n"));
    for line in [
        "  x = node { a: 1 }\n  return k(x)",
        "  x = node { b: \"t\" }\n  return k(x)",
        "  x1 = node { a: 1 }\n  x2 = node { b: \"t\" }\n  x = n > 1 ? x1 : x2\n  return k(x)",
    ] {
        assert_eq!(call(line), Vec::<String>::new(), "{line}");
    }
    // A record value is no record of a node, for the union as for one node.
    let told = one(call("  x = { a: 1 }\n  return k(x)"), "MOV_CALL_ARG_TYPE");
    assert!(told.contains("a record type takes a record"), "{told}");
}

/// A node record fits a declared union of nodes when it fits a member;
/// where it fits none it is refused, naming the union and why each member
/// does not take it, in the words that member's own refusal uses.
#[test]
fn a_node_record_that_fits_no_member_of_a_declared_union_of_nodes_is_refused() {
    let nodes = "node A {\n  a: <number>\n}\nnode B {\n  b: <text>\n}\n";
    let call = |declared: &str, line: &str| errors(&format!("{PRELUDE}{nodes}function k(v: <{declared}>): <number> {{\n  return 1\n}}\nfunction g(n: <number>): <number> {{\n{line}\n}}\n"));
    for (record, a_misfit, b_misfit) in [("node { c: 1 }", "it has no `a`", "it has no `b`"), ("node { a: \"t\" }", "its `a` is text, not number", "it has no `b`")] {
        let line = format!("  x = {record}\n  return k(x)");
        let alone = one(call("A", &line), "MOV_NODE_ARG_SHAPE");
        assert!(alone.contains(a_misfit), "{alone}");
        let told = one(call("A | B", &line), "MOV_NODE_ARG_SHAPE");
        assert!(told.contains("A | B"), "{told}");
        assert!(told.contains(&format!("A ({a_misfit})")) && told.contains(&format!("B ({b_misfit})")), "{told}");
        assert!(told.contains("fits none of"), "{told}");
    }
    assert_eq!(call("A | B", "  x = node { a: 1, c: 2 }\n  return k(x)"), Vec::<String>::new());
}

#[test]
fn a_declared_union_with_an_all_optional_record_takes_a_value_another_member_takes() {
    for line in ["  x = { c: 1 }\n  return r.pick(x)", "  x = { a: 1 }\n  return r.pick(x)", "  x = {}\n  return r.pick(x)"] {
        assert_eq!(body(line), Vec::<String>::new(), "{line}");
    }
    let told = one(body("  x = { b: 1 }\n  return r.pick(x)"), "MOV_CALL_ARG_TYPE");
    assert!(told.contains("{ b: number }"), "{told}");
}

/// A write's field cannot name keys (the catalog refuses it at load,
/// `write_field_record_shape.rs`), so the rule never meets one: a record
/// that shares no key with anything is a `json` field's value.
#[test]
fn a_record_written_into_a_json_field_names_no_key_to_share() {
    let catalog = r#"{"adapters":{"crm":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{"Company":{"properties":{"Name":"text"},"edges":{}}},"collections":{"Companies":{"target":"Company"}},"writableRoots":{"Company":{"fields":{"Name":"text","Rule":"json"},"requiredFields":[],"resultShape":{"externalId":"text"}}}}}}},"credentials":{},"plugins":{}}"#;
    let catalog = CatalogSnapshot::load(catalog).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    let source = "import { crm } from adapters\nc = connect crm\nfunction g(n: <number>) {\n  x = { b: 1 }\n  write c-[:Companies]-> { Name: \"a\", Rule: x }\n}\n";
    let told: Vec<String> = sides::check_source(source, &catalog, options).unwrap().into_iter().filter(|d| d.is_error()).map(|d| d.code).collect();
    assert_eq!(told, Vec::<String>::new());
}

/// The program the CHANGELOG shows for this refusal, word for word.
#[test]
fn the_changelogs_sample_is_refused_in_the_words_it_quotes() {
    let sample = "function f(v: <{ a?: number }>): <number> {\n  return 1\n}\nfunction g(): <number> {\n  x = { b: 1 }\n  return f(x)\n}\n";
    let told = one(errors(sample), "MOV_CALL_ARG_TYPE");
    assert!(told.ends_with("but this argument has none of its keys: it names only the key 'a', which may be left out, and this argument has the key 'b'"), "{told}");
    let changelog = include_str!("../../../CHANGELOG.md");
    assert!(changelog.contains(&sample.lines().map(|line| format!("  {line}")).collect::<Vec<_>>().join("\n")), "the CHANGELOG shows another program");
}

