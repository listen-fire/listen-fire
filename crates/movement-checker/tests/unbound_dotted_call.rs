//! A call on a dotted name whose first part nothing binds (no variable,
//! parameter, connection, import, plugin or built in namespace of that name)
//! is refused where it is written (MOV_FUNCTION_UNKNOWN), in whatever place
//! the call stands, a branch no run reaches included: it can only fail the
//! run that reaches it. The built in meant is named where the table of wrong
//! spellings has one (`Math.max(a, b)` is `Number.max(a, b)`).

use movement_checker::{CheckOptions, Diagnostic, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

fn options() -> CheckOptions<'static> {
    CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones }
}

const CRM: &str = r#"{"adapters":{"crm":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
    "Deal":{"properties":{"Name":"text","Amount":"number"},"edges":{}}},
  "collections":{"Deals":{"target":"Deal"}}}}}},
  "credentials":{},"plugins":{}}"#;

fn errors_of(above: &str, body: &str) -> Vec<Diagnostic> {
    let source = format!("import {{ crm as m }} from adapters\ncrm = connect m\n{above}function f() {{\n{body}\n}}\n");
    check_source(&source, &CatalogSnapshot::load(CRM).unwrap(), options())
        .unwrap_or_else(|e| panic!("{source}: {e:?}"))
        .into_iter()
        .filter(|d| d.severity.is_none())
        .collect()
}

fn refused_once(found: &[Diagnostic]) -> &str {
    let codes: Vec<&str> = found.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["MOV_FUNCTION_UNKNOWN"], "{found:#?}");
    &found[0].message
}

#[test]
fn another_language_s_namespace_is_refused_naming_the_built_in_meant() {
    let found = errors_of("", "  x = Math.max(1, 2)");
    assert!(refused_once(&found).contains("`Number.max(a, b)`"), "{found:#?}");
}

#[test]
fn it_is_refused_in_every_place_a_call_stands() {
    for (above, body) in [
        ("", "  if (false) {\n    y = math.sqrt(4)\n  }"),
        ("", "  t = \"abc\"\n  z = Text.trim(string.replace(t, \"a\", \"b\"))"),
        ("", "  t = \"abc\"\n  z = \"${string.replace(t, \"a\", \"b\")}\""),
        ("", "  return Math.max(1, 2)"),
        ("", "  ds = crm-[d:Deals WHERE Math.abs(d.Amount) > 1 ORDER BY d.Name]-> {\n    return d.Name\n  }"),
        ("function helper() {\n  return Math.max(1, 2)\n}\n", "  q = 1"),
    ] {
        refused_once(&errors_of(above, body));
    }
}

#[test]
fn a_name_nothing_defines_says_so_and_lists_the_namespaces() {
    let found = errors_of("", "  x = foo.bar(1)");
    let message = refused_once(&found);
    for said in ["'foo'", "Text", "Number", "List"] {
        assert!(message.contains(said), "{said} in {message}");
    }
}

#[test]
fn a_bound_name_and_a_built_in_namespace_are_judged_as_before() {
    let found = errors_of("", "  t = \"abc\"\n  x = t.trim()");
    assert!(refused_once(&found).contains("There are no methods"), "{found:#?}");
    assert_eq!(errors_of("", "  x = Number.floor(1.5)"), vec![]);
    let found = errors_of("", "  x = Number.nope(1, 2)");
    assert_eq!(found.len(), 1, "a member a namespace lacks is said once: {found:#?}");
    let found = errors_of("", "  x = text.trim(\"a\")");
    assert!(found.iter().all(|d| d.code != "MOV_FUNCTION_UNKNOWN"), "a namespace in another letter case is the spelling's to name: {found:#?}");
}
