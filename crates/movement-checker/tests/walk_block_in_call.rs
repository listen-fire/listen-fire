//! A walk with a block is a statement, so it cannot sit inside a call's
//! arguments. The refusal (MOV_EXPR_PARSE) says what to do: bind the walk to
//! a name first, then pass the name, which checks clean.

use movement_checker::{CheckOptions, Diagnostic, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

fn options() -> CheckOptions<'static> {
    CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones }
}

const CRM: &str = r#"{"adapters":{"crm":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
    "Deal":{"properties":{"Name":"text"},"edges":{"Peers":{"target":"Deal","writable":true}}}},
  "collections":{"Deals":{"target":"Deal"}}}}}},
  "credentials":{},"plugins":{}}"#;

fn found_in(body: &str) -> Vec<Diagnostic> {
    let source = format!("import {{ crm as m }} from adapters\ncrm = connect m\nfunction f(deal: <crm-[:Deals]->>) {{\n{body}\n}}\n");
    match check_source(&source, &CatalogSnapshot::load(CRM).unwrap(), options()) {
        Ok(found) => found.into_iter().filter(|d| d.severity.is_none()).collect(),
        Err(refusal) => panic!("{source}: {refusal:?}"),
    }
}

#[test]
fn a_walk_with_a_block_inside_a_call_is_refused_with_the_binding_to_write_first() {
    let found = found_in("  n = count(deal-[p:Peers]-> { return p.Name })");
    assert_eq!(found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_EXPR_PARSE"], "{found:#?}");
    let message = &found[0].message;
    assert!(message.contains("Expected ')' to close the arguments, got '{'"), "{message}");
    assert!(message.contains("Bind the walk first"), "{message}");
    assert!(message.contains("then pass the name"), "{message}");
}

#[test]
fn the_walk_bound_first_and_its_name_passed_checks_clean() {
    let found = found_in("  names = deal-[p:Peers]-> { return p.Name }\n  n = count(names)");
    assert_eq!(found.iter().map(|d| d.code.as_str()).collect::<Vec<&str>>(), Vec::<&str>::new(), "{found:#?}");
}
