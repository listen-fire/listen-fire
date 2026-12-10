//! A walk read for a field (`monster-[:Lair]->.Title`) is one value for
//! each record the walk lands on, and the edge catalog says nothing of how
//! many that is. What the checker types each form of it as, and how a part
//! of an interpolated text that is such a read is refused
//! (MOV_TEXT_PART_LIST): in place, or read off a name bound to the walk.
//! What a run writes for each is movement-engine embed::walk_parts.

#[path = "support/places.rs"]
mod places;
use movement_parser::ast::Loc;
use movement_parser::catalog::types::CatalogSnapshot;
use movement_parser::stmt::parse_program;
use places::*;

const WORLD: &str = r#"{"adapters":{"world":{"canFire":true,"constructionArgs":[],"schemas":{"":{"positions":{
  "Monster":{"properties":{"Name":"text","Flag":"boolean"},"edges":{"Lair":{"target":"Note"}}},
  "Note":{"properties":{"Title":"text","Full Name":"text"},"edges":{"Team":{"target":"Note"}}}},
  "collections":{"notes":{"target":"Note"},"Monster":{"target":"Monster","readable":false,"listenable":true,"delivery":"connection"}},
  "writableRoots":{"Note":{"fields":{"Title":"text"},"resultShape":{"externalId":"text"}}}}}}
},"credentials":{},"plugins":{}}"#;

fn src(body: &str) -> String {
    format!("import {{ world }} from adapters\ngame = connect world\nfunction m(monster: <game-[:Monster]->>, flag: <boolean>) {{\n{body}\n  return 1\n}}\n")
}

fn told_of(source: &str) -> Vec<Diagnostic> {
    check_source(source, &CatalogSnapshot::load(WORLD).unwrap(), options()).unwrap_or_else(|e| panic!("{source}: {e:?}"))
}

fn said(body: &str) -> Vec<Diagnostic> {
    told_of(&src(body))
}

/// The type the checker binds `name` to at the end of `body`, and whether
/// it holds it as many values under one value's type.
fn type_of(body: &str, name: &str) -> (Option<String>, bool) {
    let source = src(body);
    let program = parse_program(&source, false).unwrap();
    let analysis = movement_checker::query::analyze(&program, &CatalogSnapshot::load(WORLD).unwrap(), options());
    let last = body.lines().count() + 4;
    let id = analysis.resolve(Loc { line: last, col: 3 }, name).unwrap_or_else(|| panic!("{name} is not bound in {body}"));
    (analysis.type_text(id), analysis.symbol(id).types.many_valued)
}

/// What the checker binds each form of a walk read to: (its type, whether
/// it is held as many values under one value's type). A walk read is typed
/// as one value that is never absent, though a run holds nothing for it
/// where the walk lands on no record (movement-engine embed::walk_parts
/// `a_walk_read_is_absent_one_value_or_many`); a fallback over it, a
/// condition with it as an arm, and a field read off a name bound to the
/// walk are typed as one value, and not held as many.
#[test]
fn what_the_checker_types_each_form_of_a_walk_read_as() {
    let text = (Some("text".to_string()), false);
    let many = (Some("text".to_string()), true);
    let maybe = (Some("text | null".to_string()), false);
    for (lines, expr, typed) in [
        ("", "monster-[:Lair]->.Title", &many),
        ("", "monster-[n:Lair ORDER BY n.Title]->.Title", &many),
        ("", "monster-[:Lair]->-[:Team]->.Title", &many),
        ("  names = monster-[:Lair]->.Title\n", "names", &many),
        ("  lair = monster-[:Lair]->\n", "lair", &(Some("Note[]".to_string()), false)),
        ("  lair = monster-[:Lair]->\n", "lair.Title", &text),
        ("", "coalesce(monster-[:Lair]->.Title, \"unknown\")", &text),
        ("", "monster-[:Lair]->.Title ?? \"x\"", &text),
        ("", "flag ? monster-[:Lair]->.Title : \"-\"", &text),
        ("", "only(monster-[:Lair]->)?.Title", &maybe),
        ("  lair = monster-[:Lair]->\n", "only(lair)?.Title", &maybe),
        ("  names = monster-[:Lair]->.Title\n", "only(names)", &maybe),
        ("", "first(monster-[:Lair]->.Title)", &maybe),
        ("  names = monster-[:Lair]->.Title\n", "Text.join(names, \",\")", &text),
    ] {
        assert_eq!(&type_of(&format!("{lines}  v = {expr}"), "v"), typed, "{expr}");
    }
}

