//! A name assigned in two branches to records of different types that share a
//! field, or in one branch only: reading the shared field, a guard around the
//! read, and the remedy the diagnostic prints.

use movement_checker::{CheckOptions, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

const CATALOG: &str = r#"{"adapters":{"crm":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
    "Memo":{"properties":{"Text":"text","Mood":"text"},"edges":{}},
    "Remark":{"properties":{"Text":"text","Tone":"text"},"edges":{}}},
    "unions":{},
    "collections":{"Memos":{"target":"Memo"},"Remarks":{"target":"Remark"}},
    "writableRoots":{}}}}},"credentials":{},"plugins":{}}"#;

const PRELUDE: &str = "import { crm as m } from adapters\ncrm = connect m\n";

fn errors(source: &str) -> Vec<String> {
    let source = format!("{PRELUDE}{source}");
    let catalog = CatalogSnapshot::load(CATALOG).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(&source, &catalog, options)
        .unwrap_or_else(|e| panic!("{source}: {e:?}"))
        .into_iter()
        .filter(|d| d.severity.is_none())
        .map(|d| format!("{} {}", d.code, d.message))
        .collect()
}

fn program(binding: &str, body: &str) -> Vec<String> {
    errors(&format!("function f(flag: <boolean>) {{\n  x = {binding}\n{body}\n}}\n"))
}

const TWO: &str = "flag ? only(crm-[:Memos]->) : only(crm-[:Remarks]->)";
const ONE_OR_NOTHING: &str = "flag ? only(crm-[:Memos]->) : null";

/// `only` answers nothing when there is no such record, so each binding may
/// be absent.
#[test]
fn a_field_both_types_share_is_read_through_the_absence_only() {
    for binding in [TWO, ONE_OR_NOTHING] {
        let refused = program(binding, "  return x.Text");
        assert_eq!(refused.len(), 1, "{binding}: {refused:#?}");
        assert!(refused[0].starts_with("MOV_ABSENT_REQUIRED 'x' may be absent, and 'x.Text' reads through it."), "{refused:#?}");
        assert_eq!(program(binding, "  return x?.Text"), Vec::<String>::new(), "{binding}");
    }
}

/// A field only one type has is refused once, by the union rule, whether or
/// not a guard has proved the name present.
#[test]
fn a_field_one_type_lacks_is_refused_once() {
    for body in ["  return x?.Mood", "  if (x != null) {\n    return x.Mood\n  }\n  return \"\""] {
        let refused = program(TWO, body);
        assert_eq!(refused.len(), 1, "{body}: {refused:#?}");
        assert!(refused[0].starts_with("MOV_UNKNOWN_PROPERTY 'Mood' can't be read here"), "{refused:#?}");
    }
}

#[test]
fn a_guard_around_the_read_proves_the_name_present() {
    for binding in [TWO, ONE_OR_NOTHING] {
        for body in [
            "  if (x != null) {\n    return x.Text\n  }\n  return \"\"",
            "  if (exists(x)) {\n    return x.Text\n  }\n  return \"\"",
            "  if (x == null) {\n    return \"\"\n  }\n  return x.Text",
            "  return x != null && x.Text == \"a\"",
            "  return exists(x) && x.Text == \"a\"",
            "  return x != null ? x.Text : \"\"",
        ] {
            assert_eq!(program(binding, body), Vec::<String>::new(), "{binding}\n{body}");
        }
    }
}

/// Every remedy the message prints, substituted for the read it refuses.
#[test]
fn the_remedies_the_diagnostic_prints_check_clean() {
    let refused = program(TWO, "  return x.Text");
    let message = &refused[0];
    assert!(message.contains("Read it with `x?.Text`") && message.contains("`exists(x) && x.Text …`") && message.contains("`if (exists(x)) { … }`"), "{message}");
    assert_eq!(program(TWO, "  return x?.Text"), Vec::<String>::new());
    assert_eq!(program(TWO, "  return exists(x) && x.Text == \"a\""), Vec::<String>::new());
    assert_eq!(program(TWO, "  if (exists(x)) {\n    return x.Text\n  }\n  return \"\""), Vec::<String>::new());
}

/// A union nested in another (two types in one arm, nothing in the other)
/// reads and guards as the flat one does.
#[test]
fn a_nested_union_reads_and_guards_as_a_flat_one() {
    let nested = "flag ? (flag ? only(crm-[:Memos]->) : only(crm-[:Remarks]->)) : null";
    let refused = program(nested, "  return x.Text");
    assert_eq!(refused.len(), 1, "{refused:#?}");
    assert!(refused[0].starts_with("MOV_ABSENT_REQUIRED 'x' may be absent, and 'x.Text' reads through it."), "{refused:#?}");
    assert_eq!(program(nested, "  return x?.Text"), Vec::<String>::new());
    assert_eq!(program(nested, "  if (x != null) {\n    return x.Text\n  }\n  return \"\""), Vec::<String>::new());
}
