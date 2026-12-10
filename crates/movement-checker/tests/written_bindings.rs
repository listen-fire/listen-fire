//! The check answers, when asked, the written type of every binding it
//! declared, keyed by where the name is declared: a run that parks saves
//! each held value's type beside it, and the check of its resume types the
//! value from that. A type is written only where reading it back gives the
//! very type the check held; a record, a file and a closure keep their live
//! type (`live`); anything else is written as nothing.

use std::collections::BTreeSet;
use std::rc::Rc;

use movement_checker::CheckOptions;
use movement_checker::answer::{Asked, check_answer, check_answer_with};
use movement_checker::types::field::{OpenEnum, OwnedScalar, Ty, branded, maybe_absent, value_union};
use movement_checker::written_type::{Written, read_field};
use movement_parser::catalog::types::{CatalogSnapshot, OwnedFormat};
use movement_parser::util::form::form_of_text;
use serde_json::{Value as Json, json};

const ADAPTER: &str = r#""at":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
  "Table":{"properties":{"Name":"text","Before":{"kind":"record","position":{"kind":"position","position":"Table"}}},"edges":{"History":{"target":"Change"}}},
  "Change":{"properties":{"Id":"text","Kind":"text","Doc":"file"},"edges":{}}},
  "collections":{"Tables":{"target":"Table"}},
  "writableRoots":{}}}}"#;

const HEADER: &str = "import { at as m } from adapters\nat = connect m\n";

fn options() -> CheckOptions<'static> {
    CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones }
}

fn catalog(files: &str) -> CatalogSnapshot {
    CatalogSnapshot::load(&format!(r#"{{"adapters":{{{ADAPTER}}},"credentials":{{}},"plugins":{{}},"files":{files}}}"#)).unwrap()
}

fn bindings_of(source: &str, files: &str) -> Vec<Json> {
    let program = movement_parser::stmt::parse_program(&form_of_text(source), false).unwrap();
    let answer = check_answer_with(&program, &catalog(files), options(), Asked { bindings: true, ..Asked::default() }).to_json();
    answer["bindings"].as_array().unwrap_or_else(|| panic!("no bindings in {answer:#}")).clone()
}

/// The entry for `name` declared at `at` in `file` (none: the program).
fn entry<'b>(bindings: &'b [Json], file: Option<&str>, at: [u64; 2], name: &str) -> &'b Json {
    bindings
        .iter()
        .find(|b| b["name"] == name && b["at"] == json!(at) && b.get("file").and_then(Json::as_str) == file)
        .unwrap_or_else(|| panic!("no entry for {name} at {at:?} in {file:?}: {bindings:#?}"))
}

fn written_field(written: &Json) -> Ty {
    read_field(written).unwrap_or_else(|| panic!("not a field: {written}")).unwrap_or_else(|| panic!("an untyped field: {written}"))
}

fn round_trips(ty: Ty) {
    let types = movement_checker::types::scope_env::SymbolTypes { field: Some(ty.clone()), ..Default::default() };
    let written = movement_checker::written_type::write_types(&types, &|_| false).unwrap_or_else(|| panic!("{ty:?} writes nothing"));
    let Written::Field(_) = &written else { panic!("{ty:?} writes {written:?}") };
    let back = written_field(&written.to_json());
    assert_eq!(format!("{back:?}"), format!("{ty:?}"), "{ty:?} reads back as {back:?}");
}

#[test]
fn written_field_round_trips_every_faithful_shape() {
    for scalar in [Ty::Text, Ty::Number, Ty::Boolean, Ty::Date, Ty::Datetime, Ty::Json] {
        round_trips(scalar);
    }
    round_trips(Ty::list(Ty::Number));
    round_trips(Ty::List { of: Rc::new(Ty::Text), unordered: true });
    round_trips(Ty::Tuple { of: Rc::new(vec![Some(Ty::Text), None, Some(Ty::Number)]), rest: None });
    round_trips(Ty::Dict { of: Rc::new(Ty::Number), shape: None });
    round_trips(Ty::Enum { options: vec!["open".into(), "closed".into()], open: None });
    round_trips(Ty::Enum { options: vec!["a".into()], open: Some(OpenEnum { allow_pattern: Some("^x".into()) }) });
    round_trips(Ty::Owned(Rc::new(OwnedScalar { name: "schedule".into(), owner: "cron".into(), allow_pattern: None, format: Some(OwnedFormat::Cron) })));
    round_trips(maybe_absent(Ty::Text));
    round_trips(branded(Ty::Text, ["Email".to_string()]));
    round_trips(value_union(&[Ty::Text, Ty::Number]).unwrap());
}

#[test]
fn an_untyped_plain_binding_writes_field_null() {
    let written = movement_checker::written_type::write_types(&Default::default(), &|_| false).unwrap();
    assert_eq!(written.to_json(), json!({ "field": null }));
    assert_eq!(read_field(&written.to_json()).map(|t| t.is_none()), Some(true));
}

#[test]
fn a_type_that_does_not_round_trip_writes_nothing() {
    let bindings = bindings_of(&format!("{HEADER}function go(t: <at-[:Tables]->>) {{\n  before = t.Before\n  return before\n}}\n"), "{}");
    let before = entry(&bindings, None, [4, 3], "before");
    assert!(before.get("type").is_none(), "a record's fields held as a value have no written form: {before}");
}

/// A value made only of records of a system and files parks as references
/// to them, never as their data, so it is typed again from the program.
#[test]
fn records_of_a_system_however_held_write_live() {
    let source = format!(
        "{HEADER}function go(t: <at-[:Tables]->>, flag: <boolean>) {{\n  msgs = t-[:History]->\n  both = [t, t]\n  d = {{ a: t }}\n  first = FIRST(t-[:History]->)\n  u = IF flag THEN t ELSE first END\n  rows = at-[a:Tables]-> {{ return a }}\n  docs = t-[:History]->.Doc\n  return 1\n}}\n"
    );
    let bindings = bindings_of(&source, "{}");
    let live = json!({ "live": true });
    assert_eq!(entry(&bindings, None, [4, 3], "msgs")["type"], live, "records inside a list");
    assert_eq!(entry(&bindings, None, [5, 3], "both")["type"], live, "records in a tuple");
    assert_eq!(entry(&bindings, None, [6, 3], "d")["type"], live, "records in a dict");
    assert_eq!(entry(&bindings, None, [8, 3], "u")["type"], live, "one of several records, or none");
    assert_eq!(entry(&bindings, None, [9, 3], "rows")["type"], live, "a walk's records");
    // A walk read for a file is a list of files, which reads back as written.
    assert_eq!(entry(&bindings, None, [10, 3], "docs")["type"], json!({ "field": { "kind": "list", "of": "file", "unordered": true } }), "a walk's files");
}

/// A record a write to a system the catalog types binds is that system's
/// record, so it is saved live like one read from it.
#[test]
fn a_record_a_write_to_a_catalog_typed_system_made_writes_live() {
    let writable = ADAPTER.replace(r#""writableRoots":{}"#, r#""writableRoots":{"Table":{"fields":{"Name":"text"},"resultShape":{"externalId":"text"}}}"#);
    assert_ne!(writable, ADAPTER);
    let catalog = CatalogSnapshot::load(&format!(r#"{{"adapters":{{{writable}}},"credentials":{{}},"plugins":{{}},"files":{{}}}}"#)).unwrap();
    let source = format!("{HEADER}function go(t: <text>) {{\n  x = write at-[:Tables]-> {{ Name: t }}\n  return 1\n}}\n");
    let program = movement_parser::stmt::parse_program(&form_of_text(&source), false).unwrap();
    let answer = check_answer_with(&program, &catalog, options(), Asked { bindings: true, ..Asked::default() }).to_json();
    let bindings = answer["bindings"].as_array().unwrap_or_else(|| panic!("no bindings in {answer:#}"));
    assert_eq!(entry(bindings, None, [4, 3], "x")["type"], json!({ "live": true }), "{answer:#}");
}

/// Plain data beside a record is saved as data: its type must be written,
/// and a written field cannot hold the record, so it writes nothing.
#[test]
fn plain_data_beside_records_writes_nothing() {
    let source = format!(
        "{HEADER}function go(t: <at-[:Tables]->>, flag: <boolean>) {{\n  mix = [t, \"x\"]\n  dm = {{ a: t, b: 1 }}\n  kinds = t-[:History]->.Kind\n  o = IF flag THEN t ELSE \"none\" END\n  return 1\n}}\n"
    );
    let bindings = bindings_of(&source, "{}");
    for (line, name) in [(4, "mix"), (5, "dm"), (7, "o")] {
        let b = entry(&bindings, None, [line, 3], name);
        assert!(b.get("type").is_none(), "{name} holds plain data beside records: {b}");
    }
    // A walk read for a field is a list of the field's values: plain data
    // alone, written as such.
    assert_eq!(entry(&bindings, None, [6, 3], "kinds")["type"], json!({ "field": { "kind": "list", "of": "text", "unordered": true } }));
}

/// A record of a node the program declares is typed by the program's text
/// alone, and the run resumes on the text it parked on, so its type is
/// worked out again (`live`): a parameter, a list of it. A write's record
/// binds a record nobody could type, which writes nothing
/// (`a_record_nobody_could_type_writes_nothing`).
#[test]
fn a_record_of_a_declared_node_writes_live() {
    let source = "node Note {\n  Body: <text>\n}\nfunction go(n: <Note>, t: <text>) {\n  nn = n\n  nl = [n]\n  w = write Note-[:item]-> { Body: t }\n  return 1\n}\n";
    let bindings = bindings_of(source, "{}");
    for (at, name) in [([4, 13], "n"), ([5, 3], "nn"), ([6, 3], "nl")] {
        assert_eq!(entry(&bindings, None, at, name)["type"], json!({ "live": true }), "{name} holds a declared node's record");
    }
    let w = entry(&bindings, None, [7, 3], "w");
    assert!(w.get("type").is_none(), "{w}");
}

/// A declared node's field may borrow another system's field type
/// (`<at-[:Table]->.`Name`>`), which the catalog defines: the catalog can change
/// between the park and the resume, so such a record is not retyped.
#[test]
fn a_record_of_a_declared_node_with_a_catalog_field_type_writes_nothing() {
    let source = format!("{HEADER}node Note {{\n  Body: <at-[:Table]->.`Name`>\n}}\nfunction go(n: <Note>) {{\n  nl = [n]\n  return 1\n}}\n");
    let bindings = bindings_of(&source, "{}");
    for (at, name) in [([6, 13], "n"), ([7, 3], "nl")] {
        let b = entry(&bindings, None, at, name);
        assert!(b.get("type").is_none(), "{name} holds a record whose field type the catalog defines: {b}");
    }
}

/// A declared node's base may borrow a system's field type: a node that
/// extends it, here or through a library, takes that field, so its record is
/// not retyped either.
#[test]
fn a_record_of_a_node_extending_a_base_with_a_catalog_field_type_writes_nothing() {
    let source = format!("{HEADER}node Base {{\n  Body: <at-[:Table]->.`Name`>\n}}\nnode Note extends Base {{\n  Extra: <text>\n}}\nfunction go(n: <Note>) {{\n  nl = [n]\n  return 1\n}}\n");
    let bindings = bindings_of(&source, "{}");
    for (at, name) in [([9, 13], "n"), ([10, 3], "nl")] {
        let b = entry(&bindings, None, at, name);
        assert!(b.get("type").is_none(), "{name} holds a record whose base's field type the catalog defines: {b}");
    }
    let library = r#"{"lib/base":{"source":"import { at as m } from adapters\nat = connect m\nexport node Base {\n  Body: <at-[:Table]->.`Name`>\n}\n"}}"#;
    let source = "import { Base } from \"lib/base\"\nnode Note extends Base {\n  Extra: <text>\n}\nfunction go(n: <Note>) {\n  nl = [n]\n  return 1\n}\n";
    let bindings = bindings_of(source, library);
    for (at, name) in [([5, 13], "n"), ([6, 3], "nl")] {
        let b = entry(&bindings, None, at, name);
        assert!(b.get("type").is_none(), "{name}, its base imported: {b}");
    }
}

/// A base whose fields are all plain text types does not change what a node
/// extending it saves: it is saved as the same node written without
/// `extends`.
#[test]
fn a_record_of_a_node_extending_a_plain_base_writes_what_the_node_without_extends_writes() {
    let extending = format!("{HEADER}node Base {{\n  Body: <text>\n}}\nnode Note extends Base {{\n  Extra: <text>\n}}\nfunction go(n: <Note>) {{\n  nl = [n]\n  return 1\n}}\n");
    let flat = format!("{HEADER}node Note {{\n  Body: <text>\n  Extra: <text>\n}}\nfunction go(n: <Note>) {{\n  nl = [n]\n  return 1\n}}\n");
    let (with, without) = (bindings_of(&extending, "{}"), bindings_of(&flat, "{}"));
    for (name, at_with, at_without) in [("n", [9, 13], [7, 13]), ("nl", [10, 3], [8, 3])] {
        let (a, b) = (entry(&with, None, at_with, name), entry(&without, None, at_without, name));
        assert_eq!(a["type"], json!({ "live": true }), "{name} extending: {a}");
        assert_eq!(a["type"], b["type"], "{name}: the same as the node without extends");
    }
}

/// A record bound where nothing could type it (an `until` whose condition
/// returns a value no one can type) may be plain data the run saved: its
/// type is not worked out again from the text.
#[test]
fn a_record_nobody_could_type_writes_nothing() {
    let types = movement_checker::types::scope_env::SymbolTypes { is_record: true, ..Default::default() };
    assert_eq!(movement_checker::written_type::write_types(&types, &|_| false), None);
}

/// An extraction's result is typed by the extraction as the program writes
/// it, so it is typed again at the resume; an annotation that borrows a
/// system's field type is the catalog's, so that result is not.
#[test]
fn an_extraction_result_writes_live() {
    let source = format!("{HEADER}function go(t: <text>) {{\n  got = extract from [t] {{\n    name: <text> \"a name\"\n  }}\n  borrowed = extract from [t] {{\n    name: <at-[:Table]->.`Name`> \"a name\"\n  }}\n  return 1\n}}\n");
    let bindings = bindings_of(&source, "{}");
    assert_eq!(entry(&bindings, None, [4, 3], "got")["type"], json!({ "live": true }));
    let borrowed = entry(&bindings, None, [7, 3], "borrowed");
    assert!(borrowed.get("type").is_none(), "an annotation the catalog defines: {borrowed}");
}

/// A node the run built keeps its data and may take its field types from
/// the catalog (a field read off a system's record), so it is not retyped.
#[test]
fn a_node_the_run_built_writes_nothing() {
    let source = format!("{HEADER}function go(t: <at-[:Tables]->>) {{\n  built = node {{ name: t.Name }}\n  return 1\n}}\n");
    let bindings = bindings_of(&source, "{}");
    let built = entry(&bindings, None, [4, 3], "built");
    assert!(built.get("type").is_none(), "a node the run built: {built}");
}

#[test]
fn a_record_binding_writes_live() {
    let bindings = bindings_of(&format!("{HEADER}function go(t: <at-[:Tables]->>) {{\n  same = t\n  return same\n}}\n"), "{}");
    assert_eq!(entry(&bindings, None, [3, 13], "t")["type"], json!({ "live": true }));
    assert_eq!(entry(&bindings, None, [4, 3], "same")["type"], json!({ "live": true }));
    assert_eq!(entry(&bindings, None, [2, 1], "at")["type"], json!({ "live": true }), "a connected system is live");
}

#[test]
fn a_closure_binding_writes_live() {
    let bindings = bindings_of("function go() {\n  inc = (n: <number>) => n + 1\n  return inc(1)\n}\n", "{}");
    assert_eq!(entry(&bindings, None, [2, 3], "inc")["type"], json!({ "live": true }));
}

#[test]
fn the_answer_lists_every_binding_with_its_place() {
    let files = r#"{"lib/a":{"source":"export function helper(s: <text>) {\n  z = s\n  return z\n}"}}"#;
    let source = format!(
        "import {{ helper }} from \"lib/a\"\n{HEADER}function go(t: <text>) {{\n  x = 1\n  f = (n: <number>) => n + 1\n  at-[a:Tables]->-[c:History]-> {{ k = c.Kind }}\n  y = helper(t)\n  return f(x)\n}}\n"
    );
    let bindings = bindings_of(&source, files);
    let text = |b: &Json| written_field(&b["type"]);
    assert!(matches!(text(entry(&bindings, None, [4, 13], "t")), Ty::Text), "a function's parameter");
    assert!(matches!(text(entry(&bindings, None, [5, 3], "x")), Ty::Number), "an assignment");
    assert_eq!(entry(&bindings, None, [6, 3], "f")["type"], json!({ "live": true }));
    assert_eq!(entry(&bindings, None, [6, 7], "f")["type"], json!({ "live": true }), "the closure's own name inside its body");
    assert!(matches!(text(entry(&bindings, None, [6, 8], "n")), Ty::Number), "a closure's parameter");
    // A walk's hop aliases are declared at the walk's head, both at one place.
    assert_eq!(entry(&bindings, None, [7, 3], "a")["type"], json!({ "live": true }));
    assert_eq!(entry(&bindings, None, [7, 3], "c")["type"], json!({ "live": true }));
    assert!(matches!(text(entry(&bindings, None, [7, 35], "k")), Ty::Text), "a binding in a walk's block");
    assert!(matches!(text(entry(&bindings, None, [8, 3], "y")), Ty::Text));
    assert!(matches!(text(entry(&bindings, Some("lib/a"), [1, 24], "s")), Ty::Text), "a library's parameter");
    assert!(matches!(text(entry(&bindings, Some("lib/a"), [2, 3], "z")), Ty::Text), "a library's binding");
    assert!(entry(&bindings, None, [4, 1], "go").get("type").is_none(), "a function's name holds no value");
    let keys: BTreeSet<String> = bindings.iter().map(|b| format!("{:?} {} {}", b.get("file"), b["at"], b["name"])).collect();
    assert_eq!(keys.len(), bindings.len(), "one entry per declaration: {bindings:#?}");
    assert!(bindings.iter().all(|b| b["name"] != "cron" && b["name"] != "manual"), "the host's units are not the program's: {bindings:#?}");
}

#[test]
fn a_narrowed_binding_writes_its_declared_type() {
    let source = "function go(t: <text>) {\n  x = IF t == \"a\" THEN t ELSE null END\n  if (x != null) {\n    y = x\n    return y\n  }\n  return \"b\"\n}\n";
    let bindings = bindings_of(source, "{}");
    let x = written_field(&entry(&bindings, None, [2, 3], "x")["type"]);
    assert!(matches!(&x, Ty::MaybeAbsent(of) if matches!(**of, Ty::Text)), "x is declared text or absent: {x:?}");
    let y = written_field(&entry(&bindings, None, [4, 5], "y")["type"]);
    assert!(matches!(y, Ty::Text), "y reads x narrowed: {y:?}");
    assert_eq!(bindings.iter().filter(|b| b["name"] == "x").count(), 1, "the narrowing is no declaration of its own");
}

#[test]
fn bindings_are_absent_unless_asked() {
    let source = "function go() {\n  x = 1\n  return x\n}\n";
    let program = movement_parser::stmt::parse_program(&form_of_text(source), false).unwrap();
    let answer = check_answer(&program, &catalog("{}"), options()).to_json();
    assert!(answer.get("bindings").is_none(), "{answer:#}");
}

#[test]
fn the_check_answer_entry_reads_the_bindings_option() {
    let catalog = format!(r#"{{"adapters":{{{ADAPTER}}},"credentials":{{}},"plugins":{{}}}}"#);
    let source = "function go() {\n  x = 1\n  return x\n}\n";
    let asked = movement_checker::check_answer_json(source, &catalog, options(), Asked { bindings: true, ..Asked::default() });
    assert_eq!(asked["bindings"][0]["name"], "go", "{asked:#}");
    let unasked = movement_checker::check_answer_json(source, &catalog, options(), Asked::default());
    assert!(unasked.get("bindings").is_none());
}
