//! A plugin package (design §2.10, §4.3), through
//! the Rust checker: ``import { `@lf/web` as web } from plugins`` binds each
//! member as `web.fetchUrl`, a call of which is an ordinary plugin call. The
//! TypeScript twin is lf-platform's packages/legacy-lang/checker/__test__/v5_packages.unit.test.ts.

#[path = "support/sides.rs"]
mod sides;
use sides::check_source;
use movement_checker::{CheckOptions, Diagnostic};
use movement_parser::catalog::types::CatalogSnapshot;

const CATALOG: &str = r#"{"adapters":{},"credentials":{},"plugins":{
  "fetch_url":{"args":["url","email"],"priced":false,"requiredArgs":["url"],"argTypes":{"url":"text","email":"text"},"effects":{},"output":{"kind":"value","type":"text"},"package":"@lf/web"},
  "research":{"args":["name","context"],"priced":false,"requiredArgs":["name"],"argTypes":{"name":"text","context":"text"},"effects":{},"output":{"kind":"record","fields":{"summary":"text"}},"package":"@lf/web"},
  "linkedin_enrichment":{"args":["depth"],"priced":false,"fedArgs":[{"name":"text","required":true}],"argTypes":{"depth":"number"},"package":"@lf/web"},
  "summarize":{"args":["text"],"priced":false,"requiredArgs":["text"],"argTypes":{"text":"text"},"effects":{},"output":{"kind":"value","type":"text"}}
}}"#;

const HEAD: &str = "import { `@lf/web` as web } from plugins\n\n";

fn check(source: &str) -> Vec<Diagnostic> {
    let catalog = CatalogSnapshot::load(CATALOG).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(source, &catalog, options).unwrap().into_iter().filter(|d| d.is_error()).collect()
}

fn codes(source: &str) -> Vec<String> {
    check(source).into_iter().map(|d| d.code).collect()
}

fn current_form(body: &str) -> String {
    format!("{HEAD}function go(u: <text>, n: <text>, s: <text>) {{\n{body}\n}}\n")
}

#[test]
fn a_package_s_members_are_called_as_its_plugins_are() {
    // Bound, a bare statement, nested in an expression, as another call's argument.
    let program = current_form("  p = web.fetchUrl(u)
  web.fetchUrl(u)
  x = Text.length(web.fetchUrl(u, { email: s })) + 1
  r = web.research(web.fetchUrl(u), { context: s })
  y = r.summary");
    assert_eq!(check(&program), Vec::<Diagnostic>::new());
    // Inside closures: a block body and a concise one.
    let closures = current_form("  g = (x: <text>) => {
    q = web.fetchUrl(x)
    return q
  }
  h = (x: <text>) => web.fetchUrl(x)
  a = g(u)
  b = h(u)");
    assert_eq!(check(&closures), Vec::<Diagnostic>::new());
}

#[test]
fn a_member_call_binds_and_is_checked_as_the_plugin_s_own_call_is() {
    assert_eq!(codes(&current_form("  p = web.fetchUrl(u, { url: s })")), vec!["MOV_CALL_ARG_TYPE".to_string()]);
    assert_eq!(codes(&current_form("  r = web.research()")), vec!["MOV_CALL_ARITY".to_string(), "MOV_CALL_ARG_MISSING".to_string()]);
    assert_eq!(codes(&current_form("  x = Text.upper(web.fetchUrl(u, s))")), vec!["MOV_CALL_ARG_TYPE".to_string()]);
    assert_eq!(codes(&current_form("  r = web.research(n)\n  p = web.fetchUrl(r)")), vec!["MOV_CALL_ARG_TYPE".to_string()]);
    // The named form gets the positional fix, as an unpackaged plugin's does.
    let named = check(&current_form("  r = web.research(name: n, context: s)"));
    let fixes: Vec<_> = named.iter().filter(|d| d.code == "MOV_V5_SPELLING").map(|d| d.fix.as_ref().map(|f| f["edits"][0]["text"].clone())).collect();
    assert_eq!(fixes, vec![Some(serde_json::json!("n, { context: s }"))]);
}

#[test]
fn an_unknown_member_names_the_package_s_members() {
    for body in ["  p = web.fetchUr(u)", "  web.fetchUr(u)", "  x = Text.length(web.fetchUr(u))"] {
        let found = check(&current_form(body));
        assert_eq!(found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), vec!["MOV_V5_UNKNOWN_MEMBER"], "{body}");
        assert_eq!(found[0].message, "`web` has no member `fetchUr` (its members: `fetchUrl`, `research`, `linkedinEnrichment`) — did you mean `fetchUrl`?");
    }
    // A plugin of no package is not one of its members.
    assert_eq!(codes(&current_form("  p = web.summarize(u)")), vec!["MOV_V5_UNKNOWN_MEMBER".to_string()]);
}

#[test]
fn an_unknown_tag_is_an_unknown_plugin() {
    let source = "import { `@lf/nope` as nope } from plugins\n\nfunction go(u: <text>) {\n  p = 1\n}\n";
    let found = check(source);
    assert_eq!(found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), vec!["MOV_IMPORT_UNKNOWN"]);
    assert_eq!(found[0].message, "Unknown plugin '@lf/nope' in 'plugins'");
}

#[test]
fn a_local_binding_is_never_a_package() {
    // A dot on a record reads a field; it is never a member call of a package.
    let found = codes(&current_form("  box = { n: 1 }\n  v = box.fetchUrl()"));
    assert_eq!(found, vec!["MOV_FUNCTION_UNKNOWN".to_string()]);
}

fn stage(through: &str) -> String {
    format!(
        "{HEAD}function go(u: <text>) {{\n  found = extract from [u] {{\n    name: \"the name\"\n  }} through [{through}] {{\n    detail: \"more\"\n  }}\n}}\n"
    )
}

#[test]
fn a_through_stage_names_a_package_s_member() {
    // The stage's own checks, beside the keyword's retirement under 5
    // (MOV_EXTRACT_KEYWORD_RETIRED, which has no rewrite for a stage).
    let check = |source: &str| check(source).into_iter().filter(|d| d.code != "MOV_EXTRACT_KEYWORD_RETIRED").collect::<Vec<_>>();
    assert_eq!(check(&stage("web.linkedinEnrichment")), Vec::<Diagnostic>::new());
    assert_eq!(check(&stage("web.linkedinEnrichment({ depth: 2 })")), Vec::<Diagnostic>::new());
    let unknown = check(&stage("web.linkedin"));
    assert_eq!(unknown.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), vec!["MOV_V5_UNKNOWN_MEMBER"]);
}

#[test]
fn a_package_imported_without_a_name_is_refused_with_one() {
    let source = "import { `@lf/web` } from plugins\n\nfunction go(u: <text>) {\n  p = 1\n}\n";
    let found = check(source);
    assert_eq!(found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), vec!["MOV_V5_IMPORT_NEEDS_ALIAS"]);
    assert_eq!(
        found[0].message,
        "`@lf/web` is imported without a name to call it by — a package's members are called through the name after 'as' (web.<member>(…)), and `@lf/web` is not a name a program can write: write `@lf/web` as web"
    );
    let fix = found[0].fix.as_ref().unwrap();
    assert_eq!(fix["edits"][0]["text"], serde_json::json!(" as web"));
    assert_eq!(fix.get("safe"), None, "the name it suggests may be taken");
    // A plugin imported by its own name needs none.
    assert_eq!(codes("import { summarize } from plugins\n\nfunction go(u: <text>) {\n  p = summarize(u)\n}\n"), Vec::<String>::new());
}

#[test]
fn a_bare_member_call_in_a_closure_of_a_nested_call_parses() {
    for body in [
        "  ys = map([u], (x) => {\n    web.fetchUrl(x)\n    return x\n  })",
        "  k = count(map([u], (x) => {\n    web.fetchUrl(x)\n    return x\n  }))",
        "  r = web.research(n, { context: Text.join(map([u], (x) => {\n    web.fetchUrl(x)\n    return x\n  }), \",\") })",
    ] {
        assert_eq!(check(&current_form(body)), Vec::<Diagnostic>::new(), "{body}");
    }
}

const TWO_RENDERS: &str = r#"{"adapters":{},"credentials":{},"plugins":{
  "@lf/pdf/render":{"args":["text"],"priced":false,"requiredArgs":["text"],"argTypes":{"text":"text"},"effects":{},"output":{"kind":"value","type":"file"},"package":"@lf/pdf","name":"render"},
  "@lf/web/render":{"args":["text"],"priced":false,"requiredArgs":["text"],"argTypes":{"text":"text"},"effects":{},"output":{"kind":"value","type":"text"},"package":"@lf/web","name":"render"}
}}"#;

fn check_two(source: &str) -> Vec<Diagnostic> {
    let catalog = CatalogSnapshot::load(TWO_RENDERS).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(source, &catalog, options).unwrap().into_iter().filter(|d| d.is_error()).collect()
}

#[test]
fn two_packages_may_each_serve_a_plugin_of_the_same_name() {
    let by = |tag: &str, local: &str| format!("import {{ `{tag}` as {local} }} from plugins\n\nfunction go(t: <text>) {{\n  x = {local}.render(t)\n  y = Text.length(x)\n}}\n");
    assert_eq!(check_two(&by("@lf/web", "web")), Vec::<Diagnostic>::new());
    assert!(!check_two(&by("@lf/pdf", "pdf")).is_empty(), "the pdf render answers a file, which Text.length refuses");
}

#[test]
fn a_bare_import_of_a_shared_name_is_refused_naming_both_packages() {
    let diagnostics = check_two("import { render } from plugins\n\nfunction go(t: <text>) {\n  x = render(t)\n}\n");
    assert!(diagnostics.iter().any(|d| d.message.contains("served by more than one package (@lf/pdf, @lf/web)")), "{diagnostics:?}");
}

const WRITABLE_CRM_WITH_WEB: &str = r#"{"adapters":{"crm":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{"Company":{"properties":{"Name":"text"},"edges":{}}},"collections":{"Companies":{"target":"Company"}},"writableRoots":{"Company":{"fields":{"Name":"text"},"requiredFields":[],"resultShape":{"externalId":"text"}}}}}}},"credentials":{},"plugins":{
  "fetch_url":{"args":["url"],"priced":false,"requiredArgs":["url"],"argTypes":{"url":"text"},"effects":{},"output":{"kind":"value","type":"text"},"package":"@lf/web"}
}}"#;

#[test]
fn a_package_member_call_in_a_write_field_is_still_the_package_member() {
    let catalog = CatalogSnapshot::load(WRITABLE_CRM_WITH_WEB).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    let source = format!("{HEAD}import {{ crm }} from adapters\nc = connect crm\nfunction go(u: <text>) {{\n  write c-[:Companies]-> {{ Name: web.fetchUrl(u) }}\n}}\n");
    let found: Vec<Diagnostic> = check_source(&source, &catalog, options).unwrap().into_iter().filter(|d| d.is_error()).collect();
    assert_eq!(found, Vec::<Diagnostic>::new());
}

/// The one spelling of a plugin call's arguments is each input by position, then the settings as one
/// record. Each message that speaks of it offers that spelling and no other, so none sends an author to a
/// form another refuses.
#[test]
fn every_message_about_a_plugin_call_s_arguments_offers_the_one_spelling() {
    let catalog = CatalogSnapshot::load(CATALOG).unwrap();
    let options = || CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    let refused = |body: &str| check_source(&current_form(body), &catalog, options()).expect_err("a mixed call does not parse").message;
    let spelling = |body: &str| {
        let found = check(&current_form(body));
        found.iter().find(|d| d.code == "MOV_V5_SPELLING").unwrap_or_else(|| panic!("no MOV_V5_SPELLING in {found:#?}")).message.clone()
    };
    let positional_then_named = refused("  r = web.research(n, context: s)");
    let named_then_positional = refused("  r = web.research(name: n, s)");
    let all_named = spelling("  r = web.research(name: n, context: s)");
    for message in [&positional_then_named, &named_then_positional, &all_named] {
        assert!(message.contains("by position"), "{message}");
        assert!(!message.contains("by name") && !message.contains("x: a, y: b"), "offers the form the checker refuses: {message}");
    }
    assert!(all_named.contains("{ name: b }"), "the settings record is part of the spelling: {all_named}");
}
