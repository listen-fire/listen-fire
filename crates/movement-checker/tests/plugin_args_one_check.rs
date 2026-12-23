//! A plugin's argument meets one check wherever the call is written: in a
//! plain call, inside a listen's filter and inside a wait's WHERE the same
//! mistake gets the same code and the same words (only where it points
//! differs), and those are the words a function's argument gets. Only
//! errors are compared: a warning about the program around the call (a
//! function no listen fires) is not the call's.

use movement_checker::{CheckOptions, check_source};
use movement_parser::catalog::types::CatalogSnapshot;
use serde_json::json;

type Said = Vec<(String, bool, String)>;

fn catalog() -> CatalogSnapshot {
    let tier = json!({ "kind": "branded", "of": { "kind": "enum", "options": ["free", "paid"] }, "brands": ["claim:plan/tier"] });
    let schema = json!({
        "positions": {
            "Message": {
                "properties": {
                    "Name": "text",
                    "Amount": "number",
                    "Maybe Amount": { "kind": "maybeAbsent", "of": "number" },
                    "Tier": tier.clone()
                },
                "edges": { "Replies": { "target": "Message", "readable": false, "listenable": true, "delivery": "connection" } }
            }
        },
        "collections": { "Messages": { "target": "Message", "listenable": true, "delivery": "connection" } },
        "writableRoots": {}
    });
    let pure = |name: &str, arg_types: serde_json::Value| {
        let args: Vec<String> = arg_types.as_object().unwrap().keys().cloned().collect();
        json!({ "args": args, "priced": false, "requiredArgs": args, "argTypes": arg_types, "effects": {}, "output": { "kind": "value", "type": "boolean" }, "package": "@acme/rules", "name": name, "pure": true })
    };
    let catalog = json!({
        "adapters": { "chat": { "canFire": true, "constructionArgs": [], "schemas": { "": schema } } },
        "credentials": {},
        "plugins": {
            "@acme/rules/over": pure("over", json!({ "n": "number" })),
            "@acme/rules/convert": pure("convert", json!({ "input": { "kind": "dict", "of": "json", "shape": { "amount": "number", "base": "text" } } })),
            "@acme/rules/allows": pure("allows", json!({ "level": { "kind": "enum", "options": ["read", "write"] } })),
            "@acme/rules/plan": pure("plan", json!({ "tier": tier }))
        }
    });
    CatalogSnapshot::load(&catalog.to_string()).unwrap()
}

fn said(source: &str) -> Said {
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(source, &catalog(), options).unwrap_or_else(|e| panic!("{source}: {e:?}")).into_iter().filter(|d| d.is_error()).map(|d| (d.code.clone(), d.is_error(), d.message)).collect()
}

const PRELUDE: &str = "import { `@acme/rules` as r } from plugins\nimport { chat } from adapters\nc = connect chat\nfunction f(m: <c-[:Message]->>) {\n  return m.Name\n}\n";

/// What `call` (a test of `m`, a message) is told written three ways: as a
/// plain call, inside a listen's filter, inside a wait's WHERE.
fn three_ways(call: &str) -> [Said; 3] {
    [
        said(&format!("{PRELUDE}function g(m: <c-[:Message]->>) {{\n  ok = {call}\n  return ok\n}}\n")),
        said(&format!("{PRELUDE}listen to c-[m:Messages WHERE {call}]-> fire f\n")),
        said(&format!("{PRELUDE}function g(p: <c-[:Message]->>) {{\n  x = await new p-[m:Replies WHERE {call}]->\n  return x.Name\n}}\n")),
    ]
}

/// The one thing `call` is told, the same all three ways. What a WHERE can
/// run at all is the place's own rule, not the argument's: a wait refuses a
/// record literal in its WHERE (MOV_AWAIT_IMPURE_WHERE) wherever it is
/// written, so that refusal is left out of the comparison.
fn told_the_same(call: &str) -> Said {
    let [plain, listen, wait] = three_ways(call);
    let wait: Said = wait.into_iter().filter(|(code, _, _)| code != "MOV_AWAIT_IMPURE_WHERE").collect();
    assert_eq!(listen, plain, "a listen's filter and a plain call differ for {call}");
    assert_eq!(wait, plain, "a wait's WHERE and a plain call differ for {call}");
    plain
}

fn one(code: &str, message: &str) -> Said {
    vec![(code.to_string(), true, message.to_string())]
}

#[test]
fn a_wrongly_typed_value_is_told_the_same_three_ways() {
    assert_eq!(told_the_same("r.over(m.Name)"), one("MOV_CALL_ARG_TYPE", "'r.over' expects number for 'n' (argument 1), but this argument is text"));
}

#[test]
fn a_right_value_checks_clean_three_ways() {
    assert_eq!(told_the_same("r.over(m.Amount)"), Said::new());
    assert_eq!(told_the_same("r.convert({ amount: m.Amount, base: m.Name })"), Said::new());
}

const CONVERT: &str = "'r.convert' expects { amount: number, base: text } for 'input' (argument 1)";

#[test]
fn a_record_input_missing_a_member_is_told_the_same_three_ways() {
    assert_eq!(told_the_same("r.convert({ amount: m.Amount })"), one("MOV_CALL_ARG_TYPE", &format!("{CONVERT}, but this argument is missing the key 'base'")));
}

#[test]
fn a_record_input_with_a_member_of_the_wrong_type_is_told_the_same_three_ways() {
    assert_eq!(
        told_the_same("r.convert({ amount: m.Name, base: m.Name })"),
        one("MOV_CALL_ARG_TYPE", &format!("{CONVERT}, and its key 'amount' takes number, but the value given for it is text"))
    );
}

#[test]
fn a_record_input_with_a_member_it_does_not_take_is_told_the_same_three_ways() {
    assert_eq!(
        told_the_same("r.convert({ amount: m.Amount, base: m.Name, rate: 2 })"),
        one("MOV_CALL_ARG_TYPE", &format!("{CONVERT}, which has no key 'rate' — did you mean 'base'?"))
    );
}

#[test]
fn a_text_written_in_place_for_an_option_set_is_accepted_three_ways() {
    // A function taking `<"read" | "write">` accepts the choice written inline.
    assert_eq!(told_the_same("r.allows(\"read\")"), Said::new());
    let found = told_the_same("r.allows(\"owner\")");
    assert_eq!(found.iter().map(|(code, error, _)| (code.as_str(), *error)).collect::<Vec<_>>(), [("MOV_ENUM_UNKNOWN_VALUE", true)], "{found:?}");
}

#[test]
fn plain_text_handed_to_a_branded_option_set_is_told_the_same_three_ways() {
    let found = told_the_same("r.plan(m.Name)");
    assert_eq!(found.iter().map(|(code, error, _)| (code.as_str(), *error)).collect::<Vec<_>>(), [("MOV_ENUM_PLAIN_TEXT", true)], "{found:?}");
    assert!(found[0].2.starts_with("'r.plan' expects "), "{}", found[0].2);
    assert_eq!(told_the_same("r.plan(m.Tier)"), Said::new());
}

#[test]
fn a_value_that_may_be_absent_is_told_the_same_three_ways() {
    assert_eq!(
        told_the_same("r.over(m.`Maybe Amount`)"),
        one("MOV_CALL_ARG_TYPE", "'r.over' expects number for 'n' (argument 1), but this argument may be absent — fill it first ('x ?? …')")
    );
    assert_eq!(told_the_same("r.over(null)"), one("MOV_CALL_ARG_TYPE", "'r.over' expects number for 'n' (argument 1), but null is absent, and this type may not be — fill it first ('x ?? …')"));
}
