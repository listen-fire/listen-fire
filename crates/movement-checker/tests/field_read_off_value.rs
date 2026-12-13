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
        "import {{ shop }} from adapters\nnode Note {{\n  Body: <text>\n}}\nco = connect shop\ntype S = <\"a\" | \"b\">\nfunction answersJson(): <json> {{\n  return 1\n}}\nfunction answersRecord(): <{{ n: number }}> {{\n  return {{ n: 1 }}\n}}\nfunction go({params}) {{\n{body}\n  return 1\n}}\n"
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
        .filter(|d| d.severity != Some(Severity::Info) && d.code != "MOV_HOP_FILTER_ENGINE")
        .map(|d| (d.code, d.message))
        .collect();
    (analysis.type_text(y), told)
}

/// `body` checks as it does with nothing called `x` bound, for `x` bound
/// to a number and to text.
fn ignores_x(params: &str, body: &str) -> (Option<String>, Vec<(String, String)>) {
    let control = checked(params, body);
    for bound in ["  x = 5\n", "  x = \"a\"\n", "  x = { n: 1 }\n", "  x = List.keyBy([{ n: 1 }], (row) => \"k\")\n"] {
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
    let refused: Vec<(&str, String)> = NO_RECORD
        .iter()
        .filter_map(|(kind, params, binds)| {
            let told = ignores_x(params, &format!("{binds}\n  y = j.x")).1;
            told.into_iter().map(|(code, _)| code).find(|code| code.ends_with("_HAS_NO_FIELDS")).map(|code| (*kind, code))
        })
        .collect();
    let refused: Vec<(&str, &str)> = refused.iter().map(|(kind, code)| (*kind, code.as_str())).collect();
    assert_eq!(
        refused,
        [
            ("text", "MOV_TEXT_HAS_NO_FIELDS"),
            ("a number", "MOV_TEXT_HAS_NO_FIELDS"),
            ("a date", "MOV_TEXT_HAS_NO_FIELDS"),
            ("a boolean", "MOV_TEXT_HAS_NO_FIELDS"),
            ("a list", "MOV_TEXT_HAS_NO_FIELDS"),
            ("an option", "MOV_TEXT_HAS_NO_FIELDS"),
        ]
    );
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

/// Reads through a record parameter's field, and through a dictionary's
/// value, that land on no record.
const NO_RECORD_BEHIND_A_KEY: &[(&str, &str, &str)] = &[
    ("a record's json field", "d: <{ a: json }>", "  y = d.a.x"),
    ("a record's number field", "d: <{ a: number }>", "  y = d.a.x"),
    ("a record's date field", "d: <{ a: date }>", "  y = d.a.x"),
    ("a record's list field", "d: <{ a: number[] }>", "  y = d.a.x"),
    ("a dictionary of numbers", "", "  by = List.keyBy([1, 2], (n) => \"k\")\n  y = by.key.x"),
    ("a dictionary of json", "items: <json[]>", "  by = List.keyBy(items, (e) => \"k\")\n  y = by.key.x"),
    ("an optional read through a record's field", "d: <{ a: json }>", "  y = d.a?.x"),
];

#[test]
fn a_field_read_through_a_key_that_lands_on_no_record_is_not_a_name_in_scope() {
    let mut typed_from_a_binding = Vec::new();
    for (kind, params, body) in NO_RECORD_BEHIND_A_KEY {
        let control = checked(params, body);
        assert_eq!(control.0, None, "{kind}");
        for bound in ["  x = 5\n", "  x = \"a\"\n", "  x = { n: 1 }\n", "  x = List.keyBy([{ n: 1 }], (row) => \"k\")\n"] {
            let found = checked(params, &format!("{bound}{body}"));
            if found != control {
                typed_from_a_binding.push(format!("{kind}, x = {}: {:?}", bound.trim().trim_start_matches("x = "), found.0));
            }
        }
    }
    assert_eq!(typed_from_a_binding, Vec::<String>::new());
}

#[test]
fn an_optional_read_and_a_quoted_field_ignore_the_binding() {
    for (params, body) in [("j: <json>", "  y = j?.x"), ("j: <json>", "  y = j.`x y`"), ("j: <json>", "  y = j.`Close Date`")] {
        let (y, _) = ignores_x(params, body);
        assert_eq!(y, None, "{body}");
    }
}

/// A typed read stays typed, whatever else is bound.
#[test]
fn a_read_with_a_record_to_read_from_stays_typed() {
    let number = Some("number".to_string());
    for (kind, params, body) in [
        ("a literal record", "", "  r = { n: 1 }\n  y = r.n"),
        ("a walk row", "", "  o = co-[:Orders]->\n  y = o.Amount"),
        ("an inline shape parameter", "", "  k = (p: <{ n: number }>) => p.n\n  y = k({ n: 1 })"),
        ("a shape parameter", "p: <{ n: number }>", "  y = p.n"),
        ("a built node", "", "  r = graph<Note> { Body: \"a\" }\n  y = r.Body"),
        ("a record a function answers", "", "  y = answersRecord().n"),
        ("a dictionary of records", "", "  by = List.keyBy([{ n: 1 }], (r) => \"k\")\n  y = by.key.n"),
        ("a record behind a record's field", "d: <{ a: { n: number } }>", "  y = d.a.n"),
    ] {
        let (y, told) = ignores_x(params, body);
        let told: Vec<_> = told.into_iter().filter(|(code, _)| code != "MOV_ABSENT_REQUIRED").collect();
        // Off a name holding a walk's records, the field of each.
        let expected = match kind {
            "a built node" => Some("text".to_string()),
            "a walk row" => Some("number[]".to_string()),
            _ => number.clone(),
        };
        assert_eq!((y, told), (expected, Vec::new()), "{kind}");
    }
}

/// A member of a `List.keyBy` map may be absent (no row had the key): a
/// field read off it needs `?.`.
#[test]
fn a_field_read_off_a_member_of_a_keyed_map_is_refused_without_the_question_dot() {
    let by = "  by = List.keyBy([{ n: 1 }], (r) => \"k\")\n";
    let codes = |read: &str| checked("", &format!("{by}  y = {read}")).1.into_iter().map(|(code, _)| code).collect::<Vec<_>>();
    assert_eq!(codes("by.key.n"), ["MOV_ABSENT_REQUIRED"]);
    assert_eq!(codes("by.key?.n"), Vec::<String>::new());
}

/// A resource hop's terminal (`-[:_resources]->.content`) is a field of the
/// resource row, read where no record is known: never a name in scope.
#[test]
fn a_resource_terminal_is_not_a_name_in_scope() {
    let extract = "  found = extract([\"t\"], node D: \"each company\" { name: <text> \"a name\" })\n";
    let mut typed_from_a_binding = Vec::new();
    for terminal in ["x", "content", "name", "bogus.x"] {
        let body = format!("{extract}  y = found-[:_resources]->.{terminal}");
        let control = checked("", &body);
        for bound in ["  x = 5\n", "  x = \"a\"\n", "  x = { n: 1 }\n"] {
            let found = checked("", &format!("{bound}{body}"));
            if found != control {
                typed_from_a_binding.push(format!(".{terminal}, x = {}: {:?} (control {:?})", bound.trim().trim_start_matches("x = "), found, control));
            }
        }
    }
    assert_eq!(typed_from_a_binding, Vec::<String>::new());
}
