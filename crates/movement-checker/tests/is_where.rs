//! 0.18.2: `x is <crm-[d:Deals WHERE d.Stage == "Won"]->>` asks whether `x`
//! is a record the same walk lands on. Its hop lands on the type its name
//! stands for, else the root collection of that name holds, as a type
//! written the same way does; its WHERE is typed as a walk's WHERE is, the
//! hop's name holding that record. Inside the arm `x` is that record, and a
//! warning says the test now matches at run (MOV_IS_WHERE_MATCHES), since
//! from 0.13.0 to 0.18.1 it never did.

use movement_checker::{CheckOptions, Diagnostic, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

const CATALOG: &str = r#"{"adapters":{"crm":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
    "Deal":{"properties":{"Name":"text","Stage":{"kind":"enum","options":["Open","Won","Lost"]},"Amount":"number"},"edges":{"Notes":{"target":"Note"}}},
    "Note":{"properties":{"Text":"text"},"edges":{}}},
    "collections":{"Deals":{"target":"Deal"},"Notes":{"target":"Note"}},
    "supportsInPlaceUpdate":true,
    "writableRoots":{"Note":{"fields":{"Text":"text"},"requiredFields":[],"resultShape":{"externalId":"text"}}}}}}},
    "credentials":{},"plugins":{}}"#;

fn checked(functions: &str) -> Vec<Diagnostic> {
    let source = format!("import {{ crm as m }} from adapters\ncrm = connect m\n{functions}\n");
    let catalog = CatalogSnapshot::load(CATALOG).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(&source, &catalog, options).unwrap_or_else(|e| panic!("{source}: {e:?}"))
}

fn errors(functions: &str) -> Vec<(String, String)> {
    checked(functions).into_iter().filter(|d| d.is_error()).map(|d| (d.code, d.message)).collect()
}

fn codes(found: &[(String, String)]) -> Vec<&str> {
    found.iter().map(|(code, _)| code.as_str()).collect()
}

/// `d is <crm-[tested]->>` on a parameter that is a Deal, its arm empty.
fn tested(tested: &str) -> String {
    format!("function go(d: <crm-[:Deal]->>) {{\n  if (d is <crm-[{tested}]->>) {{\n    return 1\n  }}\n  return 0\n}}")
}

/// The same hop walked in a body.
fn walked(hop: &str) -> String {
    format!("function go() {{\n  crm-[{hop}]-> {{\n    write crm-[:Notes]-> {{ Text: \"x\" }}\n  }}\n}}")
}

#[test]
fn a_test_whose_where_holds_checks_clean_but_for_its_warning() {
    for hop in ["x:Deals WHERE x.Stage == \"Won\"", "x:Deal WHERE x.Stage == \"Won\"", "x:Deal WHERE x.Amount > 10"] {
        assert_eq!(errors(&tested(hop)), Vec::<(String, String)>::new(), "{hop}");
    }
}

#[test]
fn a_field_the_landing_does_not_have_is_refused_as_in_a_walk() {
    let in_walk = errors(&walked("x:Deals WHERE x.Nope == \"a\""));
    assert!(!in_walk.is_empty(), "the walk refuses it");
    let in_test = errors(&tested("x:Deals WHERE x.Nope == \"a\""));
    assert_eq!(codes(&in_test), codes(&in_walk), "{in_test:?}");
}

#[test]
fn a_comparison_the_field_cannot_make_is_refused_as_in_a_walk() {
    let in_walk = errors(&walked("x:Deals WHERE x.Name > 3"));
    assert!(!in_walk.is_empty(), "the walk refuses it");
    assert_eq!(codes(&errors(&tested("x:Deals WHERE x.Name > 3"))), codes(&in_walk));
}

#[test]
fn a_choice_the_field_does_not_offer_is_refused_once() {
    let in_walk = errors(&walked("x:Deals WHERE x.Stage == \"Wonn\""));
    assert_eq!(in_walk.len(), 1, "{in_walk:?}");
    assert_eq!(codes(&errors(&tested("x:Deals WHERE x.Stage == \"Wonn\""))), codes(&in_walk));
}

/// The errors and the spelling findings `check` reports of a program.
fn said(functions: &str) -> Vec<(String, String)> {
    checked(functions).into_iter().filter(|d| d.is_error() || d.code.contains("SPELLING")).map(|d| (d.code, d.message)).collect()
}

#[test]
fn a_where_of_two_conditions_is_spelled_as_in_a_walk() {
    for hop in ["x:Deals WHERE x.Stage == \"Won\" && x.Amount > 10", "x:Deals WHERE x.Stage == \"Won\" AND x.Amount > 10"] {
        let in_walk = said(&walked(hop));
        assert_eq!(said(&tested(hop)), in_walk, "{hop}");
    }
    assert_eq!(said(&walked("x:Deals WHERE x.Stage == \"Won\" && x.Amount > 10")), Vec::<(String, String)>::new(), "a walk takes `&&` clean");
}

#[test]
fn a_hop_that_names_nothing_is_refused_as_a_type_written_so_is() {
    let found = errors(&tested("x:Nonsense WHERE x.Name == \"a\""));
    assert_eq!(codes(&found), ["MOV_UNKNOWN_POSITION"], "{found:?}");
    assert!(found[0].1.contains("'Nonsense'") && found[0].1.contains("Deal"), "{found:?}");
}

/// Since the type written by its walk (also 0.18.2), a test of more than one
/// hop is a test of the type its walk lands on, its WHERE typed as the same
/// walk's in a body.
#[test]
fn a_test_of_more_than_one_hop_is_a_test_of_the_type_its_walk_lands_on() {
    let found = errors(&tested(":Deals]->-[x:Notes WHERE x.Text == \"a\""));
    assert_eq!(codes(&found), Vec::<&str>::new(), "{found:?}");
    let unknown = errors(&tested(":Deals]->-[x:Notes WHERE x.Nope == \"a\""));
    assert_eq!(codes(&unknown), ["MOV_UNKNOWN_PROPERTY"], "{unknown:?}");
}

#[test]
fn the_warning_says_the_test_now_matches_at_run() {
    let warned: Vec<Diagnostic> = checked(&tested("x:Deals WHERE x.Stage == \"Won\"")).into_iter().filter(|d| d.code == "MOV_IS_WHERE_MATCHES").collect();
    assert_eq!(warned.len(), 1, "{warned:?}");
    assert!(!warned[0].is_error());
    assert_eq!(
        warned[0].message,
        "Since 0.18.2 this test holds at run of a record the same hop lands on, its WHERE satisfied; from 0.13.0 to 0.18.1 it held of none, so its arm never ran"
    );
    let plain = checked(&tested(":Deal"));
    assert!(plain.iter().all(|d| d.code != "MOV_IS_WHERE_MATCHES"), "{plain:?}");
}

#[test]
fn inside_the_arm_the_value_is_the_record_the_walk_lands_on() {
    let body = "function go(n: <crm-[:Deal]-> | crm-[:Note]->>) {\n  if (n is <crm-[x:Deals WHERE x.Stage == \"Won\"]->>) {\n    return n.Amount\n  }\n  return 0\n}";
    assert_eq!(errors(body), Vec::<(String, String)>::new());
}

#[test]
fn a_failed_where_rules_out_no_type_for_the_else() {
    let body = "function go(n: <crm-[:Deal]-> | crm-[:Note]->>) {\n  if (n is <crm-[x:Deals WHERE x.Stage == \"Won\"]->>) {\n    return 1\n  } else {\n    return n.Amount\n  }\n}";
    let found = errors(body);
    assert_eq!(codes(&found), ["MOV_UNKNOWN_PROPERTY"], "a Deal not won may reach the else: {found:?}");
    assert!(found[0].1.contains("Deal | Note"), "{found:?}");
}
