//! `type` names any declared type (0.17.1). An alias that names itself,
//! directly or through others, is refused by name (MOV_TYPE_ALIAS_CYCLE).
//! A declared node's field takes an alias where it takes the type written
//! in place.

use movement_checker::{CheckOptions, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

fn errors(source: &str) -> Vec<String> {
    let catalog = CatalogSnapshot::load(r#"{"adapters":{},"credentials":{},"plugins":{}}"#).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(source, &catalog, options).unwrap_or_else(|e| panic!("{source}: {e:?}")).into_iter().filter(|d| d.severity.is_none()).map(|d| format!("{} {}", d.code, d.message)).collect()
}

#[test]
fn an_alias_that_names_itself_is_refused_by_name() {
    let found = errors("type A = <B[]>\ntype B = <A | null>\ntype C = <C>\ntype D = <A>\n");
    assert!(found.iter().any(|e| e.starts_with("MOV_TYPE_ALIAS_CYCLE The type 'A' names itself (A → B → A)")), "{found:?}");
    assert!(found.iter().any(|e| e.starts_with("MOV_TYPE_ALIAS_CYCLE The type 'B'")), "{found:?}");
    assert!(found.iter().any(|e| e.starts_with("MOV_TYPE_ALIAS_CYCLE The type 'C' names itself (C → C)")), "{found:?}");
    assert!(!found.iter().any(|e| e.contains("'D'")), "D names a cycle but is not in one: {found:?}");
}

#[test]
fn an_alias_may_be_used_before_it_is_declared_and_inside_a_body() {
    assert_eq!(errors("function f(xs: <Scores>) {\n  type Local = <Score[]>\n  ys: <Local> = xs\n  return ys\n}\ntype Scores = <Score[]>\ntype Score = <number | null>\nfunction g() {\n  return f([1, null])\n}\n"), Vec::<String>::new());
}

#[test]
fn a_node_s_field_takes_an_alias_where_it_takes_the_type_in_place() {
    assert_eq!(errors("type Score = <number | null>\ntype Thesis = <\"Seed\" | \"Series A\">\ntype T = <Thesis>\nnode Deal {\n  s: <Score>\n  t: <T>\n}\n"), Vec::<String>::new());
    let found = errors("type Scores = <number[]>\nnode Deal {\n  s: <Scores>\n}\n");
    assert!(found.len() == 1 && found[0].contains("'Scores' names a type a field cannot have here"), "{found:?}");
}
