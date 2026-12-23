//! A plugin is a function whose body a module provides, so it is a value
//! wherever a function is: bound to a name and called, handed to a list
//! operation or a combinator, handed to a parameter typed as a function, and
//! returned. What a function value may not do, a plugin value may not do.

#[path = "support/sides.rs"]
mod sides;
use movement_checker::{CheckOptions, Diagnostic};
use movement_parser::catalog::types::CatalogSnapshot;
use sides::check_source;

const CATALOG: &str = r#"{"adapters":{},"credentials":{},"plugins":{
  "fetch_url":{"args":["url","email"],"priced":false,"requiredArgs":["url"],"argTypes":{"url":"text","email":"text"},"effects":{},"output":{"kind":"value","type":"text"}},
  "@lf/web/fetchUrl":{"args":["url","email"],"priced":false,"requiredArgs":["url"],"argTypes":{"url":"text","email":"text"},"effects":{},"output":{"kind":"value","type":"text"},"package":"@lf/web","name":"fetchUrl"},
  "@lf/web/ping":{"args":[],"priced":false,"argTypes":{},"effects":{},"output":{"kind":"value","type":"boolean"},"package":"@lf/web","name":"ping"},
  "@lf/web/slowFetch":{"args":["url"],"priced":false,"requiredArgs":["url"],"argTypes":{"url":"text"},"effects":{"suspend":true},"output":{"kind":"value","type":"text"},"package":"@lf/web","name":"slowFetch"}
}}"#;

const HEAD: &str = "import { `@lf/web` as web } from plugins\nimport { fetchUrl } from plugins\n\n";

/// `fetchUrl` written as a function: its twin, for the rows that must read
/// as a function value's do.
const TWINS: &str = "function fetchTwin(url: <text>, options?: <{ email?: text }>): <text> { return url }\n\n";

fn check(source: &str) -> Vec<Diagnostic> {
    let catalog = CatalogSnapshot::load(CATALOG).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    let source = format!("{HEAD}{TWINS}{source}");
    check_source(&source, &catalog, options).unwrap_or_else(|e| panic!("{source}: {e:?}")).into_iter().filter(|d| d.is_error()).collect()
}

fn codes(source: &str) -> Vec<String> {
    check(source).into_iter().map(|d| d.code).collect()
}

fn go(body: &str) -> String {
    format!("function go(u: <text>, e: <text>, us: <text[]>) {{\n{body}\n}}\n")
}

#[test]
fn a_plugin_bound_to_a_name_is_called_through_it() {
    for body in [
        "  f = web.fetchUrl\n  a = f(u)\n  b = f(u, { email: e })",
        "  f = fetchUrl\n  a = f(u)\n  b = f(u, { email: e })",
        "  f = web.fetchUrl\n  a = f(u) == \"!\"",
        "  f = web.fetchUrl\n  a: <text> = f(u)",
    ] {
        assert_eq!(codes(&go(body)), Vec::<String>::new(), "{body}: {:#?}", check(&go(body)));
    }
}

#[test]
fn a_plugin_is_handed_to_a_list_operation() {
    for body in [
        "  m = map(us, web.fetchUrl)",
        "  m = map(us, fetchUrl)",
        "  n = count(map(us, web.fetchUrl))",
        "  n = count(map(us, fetchUrl))",
        "  m: <text[]> = map(us, web.fetchUrl)",
    ] {
        assert_eq!(codes(&go(body)), Vec::<String>::new(), "{body}: {:#?}", check(&go(body)));
    }
}

#[test]
fn a_plugin_is_handed_to_a_parameter_typed_as_a_function() {
    let using = "function use(g: <(u: <text>) => <text>>): <text> {\n  return g(\"x\")\n}\n";
    for body in ["  d = use(web.fetchUrl)", "  d = use(fetchUrl)", "  f = web.fetchUrl\n  d = use(f)"] {
        assert_eq!(codes(&format!("{using}{}", go(body))), Vec::<String>::new(), "{body}");
    }
}

#[test]
fn a_plugin_is_returned_and_called() {
    for pick in ["function pick(): <(u: <text>) => <text>> {\n  return web.fetchUrl\n}\n", "function pick(): <(u: <text>) => <text>> {\n  return fetchUrl\n}\n"] {
        let source = format!("{pick}{}", go("  p = pick()\n  q: <text> = p(u)"));
        assert_eq!(codes(&source), Vec::<String>::new(), "{pick}");
        // The declared type is what the caller sees, as in TypeScript.
        let source = format!("{pick}{}", go("  p = pick()\n  q = p(u, { email: e })"));
        assert_eq!(codes(&source), ["MOV_CALL_ARITY"], "{pick}");
    }
    let source = format!("function pick() {{\n  return web.fetchUrl\n}}\n{}", go("  p = pick()\n  q: <text> = p(u)\n  r: <text> = p(u, { email: e })"));
    assert_eq!(codes(&source), Vec::<String>::new());
}

#[test]
fn a_plugin_with_no_required_input_is_a_combinators_arm() {
    for body in ["  r = all(web.ping)", "  r = all(web.ping, () => { return true })", "  r = race(web.ping, () => { return false })"] {
        assert_eq!(codes(&go(body)), Vec::<String>::new(), "{body}: {:#?}", check(&go(body)));
    }
}

#[test]
fn a_mistake_through_a_plugin_value_is_told_as_through_a_function_value() {
    // Each call through the plugin's name and through its twin's: the same
    // codes and words, but for the name each is held in.
    let told = |held: &str, call: &str| {
        check(&go(&format!("  f = {held}\n  x = {call}"))).into_iter().map(|d| (d.code, d.message)).collect::<Vec<_>>()
    };
    for call in ["f()", "f(u, {}, 1)", "f(1)", "f(u, { emial: e })", "f(u, { email: 1 })", "f(u, 2)"] {
        let plugin = told("web.fetchUrl", call);
        assert!(!plugin.is_empty(), "{call}");
        assert_eq!(plugin, told("fetchTwin", call), "{call}");
    }
    // A function handed where a function of another type is asked for.
    let wrong = "function use(g: <(u: <number>) => <text>>): <text> {\n  return g(1)\n}\n";
    let handed = |held: &str| codes(&format!("{wrong}{}", go(&format!("  d = use({held})"))));
    assert_eq!(handed("web.fetchUrl"), ["MOV_CALL_ARG_TYPE"]);
    assert_eq!(handed("web.fetchUrl"), handed("fetchTwin"));
    // A list operation hands each member to a function that takes none, as
    // it does to a closure that takes none.
    assert_eq!(codes(&go("  m = map(us, web.ping)")), codes(&go("  p = () => true\n  m = map(us, p)")));
}

#[test]
fn a_plugin_value_is_not_data() {
    for body in ["  l = [web.fetchUrl]", "  r = { h: web.fetchUrl }", "  f = fetchUrl\n  l = [f]"] {
        let found = codes(&go(body));
        assert_eq!(found, codes(&go(&body.replace("web.fetchUrl", "fetchTwin").replace("= fetchUrl", "= fetchTwin"))), "{body}");
        assert!(found.iter().any(|c| c == "MOV_CLOSURE_NOT_DATA"), "{body}: {found:?}");
    }
}

#[test]
fn a_plugin_value_is_not_fired() {
    let found = codes(&go("  f = web.fetchUrl\n  fire f(u)"));
    assert_eq!(found, codes(&go("  f = fetchTwin\n  fire f(u)")));
    assert_eq!(found, ["MOV_FIRE_NOT_FUNCTION"]);
}

#[test]
fn a_plugin_value_that_waits_is_not_called_inside_an_expression() {
    let told = |body: &str| check(&go(body)).into_iter().map(|d| (d.code, d.message)).collect::<Vec<_>>();
    let through = told("  f = web.slowFetch\n  x = f(u) == \"!\"");
    assert_eq!(through.iter().map(|(code, _)| code.as_str()).collect::<Vec<_>>(), ["MOV_NESTED_CALL_SUSPENDS"]);
    let direct: Vec<_> = told("  x = web.slowFetch(u) == \"!\"").into_iter().map(|(code, message)| (code, message.replace("web.slowFetch", "f"))).collect();
    assert_eq!(through, direct);
    // Called as a statement, it waits as the plugin itself would.
    assert_eq!(codes(&go("  f = web.slowFetch\n  x = f(u)")), Vec::<String>::new());
}

#[test]
fn a_plugin_value_is_typed_as_its_signature() {
    // Held in a name, the plugin is no other function: handing its answer
    // where a number is asked is refused as for the plugin's own call.
    let found = codes(&go("  f = web.fetchUrl\n  n: <number> = f(u)"));
    assert_eq!(found, codes(&go("  n: <number> = web.fetchUrl(u)")));
    assert_eq!(found, ["MOV_BINDING_TYPE"]);
    let found = codes(&go("  m: <number[]> = map(us, web.fetchUrl)"));
    assert_eq!(found, codes(&go("  m: <number[]> = map(us, fetchTwin)")));
    assert!(!found.is_empty());
}

#[test]
fn a_package_member_it_lacks_is_named_with_its_members() {
    for body in ["  f = web.nope", "  m = map(us, web.nope)", "  r = all(web.nope)"] {
        let found = check(&go(body));
        assert_eq!(found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_V5_UNKNOWN_MEMBER"], "{body}");
        assert_eq!(found[0].message, "`web` has no member `nope` (its members: `fetchUrl`, `ping`, `slowFetch`)", "{body}");
    }
}

#[test]
fn a_local_name_is_never_a_package() {
    // A parameter called `web` hides the package, as it hides any name.
    let shadowed = |body: &str| codes(&format!("function go(web: <{{ fetchUrl: text }}>, us: <text[]>) {{\n{body}\n}}\n"));
    assert_eq!(shadowed("  f = web.fetchUrl\n  x: <text> = f"), Vec::<String>::new());
    assert!(!shadowed("  m = map(us, web.fetchUrl)").is_empty());
}

#[test]
fn what_a_list_operation_hands_a_plugin_crosses_to_its_module() {
    // Each member is handed to the plugin as its own call would hand it.
    let mapped = codes(&go("  rs = [{ a: 1 }]\n  m = map(rs, web.fetchUrl)"));
    assert_eq!(mapped, codes(&go("  rs = [{ a: 1 }]\n  m = map(rs, (r) => web.fetchUrl(r))")));
    assert!(!mapped.is_empty());
}
