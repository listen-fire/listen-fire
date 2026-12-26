//! 0.17's conversions, each named for the type it takes: `Number.toText`,
//! `Boolean.toText`, `DateTime.parse`, `DateTime.toDate` and
//! `DateTime.format`. Each takes exactly its type; a wrong one is refused
//! with the standard argument message, and one that may be absent passes its
//! absence on.

use movement_checker::query::analyze;
use movement_checker::{CheckOptions, Diagnostic, Severity, check_source};
use movement_parser::ast::Loc;
use movement_parser::catalog::types::CatalogSnapshot;

const CATALOG: &str = r#"{"adapters":{"shop":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
  "Order":{"properties":{"Amount":"number","Note":"text","Done":"boolean","Close":"date","At":"datetime","Data":"json",
    "Opt":{"kind":"maybeAbsent","of":"number"}},"edges":{}}},
  "collections":{"Orders":{"target":"Order"}},"writableRoots":{}}}}
},"credentials":{},"plugins":{}}"#;

const PRELUDE: &str = "import { shop } from adapters\nco = connect shop\n";

const HEAD: &str = "import { shop } from adapters\nco = connect shop\nfunction go(t: <text>, n: <number>, b: <boolean>, d: <date>, at: <datetime>, j: <json>, xs: <number[]>) {\n";

fn source(body: &str) -> String {
    format!("{HEAD}{body}\n  return 1\n}}\n")
}

fn options() -> CheckOptions<'static> {
    CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones }
}

fn check_whole(source: &str) -> Vec<Diagnostic> {
    // The read off the connection is warned as filtered here (hop_read.rs
    // pins that warning); these rows are about something else.
    check_source(source, &CatalogSnapshot::load(CATALOG).unwrap(), options()).unwrap_or_else(|e| panic!("{source}: {e:?}")).into_iter().filter(|d| d.code != "MOV_HOP_FILTER_ENGINE").collect()
}

/// The errors and warnings `body` raises (no information).
fn told(body: &str) -> Vec<Diagnostic> {
    check_whole(&source(body)).into_iter().filter(|d| d.severity != Some(Severity::Info)).collect()
}

fn errors(body: &str) -> Vec<(String, String)> {
    told(body).into_iter().map(|d| (d.code, d.message)).collect()
}

fn codes(body: &str) -> Vec<String> {
    told(body).into_iter().map(|d| d.code).collect()
}

/// The type the check gave `name`, bound in `body`, as a program writes it.
fn type_of(body: &str, name: &str) -> String {
    let source = source(body);
    let program = movement_parser::stmt::parse_program(&source, false).unwrap();
    let analysis = analyze(&program, &CatalogSnapshot::load(CATALOG).unwrap(), options());
    let last = source.lines().count() - 1;
    let id = analysis.resolve(Loc { line: last, col: 3 }, name).unwrap_or_else(|| panic!("{name} is not bound"));
    analysis.type_text(id).unwrap_or_else(|| panic!("{name} is untyped"))
}

#[test]
fn the_new_conversions_take_their_type() {
    assert_eq!(errors("  t2 = Number.toText(2)"), vec![]);
    assert_eq!(type_of("  t2 = Number.toText(2)", "t2"), "text");
    assert_eq!(codes("  t2 = Number.toText(\"2\")"), vec!["MOV_BUILTIN_ARG_TYPE"]);
    assert_eq!(type_of("  t2 = Boolean.toText(true)", "t2"), "text");
    assert_eq!(codes("  t2 = Boolean.toText(1)"), vec!["MOV_BUILTIN_ARG_TYPE"]);
    assert_eq!(type_of("  d2 = DateTime.parse(\"2026-03-12\")", "d2"), "datetime | null");
    assert_eq!(type_of("  d2 = DateTime.toDate(@current_timestamp)", "d2"), "date");
    assert_eq!(codes("  d2 = DateTime.toDate(@current_date)"), vec!["MOV_BUILTIN_ARG_TYPE"]);
    assert_eq!(type_of("  f = DateTime.format(@current_timestamp, \"MMMM D, YYYY\")", "f"), "text");
    assert_eq!(codes("  Boolean = 1"), vec!["MOV_V5_HIDES_BUILTIN"]);
}

/// The standard argument message, as every built-in's: what the parameter
/// takes, what it was handed, and the signature.
#[test]
fn a_wrong_type_is_refused_with_the_standard_message() {
    let refused = [
        ("Number.toText(t)", "Number.toText's 'number' takes a number, and this is text — Number.toText(number)"),
        ("Number.toText(b)", "Number.toText's 'number' takes a number, and this is boolean — Number.toText(number)"),
        ("Boolean.toText(n)", "Boolean.toText's 'boolean' takes a boolean, and this is number — Boolean.toText(boolean)"),
        ("Boolean.toText(t)", "Boolean.toText's 'boolean' takes a boolean, and this is text — Boolean.toText(boolean)"),
        ("DateTime.parse(n)", "DateTime.parse's 'text' takes text, and this is number — DateTime.parse(text)"),
        ("DateTime.parse(at)", "DateTime.parse reads a date and time out of text, and this is already a date and time: write `at`; the old call rewrote its text in UTC, where the value itself is kept as it is held, so `listen-fire upgrade --all` applies it"),
        ("DateTime.parse(d)", "DateTime.parse reads a date and time out of text, and this is a date: write `DateTime.at(d, \"00:00\", \"UTC\")`"),
        ("DateTime.toDate(t)", "DateTime.toDate takes a date and time, and this is text: write `DateTime.toDate(DateTime.parse(t))`"),
        ("DateTime.toDate(d)", "DateTime.toDate takes a date and time, and this is already a date: write `d`; the old call answered absent for a date field that holds no readable date (an empty text, say), where the value itself is handed on as it is held, so `listen-fire upgrade --all` applies it"),
        ("DateTime.format(d, \"YYYY\")", "DateTime.format's 'datetime' takes a date and time, and this is date — DateTime.format(datetime, pattern)"),
        ("DateTime.format(t, \"YYYY\")", "DateTime.format's 'datetime' takes a date and time, and this is text — DateTime.format(datetime, pattern)"),
    ];
    for (call, message) in refused {
        assert_eq!(errors(&format!("  v = {call}")), vec![("MOV_BUILTIN_ARG_TYPE".to_string(), message.to_string())], "{call}");
    }
    for call in ["Number.toText(n)", "Boolean.toText(b)", "Boolean.toText(n > 1)", "DateTime.parse(t)", "DateTime.toDate(at)", "DateTime.format(at, \"YYYY\")"] {
        assert_eq!(errors(&format!("  v = {call}")), vec![], "{call}");
    }
}

/// A JSON value is no plain value, here as everywhere (MOV_JSON_OPAQUE);
/// a field read off one has no type at all, which a parse function takes
/// and the other four refuse (tests/untyped_refused.rs).
#[test]
fn a_json_value_is_opaque_and_an_untyped_one_is_refused_but_parsed() {
    for call in ["Number.toText(j)", "Boolean.toText(j)", "DateTime.parse(j)", "DateTime.toDate(j)", "DateTime.format(j, \"YYYY\")"] {
        assert_eq!(codes(&format!("  v = {call}")), vec!["MOV_JSON_OPAQUE"], "{call}");
    }
    for call in ["Number.toText(j.n)", "Boolean.toText(j.b)", "DateTime.toDate(j.at)", "DateTime.format(j.at, \"YYYY\")"] {
        let found = errors(&format!("  v = {call}"));
        assert_eq!(found.len(), 1, "{call}: {found:?}");
        assert_eq!(found[0].0, "MOV_BUILTIN_ARG_TYPE", "{call}");
        assert!(found[0].1.contains("and the checker cannot tell what this is"), "{call}: {}", found[0].1);
    }
    assert_eq!(errors("  v = DateTime.parse(j.at)"), vec![]);
}

/// Review 4: `Number.toText(lowest) ?? ""` checks clean, as `Text.from(lowest)
/// ?? ""` did. Each conversion passes an absent argument on, where
/// `Number.abs` refuses a number that may be absent.
#[test]
fn a_to_text_of_a_maybe_absent_number_checks_clean() {
    assert_eq!(errors("  t2 = Number.toText(Number.smallest([1])) ?? \"\""), vec![]);
    assert_eq!(type_of("  t2 = Number.toText(Number.smallest([1]))", "t2"), "text | null");
    assert_eq!(codes("  v = Number.abs(Number.smallest([1]))"), vec!["MOV_ABSENT_REQUIRED"]);
    assert_eq!(type_of("  v = Boolean.toText(first([true]))", "v"), "text | null");
    assert_eq!(type_of("  v = DateTime.toDate(DateTime.parse(t))", "v"), "date | null");
    assert_eq!(type_of("  v = DateTime.format(DateTime.parse(t), \"YYYY\")", "v"), "text | null");
    assert_eq!(type_of("  v = DateTime.parse(first([t]))", "v"), "datetime | null");
    assert_eq!(type_of("  v = Number.toText(n)", "v"), "text");
}

/// The pattern is read as `Date.format`'s: the same finding, word for word.
#[test]
fn a_date_time_pattern_is_checked_as_a_date_pattern() {
    let date = errors("  v = Date.format(@current_date, \"YYYY-QQ\")");
    assert_eq!(date.len(), 1, "{date:?}");
    assert_eq!(errors("  v = DateTime.format(@current_timestamp, \"YYYY-QQ\")"), date);
    let computed = errors("  v = DateTime.format(@current_timestamp, t)");
    assert_eq!(computed.iter().map(|(code, _)| code.as_str()).collect::<Vec<_>>(), vec!["MOV_STDLIB_ARG_NOT_LITERAL"]);
    assert!(computed[0].1.starts_with("DateTime.format(datetime, pattern) reads the format pattern"), "{computed:?}");
}

/// `Boolean` is a namespace: a name a program binds may not hide it, as
/// `Text` may not. `boolean` hides nothing (letter case counts).
#[test]
fn a_binding_named_boolean_is_refused() {
    let found = errors("  Boolean = 1");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "MOV_V5_HIDES_BUILTIN");
    assert!(found[0].1.starts_with("'Boolean' is the namespace `Boolean`, so it can't be a name"), "{}", found[0].1);
    assert_eq!(errors("  boolean = 1"), vec![]);
    let param = check_whole(&format!("{PRELUDE}function go(Boolean: <number>) {{\n  return Boolean\n}}\n"));
    assert!(param.iter().any(|d| d.code == "MOV_V5_HIDES_BUILTIN"), "{param:?}");
}

/// A did-you-mean for the wrong letter case, with its fix, as every
/// namespaced call gets.
#[test]
fn a_wrong_letter_case_is_named_with_its_fix() {
    for (call, wanted, message) in [
        ("number.totext(n)", "Number.toText", "`number.totext` — did you mean `Number.toText`?"),
        ("boolean.toText(b)", "Boolean.toText", "`boolean.toText` — did you mean `Boolean.toText`?"),
        ("datetime.todate(at)", "DateTime.toDate", "`datetime.todate` — did you mean `DateTime.toDate`?"),
        // The tree's name in another letter case is an old spelling, as `Datetime.at` is.
        ("Datetime.parse(t)", "DateTime.parse", "the retired spelling `Datetime.parse` is written `DateTime.parse`"),
        ("number.to_text(n)", "Number.toText", "the retired spelling `number.to_text` is written `Number.toText`"),
    ] {
        let found: Vec<Diagnostic> = check_whole(&source(&format!("  v = {call}"))).into_iter().filter(|d| d.code.starts_with("MOV_V5_")).collect();
        assert_eq!(found.len(), 1, "{call}: {found:?}");
        assert_eq!(found[0].message, message, "{call}");
        let fix = found[0].fix.as_ref().unwrap_or_else(|| panic!("{call}: no fix"));
        assert_eq!(fix["edits"][0]["text"], wanted, "{call}");
        assert_eq!(fix["safe"], true, "{call}: the letter case alone changes");
    }
    // A member the namespace lacks is a guess, never safe.
    let found: Vec<Diagnostic> = check_whole(&source("  v = Number.totext(n)")).into_iter().filter(|d| d.code.starts_with("MOV_V5_")).collect();
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].message.starts_with("`Number` has no member `totext` — did you mean `Number.toText`? (its members: "), "{}", found[0].message);
}

/// Inside a walk's brackets each new function is a pure scalar function, as
/// its neighbours are: checked there, and refused there by the same rules.
#[test]
fn the_new_conversions_read_inside_walk_brackets() {
    let walk = |condition: &str| format!("  v = count(co-[o:Orders WHERE {condition}]->)");
    for condition in [
        "Number.toText(o.Amount) == \"2\"",
        "Boolean.toText(o.Done) == \"true\"",
        "DateTime.toDate(o.At) == @current_date",
        "DateTime.format(o.At, \"YYYY\") == \"2026\"",
        "DateTime.parse(o.Note) != null",
        "Number.toText(o.Opt) == \"2\"",
    ] {
        assert_eq!(errors(&walk(condition)), vec![], "{condition}");
    }
    assert_eq!(codes(&walk("Number.toText(o.Note) == \"2\"")), vec!["MOV_BUILTIN_ARG_TYPE"]);
    assert_eq!(codes(&walk("DateTime.toDate(o.Close) == @current_date")), vec!["MOV_BUILTIN_ARG_TYPE"]);
    assert_eq!(codes(&walk("DateTime.format(o.At, \"YYYY-QQ\") == \"x\"")), vec!["MOV_STDLIB_ARG_INVALID"]);
    // The wrong letter case says inside the brackets what it says outside.
    for (call, outside) in [("number.totext(o.Amount)", "number.totext(n)"), ("boolean.toText(o.Done)", "boolean.toText(b)")] {
        let spelt = |body: String| -> Vec<(String, String, Option<(serde_json::Value, serde_json::Value)>)> {
            check_whole(&source(&body)).into_iter().filter(|d| d.code.starts_with("MOV_V5_")).map(|d| (d.code, d.message, d.fix.map(|f| (f["edits"][0]["text"].clone(), f["safe"].clone())))).collect()
        };
        let inside = spelt(walk(&format!("{call} == \"x\"")));
        assert_eq!(inside, spelt(format!("  v = {outside}")), "{call}");
        assert_eq!(inside.len(), 1, "{call}");
    }
}
