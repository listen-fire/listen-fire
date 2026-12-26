//! The list built ins modelled on Gleam's `list` that take a function, with
//! `reduce` with no start and `Number.range`: each answer typed from the list
//! it is given and what its function returns; a function handed exactly the
//! arguments its row names; one that reads members by position refusing a
//! list in no order; and `map` refusing a second parameter it never hands.

use movement_checker::query::analyze;
use movement_checker::{CheckOptions, Diagnostic, Severity, check_source};
use movement_parser::ast::Loc;
use movement_parser::catalog::types::CatalogSnapshot;

const CATALOG: &str = r#"{"adapters":{},"credentials":{},"plugins":{}}"#;

const HEAD: &str = "function go(xs: <number[]>, ys: <text[]>) {\n  by = List.groupBy([\"a\", \"b\"], (s) => s)\n";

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
const TYPED: [(&str, &str); 15] = [
    ("List.indexMap(ys, (x, i) => i)", "number[]"),
    ("List.indexFold(xs, (carried, x, i) => carried + x * i, 0)", "number"),
    ("List.map2(ys, xs, (x, y) => y)", "number[]"),
    ("List.mapFold(xs, (carried, x) => [carried + x, carried], 0)", "[number, number[]]"),
    ("List.reduceRight(ys, (carried, x) => \"${carried}${x}\", \"\")", "text"),
    ("List.foldUntil(xs, (carried, x) => { return { value: carried + x, done: x > 2 } }, 0)", "number"),
    ("List.scan(xs, (carried, x) => carried + x, 0)", "number[]"),
    ("List.takeWhile(ys, (x) => x == \"a\")", "text[]"),
    ("List.dropWhile(xs, (x) => x > 1)", "number[]"),
    ("List.splitWhile(xs, (x) => x > 1)", "[number[], number[]]"),
    ("List.chunk(xs, (x) => x % 2)", "number[][]"),
    ("List.flatMap(xs, (x) => [x, x])", "number[]"),
    ("reduce(xs, (carried, x) => carried + x)", "number | null"),
    ("reduce(xs, (carried, x) => carried + x, 0)", "number"),
    ("Number.range(0, 4, (carried, n) => carried + n, 0)", "number"),
];

#[test]
fn each_list_built_in_that_takes_a_function_checks_clean_and_is_typed() {
    for (call, ty) in TYPED {
        let body = format!("  v = {call}");
        assert_eq!(codes(&body), Vec::<String>::new(), "{call}: {:?}", messages(&body));
        assert_eq!(type_of(&body, "v"), ty, "{call}");
    }
}

#[test]
fn the_function_is_handed_exactly_what_the_row_names() {
    // The position is a number, the second list's member its own type.
    assert_eq!(codes("  v = List.indexMap(ys, (x, i) => Text.upper(i))"), vec!["MOV_BUILTIN_ARG_TYPE"]);
    assert_eq!(codes("  v = List.map2(ys, xs, (x, y) => Text.upper(y))"), vec!["MOV_BUILTIN_ARG_TYPE"]);
    // A parameter no one hands is also asked for a type it could never get.
    for call in ["List.indexMap(ys, (x) => x)", "List.indexFold(xs, (carried, x) => carried, 0)", "List.takeWhile(xs, (x, i) => true)", "Number.range(0, 2, (n) => n, 0)"] {
        assert_eq!(codes(&format!("  v = {call}")).first().map(String::as_str), Some("MOV_COLLECTION_OP_ARITY"), "{call}");
    }
    let said = messages("  v = List.indexFold(xs, (carried, x) => carried, 0)");
    assert!(said[0].contains("the value carried so far, the next member and its position"), "{said:?}");
}

#[test]
fn a_second_parameter_handed_to_map_is_refused_naming_index_map() {
    for body in ["  v = map(xs, (x, i?) => i)", "  v = map(xs, (x, i) => i)", "  v = map(xs, (x: <number>, i?: <number>) => x)"] {
        let said = told(body);
        assert_eq!(said.first().map(|d| d.code.as_str()), Some("MOV_COLLECTION_OP_ARITY"), "{body}: {said:?}");
        assert!(said[0].message.contains("`List.indexMap(xs, (x, i) => …)`"), "{said:?}");
    }
    assert_eq!(codes("  v = map(xs, (x) => x)"), Vec::<String>::new());
    // A function by name may be handed its optional parameter by its other callers.
    assert_eq!(codes("  f = (x: <number>, o?: <number>) => x\n  v = map(xs, f)"), Vec::<String>::new());
}

#[test]
fn a_function_that_reads_by_position_refuses_a_list_in_no_order() {
    for call in [
        "List.indexMap(Dict.keys(by), (x, i) => i)",
        "List.scan(Dict.keys(by), (carried, x) => carried, \"\")",
        "List.takeWhile(Dict.keys(by), (x) => true)",
        "List.chunk(Dict.keys(by), (x) => x)",
        "List.map2(ys, Dict.keys(by), (x, y) => x)",
        "reduce(Dict.keys(by), (carried, x) => carried)",
    ] {
        assert_eq!(codes(&format!("  v = {call}")), vec!["MOV_FOLD_NEEDS_ORDER"], "{call}");
    }
    assert_eq!(codes("  v = List.flatMap(Dict.keys(by), (x) => [x])"), Vec::<String>::new());
}

#[test]
fn a_range_counts_between_two_numbers() {
    assert_eq!(codes("  t = Text.upper(\"a\")\n  v = Number.range(t, 4, (carried, n) => carried + n, 0)"), vec!["MOV_BUILTIN_ARG_TYPE"]);
    assert_eq!(codes("  t = Text.upper(\"a\")\n  v = Number.range(0, t, (carried, n) => carried + n, 0)"), vec!["MOV_BUILTIN_ARG_TYPE"]);
}
