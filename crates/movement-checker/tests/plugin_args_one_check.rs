//! A plugin's argument meets one check wherever the call is written: in a
//! plain call, inside a listen's filter and inside a wait's WHERE the same
//! mistake gets the same code and the same words (only where it points
//! differs), and those are the words a function's argument gets. Only
//! errors are compared: a warning about the program around the call (a
//! function no listen fires) is not the call's.

#[path = "support/sides.rs"]
mod sides;
use sides::check_source;
use movement_checker::CheckOptions;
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

/// A plugin's input declared as a list of present numbers, as a function's
/// `<number[]>` parameter; one declared as a list whose members may be
/// absent, as `<(number | null)[]>`; and a record input with such a list
/// as a member.
fn list_catalog() -> CatalogSnapshot {
    let numbers = json!({ "kind": "list", "of": "number" });
    let schema = json!({
        "positions": {
            "Message": {
                "properties": { "Name": "text", "Amount": "number", "Maybe Amount": { "kind": "maybeAbsent", "of": "number" } },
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
            "@acme/rules/any": pure("any", json!({ "xs": numbers.clone() })),
            "@acme/rules/anyKnown": pure("anyKnown", json!({ "xs": { "kind": "list", "of": { "kind": "maybeAbsent", "of": "number" } } })),
            "@acme/rules/sum": pure("sum", json!({ "input": { "kind": "dict", "of": "json", "shape": { "xs": numbers } } }))
        }
    });
    CatalogSnapshot::load(&catalog.to_string()).unwrap()
}

/// `call` written three ways over `list_catalog`, beside the same call of a
/// function of the program declaring the same parameter (`fn_`), whose
/// errors, the callee's name swapped, are the plugin's in all three.
fn lists_told_the_same(call: &str, fn_: &str) -> Said {
    let options = || CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    let errors = |source: String| -> Said {
        check_source(&source, &list_catalog(), options()).unwrap_or_else(|e| panic!("{source}: {e:?}")).into_iter().filter(|d| d.is_error()).map(|d| (d.code.clone(), d.is_error(), d.message)).collect()
    };
    let prelude = format!("{PRELUDE}{fn_}\n");
    let function_call = call.replace("r.", "own_");
    let function = errors(format!("{prelude}function g(m: <c-[:Message]->>) {{\n  ok = {function_call}\n  return ok\n}}\n"))
        .into_iter()
        .map(|(code, error, message)| (code, error, message.replace("'own_", "'r.")))
        .collect::<Said>();
    let ways = [
        errors(format!("{prelude}function g(m: <c-[:Message]->>) {{\n  ok = {call}\n  return ok\n}}\n")),
        errors(format!("{prelude}listen to c-[m:Messages WHERE {call}]-> fire f\n")),
        errors(format!("{prelude}function g(p: <c-[:Message]->>) {{\n  x = await new p-[m:Replies WHERE {call}]->\n  return x.Name\n}}\n"))
            .into_iter()
            .filter(|(code, _, _)| code != "MOV_AWAIT_IMPURE_WHERE")
            .collect(),
    ];
    for (way, said) in ["a plain call", "a listen's filter", "a wait's WHERE"].iter().zip(ways) {
        assert_eq!(said, function, "{way} differs from a function's call for {call}");
    }
    function
}

const ABSENT_MEMBER: &str = "but a member of this argument may be absent — declare <(number | null)[]>, or keep the members that are present: 'filter(xs, (x) => x != null)'";

#[test]
fn a_list_whose_members_may_be_absent_is_refused_as_a_function_refuses_it() {
    let fn_ = "function own_any(xs: <number[]>): <boolean> {\n  return true\n}";
    assert_eq!(
        lists_told_the_same("r.any([m.Amount, m.`Maybe Amount`])", fn_),
        one("MOV_CALL_ARG_TYPE", &format!("'r.any' expects number[] for 'xs' (argument 1), {ABSENT_MEMBER}"))
    );
    assert_eq!(lists_told_the_same("r.any([m.Amount, 2])", fn_), Said::new());
}

#[test]
fn a_list_whose_members_may_be_absent_inside_a_record_input_is_refused_as_a_function_refuses_it() {
    let fn_ = "function own_sum(input: <{ xs: number[] }>): <boolean> {\n  return true\n}";
    let found = lists_told_the_same("r.sum({ xs: [m.Amount, m.`Maybe Amount`] })", fn_);
    assert_eq!(found.iter().map(|(code, error, _)| (code.as_str(), *error)).collect::<Vec<_>>(), [("MOV_CALL_ARG_TYPE", true)], "{found:?}");
    assert!(found[0].2.starts_with("'r.sum' expects { xs: number[] } for 'input' (argument 1), and its key 'xs' takes number[]"), "{}", found[0].2);
    assert_eq!(lists_told_the_same("r.sum({ xs: [m.Amount, 2] })", fn_), Said::new());
}

#[test]
fn an_input_declaring_members_that_may_be_absent_takes_such_a_list() {
    let fn_ = "function own_anyKnown(xs: <(number | null)[]>): <boolean> {\n  return true\n}";
    assert_eq!(lists_told_the_same("r.anyKnown([m.Amount, m.`Maybe Amount`])", fn_), Said::new());
}
