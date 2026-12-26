//! `fire Name(arguments)`: starts a new run of a declared function on the
//! file's current text. It checks as the call it wraps, and holds the
//! callee to what a run can be started on: a top level function, handed
//! values and no code.
//!
//! `chat`: Channels → Messages, for the listen a fire cannot reach.

#[path = "support/sides.rs"]
mod sides;
use sides::check_source;
use movement_checker::{CheckOptions, Diagnostic};
use movement_parser::catalog::types::CatalogSnapshot;
use serde_json::json;

const ADAPTERS: &str = r#"{"chat":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
    "Channel":{"properties":{"Name":"text"},
      "edges":{"Messages":{"target":"Message","listenable":true,"identity":"Id","delivery":"connection","carries":["Channels"]}}},
    "Message":{"properties":{"Id":"text","Text":"text"},"edges":{}}},
    "collections":{"Channels":{"target":"Channel"}},
    "writableRoots":{}}}}}"#;

const DECIDE: &str = "export function settle(d: <text>) { }\n";

const ROOT: &str = "import { chat } from adapters\nc = connect chat\nfunction Decide(d: <text>) { }\nfunction Run(work: <() => <text>>) { }\n";

fn catalog() -> CatalogSnapshot {
    let files = json!({ "lib/decide": { "source": DECIDE } });
    CatalogSnapshot::load(&format!(r#"{{"adapters":{ADAPTERS},"credentials":{{}},"plugins":{{}},"files":{files}}}"#)).unwrap()
}

fn options() -> CheckOptions<'static> {
    CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones }
}

fn check(source: &str) -> Vec<Diagnostic> {
    let source = format!("{ROOT}{source}");
    check_source(&source, &catalog(), options()).unwrap().into_iter().filter(|d| d.severity.is_none()).collect()
}

fn codes(source: &str) -> Vec<String> {
    check(source).into_iter().map(|d| d.code).collect()
}

/// `body` as the body of a function, where a fire runs.
fn go(body: &str) -> String {
    format!("function Go() {{\n{body}}}\n")
}

const NONE: [&str; 0] = [];

#[test]
fn a_fire_checks_as_a_call() {
    assert_eq!(codes(&go("fire Decide(\"x\")\n")), NONE);
}

#[test]
fn a_fire_holds_its_arguments_to_the_parameters() {
    assert_eq!(codes(&go("fire Decide(5)\n")), ["MOV_CALL_ARG_TYPE"]);
}

#[test]
fn a_fire_counts_its_arguments() {
    assert!(codes(&go("fire Decide()\n")).contains(&"MOV_CALL_ARITY".to_string()));
}

#[test]
fn a_fire_names_a_declared_function() {
    let held = check(&format!("f = () => {{ }}\n{}", go("fire f()\n")));
    assert_eq!(held.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_FIRE_NOT_FUNCTION"]);
    assert!(held[0].message.contains("'f'") && held[0].message.contains("function f(…)"), "{}", held[0].message);
    // A built-in is no function a run can start on, whatever the parser read it as.
    assert!(codes(&go("fire sleep(2d)\n")).contains(&"MOV_FIRE_NOT_FUNCTION".to_string()));
    assert!(!codes(&go("fire sleep(2d)\n")).contains(&"MOV_FUNCTION_UNKNOWN".to_string()));
    assert_eq!(codes(&go("fire map([1], (x: <number>) => { return x })\n")), ["MOV_FIRE_NOT_FUNCTION"]);
    assert_eq!(codes(&go("fire count([1])\n")), ["MOV_FIRE_NOT_FUNCTION"]);
}

#[test]
fn a_fire_names_a_top_level_function() {
    let nested = check("function Outer() {\n  function Inner() { }\n  fire Inner()\n}\n");
    assert_eq!(nested.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_FIRE_NOT_TOP_LEVEL"]);
    assert!(nested[0].message.contains("'Inner'"), "{}", nested[0].message);
    assert_eq!(codes("function Outer() {\n  fire Decide(\"x\")\n}\n"), NONE);
}

#[test]
fn a_fire_reaches_an_exported_function_of_another_file() {
    let import = "import { settle } from \"lib/decide\"\n";
    assert_eq!(codes(&format!("{import}{}", go("fire settle(\"x\")\n"))), NONE);
    assert_eq!(codes(&format!("{import}{}", go("fire settle(5)\n"))), ["MOV_CALL_ARG_TYPE"]);
}

#[test]
fn a_fire_does_not_reach_a_listen_block() {
    let found = codes("listen to c-[:Channels]->-[m:Messages]-> fire Seen {\n  return m.Id\n}\nfunction Go() {\n  fire Seen(\"x\")\n}\n");
    assert!(found.contains(&"MOV_LISTEN_HANDLER_CALLED".to_string()), "{found:?}");
    assert!(!found.contains(&"MOV_FIRE_NOT_FUNCTION".to_string()), "{found:?}");
}

#[test]
fn a_fire_carries_no_code() {
    assert!(codes(&go("fire Run(() => { return \"x\" })\n")).contains(&"MOV_FIRE_CLOSURE_ARG".to_string()));
    let held: Vec<Diagnostic> = check(&go("g = () => { return \"x\" }\nfire Run(g)\n")).into_iter().filter(|d| d.code == "MOV_FIRE_CLOSURE_ARG").collect();
    assert_eq!(held.len(), 1);
    assert!(held[0].message.contains("'Run'"), "{}", held[0].message);
    // A function named as the argument is code too.
    assert!(codes(&go("fire Run(Decide)\n")).contains(&"MOV_FIRE_CLOSURE_ARG".to_string()));
    // The same call, not fired, takes the closure.
    assert_eq!(codes(&go("g = () => { return \"x\" }\nRun(g)\n")), NONE);
}

/// A fire starts a run from inside one; written at the top of a file it
/// would run in none, so it is refused rather than skipped.
#[test]
fn a_fire_outside_a_function_is_refused() {
    let held = check("fire Decide(\"x\")\n");
    assert_eq!(held.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_FIRE_OUTSIDE_FUNCTION"]);
    assert!(held[0].message.contains("'fire Decide'") && held[0].message.contains("function"), "{}", held[0].message);
    // Wherever a body runs, it stands.
    assert_eq!(codes(&go("fire Decide(\"x\")\n")), NONE);
    assert_eq!(codes(&go("c-[ch:Channels]-> {\n  fire Decide(ch.Name)\n}\n")), NONE);
    assert_eq!(codes(&go("if (true) {\n  fire Decide(\"x\")\n}\n")), NONE);
    assert_eq!(codes(&go("f = () => {\n  fire Decide(\"x\")\n}\nf()\n")), NONE);
    assert_eq!(codes("listen to c-[:Channels]->-[m:Messages]-> fire Seen {\n  fire Decide(m.Text)\n}\n"), NONE);
}

/// A walk's block runs where it is written: one at the top of a file is
/// still in no function, and a fire in it is refused as one beside it is.
#[test]
fn a_fire_in_a_walk_at_the_top_of_a_file_is_refused() {
    let held = codes("c-[ch:Channels]-> {\n  fire Decide(ch.Name)\n}\n");
    assert_eq!(held.iter().filter(|code| *code == "MOV_FIRE_OUTSIDE_FUNCTION").count(), 1, "{held:?}");
    let nested = codes("c-[ch:Channels]-> {\n  ch-[m:Messages]-> {\n    fire Decide(m.Text)\n  }\n}\n");
    assert_eq!(nested.iter().filter(|code| *code == "MOV_FIRE_OUTSIDE_FUNCTION").count(), 1, "{nested:?}");
    // A function written in such a block is one: its own body is where a run reaches.
    let within = codes("c-[ch:Channels]-> {\n  f = () => {\n    fire Decide(\"x\")\n  }\n}\n");
    assert!(!within.iter().any(|code| code == "MOV_FIRE_OUTSIDE_FUNCTION"), "{within:?}");
}
