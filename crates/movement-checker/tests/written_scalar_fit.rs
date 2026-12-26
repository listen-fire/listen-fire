//! A value written to a scalar field a system's catalog declares is judged
//! by its base kinds (`field_type_compatible`), not by the one fit a typed
//! variable, an argument and a record held in a field are judged by: a text
//! field takes a value of any kind. So a text written to a number field is
//! refused (MOV_WRITE_FIELD_TYPE), and a number written to a text field
//! checks clean, a known gap pinned here: a module that refuses it refuses
//! it at every run.

use movement_checker::{CheckOptions, Diagnostic, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

fn options() -> CheckOptions<'static> {
    CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones }
}

const CRM: &str = r#"{"adapters":{"crm":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
    "Deal":{"properties":{"Name":"text","Stage":"text","Amount":"number"},"edges":{}}},
  "collections":{"Deals":{"target":"Deal"}},
  "supportsInPlaceUpdate":true,
  "writableRoots":{"Deal":{"fields":{"Name":"text","Stage":"text","Amount":"number"},"requiredFields":[],"resultShape":{"Name":"text"}}}}}}},
  "credentials":{},"plugins":{}}"#;

fn errors_of(body: &str) -> Vec<Diagnostic> {
    let source = format!("import {{ crm as m }} from adapters\ncrm = connect m\nfunction f() {{\n{body}\n}}\n");
    check_source(&source, &CatalogSnapshot::load(CRM).unwrap(), options())
        .unwrap_or_else(|e| panic!("{source}: {e:?}"))
        .into_iter()
        .filter(|d| d.severity.is_none())
        .collect()
}

fn codes(found: &[Diagnostic]) -> Vec<&str> {
    found.iter().map(|d| d.code.as_str()).collect()
}

#[test]
fn known_gap_a_number_written_to_a_text_field_checks_clean() {
    assert_eq!(codes(&errors_of("  write crm-[:Deals]-> { Stage: 3 }")), Vec::<&str>::new());
}

#[test]
fn a_text_written_to_a_number_field_is_refused() {
    let found = errors_of("  write crm-[:Deals]-> { Amount: \"3\" }");
    assert_eq!(codes(&found), ["MOV_WRITE_FIELD_TYPE"], "{found:#?}");
}

#[test]
fn each_written_to_its_own_type_checks_clean() {
    assert_eq!(codes(&errors_of("  write crm-[:Deals]-> { Stage: \"3\", Amount: 3 }")), Vec::<&str>::new());
}
