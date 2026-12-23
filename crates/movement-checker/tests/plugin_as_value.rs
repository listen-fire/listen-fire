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

/// A system's records, a plugin of structured data and its twin function.
const SUMMARISE: &str = r#"{"adapters":{"crm":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{"Company":{"properties":{"Name":"text"},"edges":{}}},"collections":{"Companies":{"target":"Company"}},"writableRoots":{}}}}},"credentials":{},"plugins":{
  "@lf/web/summarise":{"args":["d"],"priced":false,"requiredArgs":["d"],"argTypes":{"d":"json"},"effects":{},"output":{"kind":"value","type":"text"},"package":"@lf/web","name":"summarise"}
}}"#;

/// The errors of a program that holds a system's record, `company`, and
/// hands it on through `body`, as each code and its words.
fn through(functions: &str, body: &str) -> Vec<(String, String)> {
    let catalog = CatalogSnapshot::load(SUMMARISE).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    let head = "import { crm as crm_module } from adapters\ncrm = connect crm_module\nimport { `@lf/web` as web } from plugins\nfunction summarise(d: <json>): <text> {\n  return \"s\"\n}\n";
    let source = format!("{head}{functions}function go(company: <crm-[:Company]->>) {{\n{body}\n}}\n");
    check_source(&source, &catalog, options).unwrap_or_else(|e| panic!("{source}: {e:?}")).into_iter().filter(|d| d.is_error()).map(|d| (d.code, d.message)).collect()
}

/// A call through a value typed as a function checks each argument against
/// the parameter's declared type, as a direct call of a function with that
/// parameter does: a function's `<json>` refuses a system's record, so the
/// call through the value refuses it whatever is handed, a plugin or a
/// function, and the plugin needs nothing of its own.
#[test]
fn a_call_through_a_value_typed_as_a_function_holds_each_argument_to_the_declared_parameter() {
    let direct = through("", "  x = summarise(company)");
    assert_eq!(direct, [("MOV_CALL_ARG_TYPE".to_string(), "'summarise' expects json for 'd' (argument 1), but this argument is Company".to_string())]);
    let by_parameter = "function use(g: <(d: <json>) => <text>>, c: <crm-[:Company]->>): <text> {\n  return g(c)\n}\n";
    let by_return = "function pick(): <(d: <json>) => <text>> {\n  return web.summarise\n}\nfunction pickTwin(): <(d: <json>) => <text>> {\n  return summarise\n}\n";
    let by_list = "function each(g: <(d: <json>) => <text>>, cs: <crm-[:Company]->[]>): <text[]> {\n  return map(cs, g)\n}\n";
    for (functions, body, said) in [
        (by_parameter, "  x = use(web.summarise, company)", "'g' expects json for 'd' (argument 1), but this argument is Company"),
        (by_parameter, "  x = use(summarise, company)", "'g' expects json for 'd' (argument 1), but this argument is Company"),
        (by_return, "  p = pick()\n  x = p(company)", "'p' expects json for 'd' (argument 1), but this argument is Company"),
        (by_return, "  p = pickTwin()\n  x = p(company)", "'p' expects json for 'd' (argument 1), but this argument is Company"),
        (by_list, "  x = each(web.summarise, [company])", "'g' expects json for 'd' (argument 1), but each member 'map' hands it is Company"),
        (by_list, "  x = each(summarise, [company])", "'g' expects json for 'd' (argument 1), but each member 'map' hands it is Company"),
    ] {
        assert_eq!(through(functions, body), [("MOV_CALL_ARG_TYPE".to_string(), said.to_string())], "{body}");
    }
}

/// A list operation handing a plugin a record names the plugin in one pair
/// of quotes, as a direct call does.
#[test]
fn a_list_operation_names_the_plugin_it_hands_a_record_once_quoted() {
    // Read without the two sided guard: this refusal names one type, in words of its own.
    let catalog = CatalogSnapshot::load(SUMMARISE).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    let source = "import { crm as crm_module } from adapters\ncrm = connect crm_module\nimport { `@lf/web` as web } from plugins\nfunction go(company: <crm-[:Company]->>) {\n  x = map([company], web.summarise)\n}\n";
    let told: Vec<String> = movement_checker::check_source(source, &catalog, options).unwrap().into_iter().filter(|d| d.is_error()).map(|d| d.message).collect();
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].starts_with("'web.summarise' takes every field of the record it is given as 'd'"), "{told:?}");
}

/// `slowFetch` written as a function that waits: what holding it in a name
/// and calling it inside an expression is told, as the plugin is.
const SLOW_TWIN: &str = "function slowTwin(url: <text>): <text> {\n  await sleep(1h)\n  return url\n}\n";

/// A function that waits, reached through a name, is refused inside an
/// expression as its direct call is, and as a plugin value that waits is:
/// the call does what the function it reaches does.
#[test]
fn a_function_value_that_waits_is_not_called_inside_an_expression() {
    let told = |body: &str| check(&format!("{SLOW_TWIN}{}", go(body))).into_iter().map(|d| (d.code, d.message)).collect::<Vec<_>>();
    let through = told("  f = slowTwin\n  x = f(u) == \"!\"");
    assert_eq!(through.iter().map(|(code, _)| code.as_str()).collect::<Vec<_>>(), ["MOV_NESTED_CALL_SUSPENDS"]);
    let direct: Vec<_> = told("  x = slowTwin(u) == \"!\"").into_iter().map(|(code, message)| (code, message.replace("slowTwin", "f"))).collect();
    assert_eq!(through, direct);
    let plugin = told("  f = web.slowFetch\n  x = f(u) == \"!\"");
    assert_eq!(through, plugin);
    assert_eq!(told("  f = slowTwin\n  x = f(u)"), Vec::new());
    // A closure that waits, bound to a name and then to another, as well.
    let rebound = told("  h = (v: <text>) => {\n    await sleep(1h)\n    return v\n  }\n  f = h\n  x = f(u) == \"!\"");
    assert_eq!(rebound, through);
}

/// A plugin handed in behind a declared function type is not checked by its
/// own rules for crossing to a module, but needs none: the declared
/// parameter's `<json>` refuses a file inside a value, as it refuses a
/// system's record, so the call through the value is refused whatever is
/// handed.
#[test]
fn a_file_inside_a_value_is_refused_through_a_value_typed_as_a_function() {
    let by_parameter = "function use(g: <(d: <json>) => <text>>, f: <file>): <text> {\n  return g({ a: f })\n}\n";
    let said = [("MOV_CALL_ARG_TYPE".to_string(), "'g' expects json for 'd' (argument 1), but this argument is { a: file }".to_string())];
    assert_eq!(through(by_parameter, ""), said);
    for handed in ["web.summarise", "summarise"] {
        let hand = format!("{by_parameter}function hand(f: <file>): <text> {{\n  return use({handed}, f)\n}}\n");
        assert_eq!(through(&hand, ""), said, "{handed}");
    }
}
