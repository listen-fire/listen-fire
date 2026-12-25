//! 0.18.2: `x is <crm-[:Party]->>` over a union holds at run of a record of
//! any member of it (`Person` or `Company`); in 0.18.1 it held of none. A
//! warning says so where the test is written (MOV_IS_UNION_MATCHES), since a
//! construct whose meaning changed never checks clean without one.

use movement_checker::{CheckOptions, Diagnostic, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

/// `Party` is a `Person` or a `Company`, keyed apart from the names they
/// show; `Parties` is the root collection that lands on it.
const CATALOG: &str = r#"{"adapters":{"crm":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
    "tblP":{"properties":{"Name":"text"},"edges":{},"displayName":"Person"},
    "tblC":{"properties":{"Name":"text"},"edges":{},"displayName":"Company"}},
    "unions":{"Party":["tblP","tblC"]},
    "collections":{"Parties":{"target":"Party"},"People":{"target":"tblP"}},
    "supportsInPlaceUpdate":true}}}},
    "credentials":{},"plugins":{}}"#;

fn checked(functions: &str) -> Vec<Diagnostic> {
    let source = format!("import {{ crm as m }} from adapters\ncrm = connect m\n{functions}\n");
    let catalog = CatalogSnapshot::load(CATALOG).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(&source, &catalog, options).unwrap_or_else(|e| panic!("{source}: {e:?}"))
}

/// `d is <crm-[tested]->>` on a parameter that is a Person, its arm empty.
fn tested(tested: &str) -> String {
    format!("function go(d: <crm-[:People]->>) {{\n  if (d is <crm-[{tested}]->>) {{\n    return 1\n  }}\n  return 0\n}}")
}

fn warned(functions: &str, code: &str) -> Vec<Diagnostic> {
    checked(functions).into_iter().filter(|d| d.code == code).collect()
}

#[test]
fn the_plain_test_by_a_union_warns_naming_the_union_and_its_members() {
    let found = warned(&tested(":Party"), "MOV_IS_UNION_MATCHES");
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(!found[0].is_error());
    assert_eq!(
        found[0].message,
        "Since 0.18.2 this test holds at run of a record of any member of Party (Person | Company); from 0.13.0 to 0.18.1 it held of none, so its arm never ran"
    );
}

#[test]
fn a_hop_landing_on_a_union_warns_the_same() {
    let found = warned(&tested("x:Parties"), "MOV_IS_UNION_MATCHES");
    assert_eq!(found.len(), 1, "{found:?}");
}

#[test]
fn a_union_and_a_where_warn_both() {
    let source = tested("x:Parties WHERE x.Name == \"a\"");
    assert_eq!(warned(&source, "MOV_IS_UNION_MATCHES").len(), 1);
    assert_eq!(warned(&source, "MOV_IS_WHERE_MATCHES").len(), 1);
}

#[test]
fn a_test_of_one_type_does_not_warn_of_a_union() {
    for plain in [":Person", ":Company", "x:People"] {
        let found = warned(&tested(plain), "MOV_IS_UNION_MATCHES");
        assert!(found.is_empty(), "{plain}: {found:?}");
    }
}
