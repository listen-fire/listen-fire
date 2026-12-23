//! What `members(<T>)` is where it is bound to a name.

#[path = "support/sides.rs"]
mod sides;
use sides::check_source;
use movement_checker::CheckOptions;
use movement_parser::catalog::types::CatalogSnapshot;

/// 0.17 types `members(<T>)` bound to a name (or written inline, where the
/// check binds it to a name only the engine spells) as the list of its
/// options. Before, it bound no type, so neither form was refused below.
#[test]
fn members_of_a_type_bound_to_a_name_is_the_list_of_its_options() {
    let program = |body: &str| format!("type Thesis = <\"Consumer\" | \"Infra\">\nfunction g(t: <text>) {{\n  return t\n}}\nfunction go() {{\n{body}\n  return 1\n}}\n");
    let told = |body: &str| -> Vec<(String, String)> {
        let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
        check_source(&program(body), &CatalogSnapshot::load(r#"{"adapters":{},"credentials":{},"plugins":{}}"#).unwrap(), options).unwrap().into_iter().map(|d| (d.code, d.message)).collect()
    };
    let iff = |condition: &str| format!("  if ({condition}) {{\n    return 2\n  }}");
    assert_eq!(told("  theses = members(<Thesis>)\n  n = count(theses)\n  s = Text.join(theses, \", \")\n  m = map(theses, (t) => Text.upper(t))"), vec![]);
    let bogus = ("MOV_ENUM_UNKNOWN_VALUE".to_string(), "\"Bogus\" isn't a value of \"Consumer\" | \"Infra\" — expected one of: Consumer | Infra.".to_string());
    assert_eq!(told(&format!("  theses = members(<Thesis>)\n{}", iff("first(theses) == \"Bogus\""))), [bogus.clone()]);
    assert_eq!(told(&iff("first(members(<Thesis>)) == \"Bogus\"")), [bogus]);
    let empty = ("MOV_CALL_ARG_TYPE".to_string(), "'g' expects text for 't' (argument 1), but 'first' may answer nothing — fill it first ('x ?? …') or declare the type as one that may be absent: <text | null>".to_string());
    for body in ["  theses = members(<Thesis>)\n  x = g(first(theses))", "  theses = members(<Thesis>)\n  fire g(first(theses))", "  x = g(first(members(<Thesis>)))"] {
        assert_eq!(told(body), [empty.clone()], "{body}");
    }
    assert_eq!(told("  theses = members(<Thesis>)\n  x = g(first(theses) ?? \"none\")"), vec![]);
}
