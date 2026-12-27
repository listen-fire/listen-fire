//! A value written to a scalar field a system's catalog declares is judged
//! by its base kinds (`field_type_compatible`). A text field takes text and
//! nothing else (a choice is text), the owner's ruling of 2026-12-26: a
//! number, a yes or no, a date or a date and time written to one is refused
//! (MOV_WRITE_FIELD_TYPE), naming the function that writes it as text.

use movement_checker::{CheckOptions, Diagnostic, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

fn options() -> CheckOptions<'static> {
    CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones }
}

const CRM: &str = r#"{"adapters":{"crm":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
    "Deal":{"properties":{"Name":"text","Stage":"text","Amount":"number","Value":{"kind":"maybeAbsent","of":"text"}},"edges":{}}},
  "collections":{"Deals":{"target":"Deal"}},
  "supportsInPlaceUpdate":true,
  "writableRoots":{"Deal":{"fields":{"Name":"text","Stage":"text","Amount":"number","Value":{"kind":"maybeAbsent","of":"text"}},"requiredFields":[],"resultShape":{"Name":"text"}}}}}}},
  "credentials":{},"plugins":{}}"#;

fn errors_in(params: &str, body: &str) -> Vec<Diagnostic> {
    let source = format!("import {{ crm as m }} from adapters\ncrm = connect m\nfunction f({params}) {{\n{body}\n}}\n");
    check_source(&source, &CatalogSnapshot::load(CRM).unwrap(), options())
        .unwrap_or_else(|e| panic!("{source}: {e:?}"))
        .into_iter()
        .filter(|d| d.severity.is_none())
        .collect()
}

fn errors_of(body: &str) -> Vec<Diagnostic> {
    errors_in("", body)
}

fn codes(found: &[Diagnostic]) -> Vec<&str> {
    found.iter().map(|d| d.code.as_str()).collect()
}

fn refused_once(found: &[Diagnostic]) -> &str {
    assert_eq!(codes(found), ["MOV_WRITE_FIELD_TYPE"], "{found:#?}");
    &found[0].message
}

#[test]
fn a_number_written_to_a_text_field_is_refused_naming_number_to_text() {
    let found = errors_of("  write crm-[:Deals]-> { Stage: 3 }");
    let message = refused_once(&found);
    for said in ["'Stage'", "text", "number", "`Number.toText(…)`"] {
        assert!(message.contains(said), "{said} in {message}");
    }
}

#[test]
fn a_number_is_refused_where_a_write_changes_a_record_and_where_the_field_may_be_absent() {
    let found = errors_of("  crm-[d:Deals ORDER BY d.Name]-> {\n    write d { Stage: d.Amount }\n  }");
    assert!(refused_once(&found).contains("`Number.toText(…)`"));
    let found = errors_of("  write crm-[:Deals]-> { Value: 3 }");
    assert!(refused_once(&found).contains("`Number.toText(…)`"));
}

#[test]
fn a_number_is_refused_through_a_node_the_run_built() {
    let found = errors_of("  n = node { deals: <crm-[:Deals]->> }\n  write n-[:deals]-> { Stage: 3 }");
    assert!(refused_once(&found).contains("`Number.toText(…)`"), "{found:#?}");
}

#[test]
fn a_yes_or_no_and_a_date_are_refused_each_naming_its_own_conversion() {
    let found = errors_of("  write crm-[:Deals]-> { Stage: true }");
    assert!(refused_once(&found).contains("text"), "{found:#?}");
    let found = errors_in("d: <date>", "  write crm-[:Deals]-> { Stage: d }");
    assert!(refused_once(&found).contains("`Date.format("), "{found:#?}");
    let found = errors_in("d: <datetime>", "  write crm-[:Deals]-> { Stage: d }");
    assert!(refused_once(&found).contains("`DateTime.toIso(…)`"), "{found:#?}");
}

/// As 0.18.2 had it: a value typed as any data is refused by every field
/// that does not itself hold any data, a text field included.
#[test]
fn a_value_typed_as_any_data_is_refused_as_it_was() {
    let found = errors_in("v: <json>", "  write crm-[:Deals]-> { Stage: v }");
    assert!(refused_once(&found).contains("json"), "{found:#?}");
}

#[test]
fn text_written_as_text_checks_clean() {
    assert_eq!(codes(&errors_of("  write crm-[:Deals]-> { Stage: Number.toText(3), Name: \"${true}\" }")), Vec::<&str>::new());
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

/// One mistake, one diagnostic: a `+` on text is refused by the arithmetic
/// rule, and the number it would have made is no value to judge against the
/// field, so the write adds no second error with the wrong advice.
#[test]
fn a_write_whose_value_was_already_refused_draws_no_second_error() {
    for body in [
        "  crm-[d:Deals ORDER BY d.Name]-> {\n    write crm-[:Deals]-> { Stage: d.Name + \"!\" }\n  }",
        "  crm-[d:Deals ORDER BY d.Name]-> {\n    write crm-[:Deals]-> { Stage: \"x\" + d.Amount }\n  }",
        "  crm-[d:Deals ORDER BY d.Name]-> {\n    write crm-[:Deals]-> { Stage: (d.Name + \"!\") + 1 }\n  }",
        "  crm-[d:Deals ORDER BY d.Name]-> {\n    write crm-[:Deals]-> { Stage: -d.Name }\n  }",
    ] {
        let found = errors_of(body);
        assert_eq!(codes(&found), ["MOV_ARITH_NON_NUMERIC"], "{body}\n{found:#?}");
    }
}
