//! A field read (`j.x`) is typed from what it reads off, alone. Off a value
//! with no record to read from (JSON, text, a number, a date, a list, a value
//! the checker cannot type), the field is not a name in scope: a binding
//! called `x` elsewhere in the program never types `j.x`. Each case is checked
//! against the same program with nothing called `x` bound, which is the right
//! answer for both (a field read never depends on what else is in scope).

use movement_checker::query::analyze;
use movement_checker::{CheckOptions, Severity, check_source};
use movement_parser::ast::Loc;
use movement_parser::catalog::types::CatalogSnapshot;

const CATALOG: &str = r#"{"adapters":{"shop":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
  "Order":{"properties":{"Amount":"number","Meta":"json","MaybeMeta":{"kind":"maybeAbsent","of":"json"}},"edges":{}}},
  "collections":{"Orders":{"target":"Order"}},"writableRoots":{}}}}
},"credentials":{},"plugins":{}}"#;

fn options() -> CheckOptions<'static> {
    CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones }
}

fn source(params: &str, body: &str) -> String {
    format!(
        "import {{ shop }} from adapters\nco = connect shop\ntype S = <\"a\" | \"b\">\nfunction answersJson(): <json> {{\n  return 1\n}}\nfunction go({params}) {{\n{body}\n  return 1\n}}\n"
    )
}

/// What the check gave `y`, bound in `body` (`None`: untyped), and the
/// errors and warnings it raised.
fn checked(params: &str, body: &str) -> (Option<String>, Vec<(String, String)>) {
    let source = source(params, body);
    let catalog = CatalogSnapshot::load(CATALOG).unwrap();
    let program = movement_parser::stmt::parse_program(&source, false).unwrap();
    let analysis = analyze(&program, &catalog, options());
    let last = source.lines().count() - 1;
    let y = analysis.resolve(Loc { line: last, col: 3 }, "y").unwrap_or_else(|| panic!("y is not bound in {source}"));
    let told = check_source(&source, &catalog, options())
        .unwrap_or_else(|e| panic!("{source}: {e:?}"))
        .into_iter()
        .filter(|d| d.severity != Some(Severity::Info))
        .map(|d| (d.code, d.message))
        .collect();
    (analysis.type_text(y), told)
}

/// `body` checks as it does with nothing called `x` bound, for `x` bound
/// to a number and to text.
fn ignores_x(params: &str, body: &str) -> (Option<String>, Vec<(String, String)>) {
    let control = checked(params, body);
    for bound in ["  x = 5\n", "  x = \"a\"\n"] {
        assert_eq!(checked(params, &format!("{bound}{body}")), control, "{bound}{body}");
    }
    control
}

/// The values with no record to read a field from: the parameter list and
/// the statements that bind `j`.
const NO_RECORD: &[(&str, &str, &str)] = &[
    ("a json parameter", "j: <json>", ""),
    ("a record's json field", "", "  o = co-[:Orders]->\n  j = o.Meta"),
    ("a record's absent-able json field", "", "  o = co-[:Orders]->\n  j = o.MaybeMeta"),
    ("a function's json answer", "", "  j = answersJson()"),
    ("text", "j: <text>", ""),
    ("a number", "j: <number>", ""),
    ("a date", "j: <date>", ""),
    ("a boolean", "j: <boolean>", ""),
    ("a list", "j: <number[]>", ""),
    ("an option", "j: <S>", ""),
    ("a value the checker cannot type", "", "  j = first([])"),
];

#[test]
fn a_field_read_off_a_value_with_no_record_is_not_a_name_in_scope() {
    for (kind, params, binds) in NO_RECORD {
        let (y, _) = ignores_x(params, &format!("{binds}\n  y = j.x"));
        assert_eq!(y, None, "{kind}");
    }
}

#[test]
fn the_fields_with_no_record_are_refused_where_they_were() {
    let refused: Vec<&str> =
        NO_RECORD.iter().filter(|(_, params, binds)| ignores_x(params, &format!("{binds}\n  y = j.x")).1.iter().any(|(code, _)| code == "MOV_TEXT_HAS_NO_FIELDS")).map(|(kind, _, _)| *kind).collect();
    assert_eq!(refused, ["text", "a number", "a boolean", "an option"]);
}

#[test]
fn a_closure_parameter_does_not_type_a_field_of_the_same_name() {
    let named_x = checked("j: <json>", "  k = (x: <{ n: number }>) => j.x\n  y = k({ n: 1 })");
    let named_p = checked("j: <json>", "  k = (p: <{ n: number }>) => j.x\n  y = k({ n: 1 })");
    assert_eq!(named_x, named_p);
    assert_eq!(named_x, (None, Vec::new()));
}

#[test]
fn a_field_read_in_a_walk_head_a_block_head_and_an_interpolation_ignores_the_binding() {
    for body in [
        "  y = co-[o:Orders WHERE Text.upper(j.x) == \"A\"]->",
        "  co-[o:Orders WHERE Text.upper(j.x) == \"A\"]-> {\n    z = 1\n  }\n  y = 1",
        "  y = \"${Text.upper(j.x)}\"",
        "  y = Text.upper(j.x)",
    ] {
        let (_, told) = ignores_x("j: <json>", body);
        assert_eq!(told, [], "{body}");
    }
}

#[test]
fn a_sort_key_read_off_json_is_not_known_whatever_is_bound() {
    let (_, told) = ignores_x("j: <json>", "  rows = [1, 2]\n  y = Number.sort(rows, (r) => j.x)");
    assert_eq!(told.len(), 1, "{told:#?}");
    assert!(told[0].1.contains("the checker does not know what it answers"), "{told:#?}");
}

#[test]
fn a_two_step_read_names_neither_step_in_scope() {
    let (y, _) = ignores_x("j: <json>", "  y = j.a.x");
    assert_eq!(y, None);
    let control = checked("j: <json>", "  y = j.a.x");
    assert_eq!(checked("j: <json>", "  a = { x: 5 }\n  y = j.a.x"), control);
}

/// Inside a walk's brackets, a field is read through the hop's alias; the
/// bare spelling is refused by name, and both read the hop's field.
#[test]
fn a_field_in_a_walk_s_brackets_reads_the_hop() {
    let (_, told) = ignores_x("", "  y = co-[o:Orders WHERE Text.upper(o.Amount) == \"A\"]->");
    assert_eq!(told, [("MOV_BUILTIN_ARG_TYPE".to_string(), "Text.upper's 'text' takes text, and this is number — Text.upper(text)".to_string())]);
    let (_, told) = ignores_x("", "  y = co-[o:Orders WHERE Text.upper(Amount) == \"A\"]->");
    let codes: Vec<&str> = told.iter().map(|(code, _)| code.as_str()).collect();
    assert_eq!(codes, ["MOV_V5_SPELLING", "MOV_BUILTIN_ARG_TYPE"], "{told:#?}");
}
