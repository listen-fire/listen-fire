//! A plugin call written to the right of a test is checked under what the
//! test proved, as a call to a function the program declares is: the engine
//! asks the plugin only when the test let it reach the call (movement-engine
//! run.rs, `a_plugin_call_right_of_a_test_runs_only_when_the_test_lets_it`).
//! 0.16.0 refused `exists(who) && game.stacksOf(who.Id, …)`, though its own
//! refusal of the unguarded read suggested exactly that form.
//!
//! And the refusal of a read through a value that may be absent suggests
//! forms that check clean where it is offered: each case below reads the
//! suggestion out of the refusal's own text and checks the program it gives.
//!
//! The catalog: a `User` with a required `Id` and `Name`, and an `Actor`
//! edge, so `who = only(u-[:Actor]->)` may be absent. A plugin `stacksOf`
//! (`id`, `def`, both text) hands back a record with `Stacks`, imported both
//! as a package's member (`game.stacksOf`) and by its own name.

#[path = "support/sides.rs"]
mod sides;
use sides::check_source;
use movement_checker::CheckOptions;
use movement_parser::catalog::types::CatalogSnapshot;
use serde_json::json;

fn catalog() -> CatalogSnapshot {
    let schema = json!({
        "positions": { "User": { "properties": { "Id": "text", "Name": "text" }, "edges": { "Actor": { "target": "User" } } } },
        "collections": { "Users": { "target": "User" } }
    });
    let plugin = |package: Option<&str>| {
        let mut spec = json!({
            "name": "stacks_of", "args": ["id", "def"], "requiredArgs": ["id", "def"], "priced": false, "effects": {},
            "argTypes": { "id": "text", "def": "text" }, "output": { "kind": "record", "fields": { "Stacks": "number" } }
        });
        if let Some(package) = package {
            spec["package"] = json!(package);
        }
        spec
    };
    let catalog = json!({
        "adapters": { "s": { "canFire": true, "constructionArgs": [], "schemas": { "": schema } } },
        "credentials": {},
        "plugins": { "stacks_of": plugin(None), "game_stacks_of": plugin(Some("@lf/game")) }
    });
    CatalogSnapshot::load(&catalog.to_string()).unwrap()
}

/// Each error `body` draws, as code and message: `body` is the inside of
/// `go(u)`, after `who`, the actor a walk may not find, is bound.
fn errors(body: &str) -> Vec<String> {
    let source = format!(
        "import {{ s as sm }} from adapters\nimport {{ `@lf/game` as game }} from plugins\nimport {{ stacksOf }} from plugins\ns = connect sm\nfunction low(t: <text>) {{ return Text.lower(t) }}\nfunction go(u: <s-[:User]->>) {{\n  who = only(u-[:Actor]->)\n{body}\n}}\n"
    );
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(&source, &catalog(), options)
        .unwrap_or_else(|e| panic!("{source}: {e:?}"))
        .into_iter()
        .filter(|d| d.severity.is_none())
        .map(|d| format!("{} {}", d.code, d.message))
        .collect()
}

/// A call of each kind reading `X`, as an expression that is a boolean.
const CALLS: [(&str, &str); 4] = [
    ("a function the program declares", "low(X) == \"a\""),
    ("a built-in", "Text.includes(X, \"a\")"),
    ("a package's plugin", "game.stacksOf(X, \"def:a\").Stacks > 0"),
    ("a plugin imported by its name", "stacksOf(X, \"def:a\").Stacks > 0"),
];

fn plugin_calls() -> impl Iterator<Item = &'static str> {
    CALLS[2..].iter().map(|(_, call)| *call)
}

/// The game's shapes: a plugin call right of a test, in each form the
/// engine short-circuits, checks clean.
#[test]
fn a_plugin_call_right_of_a_test_is_checked_under_its_proof() {
    for call in plugin_calls() {
        let call = call.replace('X', "who.Id");
        for body in [
            format!("  up = exists(who) && {call}"),
            format!("  up = who != null && {call}"),
            format!("  up = who != null ? {call} : false"),
            format!("  up = !exists(who) || {call}"),
            format!("  up = who == null ? false : {call}"),
            format!("  if (exists(who) && {call}) {{ return 1 }}\n  return 0"),
            format!("  if (who == null || {call}) {{ return 1 }}\n  return 0"),
        ] {
            assert_eq!(errors(&body), Vec::<String>::new(), "{body}");
        }
    }
}

/// A plugin call the test does not guard stays refused: before the test, on
/// the wrong connective, or in the arm the test does not decide.
#[test]
fn a_plugin_call_the_test_does_not_guard_stays_refused() {
    for call in plugin_calls() {
        let call = call.replace('X', "who.Id");
        for body in [
            format!("  up = {call}"),
            format!("  up = {call} && exists(who)"),
            format!("  up = exists(who) || {call}"),
            format!("  up = who == null && {call}"),
            format!("  up = who != null ? false : {call}"),
            format!("  if ({call}) {{ return 1 }}\n  return 0"),
        ] {
            let found = errors(&body);
            assert!(!found.is_empty() && found.iter().all(|d| d.starts_with("MOV_ABSENT_REQUIRED")), "{body}: {found:?}");
        }
    }
}

/// The text between `before` and the next backtick of the one refusal
/// `body` draws.
fn suggested(body: &str, before: &str) -> String {
    let found = errors(body);
    assert_eq!(found.len(), 1, "{body}: {found:?}");
    assert!(found[0].starts_with("MOV_ABSENT_REQUIRED"), "{body}: {found:?}");
    let (_, rest) = found[0].split_once(before).unwrap_or_else(|| panic!("{body}: no '{before}' in {found:?}"));
    rest.split('`').next().unwrap().to_string()
}

/// The refusal of `who.Id` read inside a call suggests a test (`exists(who)
/// && who.Id …`) and an `if` (`if (exists(who)) { … }`); each, taken as
/// written, checks clean for every kind of call. Its third suggestion,
/// `who?.Id`, checks clean where the call takes an absent value (the
/// built-in); a function the program declares with a `<text>` parameter
/// does not, nor does a plugin declaring a text input, and each refusal
/// says so, with its own remedy.
#[test]
fn the_refusal_s_suggestions_check_clean_inside_every_kind_of_call() {
    for (kind, call) in CALLS {
        let unguarded = format!("  up = {}", call.replace('X', "who.Id"));
        let test = suggested(&unguarded, "test it first: `");
        let guard = test.strip_suffix("who.Id …").unwrap_or_else(|| panic!("{kind}: the test suggested is {test}"));
        let tested = format!("  up = {guard}{}", call.replace('X', "who.Id"));
        assert_eq!(errors(&tested), Vec::<String>::new(), "{kind}: {tested}");

        let inside = suggested(&unguarded, "read it inside `");
        let block = inside.replace('…', &format!("up = {}", call.replace('X', "who.Id")));
        let blocked = format!("  {block}");
        assert_eq!(errors(&blocked), Vec::<String>::new(), "{kind}: {blocked}");

        let optional = suggested(&unguarded, "Read it with `");
        let chained = format!("  up = {}", call.replace('X', &optional));
        let found = errors(&chained);
        if kind != "a built-in" {
            assert_eq!(found.len(), 1, "{kind}: {chained}: {found:?}");
            assert!(found[0].starts_with("MOV_CALL_ARG_TYPE") && found[0].contains("x ?? …"), "{kind}: {chained}: {found:?}");
        } else {
            assert_eq!(found, Vec::<String>::new(), "{kind}: {chained}");
        }
    }
}
