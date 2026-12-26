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
