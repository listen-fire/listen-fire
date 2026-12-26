//! The text built ins modelled on Gleam's `string`: each typed as the plan's
//! row answers; one that answers text passes an absent text on, as
//! `Text.trim` does; one that answers a boolean refuses a text that may be
//! absent, as `Number.abs` refuses a number; a count, a length or a place
//! written with a fraction is refused; and two texts compare with `<`.

use movement_checker::query::analyze;
use movement_checker::{CheckOptions, Diagnostic, Severity, check_source};
use movement_parser::ast::Loc;
use movement_parser::catalog::types::CatalogSnapshot;

const CATALOG: &str = r#"{"adapters":{},"credentials":{},"plugins":{}}"#;

const HEAD: &str = "function go(t: <text>, n: <number>, xs: <number[]>, maybe: <text | null>) {\n";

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
const TYPED: [(&str, &str); 23] = [
    ("Text.startsWith(t, \"a\")", "boolean"),
    ("Text.endsWith(t, \"a\")", "boolean"),
    ("Text.replaceAll(t, \"a\", \"b\")", "text"),
    ("Text.trimStart(t)", "text"),
    ("Text.trimEnd(t)", "text"),
    ("Text.removePrefix(t, \"a\")", "text"),
    ("Text.removeSuffix(t, \"a\")", "text"),
    ("Text.crop(t, \"a\")", "text"),
    ("Text.splitOnce(t, \"=\")", "[text, text] | null"),
    ("Text.repeat(t, 2)", "text"),
    ("Text.capitalise(t)", "text"),
    ("Text.first(t)", "text | null"),
    ("Text.last(t)", "text | null"),
    ("Text.slice(t, 1, -1)", "text"),
    ("Text.dropStart(t, 1)", "text"),
    ("Text.dropEnd(t, 1)", "text"),
    ("Text.padStart(t, 5, \"0\")", "text"),
    ("Text.padEnd(t, 5, \"0\")", "text"),
    ("Text.reverse(t)", "text"),
    ("Text.popGrapheme(t)", "[text, text] | null"),
    ("Text.toGraphemes(t)", "text[]"),
    ("Text.toCodePoints(t)", "number[]"),
    ("Text.fromCodePoint(xs)", "text | null"),
];

#[test]
fn each_text_built_in_checks_clean_and_is_typed_as_its_row_answers() {
    for (call, ty) in TYPED {
        let body = format!("  v = {call}");
        assert_eq!(codes(&body), Vec::<String>::new(), "{call}: {:?}", messages(&body));
        assert_eq!(type_of(&body, "v"), ty, "{call}");
    }
}

#[test]
fn a_slice_takes_an_end_or_runs_to_the_end_of_the_text() {
    assert_eq!(codes("  v = Text.slice(t, 1)"), Vec::<String>::new());
    let said = messages("  v = Text.slice(t)");
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].starts_with("Text.slice(text, start, end?) takes"), "{said:?}");
}

#[test]
fn a_function_that_answers_text_passes_an_absent_text_on() {
    for call in ["Text.trimStart(maybe)", "Text.replaceAll(maybe, \"a\", \"b\")", "Text.slice(maybe, 1)", "Text.padStart(maybe, 3, \"0\")", "Text.reverse(maybe)", "Text.capitalise(maybe)"] {
        let body = format!("  v = {call}");
        assert_eq!(codes(&body), Vec::<String>::new(), "{call}: {:?}", messages(&body));
        assert_eq!(type_of(&body, "v"), "text | null", "{call}");
    }
    assert_eq!(type_of("  v = Text.first(maybe)", "v"), "text | null");
}

#[test]
fn a_function_that_answers_a_boolean_refuses_a_text_that_may_be_absent() {
    for call in ["Text.startsWith(maybe, \"a\")", "Text.endsWith(maybe, \"a\")", "Text.startsWith(t, Text.first(t))"] {
        assert_eq!(codes(&format!("  v = {call}")), vec!["MOV_ABSENT_REQUIRED"], "{call}");
    }
}

#[test]
fn an_answer_that_may_be_absent_must_be_handled() {
    assert_eq!(codes("  v = Text.splitOnce(t, \"=\") ?? [\"\", \"\"]"), Vec::<String>::new());
    assert!(!type_of("  v = Text.splitOnce(t, \"=\") ?? [t, t]", "v").contains("null"));
}

#[test]
fn a_value_of_another_type_is_refused() {
    assert_eq!(codes("  v = Text.startsWith(n, \"a\")"), vec!["MOV_BUILTIN_ARG_TYPE"]);
    assert_eq!(codes("  v = Text.repeat(t, t)"), vec!["MOV_BUILTIN_ARG_TYPE"]);
    assert_eq!(codes("  v = Text.fromCodePoint(t)"), vec!["MOV_BUILTIN_ARG_TYPE"]);
}

#[test]
fn a_count_a_length_or_a_place_written_with_a_fraction_is_refused() {
    for call in ["Text.repeat(t, 1.5)", "Text.dropStart(t, 0.5)", "Text.dropEnd(t, 0.5)", "Text.padStart(t, 2.5, \"0\")", "Text.padEnd(t, 2.5, \"0\")", "Text.slice(t, 0.5)", "Text.slice(t, 0, 1.5)"] {
        let said = messages(&format!("  v = {call}"));
        assert_eq!(codes(&format!("  v = {call}")), vec!["MOV_STDLIB_ARG_INVALID"], "{call}: {said:?}");
        assert!(said[0].contains("takes a whole number here — a count, a length or a place in a text"), "{call}: {said:?}");
    }
}

#[test]
fn two_texts_are_ordered_by_the_comparison_operators() {
    assert_eq!(codes("  v = t < \"b\""), Vec::<String>::new());
    assert_eq!(type_of("  v = t >= \"b\"", "v"), "boolean");
}

#[test]
fn a_wrong_spelling_of_a_text_built_in_names_the_one_it_means() {
    let said = messages("  v = Text.replace(t, \"a\", \"b\")");
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("replace every match in a text with `Text.replaceAll(text, each, with)`"), "{said:?}");
    let said = messages("  v = capitalize(t)");
    assert!(said[0].starts_with("Unknown function 'capitalize' — upper case the first character of a text and lower case the rest with `Text.capitalise(text)` — "), "{said:?}");
    let said = messages("  v = Text.reversed(t)");
    assert!(said[0].contains("turn a text around with `Text.reverse(text)`"), "{said:?}");
}

/// A member that `Text` and `List` both hold, written bare, names each
/// namespace that holds it, as a call written on a value of no known type does.
#[test]
fn a_member_of_two_namespaces_written_bare_names_each_namespace() {
    for (call, member) in [("reverse(t)", "reverse"), ("repeat(t, 2)", "repeat")] {
        let said = messages(&format!("  v = {call}"));
        assert_eq!(said.len(), 1, "{call}: {said:?}");
        let sentence = format!("Unknown function '{member}' — '{member}' is in more than one place, `Text.{member}` and `List.{member}`: write the one that takes this value — ");
        assert!(said[0].starts_with(&sentence), "{call}: {said:?}");
    }
    // `last` is also the retired spelling of `List.last`.
    let said = messages("  v = last(xs)");
    assert_eq!(said, ["the retired spelling `last` is written `Text.last` or `List.last`: write the one that takes this value"], "{said:?}");
    let said = messages("  v = split(t, \",\")");
    assert_eq!(said, ["the retired spelling `split` is written `Text.split` or `List.split`: write the one that takes this value"], "{said:?}");
}
