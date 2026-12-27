//! A member a standard namespace does not have is one mistake, so one
//! diagnostic: it names the namespace as the author wrote it, and says
//! what the namespace has.

use movement_checker::{CheckOptions, Diagnostic, Severity, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

const CATALOG: &str = r#"{"adapters":{},"credentials":{},"plugins":{}}"#;

fn told(body: &str) -> Vec<Diagnostic> {
    let source = format!("function go(n: <number>) {{\n{body}\n  return 1\n}}\n");
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(&source, &CatalogSnapshot::load(CATALOG).unwrap(), options)
        .unwrap_or_else(|e| panic!("{source}: {e:?}"))
        .into_iter()
        .filter(|d| d.severity != Some(Severity::Info))
        .collect()
}

#[test]
fn an_unknown_member_is_one_diagnostic_naming_the_namespace_as_written() {
    for (written, namespace) in [("Number.nope(n)", "Number"), ("List.nope(n)", "List"), ("Text.nope(n)", "Text")] {
        let found = told(&format!("  v = {written}"));
        let said: Vec<String> = found.iter().map(|d| format!("{} {}", d.code, d.message)).collect();
        assert_eq!(said.len(), 1, "{written}: {said:?}");
        assert!(said[0].starts_with(&format!("MOV_V5_UNKNOWN_MEMBER `{namespace}` has no member `nope`")), "{written}: {said:?}");
    }
}

#[test]
fn it_lists_what_the_namespace_has() {
    let said = told("  v = List.nope([1])").remove(0).message;
    assert!(said.contains("(its members: ") && said.contains("`distinct`") && said.contains("`keyBy`"), "{said}");
    assert!(!said.contains("LIST") && !said.contains("Number.parse"), "{said}");
    let said = told("  v = Number.nope(n)").remove(0).message;
    assert!(said.contains("`sum`") && !said.contains("Number.parse"), "{said}");
}

const NAMESPACES: [&str; 11] = ["Text", "Number", "List", "Boolean", "Json", "Url", "Date", "DateTime", "Dict", "Currency", "File"];

/// A rule for every namespace, not for the two a case was found in: a
/// member it lacks is one diagnostic naming it as written, with the list of
/// what it has, whether the call stands alone or is handed to `map`.
#[test]
fn a_missing_member_of_any_namespace_is_one_diagnostic() {
    for namespace in NAMESPACES {
        for written in [format!("  v = {namespace}.nope(n)"), format!("  v = map([n], (x) => {namespace}.nope(x))")] {
            let said: Vec<String> = told(&written).iter().map(|d| format!("{} {}", d.code, d.message)).collect();
            assert_eq!(said.len(), 1, "{written}: {said:?}");
            assert!(said[0].starts_with(&format!("MOV_V5_UNKNOWN_MEMBER `{namespace}` has no member `nope`")) && said[0].contains("(its members: "), "{written}: {said:?}");
        }
    }
    for written in ["  v = Json.parse(\"1\")", "  v = map([\"1\"], (x) => Json.parse(x))"] {
        let said: Vec<String> = told(written).iter().map(|d| format!("{} {}", d.code, d.message)).collect();
        assert_eq!(said.len(), 1, "{written}: {said:?}");
        assert!(said[0].starts_with("MOV_V5_UNKNOWN_MEMBER `Json` has no member `parse`"), "{written}: {said:?}");
    }
}

/// A namespace written in another letter case is one diagnostic: the spelling
/// it should have, in the case the author wrote, and no second refusal of the
/// same call for a name nothing defines.
#[test]
fn a_namespace_in_the_wrong_case_is_one_diagnostic_naming_what_to_write() {
    for (written, right) in [
        ("text.trim(\"a\")", "Text.trim"),
        ("number.abs(n)", "Number.abs"),
        ("list.last([1])", "List.last"),
        ("boolean.toText(true)", "Boolean.toText"),
        ("json.stringify(n)", "Json.stringify"),
        ("url.host(\"http://a.b\")", "Url.host"),
        ("date.parse(\"2026-01-01\")", "Date.parse"),
        ("dict.keys({ a: 1 })", "Dict.keys"),
    ] {
        for program in [format!("  v = {written}"), format!("  v = map([n], (x) => {written})")] {
            let said: Vec<String> = told(&program).iter().map(|d| format!("{} {}", d.code, d.message)).collect();
            assert_eq!(said.len(), 1, "{program}: {said:?}");
            assert!(said[0].starts_with("MOV_V5_SPELLING") && said[0].contains(right), "{program}: {said:?}");
        }
    }
}
