//! A list where one value is taken: a field read off a walk over an edge
//! that holds many, `Text.split`, a `coalesce`, `??` or condition with a
//! list on one side. What each is typed as.

#[path = "support/places.rs"]
mod places;
use movement_parser::ast::Loc;
use movement_parser::catalog::types::CatalogSnapshot;
use movement_parser::stmt::parse_program;
use places::{Diagnostic, check_source, options};

/// `Lair` holds many notes, `Home` one or none. A note's `Tags` holds a
/// list of text; `Data` any data.
const WORLD: &str = r#"{"adapters":{"world":{"canFire":true,"constructionArgs":[],"schemas":{"":{"positions":{
  "Monster":{"properties":{"Name":"text","Flag":"boolean"},"edges":{
    "Lair":{"target":"Note"},"Home":{"target":"Note","holds":"oneOrZero"}}},
  "Note":{"properties":{"Title":"text","Body":{"kind":"maybeAbsent","of":"text"},"Tags":{"kind":"list","of":"text"},"Size":"number","Kind":"text","Data":"json"},"edges":{
    "Team":{"target":"Note"}}}},
  "collections":{"notes":{"target":"Note"},"Monster":{"target":"Monster","readable":false,"listenable":true,"delivery":"connection"}},
  "writableRoots":{"Note":{"fields":{"Title":"text","Body":{"kind":"maybeAbsent","of":"text"},"Tags":{"kind":"list","of":"text"},"Size":"number","Kind":"text","Data":"json"},"requiredFields":["Title"],"resultShape":{"externalId":"text"}}}}}}
},"credentials":{},"plugins":{}}"#;

/// The lines before `body`; `ys` is a plain list of text, `deck` a node the
/// run builds, whose `Card` has a text and a text that may be absent.
const BEFORE: &str = "import { world } from adapters\ngame = connect world\nnode Card {\n  title: <text>\n  note: <text | null>\n}\nfunction m(monster: <game-[:Monster]->>, flag: <boolean>) {\n  deck = node { cards: <Card> }\n  ys = Text.split(\"a,b\", \",\")\n";

fn src(body: &str) -> String {
    format!("{BEFORE}{body}\n  return 1\n}}\n")
}

fn told_of(source: &str) -> Vec<Diagnostic> {
    check_source(source, &CatalogSnapshot::load(WORLD).unwrap(), options()).unwrap_or_else(|e| panic!("{source}: {e:?}"))
}

fn errors(body: &str) -> Vec<Diagnostic> {
    told_of(&src(body)).into_iter().filter(|d| d.severity.is_none()).collect()
}

fn codes(body: &str) -> Vec<String> {
    errors(body).into_iter().map(|d| d.code).collect()
}

/// The type the checker binds `v` to at the end of `body`.
fn type_of(body: &str) -> Option<String> {
    let source = src(body);
    let program = parse_program(&source, false).unwrap_or_else(|e| panic!("{source}: {e:?}"));
    let analysis = movement_checker::query::analyze(&program, &CatalogSnapshot::load(WORLD).unwrap(), options());
    let last = BEFORE.lines().count() + body.lines().count() + 1;
    let id = analysis.resolve(Loc { line: last, col: 3 }, "v").unwrap_or_else(|| panic!("v is not bound in {body}"));
    analysis.type_text(id)
}

/// The two lists every table is run over: a plain list, and a field read
/// off a walk over an edge that holds many.
const LISTS: [&str; 2] = ["ys", "monster-[:Lair]->.Title"];


/// What `coalesce`, `??` and a condition with a list on one side are typed
/// as, before this rule and after it (the typing is unchanged): what their
/// sides can give, as TypeScript types them. A list is never absent, so
/// `coalesce(xs, "x")` and `xs ?? "x"` are the list; a list that may be
/// absent, or a fallback that is a list, gives either; a condition gives
/// either arm. No diagnostic says `??` on a value that is never absent.
#[test]
fn a_fallback_or_a_condition_with_a_list_on_one_side_is_typed_as_what_its_sides_give() {
    for l in LISTS {
        for (body, ty) in [
            (format!("  v = coalesce({l}, \"x\")"), "text[]"),
            (format!("  v = {l} ?? \"x\""), "text[]"),
            (format!("  v = flag ? {l} : \"x\""), "text | text[]"),
            (format!("  v = flag ? \"x\" : {l}"), "text | text[]"),
            (format!("  v = coalesce(\"x\", {l})"), "text"),
            (format!("  v = coalesce(monster-[:Home]->?.Title, {l})"), "text | text[]"),
            (format!("  v = monster-[:Home]->?.Title ?? {l}"), "text | text[]"),
        ] {
            assert_eq!((type_of(&body).as_deref(), codes(&body)), (Some(ty), vec![]), "{body}");
        }
    }
    for (body, ty) in [
        ("  v = coalesce(monster-[:Home]->?.Tags, \"x\")", "text | text[]"),
        ("  v = monster-[:Home]->?.Tags ?? \"x\"", "text | text[]"),
        ("  v = flag ? ys : 3", "number | text[]"),
        ("  v = \"a\" ?? \"b\"", "text"),
    ] {
        assert_eq!((type_of(body).as_deref(), codes(body)), (Some(ty), vec![]), "{body}");
    }
}
