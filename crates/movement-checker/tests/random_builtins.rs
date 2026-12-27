//! The random built ins: `Number.random(max)` answers a number for every
//! `max`, so it needs no handling of absent; `List.shuffle` and `List.sample`
//! are typed by the list they are given, a shuffle in an order and a sample in
//! none. A count with a fraction is refused where it is written, and a most
//! that may be absent is refused as `Number.abs` refuses one.

use movement_checker::query::analyze;
use movement_checker::{CheckOptions, Diagnostic, Severity, check_source};
use movement_parser::ast::Loc;
use movement_parser::catalog::types::CatalogSnapshot;

const CATALOG: &str = r#"{"adapters":{},"credentials":{},"plugins":{}}"#;

const HEAD: &str = "function go(n: <number>, ys: <text[]>, maybe: <number | null>) {\n";

fn source(body: &str) -> String {
    format!("{HEAD}{body}\n  return 1\n}}\n")
}

fn options() -> CheckOptions<'static> {
    CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones }
}

fn told(body: &str) -> Vec<Diagnostic> {
    let source = source(body);
    check_source(&source, &CatalogSnapshot::load(CATALOG).unwrap(), options())
        .unwrap_or_else(|e| panic!("{source}: {e:?}"))
        .into_iter()
        .filter(|d| d.severity != Some(Severity::Info))
        .collect()
}

fn codes(body: &str) -> Vec<String> {
    told(body).into_iter().map(|d| d.code).collect()
}

fn type_of(body: &str, name: &str) -> String {
    let source = source(body);
    let program = movement_parser::stmt::parse_program(&source, false).unwrap();
    let analysis = analyze(&program, &CatalogSnapshot::load(CATALOG).unwrap(), options());
    let last = source.lines().count() - 1;
    let id = analysis.resolve(Loc { line: last, col: 3 }, name).unwrap_or_else(|| panic!("{name} is not bound"));
    analysis.type_text(id).unwrap_or_else(|| panic!("{name} is untyped"))
}

#[test]
fn each_random_built_in_checks_clean_and_is_typed() {
    for (call, typed) in [("Number.random(6)", "number"), ("Number.random(6) + 1", "number"),("List.shuffle(ys)", "text[]"), ("List.sample(ys, 2)", "text[]"), ("List.shuffle([1, 2])", "number[]")] {
        let body = format!("  v = {call}");
        assert_eq!(codes(&body), Vec::<String>::new(), "{call}");
        assert_eq!(type_of(&body, "v"), typed, "{call}");
    }
}

#[test]
fn a_shuffle_has_an_order_and_a_sample_has_none() {
    assert_eq!(codes("  v = first(List.shuffle(ys))"), Vec::<String>::new());
    assert_eq!(codes("  v = first(List.sample(ys, 2))"), vec!["MOV_FOLD_NEEDS_ORDER"]);
    assert_eq!(codes("  v = List.take(List.sample(ys, 2), 1)"), vec!["MOV_FOLD_NEEDS_ORDER"]);
}

#[test]
fn a_count_with_a_fraction_is_refused_where_it_is_written() {
    assert_eq!(codes("  v = List.sample(ys, 1.5)"), vec!["MOV_STDLIB_ARG_INVALID"]);
    assert_eq!(codes("  v = List.sample(ys, n)"), Vec::<String>::new());
}

#[test]
fn a_most_that_may_be_absent_is_refused_and_a_value_of_another_type_is_refused() {
    assert_eq!(codes("  v = Number.random(maybe)"), vec!["MOV_ABSENT_REQUIRED"]);
    assert_eq!(codes("  v = Number.random(\"6\")"), vec!["MOV_BUILTIN_ARG_TYPE"]);
    assert_eq!(codes("  v = List.shuffle(n)"), vec!["MOV_BUILTIN_ARG_TYPE"]);
}

#[test]
fn a_most_not_given_is_refused_naming_the_most() {
    let said = told("  v = Number.random()");
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].message.contains("Number.random(max) takes 1 argument, got 0"), "{said:?}");
    assert!(said[0].message.contains("a fraction is `Number.random(1000000) / 1000000`"), "{said:?}");
}
