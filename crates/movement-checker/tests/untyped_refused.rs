//! 0.17: the functions this release narrowed to one type refuse a value the
//! checker cannot type (DESIGN-stdlib-pass3.md, "What the checker does"):
//! `Number.toText`, `Boolean.toText`, `DateTime.toDate`, `DateTime.format`,
//! every argument of `Text.concat`, `File.from`'s text, `fail`'s message,
//! `Date.addDays`, `Date.daysBetween`, `Date.format`, `DateTime.at`'s date and
//! `DateTime.toIso`. One diagnostic at the argument, no fix, and a message
//! whose printed call reads the value first and checks clean. The three
//! parse functions take such a value: they are where it is read into a type.

#[path = "support/places.rs"]
mod places;
use movement_parser::ast::Loc;
use movement_parser::catalog::types::CatalogSnapshot;
use movement_parser::stmt::parse_program;
use places::*;

/// The type the check gave `name`, bound on the last line of `body`, as a
/// program writes it; `None` where the checker cannot type it.
fn type_of(body: &str, name: &str) -> Option<String> {
    let source = slot(body);
    let program = parse_program(&source, false).unwrap();
    let analysis = movement_checker::query::analyze(&program, &CatalogSnapshot::load(CATALOG).unwrap(), options());
    let last = body.lines().count() + 2;
    let id = analysis.resolve(Loc { line: last, col: 3 }, name).unwrap_or_else(|| panic!("{name} is not bound in {body}"));
    analysis.type_text(id)
}

fn codes(source: &str) -> Vec<String> {
    told(source).into_iter().map(|d| d.code).collect()
}

/// What the checker types as nothing (untyped), and what it types as JSON,
/// which keeps its own rule (MOV_JSON_OPAQUE). An untyped value is one whose
/// type is unknown, never one known to be anything at all: anything read
/// from it, or chosen between it and another value, is untyped too.
#[test]
fn which_values_the_checker_cannot_type() {
    for (what, body) in [
        ("a model's answer with no shape", "  w = ai(\"x\")"),
        ("a field read off a JSON value", "  w = j.a"),
        ("a field read off a JSON field bound to a name", "  d = only(co-[o:Orders]->.Data)\n  w = d.a"),
        ("the first of an untyped value", "  v = ai(\"x\")\n  w = first(v)"),
        ("a member of an untyped value", "  v = ai(\"x\")\n  w = v[0]"),
        ("an untyped value or a number", "  v = ai(\"x\")\n  w = v ?? 1"),
        ("an untyped value or text", "  v = ai(\"x\")\n  w = n > 1 ? v : t"),
        ("a member mapped from an untyped list", "  v = ai(\"x\")\n  m = map(v, (q) => q)\n  w = first(m)"),
        ("a dict's member that is untyped", "  d = { a: ai(\"x\") }\n  w = d.a"),
        ("a name bound to null", "  w = null"),
    ] {
        assert_eq!(type_of(body, "w"), None, "{what}: {body}");
    }
    for (what, body) in [
        ("a JSON parameter", "  w = j"),
        ("a member of a JSON value", "  w = j[0]"),
        ("the first of a JSON value", "  w = first(j)"),
        ("a JSON field read through a walk", "  w = co-[o:Orders]->.Data"),
    ] {
        assert!(type_of(body, "w").is_some_and(|ty| ty.starts_with("json")), "{what}: {body}");
    }
    // A program function whose answer is untyped answers untyped.
    let source = format!("{PRELUDE}function h() {{\n  return ai(\"y\")\n}}\nfunction go(n: <number>) {{\n  w = h()\n  return 1\n}}\n");
    let program = parse_program(&source, false).unwrap();
    let analysis = movement_checker::query::analyze(&program, &CatalogSnapshot::load(CATALOG).unwrap(), options());
    let id = analysis.resolve(Loc { line: 7, col: 3 }, "w").unwrap();
    assert_eq!(analysis.type_text(id), None);
    // Two sources of an untyped value are refused where they are written,
    // before any function is handed one: a function's parameter with no
    // type, and a plugin that declares no answer.
    let untyped_param = format!("{PRELUDE}function go(u) {{\n  s = Text.lower(u)\n  return 1\n}}\n");
    // (The parameter is not bound at all, so its use is unresolved too.)
    assert_eq!(codes(&untyped_param), ["MOV_PARAM_NEEDS_TYPE", "MOV_NAME_UNRESOLVED"]);
    let catalog = CATALOG.replace(r#""plugins":{}"#, r#""plugins":{"enrich":{"args":["text"],"priced":false,"requiredArgs":["text"],"argTypes":{"text":"text"},"effects":{}}}"#);
    let source = format!("import {{ enrich }} from plugins\n{PRELUDE}function go(t: <text>) {{\n  w = enrich(t)\n  return 1\n}}\n");
    let found = check_source(&source, &CatalogSnapshot::load(&catalog).unwrap(), options()).unwrap();
    assert_eq!(found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_PLUGIN_OUTPUT_UNDECLARED"]);
}
