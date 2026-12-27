//! Every argument of a plugin called inside an expression is judged, or the
//! call is refused, wherever the expression is written: a wait's WHERE, a
//! listen's filter, a block's head, a walk read as a value, returned, tested
//! in an `if`, or handed to a call. A typing that only reads names or a type
//! off such an expression drops the arguments by name (the walk of the same
//! expression judges them); a debug build fails where one is dropped
//! otherwise, so each place below is also a check that none is.

#[path = "support/sides.rs"]
mod sides;

use movement_checker::{CheckOptions, Diagnostic};
use movement_parser::catalog::types::CatalogSnapshot;
use serde_json::json;

fn catalog() -> CatalogSnapshot {
    let schema = json!({
        "positions": { "Message": { "properties": { "Name": "text", "Email": "text", "When": "date" }, "edges": {} } },
        "collections": { "Messages": { "target": "Message", "listenable": true, "delivery": "connection" } },
        "writableRoots": {}
    });
    let catalog = json!({
        "adapters": { "chat": { "canFire": true, "constructionArgs": [], "schemas": { "": schema } } },
        "credentials": {},
        "plugins": {
            "@acme/team/nameOf": {
                "args": ["e"], "priced": false, "requiredArgs": ["e"], "argTypes": { "e": "text" }, "effects": {},
                "output": { "kind": "value", "type": "text" }, "package": "@acme/team", "name": "nameOf", "pure": true
            },
            "@acme/team/isMember": {
                "args": ["e"], "priced": false, "requiredArgs": ["e"], "argTypes": { "e": "text" }, "effects": {},
                "output": { "kind": "value", "type": "boolean" }, "package": "@acme/team", "name": "isMember", "pure": true
            }
        }
    });
    CatalogSnapshot::load(&catalog.to_string()).unwrap()
}

const PRELUDE: &str = "import { `@acme/team` as t } from plugins\nimport { chat } from adapters\nc = connect chat\nfunction f(m: <c-[:Message]->>) {\n  return m.Name\n}\n";

fn errors_of(source: &str) -> Vec<Diagnostic> {
    let source = format!("{PRELUDE}{source}");
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    sides::check_source(&source, &catalog(), options).unwrap_or_else(|e| panic!("{source}: {e:?}")).into_iter().filter(|d| d.is_error()).collect()
}

const WALK: &str = "c-[m:Messages WHERE t.isMember(null)]->";
const CLEAN_WALK: &str = "c-[m:Messages WHERE t.isMember(m.Email)]->";

/// Each place a walk with a plugin call in its WHERE may be written, as a
/// function's body.
fn places(walk: &str) -> Vec<(&'static str, String)> {
    vec![
        ("a wait", format!("function go() {{\n  a = await {walk}\n  return a.Name\n}}\n")),
        ("a listen", format!("listen to {walk} fire f\n")),
        ("a block's head", format!("function go() {{\n  {walk} {{\n    x = m.Name\n  }}\n}}\n")),
        ("a walk read as a value", format!("function go() {{\n  xs = {walk}\n  return xs\n}}\n")),
        ("a walk returned", format!("function go() {{\n  return {walk}\n}}\n")),
        ("a walk tested in an if", format!("function go() {{\n  if (exists({walk})) {{\n    return 1\n  }}\n  return 0\n}}\n")),
        ("a walk tested in an if, negated", format!("function go() {{\n  if (!exists({walk})) {{\n    return 1\n  }}\n  return 0\n}}\n")),
        ("a walk tested in a conditional", format!("function go() {{\n  n = exists({walk}) ? 1 : 0\n  return n\n}}\n")),
        ("a walk handed to a call", format!("function go() {{\n  n = count({walk})\n  return n\n}}\n")),
        ("a walk beside ??", format!("function go() {{\n  x = only({walk}) ?? null\n  return x\n}}\n")),
        ("a walk in a closure", format!("function go() {{\n  g = (n: <number>) => count({walk})\n  return g(1)\n}}\n")),
        ("a walk in a fail message", format!("function go() {{\n  fail(\"${{count({walk})}}\")\n}}\n")),
        ("a walk in a wait's WHERE", format!("function go() {{\n  a = await c-[x:Messages WHERE exists({walk})]->\n  return a.Name\n}}\n")),
    ]
}

#[test]
fn a_plugin_argument_that_does_not_fit_is_judged_where_the_call_is_taken_and_the_call_refused_elsewhere() {
    for ((place, clean), (_, wrong)) in places(CLEAN_WALK).into_iter().zip(places(WALK)) {
        let clean: Vec<String> = errors_of(&clean).into_iter().map(|d| d.code).collect();
        let wrong: Vec<String> = errors_of(&wrong).into_iter().map(|d| d.code).collect();
        // Outside a wait and a listen a call nested in an expression is bound first.
        let expected = if clean.is_empty() { "MOV_CALL_ARG_TYPE" } else { "MOV_CALL_NESTED" };
        assert!(clean.iter().all(|code| code == "MOV_CALL_NESTED"), "{place}: {clean:?}");
        assert!(wrong.iter().any(|code| code == expected), "{place}: {wrong:?}, wanted {expected}");
    }
}

#[test]
fn a_plugin_call_in_a_plugins_argument_is_judged() {
    let wait = |arg: &str| errors_of(&format!("function go() {{\n  a = await c-[m:Messages WHERE t.isMember(t.nameOf({arg}))]->\n  return a.Name\n}}\n"));
    assert_eq!(wait("m.Email").into_iter().map(|d| d.code).collect::<Vec<_>>(), Vec::<String>::new());
    assert_eq!(wait("null").into_iter().map(|d| d.code).collect::<Vec<_>>(), ["MOV_CALL_ARG_TYPE"]);
}

/// A typing that reads another side of an expression a plugin call is in
/// (to narrow what a test proves, or to say what a mismatch could have
/// been) must leave the call to be refused, never panic a debug build.
const NESTED: &str = "c-[m:Messages WHERE t.isMember(m.Email)]->";

fn refused_as_nested(place: &str, body: &str) {
    // The walk's WHERE takes the plugin, which declares it changes nothing:
    // what is left to prove is that the typing does not panic.
    let codes: Vec<String> = errors_of(body).into_iter().map(|d| d.code).collect();
    assert!(!codes.iter().any(|code| code == "MOV_CALL_NESTED"), "{place}: {codes:?}");
}

#[test]
fn a_test_with_a_plugin_call_beside_an_equality_is_refused_not_panicked_on() {
    let walk = NESTED;
    refused_as_nested("narrow_presence, an if that holds", &format!("function go(y: <text | null>) {{\n  if (y == only({walk}).Name) {{\n    return 1\n  }}\n  return 0\n}}\n"));
    refused_as_nested("narrow_condition_negation, the else arm", &format!("function go(y: <text | null>) {{\n  if (y == only({walk}).Name) {{\n    return 1\n  }} else {{\n    return 2\n  }}\n}}\n"));
    refused_as_nested("narrow_condition_negation, an arm that leaves", &format!("function go(y: <text | null>) {{\n  if (y != only({walk}).Name) {{\n    return 1\n  }}\n  return 0\n}}\n"));
    refused_as_nested("a returned conditional", &format!("function go(y: <text | null>) {{\n  return y == only({walk}).Name ? 1 : 0\n}}\n"));
    refused_as_nested("narrow_after_value", &format!("function go(y: <text | null>) {{\n  ok = y == only({walk}).Name\n  return ok\n}}\n"));
    refused_as_nested("a test passed before a later call", &format!("function g(a: <text>) {{\n  return 1\n}}\nfunction go(y: <text | null>) {{\n  ok = y == only({walk}).Name && g(y) == 1\n  return ok\n}}\n"));
}

#[test]
fn a_mismatch_comparison_with_a_plugin_call_in_a_date_is_refused_not_panicked_on() {
    let walk = NESTED;
    refused_as_nested("a mismatch read off a date", &format!("function go() {{\n  if (DateTime.toIso(only({walk}).When) == 1) {{\n    return 1\n  }}\n  return 0\n}}\n"));
}
