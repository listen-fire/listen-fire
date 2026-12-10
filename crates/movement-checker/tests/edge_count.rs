//! An edge can say how many records it holds off one record (`holds` in
//! the catalog: `"one"`, `"oneOrZero"`, absent for any number). A walk is
//! typed by the count its edges declare: over many, a list; over one or
//! zero, the record that may be absent (the type `only(walk)` has); over
//! exactly one, the record. A field read off the walk has the walk's type:
//! a list of the field's values, the field's type that may be absent (read
//! with `?.`), or the field's type.

#[path = "support/places.rs"]
mod places;
use movement_parser::ast::Loc;
use movement_parser::catalog::types::CatalogSnapshot;
use movement_parser::stmt::parse_program;
use places::{Diagnostic, check_source, options};

/// `Lair` holds many notes, `Home` one or none, `Den` exactly one; a note's
/// `Team` many, `Owner` one or none, `Site` exactly one. `Kin` lands on one
/// of two types and says it holds one.
const WORLD: &str = r#"{"adapters":{"world":{"canFire":true,"constructionArgs":[],"schemas":{"":{"positions":{
  "Monster":{"properties":{"Name":"text","Flag":"boolean"},"edges":{
    "Lair":{"target":"Note"},"Home":{"target":"Note","holds":"oneOrZero"},"Den":{"target":"Note","holds":"one"},
    "Kin":{"target":"Kind","polymorphic":true,"holds":"one"}}},
  "Note":{"properties":{"Title":"text","Body":{"kind":"maybeAbsent","of":"text"}},"edges":{
    "Team":{"target":"Note"},"Owner":{"target":"Note","holds":"oneOrZero"},"Site":{"target":"Note","holds":"one"},
    "Keeper":{"target":"Monster","holds":"one"}}}},
  "unions":{"Kind":["Note","Monster"]},
  "collections":{"notes":{"target":"Note"},"Monster":{"target":"Monster","readable":false,"listenable":true,"delivery":"connection"}},
  "writableRoots":{"Note":{"fields":{"Title":"text","Body":{"kind":"maybeAbsent","of":"text"}},"requiredFields":["Title"],"resultShape":{"externalId":"text"}}}}}}
},"credentials":{},"plugins":{}}"#;

fn src(body: &str) -> String {
    format!("import {{ world }} from adapters\ngame = connect world\nfunction m(monster: <game-[:Monster]->>, flag: <boolean>) {{\n{body}\n  return 1\n}}\n")
}

fn told_of(source: &str) -> Vec<Diagnostic> {
    check_source(source, &CatalogSnapshot::load(WORLD).unwrap(), options()).unwrap_or_else(|e| panic!("{source}: {e:?}"))
}

/// The errors `body` draws, each as its code and message.
fn said(body: &str) -> Vec<String> {
    told_of(&src(body)).into_iter().filter(|d| d.severity.is_none()).map(|d| format!("{} {}", d.code, d.message)).collect()
}

fn codes(body: &str) -> Vec<String> {
    said(body).into_iter().map(|e| e.split(' ').next().unwrap().to_string()).collect()
}

/// The type the checker binds `name` to at the end of `body`.
fn type_of(body: &str, name: &str) -> Option<String> {
    let source = src(body);
    let program = parse_program(&source, false).unwrap_or_else(|e| panic!("{source}: {e:?}"));
    let analysis = movement_checker::query::analyze(&program, &CatalogSnapshot::load(WORLD).unwrap(), options());
    let last = body.lines().count() + 4;
    let id = analysis.resolve(Loc { line: last, col: 3 }, name).unwrap_or_else(|| panic!("{name} is not bound in {body}"));
    analysis.type_text(id)
}

/// What `only(walk)` is typed as, and what each form written on it draws:
/// the type a walk over an edge that holds one or no record must have, and
/// the same answers it must give, but for `only`, `first` and `last` around
/// it. `count` of it is a number; `map` and `exists` refuse it as one value.
#[test]
fn what_only_of_a_walk_is_and_draws_in_each_form() {
    let w = "only(monster-[:Lair]->)";
    for (body, ty, drawn) in [
        (format!("  v = {w}"), Some("Note | null"), vec![]),
        (format!("  v = {w}.Title"), Some("text"), vec!["MOV_ABSENT_REQUIRED"]),
        (format!("  v = {w}?.Title"), Some("text | null"), vec![]),
        (format!("  s = {w}\n  v = s.Title"), Some("text"), vec!["MOV_ABSENT_REQUIRED"]),
        (format!("  s = {w}\n  v = s?.Title"), Some("text | null"), vec![]),
        (format!("  v = \"${{{w}?.Title}}\""), Some("text"), vec![]),
        (format!("  v = coalesce({w}?.Title, \"x\")"), Some("text"), vec![]),
        (format!("  v = only({w})"), Some("Note | null"), vec![]),
        (format!("  v = first({w})"), Some("Note | null"), vec![]),
        (format!("  v = count({w})"), Some("number"), vec![]),
        (format!("  v = map({w}, (n) => n.Title)"), None, vec!["MOV_COLLECTION_OP_NOT_A_COLLECTION"]),
        (format!("  v = EXISTS({w})"), None, vec!["MOV_V5_SPELLING", "MOV_EXPR_PARSE"]),
    ] {
        assert_eq!((type_of(&body, "v").as_deref(), codes(&body)), (ty, drawn.iter().map(|c| c.to_string()).collect()), "{body}");
    }
    for (body, drawn) in [
        (format!("  write game-[:notes]-> {{ Title: {w}?.Title }}"), vec!["MOV_ABSENT_REQUIRED"]),
        (format!("  s = {w}\n  s-[:Team]-> {{\n    x = 1\n  }}"), vec!["MOV_ABSENT_REQUIRED"]),
    ] {
        assert_eq!(codes(&body), drawn, "{body}");
    }
    // `only(…)` takes no block of its own: a block is written on a walk.
    assert!(parse_program(&src(&format!("  {w} {{\n    x = 1\n  }}")), false).is_err());
}

/// What a field read off a walk over an edge that holds many draws today in
/// each place one value is taken: nothing, but in text (MOV_TEXT_PART_LIST).
/// A run holds nothing for it where the walk lands on no record and both
/// values where it lands on two (movement-engine embed::walk_parts).
#[test]
fn a_walk_read_over_many_in_each_place_one_value_is_taken() {
    let r = "monster-[:Lair]->.Title";
    for (body, drawn) in [
        (format!("  v = {r} == \"x\""), vec![]),
        (format!("  write game-[:notes]-> {{ Title: {r} }}"), vec![]),
        (format!("  write game-[:notes]-> {{ Title: \"t\", Body: {r} }}"), vec![]),
        (format!("  v = coalesce({r}, \"x\")"), vec![]),
        (format!("  v = {r} ?? \"x\""), vec![]),
        (format!("  v = flag ? {r} : \"x\""), vec![]),
        (format!("  v = Text.lower({r})"), vec![]),
        (format!("  v = only(game-[n:notes WHERE n.Title == {r}]->)"), vec![]),
        (format!("  v = \"${{{r}}}\""), vec!["MOV_TEXT_PART_LIST"]),
    ] {
        assert_eq!(codes(&body), drawn.iter().map(|c| c.to_string()).collect::<Vec<_>>(), "{body}");
    }
}

/// `?.` after a walk in place is refused as the expression is lowered: it
/// reads a field through a value that may be missing, and a walk's records
/// are read with `.`.
#[test]
fn an_optional_read_after_a_walk_in_place() {
    assert_eq!(codes("  v = monster-[:Lair]->?.Title"), ["MOV_EXPR_PARSE"]);
}
