//! The number built ins modelled on Gleam's `int` and `float`: each checks
//! clean on the values it takes, its answer is typed `number | null` where
//! Gleam answers an error, it refuses an argument that may be absent, and a
//! spelling of another language is answered with the built in's name.

use movement_checker::query::analyze;
use movement_checker::{CheckOptions, Diagnostic, Severity, check_source};
use movement_parser::ast::Loc;
use movement_parser::catalog::types::CatalogSnapshot;

const CATALOG: &str = r#"{"adapters":{},"credentials":{},"plugins":{}}"#;

const HEAD: &str = "function go(t: <text>, n: <number>, xs: <number[]>, ys: <text[]>, maybe: <number | null>, flag: <boolean>) {\n";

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

fn messages(body: &str) -> Vec<String> {
    told(body).into_iter().map(|d| d.message).collect()
}

fn type_of(body: &str, name: &str) -> String {
    let source = source(body);
    let program = movement_parser::stmt::parse_program(&source, false).unwrap();
    let analysis = analyze(&program, &CatalogSnapshot::load(CATALOG).unwrap(), options());
    let last = source.lines().count() - 1;
    let id = analysis.resolve(Loc { line: last, col: 3 }, name).unwrap_or_else(|| panic!("{name} is not bound"));
    analysis.type_text(id).unwrap_or_else(|| panic!("{name} is untyped"))
}

/// Each call, and the type of its answer.
const TYPED: [(&str, &str); 18] = [
    ("Number.pow(n, 2)", "number | null"),
    ("Number.max(n, 2)", "number"),
    ("Number.min(n, 2)", "number"),
    ("Number.modulo(n, 2)", "number | null"),
    ("Number.trunc(n)", "number"),
    ("Number.sqrt(n)", "number | null"),
    ("Number.exp(n)", "number | null"),
    ("Number.log(n)", "number | null"),
    ("Number.product(xs)", "number"),
    ("Number.looselyEquals(n, 1, 0.1)", "boolean"),
    ("Number.toBaseText(n, 16)", "text | null"),
    ("Number.baseParse(t, 16)", "number | null"),
    ("Number.bitwiseAnd(n, 1)", "number | null"),
    ("Number.bitwiseOr(n, 1)", "number | null"),
    ("Number.bitwiseExclusiveOr(n, 1)", "number | null"),
    ("Number.bitwiseNot(n)", "number | null"),
    ("Number.bitwiseShiftLeft(n, 1)", "number | null"),
    ("Number.bitwiseShiftRight(n, 1)", "number | null"),
];

#[test]
fn each_number_built_in_checks_clean_and_is_typed_as_gleam_answers() {
    for (call, ty) in TYPED {
        let body = format!("  v = {call}");
        assert_eq!(codes(&body), Vec::<String>::new(), "{call}");
        assert_eq!(type_of(&body, "v"), ty, "{call}");
    }
}

#[test]
fn an_answer_that_may_be_absent_must_be_handled_before_arithmetic() {
    assert_eq!(codes("  v = Number.pow(n, 2) + 1"), vec!["MOV_ABSENT_REQUIRED"]);
    assert_eq!(codes("  v = (Number.pow(n, 2) ?? 0) + 1"), Vec::<String>::new());
}

#[test]
fn a_number_that_may_be_absent_is_refused_as_number_abs_refuses_it() {
    for call in ["Number.pow(maybe, 2)", "Number.max(maybe, 2)", "Number.trunc(maybe)", "Number.looselyEquals(maybe, 1, 0.1)", "Number.bitwiseNot(maybe)"] {
        assert_eq!(codes(&format!("  v = {call}")), vec!["MOV_ABSENT_REQUIRED"], "{call}");
    }
}

#[test]
fn a_value_of_another_type_is_refused() {
    assert_eq!(codes("  v = Number.pow(t, 2)"), vec!["MOV_BUILTIN_ARG_TYPE"]);
    assert_eq!(codes("  v = Number.product(ys)"), vec!["MOV_BUILTIN_ARG_TYPE"]);
    assert_eq!(codes("  v = Number.baseParse(n, 2)"), vec!["MOV_BUILTIN_ARG_TYPE"]);
}

#[test]
fn two_booleans_are_compared_with_the_operators_gleam_names_exclusive_or_and_nor() {
    assert_eq!(codes("  v = flag != Number.looselyEquals(n, 1, 0.1)"), Vec::<String>::new());
    assert_eq!(type_of("  v = flag == Number.looselyEquals(n, 1, 0.1)", "v"), "boolean");
}

#[test]
fn the_list_form_and_the_two_number_form_name_each_other() {
    assert_eq!(messages("  v = Number.max(xs)"), vec!["Number.max(a, b) takes 2 arguments, got 1 — the largest of a list is `Number.largest(list)`"]);
    assert_eq!(messages("  v = Number.min(xs)"), vec!["Number.min(a, b) takes 2 arguments, got 1 — the smallest of a list is `Number.smallest(list)`"]);
    assert_eq!(messages("  v = Number.largest(n, 2)"), vec!["Number.largest(list) takes 1 argument, got 2 — the larger of two numbers is `Number.max(a, b)`"]);
    assert_eq!(messages("  v = Number.smallest(n, 2)"), vec!["Number.smallest(list) takes 1 argument, got 2 — the smaller of two numbers is `Number.min(a, b)`"]);
}

#[test]
fn a_bare_word_of_another_language_names_the_built_in() {
    let said = messages("  v = pow(n, 2)");
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].starts_with("Unknown function 'pow' — raise a number to a power with `Number.pow(base, exponent)` — "), "{said:?}");
    let said = messages("  v = Number.power(n, 2)");
    assert!(said[0].contains("`Number` has no member `power` — raise a number to a power with `Number.pow(base, exponent)`"), "{said:?}");
    let said = messages("  v = squareRoot(n)");
    assert!(said[0].starts_with("Unknown function 'squareRoot' — take a number's square root with `Number.sqrt(x)` — "), "{said:?}");
    let said = messages("  v = Number.squareRoot(4)");
    assert!(said[0].contains("take a number's square root with `Number.sqrt(x)`"), "{said:?}");
}

#[test]
fn a_program_that_binds_the_word_calls_its_own() {
    let source = "function pow(a: <number>, b: <number>) {\n  return a\n}\n\nfunction go(n: <number>) {\n  v = pow(n, 2)\n  return v\n}\n";
    let told = check_source(source, &CatalogSnapshot::load(CATALOG).unwrap(), options()).unwrap();
    assert!(told.iter().all(|d| d.severity == Some(Severity::Info)), "{told:?}");
}
