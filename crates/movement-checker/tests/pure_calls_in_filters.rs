//! A listen's filter and a wait's WHERE may call a pure function: a stdlib
//! function with no effects, or a plugin whose spec declares itself pure
//! (a host function such as `team.isMember`). Its arguments are judged as
//! the filter is: a hop's fields, literals, other pure calls. Anywhere else
//! a call nested in an expression is bound first (MOV_CALL_NESTED), and the
//! plan orders each AND and OR so a host is asked last.

#[path = "support/sides.rs"]
mod sides;
use sides::check_source;
use movement_checker::{CheckOptions, Diagnostic};
use movement_parser::catalog::types::CatalogSnapshot;
use movement_parser::listen_plan::ListenPlan;
use movement_parser::lowering::expression::{Expression, LogicalOp};
use serde_json::json;

fn branded(brands: &[&str]) -> serde_json::Value {
    json!({ "kind": "branded", "of": "text", "brands": brands })
}

fn catalog() -> CatalogSnapshot {
    let email = branded(&["claim:email/address"]);
    let schema = json!({
        "positions": {
            "Message": {
                "properties": {
                    "Channel": "text",
                    "From": "text",
                    "User Email": email,
                    "Maybe Email": { "kind": "maybeAbsent", "of": email },
                    "Name": "text"
                },
                "propertyCapabilities": { "Channel": { "filterOperators": ["eq"] } },
                "edges": {
                    "Replies": { "target": "Message", "readable": false, "listenable": true, "delivery": "connection" }
                }
            }
        },
        "collections": {
            "Messages": { "target": "Message", "listenable": true, "delivery": "connection" },
            "Threads": { "target": "Message", "listenable": true, "delivery": "connection", "capability": { "filter": "native", "supportsLimit": false } }
        },
        "writableRoots": {}
    });
    let user = json!({
        "Id": "text",
        "Email": email.clone(),
        "Name": { "kind": "maybeAbsent", "of": "text" },
        "Level": { "kind": "enum", "options": ["read", "write", "admin"] }
    });
    let catalog = json!({
        "adapters": { "slack": { "canFire": true, "constructionArgs": [], "schemas": { "": schema } } },
        "credentials": {},
        "plugins": {
            "@lf-platform/team/isMember": {
                "args": ["e"], "priced": false, "requiredArgs": ["e"], "argTypes": { "e": email }, "effects": {},
                "output": { "kind": "value", "type": "boolean" }, "package": "@lf-platform/team", "name": "isMember",
                "pure": true, "maxAgeSeconds": 300
            },
            "@lf-platform/team/userFor": {
                "args": ["e"], "priced": false, "requiredArgs": ["e"], "argTypes": { "e": email }, "effects": {},
                "output": { "kind": "record", "fields": user.clone(), "maybeAbsent": true },
                "package": "@lf-platform/team", "name": "userFor", "pure": true
            },
            "@lf-platform/team/ownerOf": {
                "args": ["e"], "priced": false, "requiredArgs": ["e"], "argTypes": { "e": email }, "effects": {},
                "output": { "kind": "record", "fields": user },
                "package": "@lf-platform/team", "name": "ownerOf", "pure": true
            },
            "@lf-platform/team/score": {
                "args": ["n"], "priced": false, "requiredArgs": ["n"], "argTypes": { "n": "number" }, "effects": {},
                "output": { "kind": "value", "type": "boolean" }, "package": "@lf-platform/team", "name": "score", "pure": true
            },
            "@lf-platform/team/check": {
                "args": ["e", "strict"], "priced": false, "requiredArgs": ["e"], "argTypes": { "e": email, "strict": "boolean" }, "effects": {},
                "output": { "kind": "value", "type": "boolean" }, "package": "@lf-platform/team", "name": "check", "pure": true
            },
            "@lf-platform/team/isGuest": {
                "args": ["e"], "priced": false, "requiredArgs": ["e"], "argTypes": { "e": email }, "effects": {},
                "output": { "kind": "value", "type": "boolean" }, "package": "@lf-platform/team", "name": "isGuest"
            }
        }
    });
    CatalogSnapshot::load(&catalog.to_string()).unwrap()
}

const PRELUDE: &str = "import { `@lf-platform/team` as t } from plugins\nimport { slack } from adapters\ns = connect slack\nfunction f(m: <s-[:Message]->>) { return m.Name }\n";

fn options() -> CheckOptions<'static> {
    CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones }
}

/// Every error (a warning is not one).
fn errors_of(source: &str) -> Vec<Diagnostic> {
    let source = format!("{PRELUDE}{source}");
    check_source(&source, &catalog(), options()).unwrap_or_else(|e| panic!("{source}: {e:?}")).into_iter().filter(|d| d.is_error()).collect()
}

fn codes(found: &[Diagnostic]) -> Vec<&str> {
    found.iter().map(|d| d.code.as_str()).collect()
}

fn listen(filter: &str) -> Vec<Diagnostic> {
    errors_of(&format!("listen to s-[m:Messages WHERE {filter}]-> fire f\n"))
}

/// The errors of a run that waits for a reply to the message it was fired with.
fn wait(filter: &str) -> Vec<Diagnostic> {
    errors_of(&format!("function go(p: <s-[:Message]->>) {{\n  r = await new p-[x:Replies WHERE {filter}]->\n  return r.Name\n}}\n"))
}

fn plans_of(filter: &str) -> Vec<ListenPlan> {
    plans_on("Messages", filter)
}

fn plans_on(collection: &str, filter: &str) -> Vec<ListenPlan> {
    let source = format!("{PRELUDE}listen to s-[m:{collection} WHERE {filter}]-> fire f\n");
    let program = movement_parser::stmt::parse_program(&source, false).unwrap_or_else(|e| panic!("{source}: {}", e.message));
    let answer = movement_checker::answer::check_answer(&program, &catalog(), options());
    let errors: Vec<_> = answer.diagnostics.iter().filter(|d| d.is_error()).map(|d| d.code.clone()).collect();
    assert_eq!(errors, Vec::<String>::new(), "{source}");
    answer.listens
}

#[test]
fn a_pure_plugin_call_checks_in_a_listen_filter() {
    let found = listen("m.Channel == \"C1\" AND t.isMember(m.`User Email`)");
    assert_eq!(codes(&found), Vec::<&str>::new(), "{found:#?}");
}

#[test]
fn a_wrong_count_in_a_filter_reads_as_a_call_statement_does() {
    let message = |found: &[Diagnostic]| found.iter().map(|d| (d.code.clone(), d.message.clone())).collect::<Vec<_>>();
    let many = listen("t.isMember(m.`User Email`, m.Name)");
    assert_eq!(message(&many), vec![("MOV_CALL_ARITY".to_string(), "'t.isMember' takes 1 argument, got 2".to_string())]);
    let few = wait("t.isMember()");
    assert_eq!(message(&few), vec![("MOV_CALL_ARITY".to_string(), "'t.isMember' takes 1 argument, got 0".to_string()), ("MOV_CALL_ARG_MISSING".to_string(), "'t.isMember' is missing the argument 'e' — pass one argument per parameter, in order: t.isMember(e)".to_string())]);
}

#[test]
fn an_impure_plugin_in_a_filter_is_refused() {
    let found = listen("m.Channel == \"C1\" AND t.isGuest(m.`User Email`)");
    assert_eq!(codes(&found), ["MOV_LISTEN_IMPURE_WHERE"], "{found:#?}");
    assert!(found[0].message.contains("'t.isGuest' does not declare itself pure"), "{}", found[0].message);
}

#[test]
fn a_stdlib_function_checks_in_a_listen_filter() {
    let found = listen("Text.regexExtract(m.From, \"@([^@]+)$\", 1) == \"acme.com\"");
    assert_eq!(codes(&found), Vec::<&str>::new(), "{found:#?}");
    let found = listen("m.Channel == \"C1\" AND Text.lower(m.Name) == \"deals\"");
    assert_eq!(codes(&found), Vec::<&str>::new(), "{found:#?}");
    // A function with an effect stays refused: `Date.today` reads the clock.
    let found = listen("Text.concat(m.Name, Date.format(Date.today(\"UTC\"), \"YYYY-MM-DD\")) == \"x\"");
    assert_eq!(codes(&found), ["MOV_LISTEN_IMPURE_WHERE"], "{found:#?}");
}

/// A random draw is an effect of the run as a clock read is: a listen's
/// filter and a wait's WHERE, judged without the run, refuse one, naming it.
#[test]
fn a_random_draw_in_a_filter_is_refused_as_a_clock_read_is() {
    for found in [listen("Number.random(2) == 0"), listen("count(List.shuffle([m.Name])) == 1"), wait("count(List.sample([x.Name], 1)) == 1")] {
        assert_eq!(found.len(), 1, "{found:#?}");
        assert!(matches!(found[0].code.as_str(), "MOV_LISTEN_IMPURE_WHERE" | "MOV_AWAIT_IMPURE_WHERE"), "{found:#?}");
        assert!(found[0].message.contains("draws at random"), "{}", found[0].message);
    }
}

#[test]
fn a_pure_call_reads_only_what_the_filter_may() {
    // An argument of a pure call is judged as the filter is: a name the run
    // binds is not a hop.
    let found = errors_of("e = \"x\"\nlisten to s-[m:Messages WHERE Text.lower(e) == \"deals\"]-> fire f\n");
    assert_eq!(codes(&found), ["MOV_LISTEN_IMPURE_WHERE"], "{found:#?}");
    assert!(found[0].message.contains("'e' is neither"), "{}", found[0].message);
    // An impure call nested in a pure one is refused by its own name.
    let found = listen("t.isMember(Text.concat(m.Name, Date.format(Date.today(\"UTC\"), \"YYYY-MM-DD\"))) == true");
    assert_eq!(codes(&found), ["MOV_BRAND_REQUIRED", "MOV_LISTEN_IMPURE_WHERE"], "{found:#?}");
}

#[test]
fn the_brand_rule_holds_inside_a_filter() {
    let found = listen("t.isMember(m.From)");
    assert_eq!(codes(&found), ["MOV_BRAND_REQUIRED"], "{found:#?}");
    let found = listen("t.isMember(\"a@x.com\")");
    assert_eq!(codes(&found), ["MOV_BRAND_REQUIRED"], "{found:#?}");
    // An operation drops the brand.
    let found = listen("t.isMember(Text.lower(m.`User Email`))");
    assert_eq!(codes(&found), ["MOV_BRAND_REQUIRED"], "{found:#?}");
}

#[test]
fn a_maybe_absent_claim_must_be_narrowed_before_a_pure_call() {
    let found = listen("t.isMember(m.`Maybe Email`)");
    assert_eq!(codes(&found), ["MOV_CALL_ARG_TYPE"], "{found:#?}");
    assert!(found[0].message.ends_with("but this argument may be absent — fill it first ('x ?? …')"), "{}", found[0].message);
    let found = listen("m.`Maybe Email` != null AND t.isMember(m.`Maybe Email`)");
    assert_eq!(codes(&found), Vec::<&str>::new(), "{found:#?}");
}

#[test]
fn a_pure_call_checks_in_a_wait_where() {
    let found = wait("x.Channel == \"C1\" AND t.isMember(x.`User Email`)");
    assert_eq!(codes(&found), Vec::<&str>::new(), "{found:#?}");
    let found = wait("Text.lower(x.Name) == \"yes\"");
    assert_eq!(codes(&found), Vec::<&str>::new(), "{found:#?}");
    let found = wait("t.isGuest(x.`User Email`)");
    assert_eq!(codes(&found), ["MOV_AWAIT_IMPURE_WHERE"], "{found:#?}");
    assert!(found[0].message.contains("'t.isGuest', which does not declare itself pure"), "{}", found[0].message);
    assert_eq!(codes(&wait("t.isMember(x.`Maybe Email`)")), ["MOV_CALL_ARG_TYPE"]);
    let found = wait("x.`Maybe Email` != null AND t.isMember(x.`Maybe Email`)");
    assert_eq!(codes(&found), Vec::<&str>::new(), "{found:#?}");
}

/// A function the program declares, or a plugin, that changes nothing is
/// taken in a walk's WHERE or ORDER BY (tests/walk_head_calls.rs has the
/// refusals). The walk's alias handed to the function is the record, never
/// a field of it.
#[test]
fn a_function_of_the_walks_record_that_changes_nothing_is_taken_in_its_where_or_order_by() {
    for walk in ["s-[m:Messages WHERE f(m) == \"a\"]->", "s-[m:Messages ORDER BY f(m)]->", "s-[m:Messages WHERE t.isMember(m.`User Email`)]->"] {
        let found = errors_of(&format!("function go() {{\n  xs = {walk} {{\n    return m.Name\n  }}\n  return xs\n}}\n"));
        assert_eq!(codes(&found), Vec::<&str>::new(), "{walk}: {found:#?}");
    }
}

#[test]
fn a_function_that_can_wait_in_a_walks_order_by_is_refused_as_one_that_may_wait() {
    let later = "function later(m: <s-[:Message]->>) {\n  await sleep(1d)\n  return m.Name\n}\n";
    let found = errors_of(&format!("{later}function go() {{\n  xs = s-[m:Messages ORDER BY later(m)]-> {{\n    return m.Name\n  }}\n  return xs\n}}\n"));
    assert_eq!(codes(&found), ["MOV_CALL_NESTED"], "{found:#?}");
    assert!(found[0].message.starts_with("'later(…)' may wait ('await'), and a walk's WHERE and ORDER BY are read once per record"), "{}", found[0].message);
}

#[test]
fn a_call_outside_a_filter_is_judged_by_what_it_does() {
    // A run's walk reads its WHERE once per landing: a plugin that declares
    // it changes nothing is taken there.
    let found = errors_of("function go() {\n  xs = s-[m:Messages WHERE t.isMember(m.`User Email`)]->\n  return xs\n}\n");
    assert_eq!(codes(&found), Vec::<&str>::new(), "{found:#?}");
    let found = errors_of("function go() {\n  xs = s-[m:Messages WHERE m.Channel == \"C1\"]->-[x:Replies WHERE t.isMember(x.`User Email`)]->\n  return xs\n}\n");
    assert!(!codes(&found).contains(&"MOV_CALL_NESTED"), "{found:#?}");
    // A wait judges only the hop it waits on: the walk after it takes a
    // plugin that declares it changes nothing, pure or not, as the engine
    // runs it there.
    let found = errors_of("function go(c: <s-[:Message]->>) {\n  r = await new c-[x:Replies WHERE x.Name == \"y\"]->\n  xs = s-[m:Messages WHERE t.isGuest(m.`User Email`)]->\n  return xs\n}\n");
    assert_eq!(codes(&found), Vec::<&str>::new(), "{found:#?}");
    // A call in a value's expression is run first and its answer read in
    // its place, as before.
    let found = errors_of("function go(e: <text & Brand<\"claim:email/address\">>) {\n  x = t.isMember(e) == true\n  return x\n}\n");
    assert_eq!(codes(&found), Vec::<&str>::new(), "{found:#?}");
}

#[test]
fn a_dotted_call_off_a_record_is_refused() {
    // `r.lower(…)` once read as a built-in scoped to `r`; it now reads as one
    // dotted call, and nothing at run time names it.
    let found = errors_of("function go(r: <s-[:Message]->>) {\n  return r.lower(r.Name)\n}\n");
    assert_eq!(codes(&found), ["MOV_FUNCTION_UNKNOWN"], "{found:#?}");
    // A bare `Name` is its own error; the call is refused as well.
    let found = errors_of("function go(r: <s-[:Message]->>) {\n  x = r.lower(Name)\n  return x\n}\n");
    assert!(codes(&found).contains(&"MOV_FUNCTION_UNKNOWN"), "{found:#?}");
    let found = errors_of("function go(r: <s-[:Message]->>) {\n  x = r.lower(r.Name)\n  return x\n}\n");
    assert_eq!(codes(&found), ["MOV_FUNCTION_UNKNOWN"], "{found:#?}");
    let found = errors_of("function go(r: <s-[:Message]->>) {\n  xs = r-[m:Replies WHERE r.lower(m.Name) == \"a\"]->\n  return xs\n}\n");
    assert!(codes(&found).contains(&"MOV_FUNCTION_UNKNOWN"), "{found:#?}");
}

#[test]
fn fail_is_refused_in_a_filter() {
    let found = listen("m.Channel == \"C1\" AND Text.lower(ERROR(\"no\")) == \"x\"");
    let found: Vec<_> = found.into_iter().filter(|d| d.code == "MOV_LISTEN_IMPURE_WHERE").collect();
    assert_eq!(found.len(), 1);
    assert!(found[0].message.contains("cannot fail"), "{}", found[0].message);
}

#[test]
fn fail_is_refused_in_a_wait() {
    let found = wait("Text.lower(ERROR(\"no\")) == \"x\"");
    let found: Vec<_> = found.into_iter().filter(|d| d.code == "MOV_AWAIT_IMPURE_WHERE").collect();
    assert_eq!(found.len(), 1);
    assert!(found[0].message.contains("cannot fail"), "{}", found[0].message);
}

/// The top-level terms of `filter` as the plan keeps them: its operands when
/// it is an AND, else itself.
fn terms(filter: &Expression) -> Vec<String> {
    match filter {
        Expression::Logical { op: LogicalOp::And, operands } => operands.iter().map(|o| movement_checker::families::filter_split::spell(o, Some("m"))).collect(),
        other => vec![movement_checker::families::filter_split::spell(other, Some("m"))],
    }
}

#[test]
fn host_calls_are_ordered_last() {
    let plans = plans_of("t.isMember(m.`User Email`) AND m.Channel == \"C1\"");
    let hop = &plans[0].hops[0];
    let checked = hop.checked.as_ref().expect("the host checks the filter");
    // The plan names the plugin by its catalog key, which is what the host
    // invokes: the program's name for it is the program's alone.
    assert_eq!(terms(checked), ["m.Channel == \"C1\"", "@lf-platform/team/isMember(m.`User Email`)"]);
    assert!(hop.asks_host, "{hop:#?}");
    // An OR is ordered alike, inside an AND.
    let plans = plans_of("(t.isMember(m.`User Email`) OR m.Name == \"ann\") AND m.Channel == \"C1\"");
    let checked = plans[0].hops[0].checked.as_ref().unwrap();
    assert_eq!(terms(checked), ["m.Channel == \"C1\"", "m.Name == \"ann\" OR @lf-platform/team/isMember(m.`User Email`)"]);
    // Terms that ask no host keep the order they were written in.
    let plans = plans_of("m.Name == \"ann\" AND t.isMember(m.`User Email`) AND m.Channel == \"C1\"");
    let checked = plans[0].hops[0].checked.as_ref().unwrap();
    assert_eq!(terms(checked), ["m.Name == \"ann\"", "m.Channel == \"C1\"", "@lf-platform/team/isMember(m.`User Email`)"]);
    // A stdlib call is evaluated by the judge, and asks no host.
    let plans = plans_of("Text.lower(m.Name) == \"deals\"");
    assert!(!plans[0].hops[0].asks_host, "{:#?}", plans[0].hops[0]);
    // A plan whose filter asks no host says nothing of it.
    let plans = plans_of("m.Channel == \"C1\"");
    assert!(serde_json::to_value(&plans[0]).unwrap()["hops"][0].get("asksHost").is_none());
    let plans = plans_of("t.isMember(m.`User Email`)");
    assert_eq!(serde_json::to_value(&plans[0]).unwrap()["hops"][0]["asksHost"], json!(true));
}


#[test]
fn a_call_is_never_taken_by_the_module() {
    let plans = plans_on("Threads", "t.isMember(m.`User Email`) AND Text.lower(m.Name) == \"ann\" AND m.Channel == \"C1\"");
    let hop = &plans[0].hops[0];
    let spelled = |e: &Option<Expression>| e.as_ref().map(terms).unwrap_or_default();
    assert_eq!(spelled(&hop.taken), ["m.Channel == \"C1\""]);
    assert_eq!(spelled(&hop.checked), ["Text.lower(m.Name) == \"ann\"", "@lf-platform/team/isMember(m.`User Email`)"]);
    assert!(hop.asks_host);
}

#[test]
fn a_field_of_a_pure_answer_is_read_with_optional_chaining() {
    let found = listen("m.`User Email` != null AND t.userFor(m.`User Email`)?.Level == \"admin\"");
    assert_eq!(codes(&found), Vec::<&str>::new(), "{found:#?}");
    let found = wait("t.userFor(x.`User Email`)?.Level == \"admin\"");
    assert_eq!(codes(&found), Vec::<&str>::new(), "{found:#?}");
    // The field's own absence carries through, as any read's does.
    let found = listen("t.userFor(m.`User Email`)?.Name == \"Ann\"");
    assert_eq!(codes(&found), Vec::<&str>::new(), "{found:#?}");
    // The value it is compared with is held to the field's type.
    let found = listen("t.userFor(m.`User Email`)?.Level == \"owner\"");
    assert_eq!(codes(&found), ["MOV_ENUM_UNKNOWN_VALUE"], "{found:#?}");
}

#[test]
fn a_field_of_a_pure_answer_that_may_be_none_needs_optional_chaining() {
    let found = listen("t.userFor(m.`User Email`).Level == \"admin\"");
    assert_eq!(codes(&found), ["MOV_ABSENT_REQUIRED"], "{found:#?}");
    assert!(found[0].message.contains("t.userFor(…)?.Level"), "{}", found[0].message);
    assert_eq!(codes(&wait("t.userFor(x.`User Email`).Level == \"admin\"")), ["MOV_ABSENT_REQUIRED"]);
    // An answer that is always a record is read with `.` or `?.`.
    assert_eq!(codes(&listen("t.ownerOf(m.`User Email`).Level == \"admin\"")), Vec::<&str>::new());
    assert_eq!(codes(&listen("t.ownerOf(m.`User Email`)?.Level == \"admin\"")), Vec::<&str>::new());
}

#[test]
fn a_field_a_pure_answer_does_not_have_is_refused() {
    let found = listen("t.userFor(m.`User Email`)?.Rank == \"admin\"");
    assert_eq!(codes(&found), ["MOV_UNKNOWN_PROPERTY"], "{found:#?}");
    assert!(found[0].message.contains("Rank"), "{}", found[0].message);
    assert_eq!(codes(&wait("t.ownerOf(x.`User Email`).Rank == \"admin\"")), ["MOV_UNKNOWN_PROPERTY"]);
    // A value that is no record has no fields.
    let found = listen("t.isMember(m.`User Email`).Level == \"admin\"");
    assert_eq!(codes(&found), ["MOV_UNKNOWN_PROPERTY"], "{found:#?}");
}

#[test]
fn a_field_of_an_answer_is_judged_as_the_call_is() {
    // The read is the call's: an impure plugin stays refused.
    let found = errors_of("listen to s-[m:Messages WHERE t.isGuest(m.`User Email`) == true AND t.userFor(m.`User Email`)?.Level == \"admin\"]-> fire f\n");
    assert_eq!(codes(&found), ["MOV_LISTEN_IMPURE_WHERE"], "{found:#?}");
    // A run's walk takes the call, its answer's field read as anywhere.
    let found = errors_of("function go() {\n  xs = s-[m:Messages WHERE t.userFor(m.`User Email`)?.Level == \"admin\"]->\n  return xs\n}\n");
    assert_eq!(codes(&found), Vec::<&str>::new(), "{found:#?}");
    let found = errors_of("function go() {\n  xs = s-[m:Messages WHERE t.userFor(m.`User Email`)?.Rank == \"admin\"]->\n  return xs\n}\n");
    assert_eq!(codes(&found), ["MOV_UNKNOWN_PROPERTY"], "{found:#?}");
    // The plan names the plugin by its key and reads the field off its answer.
    let plans = plans_of("m.`User Email` != null AND t.userFor(m.`User Email`)?.Level == \"admin\"");
    let hop = &plans[0].hops[0];
    assert!(hop.asks_host, "{hop:#?}");
    assert_eq!(terms(hop.checked.as_ref().unwrap()), ["exists(m.`User Email`)", "@lf-platform/team/userFor(m.`User Email`)?.Level == \"admin\""]);
}

#[test]
fn a_bound_answer_that_may_be_none_is_read_as_any_value_that_may_be_absent() {
    let body = |read: &str| errors_of(&format!("function go(e: <text & Brand<\"claim:email/address\">>) {{\n  u = t.userFor(e)\n  x = {read}\n  return x\n}}\n"));
    assert_eq!(codes(&body("u.Level")), ["MOV_ABSENT_REQUIRED"]);
    assert_eq!(codes(&body("u?.Level")), Vec::<&str>::new());
    assert_eq!(codes(&body("u?.Rank")), ["MOV_UNKNOWN_PROPERTY"]);
    // Read off the call in a run's value, the call is run first, as before.
    assert_eq!(codes(&body("t.userFor(e)?.Level")), Vec::<&str>::new());
    assert_eq!(codes(&body("t.userFor(e).Level")), ["MOV_ABSENT_REQUIRED"]);
    let found = errors_of("function go(e: <text & Brand<\"claim:email/address\">>) {\n  u = t.userFor(e)\n  if (u != null) {\n    return u.Level\n  }\n  return \"none\"\n}\n");
    assert_eq!(codes(&found), Vec::<&str>::new(), "{found:#?}");
}

/// A value always absent is held to a plugin's argument by the one absence
/// test, as one that may be absent is, and as a function's argument is.
#[test]
fn a_null_argument_to_a_pure_call_is_refused_as_absent() {
    let found = listen("t.isMember(null)");
    assert_eq!(codes(&found), ["MOV_CALL_ARG_TYPE"], "{found:#?}");
    assert!(found[0].message.ends_with("but null is absent, and this type may not be — fill it first ('x ?? …')"), "{}", found[0].message);
}

#[test]
fn a_wrongly_typed_argument_in_a_filter_is_an_error() {
    let found = listen("t.score(m.Name)");
    assert_eq!(codes(&found), vec!["MOV_CALL_ARG_TYPE"], "{found:#?}");
    assert_eq!(found[0].message, "'t.score' expects number for 'n' (argument 1), but this argument is text");
}

/// A plugin held in a name is a function value, and a host judging a
/// filter or a wait's WHERE runs no program code: a call through the name
/// there is refused, in the words a closure value held there is.
#[test]
fn a_plugin_value_called_where_the_host_judges_is_refused_as_a_closure_value_is() {
    let told = |found: Vec<Diagnostic>| found.into_iter().map(|d| (d.code, d.message.replace("'c'", "'g'").replace("c(…)", "g(…)"))).collect::<Vec<_>>();
    let held = "g = t.isMember\nc = (e: <text & Brand<\"claim:email/address\">>) => true\n";
    let filter = |name: &str| errors_of(&format!("{held}listen to s-[m:Messages WHERE {name}(m.`User Email`)]-> fire f\n"));
    let plugin = told(filter("g"));
    assert!(!plugin.is_empty(), "a plugin value in a filter says nothing");
    assert_eq!(plugin, told(filter("c")));
    let waited = |name: &str, bound: &str| errors_of(&format!("function go(p: <s-[:Message]->>) {{\n  {bound}\n  r = await new p-[x:Replies WHERE {name}(x.`User Email`)]->\n  return r.Name\n}}\n"));
    let plugin = told(waited("g", "g = t.isMember"));
    assert!(!plugin.is_empty(), "a plugin value in a wait's WHERE says nothing");
    assert_eq!(plugin, told(waited("c", "c = (e: <text & Brand<\"claim:email/address\">>) => true")));
}

#[test]
fn a_plugin_value_called_in_a_walks_where_is_bound_first() {
    let walked = |bound: &str| errors_of(&format!("function go() {{\n  {bound}\n  xs = s-[m:Messages WHERE g(m.`User Email`)]->\n  return xs\n}}\n"));
    let plugin = walked("g = t.isMember");
    assert_eq!(codes(&plugin), ["MOV_CALL_NESTED"], "{plugin:#?}");
    let closure = walked("g = (e: <text & Brand<\"claim:email/address\">>) => true");
    assert_eq!(plugin.iter().map(|d| &d.message).collect::<Vec<_>>(), closure.iter().map(|d| &d.message).collect::<Vec<_>>());
}

/// A call a host judges (a listen's filter, a wait's WHERE) is told what the
/// same call written as a statement is told: no function of the program may
/// stand there, so the call statement is the twin. `@` is the record the
/// call reads: the listen's, the wait's, the function's parameter.
#[test]
fn a_plugin_call_a_host_judges_is_told_what_the_call_as_a_statement_is_told() {
    let told = |found: Vec<Diagnostic>| found.into_iter().map(|d| (d.code, d.message)).collect::<Vec<_>>();
    for (call, clean) in [
        ("t.check(@.`User Email`)", true),
        ("t.check(@.`User Email`, { strict: true })", true),
        ("t.check(@.`User Email`, null)", true),
        ("t.check()", false),
        ("t.check(@.`User Email`, { strict: true }, 1)", false),
        ("t.check(@.Name)", false),
        ("t.check(@.`User Email`, { strct: true })", false),
        ("t.check(@.`User Email`, { strict: 1 })", false),
        ("t.check(@.`User Email`, true)", false),
    ] {
        let statement = told(errors_of(&format!("function go(m: <s-[:Message]->>): <boolean> {{\n  y = {}\n  return y\n}}\n", call.replace('@', "m"))));
        assert_eq!(statement.is_empty(), clean, "{call}: {statement:?}");
        assert_eq!(told(listen(&format!("{} == true", call.replace('@', "m")))), statement, "a listen's filter: {call}");
        assert_eq!(told(wait(&format!("{} == true", call.replace('@', "x")))), statement, "a wait's WHERE: {call}");
    }
}
