//! 0.17 names each list fold for the type it works on: `Number.sum`,
//! `Number.average`, `Number.smallest`, `Number.largest` take a list of
//! numbers, and refuse a list whose members are anything else, or members
//! the checker does not know. The 0.16 `List.sum`, `List.avg`, `List.min`
//! and `List.max` are retired spellings, each refused by name
//! (MOV_V5_SPELLING) with the rewrite its argument's members allow.

use movement_checker::query::analyze;
use movement_checker::{CheckOptions, Diagnostic, Severity, check_source};
use movement_parser::ast::Loc;
use movement_parser::catalog::types::CatalogSnapshot;

const CATALOG: &str = r#"{"adapters":{"shop":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
  "Order":{"properties":{"Amount":"number","Note":"text"},"edges":{}}},
  "collections":{"Orders":{"target":"Order"}},"writableRoots":{}}}}
},"credentials":{},"plugins":{}}"#;

const HEAD: &str = "import { shop } from adapters\nco = connect shop\nfunction go(t: <text>, j: <json>, xs: <number[]>, ys: <text[]>) {\n";

fn source(body: &str) -> String {
    format!("{HEAD}{body}\n  return 1\n}}\n")
}

fn options() -> CheckOptions<'static> {
    CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones }
}

fn check(body: &str) -> Vec<Diagnostic> {
    let source = source(body);
    check_source(&source, &CatalogSnapshot::load(CATALOG).unwrap(), options()).unwrap_or_else(|e| panic!("{source}: {e:?}"))
}

/// The errors and warnings `body` raises (no information).
fn told(body: &str) -> Vec<Diagnostic> {
    check(body).into_iter().filter(|d| d.severity != Some(Severity::Info)).collect()
}

fn errors(body: &str) -> Vec<(&'static str, String)> {
    told(body).into_iter().map(|d| (leak(d.code), d.message)).collect()
}

fn codes(body: &str) -> Vec<&'static str> {
    told(body).into_iter().map(|d| leak(d.code)).collect()
}

fn leak(code: String) -> &'static str {
    Box::leak(code.into_boxed_str())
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

/// The one MOV_V5_SPELLING `body` raises.
fn refused(body: &str) -> Diagnostic {
    let mut found: Vec<Diagnostic> = check(body).into_iter().filter(|d| d.code == "MOV_V5_SPELLING").collect();
    assert_eq!(found.len(), 1, "{body}: {found:?}");
    found.remove(0)
}

/// `body` with the fix's edits made, as `listen-fire upgrade` makes them:
/// lines and columns from 1, columns in UTF-16 units.
fn applied(body: &str, d: &Diagnostic) -> String {
    let fix = d.fix.as_ref().unwrap_or_else(|| panic!("no fix: {d:?}"));
    let source = source(body);
    let units: Vec<u16> = source.encode_utf16().collect();
    let mut starts = vec![0usize];
    starts.extend(units.iter().enumerate().filter(|(_, u)| **u == u16::from(b'\n')).map(|(i, _)| i + 1));
    let offset = |at: &serde_json::Value| starts[at["line"].as_u64().unwrap() as usize - 1] + at["col"].as_u64().unwrap() as usize - 1;
    let mut edits: Vec<(usize, usize, &str)> = fix["edits"].as_array().unwrap().iter().map(|e| (offset(&e["span"]["start"]), offset(&e["span"]["end"]), e["text"].as_str().unwrap())).collect();
    edits.sort_by_key(|(from, _, _)| std::cmp::Reverse(*from));
    let mut result = units;
    for (from, to, text) in edits {
        result.splice(from..to, text.encode_utf16());
    }
    let whole = String::from_utf16(&result).unwrap();
    whole.strip_prefix(HEAD).and_then(|rest| rest.strip_suffix("\n  return 1\n}\n")).unwrap_or_else(|| panic!("{whole}")).to_string()
}

#[test]
fn number_folds_check_numbers_and_refuse_the_rest() {
    assert_eq!(errors("  s = Number.sum([1, 2])"), vec![]);
    assert_eq!(
        errors("  s = Number.sum([\"a\"])"),
        vec![("MOV_BUILTIN_ARG_TYPE", "Number.sum takes a list of numbers, and this list's members are text: convert them first — `map(xs, (x) => Number.parse(x))`".into())]
    );
    assert_eq!(codes("  s = Number.sum(j.items)"), vec!["MOV_BUILTIN_ARG_TYPE"]);
    assert_eq!(
        errors("  s = Number.sum(j.items)")[0].1,
        "Number.sum takes a list of numbers, and the checker does not know what this list's members are: convert them first — `map(xs, (x) => Number.parse(x))`"
    );
    assert_eq!(type_of("  a = Number.average([1])", "a"), "number | null");
    assert_eq!(type_of("  s = Number.sum([1])", "s"), "number");
    for fold in ["Number.smallest", "Number.largest"] {
        assert_eq!(type_of(&format!("  m = {fold}(xs)"), "m"), "number | null", "{fold}");
    }
}

#[test]
fn the_member_rule_accepts_empty_options_and_walks_and_refuses_a_mix() {
    assert_eq!(errors("  s = Number.sum([])"), vec![]);
    assert_eq!(errors("  s = Number.sum(co-[o:Orders]->.Amount)"), vec![]);
    assert_eq!(errors("  s = Number.sum(xs)"), vec![]);
    let mixed = errors("  s = Number.sum([1, \"a\"])");
    assert_eq!(mixed.len(), 1, "{mixed:?}");
    assert_eq!(mixed[0].0, "MOV_BUILTIN_ARG_TYPE");
    assert!(mixed[0].1.contains("number or text") || mixed[0].1.contains("number | text"), "{}", mixed[0].1);
    // A name's own source stands in for `xs` in the remedy.
    assert_eq!(
        errors("  s = Number.sum(ys)"),
        vec![("MOV_BUILTIN_ARG_TYPE", "Number.sum takes a list of numbers, and this list's members are text: convert them first — `map(ys, (x) => Number.parse(x))`".into())]
    );
    let absent = errors("  s = Number.sum(map(ys, (y) => Number.parse(y)))");
    assert_eq!(absent.len(), 1, "{absent:?}");
    assert_eq!(absent[0].0, "MOV_ABSENT_REQUIRED");
    assert!(absent[0].1.contains("'Number.sum(List.compact(…))'"), "{}", absent[0].1);
}

#[test]
fn a_walk_argument_is_summed_and_runs() {
    assert_eq!(errors("  s = Number.sum(co-[o:Orders]->.Amount)"), vec![]);
    assert_eq!(type_of("  s = Number.sum(co-[o:Orders]->.Amount)", "s"), "number");
    // A name bound to a walk read for a field is that walk's values.
    assert_eq!(errors("  amounts = co-[o:Orders]->.Amount\n  s = Number.sum(amounts)"), vec![]);
    assert_eq!(
        errors("  notes = co-[o:Orders]->.Note\n  s = Number.sum(notes)"),
        vec![("MOV_BUILTIN_ARG_TYPE", "Number.sum takes a list of numbers, and this list's members are text: convert them first — `map(notes, (x) => Number.parse(x))`".into())]
    );
    let d = refused("  amounts = co-[o:Orders]->.Amount\n  m = List.min(amounts)");
    assert_eq!(applied("  amounts = co-[o:Orders]->.Amount\n  m = List.min(amounts)", &d), "  amounts = co-[o:Orders]->.Amount\n  m = Number.smallest(amounts)");
}

#[test]
fn the_canonical_spelling_of_an_old_fold_is_rewritten_alike() {
    let d = refused("  s = SUM([1, 2])");
    assert_eq!(d.message, "the retired spelling `SUM` of a list of numbers is written `Number.sum`");
    assert_eq!(applied("  s = SUM([1, 2])", &d), "  s = Number.sum([1, 2])");
    assert_eq!(applied("  s = List.sum([])", &refused("  s = List.sum([])")), "  s = Number.sum([])");
}

#[test]
fn the_old_folds_are_refused_with_their_rewrite() {
    let d = refused("  s = List.sum([1, 2])");
    assert_eq!(d.message, "the retired spelling `List.sum` of a list of numbers is written `Number.sum`");
    assert_eq!(d.fix.as_ref().unwrap()["safe"], true);
    assert_eq!(applied("  s = List.sum([1, 2])", &d), "  s = Number.sum([1, 2])");
    assert_eq!(applied("  m = List.avg(xs)", &refused("  m = List.avg(xs)")), "  m = Number.average(xs)");
    assert_eq!(applied("  m = List.min(xs)", &refused("  m = List.min(xs)")), "  m = Number.smallest(xs)");
    assert_eq!(applied("  m = List.max(co-[o:Orders]->.Amount)", &refused("  m = List.max(co-[o:Orders]->.Amount)")), "  m = Number.largest(co-[o:Orders]->.Amount)");
    let text = refused("  s = List.sum([\"a\"])");
    assert!(text.fix.is_none());
    assert_eq!(text.message, "the retired spelling `List.sum` adds up numbers, and this list's members are text: convert them first — `Number.sum(map(xs, (x) => Number.parse(x)))`");
    assert_eq!(
        refused("  m = List.avg(ys)").message,
        "the retired spelling `List.avg` adds up numbers, and this list's members are text: convert them first — `Number.average(map(ys, (x) => Number.parse(x)))`"
    );
    assert_eq!(refused("  m = List.min([\"b\", \"a\"])").message, "the retired spelling `List.min` has no smallest of text: sort the list and take the first — `first(Text.sort(xs))`");
    assert_eq!(refused("  m = List.max(ys)").message, "the retired spelling `List.max` has no largest of text: sort the list and take the first — `first(Text.sort(ys, { order: \"desc\" }))`");
    let unknown = refused("  m = List.max(j.items)");
    assert!(unknown.fix.is_none());
    assert_eq!(
        refused("  s = List.sum(j.items)").message,
        "the retired spelling `List.sum` is written `Number.sum` over a list of numbers; the checker does not know this list's members, so convert them first — `map(xs, (x) => Number.parse(x))`"
    );
}
