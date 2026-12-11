//! A template's hole inside a walk's brackets reads a bare name as the
//! bracket's own bare names are read, and as the engine reads it: the
//! variable when one is in scope, else the record's field. `x.Text == v`
//! and `x.Text == "${v}"` both read the variable `v`.

use movement_checker::CheckOptions;
use movement_parser::catalog::types::CatalogSnapshot;

const CATALOG: &str = r#"{"adapters":{"crm":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
  "Company":{"properties":{"Name":"text"},"edges":{"Comments":{"target":"Comment"}}},
  "Comment":{"properties":{"Id":"text","Text":"text"},"edges":{}}},
  "collections":{"Companies":{"target":"Company"}},
  "writableRoots":{}}}}},"credentials":{},"plugins":{}}"#;

/// The codes drawn for `<body>` in a function of `v` (text) and `tags` (a
/// list of text), each with its message.
fn check(body: &str) -> Vec<String> {
    let source = format!("import {{ crm as m }} from adapters\ncrm = connect m\nfunction go(v: <text>, tags: <text[]>) {{\n{body}\n}}\n");
    let catalog = CatalogSnapshot::load(CATALOG).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    movement_checker::check_source(&source, &catalog, options)
        .unwrap_or_else(|e| panic!("{source}: {e:?}"))
        .into_iter()
        .filter(|d| d.severity.is_none())
        .map(|d| d.code.to_string())
        .collect()
}

fn walk(where_: &str) -> String {
    format!("  xs = crm-[c:Companies]->-[x:Comments WHERE {where_}]->\n  return xs")
}

#[test]
fn a_hole_in_the_brackets_reads_the_variable_as_a_bare_name_there_does() {
    assert_eq!(check(&walk("x.Text == v")), Vec::<String>::new());
    assert_eq!(check(&walk(r#"x.Text == "${v}""#)), Vec::<String>::new());
    assert_eq!(check(&walk(r#"x.Text == "said ${v}""#)), Vec::<String>::new());
}

/// Typed as the variable: a list in a hole is refused there as it is
/// outside the brackets.
#[test]
fn a_hole_naming_a_list_is_refused_as_it_is_outside_the_brackets() {
    let outside = check("  t = \"${tags}\"\n  return t");
    assert_eq!(outside, vec!["MOV_TEXT_PART_LIST".to_string()]);
    assert_eq!(check(&walk(r#"x.Text == "${tags}""#)), outside);
}

/// A hole naming the record's field without the alias, with no variable of
/// that name, draws what it drew before (no variable, so the reading is
/// unchanged). A name that is neither draws the retired spelling and the
/// unknown name, as it did before (left for a later round).
#[test]
fn a_hole_naming_a_field_of_the_record_without_the_alias_is_unchanged() {
    assert_eq!(check(&walk(r#"x.Id == "${Text}""#)), vec!["MOV_V5_SPELLING".to_string()]);
    assert_eq!(check(&walk(r#"x.Id == "${Nope}""#)), vec!["MOV_V5_SPELLING".to_string(), "MOV_UNKNOWN_PROPERTY".to_string()]);
}
