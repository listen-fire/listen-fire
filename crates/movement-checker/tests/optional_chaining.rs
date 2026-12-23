//! A field read through a value that may be missing is refused
//! (MOV_ABSENT_REQUIRED), whatever the value is: a graph record a walk may
//! not find, a nested call's or an index's result, a held record. `x?.F`
//! reads it, absent when `x` is; narrowing (`exists(x)`, `x != null`,
//! `x?.F != null`) proves it there, and a test of `l[1]` (`l[1] != null`,
//! `exists(l[1])`) proves every later `l[1]` (a name at a literal index),
//! never a call's result. A map's member is one entry, `d.a` or `d["a"]`.
//! The refusal's fix is `?.`, safe: the two read alike.

#[path = "support/sides.rs"]
mod sides;
use movement_checker::CheckOptions;
use movement_parser::catalog::types::CatalogSnapshot;
use serde_json::Value;

const CATALOG: &str = r#"{"adapters":{"at":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
  "Table":{"properties":{"Name":"text","Topic":"text","Score":{"kind":"maybeAbsent","of":"number"},"Rank":{"kind":"maybeAbsent","of":"number"}},"edges":{}}},
  "collections":{"Tables":{"target":"Table"}},
  "writableRoots":{}}}}},"credentials":{},"plugins":{}}"#;

fn diagnostics(body: &str) -> (String, Vec<movement_checker::Diagnostic>) {
    let source = format!("import {{ at as m }} from adapters\nat = connect m\nfunction go() {{\n{body}\n}}\n");
    let catalog = CatalogSnapshot::load(CATALOG).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    let found = sides::check_source(&source, &catalog, options).unwrap_or_else(|e| panic!("{source}: {e:?}"));
    (source, found.into_iter().filter(|d| d.severity.is_none()).collect())
}

fn check(body: &str) -> Vec<String> {
    diagnostics(body).1.into_iter().map(|d| format!("{} {}", d.code, d.message)).collect()
}

/// The source with every refusal's fix applied, each a one-line insertion.
fn fixed(body: &str) -> String {
    let (source, found) = diagnostics(body);
    let mut lines: Vec<String> = source.lines().map(String::from).collect();
    // A value read more than once is one report whose fix places each read's `?`.
    let mut edits: Vec<(usize, usize, String)> = found
        .iter()
        .flat_map(|d| {
            let fix = d.fix.as_ref().unwrap_or_else(|| panic!("no fix: {}", d.message));
            assert_eq!(fix["safe"], Value::Bool(true), "{}", d.message);
            fix["edits"].as_array().cloned().unwrap_or_default()
        })
        .map(|edit| {
            let (start, end) = (&edit["span"]["start"], &edit["span"]["end"]);
            assert_eq!(start, end, "an insertion");
            (start["line"].as_u64().unwrap() as usize, start["col"].as_u64().unwrap() as usize, edit["text"].as_str().unwrap().to_string())
        })
        .collect();
    edits.sort();
    for (line, col, text) in edits.into_iter().rev() {
        lines[line - 1].insert_str(col - 1, &text);
    }
    lines.join("\n")
}

const T: &str = "  t = only(at-[:Tables]->)\n";

#[test]
fn a_field_is_never_read_off_a_record_a_walk_may_not_find() {
    assert_eq!(
        check(&format!("{T}  return t.Name")),
        ["MOV_ABSENT_REQUIRED 't' may be absent, and 't.Name' reads through it. Read it with `t?.Name` (absent when 't' is), or test it first: `exists(t) && t.Name …`, or read it inside `if (exists(t)) { … }`. (see handbook: front#maybe-absent)"]
    );
    // The presence test the handbook used to recommend reads through it too.
    assert_eq!(check(&format!("{T}  if (t.Topic != null) {{\n    return t.Topic\n  }}\n  return \"none\"")).len(), 1);
}

#[test]
fn optional_chaining_reads_it_and_narrowing_proves_it_there() {
    for clean in [
        format!("{T}  return t?.Name"),
        format!("{T}  if (t?.Name != null) {{\n    return t.Topic\n  }}\n  return \"none\""),
        format!("{T}  if (exists(t)) {{\n    return t.Name\n  }}\n  return \"none\""),
        format!("{T}  if (t != null) {{\n    return t.Name\n  }}\n  return \"none\""),
        format!("{T}  return exists(t) && t.Name == \"a\""),
        format!("{T}  return t?.Name == \"a\" && t.Topic == \"b\""),
        // A value that is never missing may be read either way, as TypeScript allows.
        format!("{T}  if (t != null) {{\n    return t?.Name\n  }}\n  return \"none\""),
    ] {
        assert_eq!(check(&clean), Vec::<String>::new(), "{clean}");
    }
}

/// `t?.F != null` proves `t` and `t.F` both, as TypeScript narrows `t.F`
/// after `t?.F != null`. Only a use that needs the field present (an ordered
/// comparison) shows it: a return or an `==` accepts a missing value.
#[test]
fn a_test_through_optional_chaining_proves_the_field_too() {
    for clean in [
        format!("{T}  if (t?.Score != null) {{\n    return t.Score > 1\n  }}\n  return false"),
        format!("{T}  if (exists(t?.Score)) {{\n    return t.Score > 1\n  }}\n  return false"),
        format!("{T}  return t?.Score != null && t.Score > 1"),
        format!("{T}  if (t?.Score != null && t.Score > 1) {{\n    return 1\n  }}\n  return 0"),
        format!("{T}  if (t?.Score == null) {{ fail(\"none\") }}\n  return t.Score > 1"),
        format!("{T}  return t?.Score == null || t.Score > 1"),
    ] {
        assert_eq!(check(&clean), Vec::<String>::new(), "{clean}");
    }
    // One field's proof is never another's.
    for refused in [
        format!("{T}  if (t?.Score != null) {{\n    return t.Rank > 1\n  }}\n  return false"),
        format!("{T}  return t?.Score != null && t.Rank > 1"),
        format!("{T}  return t?.Score != null || t.Score > 1"),
    ] {
        let found = check(&refused);
        assert!(!found.is_empty() && found.iter().all(|d| d.starts_with("MOV_ABSENT_REQUIRED")), "{refused}: {found:?}");
    }
}

const L: &str = "  l = [only(at-[:Tables]->), only(at-[:Tables]->)]\n";
const D: &str = "  d = {a: only(at-[:Tables]->)}\n";

#[test]
fn a_nested_call_or_an_index_is_a_value_that_may_be_missing() {
    let call = "  return only(at-[:Tables]->).Name";
    assert_eq!(
        check(call),
        ["MOV_ABSENT_REQUIRED 'only' may answer nothing, and '.Name' reads through it. Read it with `?.Name` (absent when the value is), or name the value and test the name first: `x = …`, then `exists(x)`. (see handbook: front#maybe-absent)"]
    );
    assert_eq!(check("  return only(at-[:Tables]->)?.Name"), Vec::<String>::new());
    assert_eq!(
        check(&format!("{L}  return l[1].Name")),
        ["MOV_ABSENT_REQUIRED 'l[1]' may be absent, and 'l[1].Name' reads through it. Read it with `l[1]?.Name` (absent when 'l[1]' is), or test it first: `l[1] != null && l[1].Name …`. (see handbook: front#maybe-absent)"]
    );
    assert_eq!(check(&format!("{L}  return l[1]?.Name")), Vec::<String>::new());
}

#[test]
fn an_index_read_is_narrowed_by_what_it_reads() {
    for clean in [
        format!("{L}  if (l[1] != null) {{\n    return l[1].Name\n  }}\n  return \"none\""),
        format!("{L}  return l[1] != null && l[1].Name == \"a\""),
        format!("{L}  return l[1] == null || l[1].Name == \"a\""),
        format!("{L}  return l[1] != null ? l[1].Name : \"none\""),
        format!("{L}  if (l[1] == null) {{ fail(\"none\") }}\n  return l[1].Name"),
        format!("{L}  return l[1]?.Name != null && l[1].Topic == \"a\""),
        format!("{D}  return d[\"a\"] != null && d[\"a\"].Name == \"a\""),
        format!("{D}  if (d[\"a\"] != null) {{\n    return d[\"a\"].Name\n  }}\n  return \"none\""),
        // In an `if` condition, where each conjunct is checked on its own.
        format!("{L}  if (l[1] != null && l[1].Name == \"a\") {{\n    return 1\n  }}\n  return 0"),
        format!("{D}  if (d[\"a\"] != null && d[\"a\"].Name == \"a\") {{\n    return 1\n  }}\n  return 0"),
        format!("{L}  if (l[0] == null) {{\n    return 0\n  }} else if (l[1] != null && l[1].Name == \"a\") {{\n    return 1\n  }}\n  return 2"),
        format!("{L}  if (l[1] == null || l[1].Name == \"a\") {{\n    return 1\n  }}\n  return 0"),
        // Read inside a call on the right.
        format!("{L}  if (l[1] != null && low(l[1].Name) == \"a\") {{\n    return 1\n  }}\n  return 0\n}}\nfunction low(t: <text>) {{\n  return Text.lower(t)"),
    ] {
        assert_eq!(check(&clean), Vec::<String>::new(), "{clean}");
    }
}

#[test]
fn an_index_read_is_not_narrowed_by_another_value() {
    for refused in [
        // Read before the test.
        format!("{L}  return l[1].Name == \"a\" && l[1] != null"),
        // Another index.
        format!("{L}  return l[0] != null && l[1].Name == \"a\""),
        format!("{L}  if (l[1].Name == \"a\" && l[1] != null) {{\n    return 1\n  }}\n  return 0"),
        format!("{L}  if (l[0] != null && l[1].Name == \"a\") {{\n    return 1\n  }}\n  return 0"),
        format!("{L}  if (l[1] != null || l[1].Name == \"a\") {{\n    return 1\n  }}\n  return 0"),
        // The name rebound (refused itself, MOV_REBOUND_NAME): another list,
        // as an assignment ends TypeScript's narrowing.
        format!("{L}  if (l[1] == null) {{ fail(\"none\") }}\n{L}  return l[1].Name"),
        // A call's result: each call answers anew.
        "  return only(at-[:Tables]->) != null && only(at-[:Tables]->).Name == \"a\"".to_string(),
    ] {
        let found = check(&refused);
        let absent = found.iter().filter(|d| d.starts_with("MOV_ABSENT_REQUIRED")).count();
        let rebound = found.iter().filter(|d| d.starts_with("MOV_REBOUND_NAME")).count();
        assert!(absent == 1 && absent + rebound == found.len(), "{refused}: {found:?}");
    }
}

/// Reads through one value are one report: one cause, one test that answers
/// every read. Another value, or the same name bound in another function,
/// is reported on its own.
#[test]
fn reads_through_one_value_are_one_report() {
    let found = check(&format!("{T}  a = t.Name\n  return [a, t.Topic, t.Name]"));
    assert_eq!(
        found,
        ["MOV_ABSENT_REQUIRED 't' may be absent, and 2 fields are read through it: Name and Topic (lines 5 and 6). Test it once before the first read: `if (t == null) { fail(\"…\") }`, or read each with `?.` (`t?.Name`, absent when 't' is), or read them inside `if (exists(t)) { … }`. (see handbook: front#maybe-absent)"]
    );
    assert_eq!(check(&format!("{T}  u = only(at-[:Tables]->)\n  return [t.Name, u.Name, t.Topic]")).len(), 2);
    let two_functions = format!("{T}  return t.Name\n}}\nfunction again() {{\n{T}  return t.Topic");
    assert_eq!(check(&two_functions).len(), 2);
    // One field read twice names it once.
    let twice = check(&format!("{T}  return [t.Name, t.Name]"));
    assert!(twice.len() == 1 && twice[0].contains("and 't.Name' reads through it (line 5)"), "{twice:?}");
}

#[test]
fn the_fix_is_optional_chaining_and_checks_clean() {
    let body = format!("{T}{L}  u = only(at-[:Tables]->)\n  return [t.Name, u.Name, t.Topic, only(at-[:Tables]->).Name, l[1].Name]");
    let after = fixed(&body);
    assert!(after.contains("return [t?.Name, u?.Name, t?.Topic, only(at-[:Tables]->)?.Name, l[1]?.Name]"), "{after}");
    let body = after.split("function go() {\n").nth(1).unwrap().trim_end_matches("\n}");
    assert_eq!(check(body), Vec::<String>::new());
}

#[test]
fn exists_of_an_index_read_narrows_it() {
    for clean in [
        format!("{L}  if (exists(l[1])) {{\n    return l[1].Name\n  }}\n  return \"none\""),
        format!("{L}  return exists(l[1]) && l[1].Name == \"a\""),
        format!("{L}  if (exists(l[1]) && l[1].Name == \"a\") {{\n    return 1\n  }}\n  return 0"),
        format!("{L}  return !exists(l[1]) || l[1].Name == \"a\""),
        format!("{L}  if (!exists(l[1])) {{ fail(\"none\") }}\n  return l[1].Name"),
        format!("{D}  return exists(d[\"a\"]) && d[\"a\"].Name == \"a\""),
        format!("{D}  if (exists(d[\"a\"])) {{\n    return d[\"a\"].Name\n  }}\n  return \"none\""),
    ] {
        assert_eq!(check(&clean), Vec::<String>::new(), "{clean}");
    }
    for refused in [
        format!("{L}  return exists(l[0]) && l[1].Name == \"a\""),
        format!("{L}  return exists(l[1]) || l[1].Name == \"a\""),
        format!("{L}  if (exists(l[1])) {{ fail(\"none\") }}\n  return l[1].Name"),
    ] {
        let found = check(&refused);
        assert!(found.len() == 1 && found[0].starts_with("MOV_ABSENT_REQUIRED"), "{refused}: {found:?}");
    }
}

/// `d.a` and `d["a"]` read one member, as TypeScript narrows both spellings
/// of one property alike.
#[test]
fn a_map_member_is_one_entry_however_it_is_spelled() {
    for clean in [
        format!("{D}  if (d[\"a\"] != null) {{\n    return d.a.Name\n  }}\n  return \"none\""),
        format!("{D}  if (exists(d.a)) {{\n    return d[\"a\"].Name\n  }}\n  return \"none\""),
        format!("{D}  return d.a != null && d[\"a\"].Name == \"a\""),
        format!("{D}  return exists(d[\"a\"]) && d.a.Name == \"a\""),
        format!("{D}  return d[\"a\"] == null || d.a.Name == \"a\""),
        format!("{D}  if (d.a == null) {{ fail(\"none\") }}\n  return d[\"a\"].Name"),
        format!("{D}  if (d[\"a\"] == null) {{ fail(\"none\") }}\n  return d.a.Name"),
    ] {
        assert_eq!(check(&clean), Vec::<String>::new(), "{clean}");
    }
    const D2: &str = "  d = {a: only(at-[:Tables]->), b: only(at-[:Tables]->)}\n";
    for refused in [
        format!("{D2}  if (d[\"b\"] != null) {{\n    return d.a.Name\n  }}\n  return \"none\""),
        format!("{D2}  if (exists(d.b)) {{\n    return d[\"a\"].Name\n  }}\n  return \"none\""),
        format!("{D2}  return d.b != null && d[\"a\"].Name == \"a\""),
        format!("{D2}  return d[\"b\"] != null && d.a.Name == \"a\""),
    ] {
        let found = check(&refused);
        assert!(found.len() == 1 && found[0].starts_with("MOV_ABSENT_REQUIRED"), "{refused}: {found:?}");
    }
}

/// A presence test of a read refused for reading through a value that may be
/// missing is not also called constant: the field is always set on a found
/// record, but the read is absent whenever the record is. The refusal alone
/// is said, and once the read is `?.` nothing is said.
#[test]
fn a_refused_read_is_never_called_an_always_present_test() {
    let every_code = |body: &str| -> Vec<String> {
        let source = format!("import {{ at as m }} from adapters\nat = connect m\nfunction go() {{\n{body}\n}}\n");
        let catalog = CatalogSnapshot::load(CATALOG).unwrap();
        let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
        let found = sides::check_source(&source, &catalog, options).unwrap_or_else(|e| panic!("{source}: {e:?}"));
        found.into_iter().map(|d| d.code).collect()
    };
    for body in [
        "  t = only(at-[:Tables]->)\n  if (t.Name != null) { return 1 }",
        "  if (only(at-[:Tables]->).Name != null) { return 1 }",
        "  if (only(at-[:Tables]->).Name == null) { return 1 }",
    ] {
        assert_eq!(every_code(body), ["MOV_ABSENT_REQUIRED"], "{body}");
    }
    for body in ["  t = only(at-[:Tables]->)\n  if (t?.Name != null) { return 1 }", "  if (only(at-[:Tables]->)?.Name != null) { return 1 }"] {
        assert_eq!(every_code(body), Vec::<String>::new(), "{body}");
    }
}

/// A parenthesised value is a value like any other: `.Name` and `?.Name` read
/// off it, typed as reading off a name that holds it would be.
#[test]
fn a_field_is_read_off_a_parenthesised_value() {
    let read = |body: &str| -> Vec<String> {
        let source = format!("function go(a: <{{ Name: text }} | null>, b: <{{ Name: text }}>, c: <{{ Name: text }} | null>, j: <json>, t: <text>, l: <text[]>) {{\n{body}\n}}\n");
        let catalog = CatalogSnapshot::load(CATALOG).unwrap();
        let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
        let found = sides::check_source(&source, &catalog, options).unwrap_or_else(|e| panic!("{source}: {e:?}"));
        found.into_iter().map(|d| format!("{} {}", d.code, d.message)).collect()
    };
    // The type of the read: the key's, and absent through `?.` of a value that may be.
    assert_eq!(read("  n: <text> = (a ?? b).Name"), Vec::<String>::new());
    assert_eq!(read("  n: <text> = (b).Name"), Vec::<String>::new());
    assert_eq!(read("  n: <text | null> = (a)?.Name"), Vec::<String>::new());
    assert_eq!(read("  n: <text | null> = (a ?? c)?.Name"), Vec::<String>::new());
    assert_eq!(read("  n: <text> = (a)?.Name"), ["MOV_BINDING_TYPE 'n' is declared text, but this may be absent — fill it first ('x ?? …') or declare the type as one that may be absent: <text | null>"]);
    assert_eq!(read("  n: <number> = (b).Name"), ["MOV_BINDING_TYPE 'n' is declared number, but this is text"]);
    // A value that may be absent is read through with `?.`, as a name is.
    let through = read("  n = (a ?? c).Name");
    assert_eq!(through.len(), 1, "{through:?}");
    assert!(through[0].starts_with("MOV_ABSENT_REQUIRED this value may be absent, and '.Name' reads through it. Read it with `?.Name`"), "{through:?}");
    // A field the value lacks is refused with the code a name's read has.
    assert_eq!(read("  n = (b).Missing"), [r#"MOV_DICT_UNKNOWN_KEY this dict has no key "Missing" — it was written with: "Name"."#]);
    // A value with no fields has none to read, and json holds whatever it holds.
    assert_eq!(read("  n = (t).Name"), ["MOV_TEXT_HAS_NO_FIELDS this is text, and a text has no fields — 'Name' is not something it holds. Use the text itself, or read 'Name' off the record the text came from"]);
    assert_eq!(
        read("  n = (l).Name"),
        ["MOV_TEXT_HAS_NO_FIELDS this is a list of texts, and a text has no fields — 'Name' is not something its members hold. Use the members themselves, or read 'Name' off the records the texts came from"]
    );
    assert_eq!(read("  n = (j).Name"), Vec::<String>::new());
    // Fields read one after another.
    assert_eq!(read("  n: <text> = ({ Name: { First: \"a\" } }).Name.First"), Vec::<String>::new());
}
