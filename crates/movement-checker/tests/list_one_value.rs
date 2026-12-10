//! A list where one value is taken is refused, by its type, whatever wrote
//! it: a field read off a walk over an edge that holds many, `Text.split`,
//! a `coalesce`, `??` or condition with a list on one side. A field that
//! holds one value refuses it (MOV_WRITE_FIELD_TYPE), and so does a
//! comparison with one value (MOV_COMPARE_TYPE_MISMATCH), in a statement, a
//! condition and a walk's WHERE alike. `coalesce`, `??` and a condition are
//! not refused themselves: each is typed as what its sides can give.

#[path = "support/places.rs"]
mod places;
use movement_parser::ast::Loc;
use movement_parser::catalog::types::CatalogSnapshot;
use movement_parser::stmt::parse_program;
use places::{Diagnostic, applied, check_source, options};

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

const REMEDY: &str = "a list is not one value: read one of its members, with `only(…)` where it holds one (the run fails where it holds more) or `first(…)` once it is in order, or join them into one text with `Text.join`";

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

/// A list written into a field that holds one value: a module's field and a
/// node's the run builds alike, required or not, and the list as it is or
/// through a fallback or a condition. Before, a module's field took it
/// without a word (its fit read the list's members); a node's field
/// refused it with no remedy.
#[test]
fn a_list_written_into_a_field_that_holds_one_value_is_refused() {
    for l in LISTS {
        for (body, said) in [
            (format!("  write game-[:notes]-> {{ Title: {l} }}"), "'Title' on Note is text, but this expression produces text[]"),
            (format!("  write game-[:notes]-> {{ Title: \"t\", Body: {l} }}"), "'Body' on Note is text | null, but this expression produces text[]"),
            (format!("  write game-[:notes]-> {{ Title: \"t\", Kind ?: {l} }}"), "'Kind' on Note is text, but this expression produces text[]"),
            (format!("  write game-[:notes]-> {{ Title: coalesce({l}, \"x\") }}"), "'Title' on Note is text, but this expression produces text[]"),
            (format!("  write game-[:notes]-> {{ Title: {l} ?? \"x\" }}"), "'Title' on Note is text, but this expression produces text[]"),
            (format!("  write game-[:notes]-> {{ Title: flag ? {l} : \"x\" }}"), "'Title' on Note is text, but this expression produces text | text[]"),
            (format!("  write deck-[:cards]-> {{ title: {l} }}"), "'title' on 'cards' on a node this run built is text, and this is text[]"),
            (format!("  write deck-[:cards]-> {{ title: \"t\", note: {l} }}"), "'note' on 'cards' on a node this run built is text | null, and this is text[]"),
            (format!("  write deck-[:cards]-> {{ title: coalesce({l}, \"x\") }}"), "'title' on 'cards' on a node this run built is text, and this is text[]"),
        ] {
            let found = errors(&body);
            assert_eq!(found.len(), 1, "{body}: {found:#?}");
            assert_eq!(found[0].code, "MOV_WRITE_FIELD_TYPE", "{body}");
            assert!(found[0].message.starts_with(&format!("{said}: {REMEDY}")), "{body}: {}", found[0].message);
        }
        // Not text: no join is offered.
        assert_eq!(
            errors(&format!("  write game-[:notes]-> {{ Title: \"t\", Size: {l} }}")).iter().map(|d| d.message.clone()).collect::<Vec<_>>(),
            ["'Size' on Note is number, but this expression produces text[]: a list is not one value: read one of its members, with `only(…)` where it holds one (the run fails where it holds more) or `first(…)` once it is in order"]
        );
    }
    // A name bound to the list is the list.
    assert_eq!(codes("  u = ys\n  write game-[:notes]-> { Title: u }"), ["MOV_WRITE_FIELD_TYPE"]);
    assert_eq!(codes("  write game-[:notes]-> { Title: [\"a\"] }"), ["MOV_WRITE_FIELD_TYPE"]);
    // `[]` has no type (it widens to nothing), so no rule of type reads it.
    assert_eq!(codes("  write game-[:notes]-> { Title: [] }"), Vec::<String>::new());
}

/// A field the catalog declares to hold a list (`{"kind":"list",…}`) takes
/// a list, and one that holds any data (`json`) takes one too; one value
/// into a list field draws what it drew before (nothing). An append into a
/// field that holds one value draws what it drew before.
#[test]
fn a_field_that_holds_a_list_takes_one() {
    for l in LISTS {
        for body in [
            format!("  write game-[:notes]-> {{ Title: \"t\", Tags: {l} }}"),
            format!("  write game-[:notes]-> {{ Title: \"t\", Tags: flag ? {l} : \"x\" }}"),
            format!("  write game-[:notes]-> {{ Title: \"t\", Data: {l} }}"),
            format!("  write game-[:notes]-> {{ Title: \"t\", Tags +: {l} }}"),
        ] {
            assert_eq!(codes(&body), Vec::<String>::new(), "{body}");
        }
        assert_eq!(codes(&format!("  write game-[:notes]-> {{ Title: \"t\", Kind +: {l} }}")), ["MOV_WRITE_APPEND_NOT_MULTI"], "{l}");
        assert_eq!(codes(&format!("  write game-[:notes]-> {{ Title: \"t\", Size +: {l} }}")), ["MOV_WRITE_APPEND_NOT_MULTI", "MOV_WRITE_FIELD_TYPE"], "{l}");
    }
    for body in ["  write game-[:notes]-> { Title: \"t\", Tags: \"a\" }", "  write game-[:notes]-> { Title: \"t\", Tags: [\"a\"] }", "  write game-[:notes]-> { Title: \"t\", Tags +: \"a\" }"] {
        assert_eq!(codes(body), Vec::<String>::new(), "{body}");
    }
}

/// A list compared with one value, with `==`, `!=` or an ordering, in a
/// statement, a condition, a condition's test and a walk's WHERE alike.
/// Before, `==` and `!=` compared each member without a word and an
/// ordering was refused with no remedy. A list on both sides, `in`,
/// `contains` and a test against `null` are as they were.
#[test]
fn a_list_compared_with_one_value_is_refused() {
    for l in LISTS {
        for (body, said) in [
            (format!("  v = {l} == \"x\""), "Can't compare a text[] to a text"),
            (format!("  v = \"x\" == {l}"), "Can't compare a text to a text[]"),
            (format!("  v = {l} != \"x\""), "Can't compare a text[] to a text"),
            (format!("  v = {l} > \"x\""), "Can't compare a text[] to a text"),
            (format!("  v = coalesce({l}, \"x\") == \"x\""), "Can't compare a text[] to a text"),
            (format!("  v = ({l} ?? \"x\") == \"x\""), "Can't compare a text[] to a text"),
            (format!("  v = (flag ? {l} : \"x\") == \"x\""), "Can't compare a text | text[] to a text"),
            (format!("  if ({l} == \"x\") {{\n    w = 1\n  }}"), "Can't compare a text[] to a text"),
            (format!("  v = {l} == \"x\" ? 1 : 2"), "Can't compare a text[] to a text"),
            (format!("  v = only(game-[n:notes WHERE n.Title == {l}]->)"), "Can't compare a text to a text[]"),
        ] {
            let found = errors(&body);
            assert_eq!(found.len(), 1, "{body}: {found:#?}");
            assert_eq!(found[0].code, "MOV_COMPARE_TYPE_MISMATCH", "{body}");
            assert!(found[0].message.starts_with(&format!("{said}: {REMEDY}")), "{body}: {}", found[0].message);
        }
        assert_eq!(
            errors(&format!("  v = {l} == 3")).iter().map(|d| d.message.clone()).collect::<Vec<_>>(),
            ["Can't compare a text[] to a number: a list is not one value: read one of its members, with `only(…)` where it holds one (the run fails where it holds more) or `first(…)` once it is in order"]
        );
        for body in [
            format!("  v = {l} == {l}"),
            format!("  v = {l} == null"),
            format!("  v = only(game-[n:notes WHERE n.Title IN {l}]->)"),
            format!("  v = only(game-[n:notes WHERE n.Tags == {l}]->)"),
        ] {
            assert_eq!(codes(&body), Vec::<String>::new(), "{body}");
        }
        // Outside walk brackets `in` and `contains` are retired spellings,
        // as before.
        assert_eq!(codes(&format!("  v = \"a\" in {l}")), ["MOV_V5_SPELLING"]);
        assert_eq!(codes(&format!("  v = {l} contains \"a\"")), ["MOV_V5_SPELLING"]);
    }
    // A field that holds a list, compared with one value in a WHERE.
    assert_eq!(codes("  v = only(game-[n:notes WHERE n.Tags == \"a\"]->)"), ["MOV_COMPARE_TYPE_MISMATCH"]);
    assert_eq!(codes("  v = only(game-[n:notes WHERE \"a\" IN n.Tags]->)"), Vec::<String>::new());
}

/// One fault, one diagnostic in each place it is taken as one value, as a
/// wrong type is: a comparison and the field the condition is written into
/// each say it once, and a name bound to a refused comparison is not
/// refused again.
#[test]
fn each_place_says_it_once() {
    for (body, drawn) in [
        ("  write game-[:notes]-> { Title: ys == \"a\" ? ys : \"b\" }", vec!["MOV_COMPARE_TYPE_MISMATCH", "MOV_WRITE_FIELD_TYPE"]),
        ("  write game-[:notes]-> { Title: \"t\", Size: Text.lower(ys) }", vec!["MOV_BUILTIN_ARG_TYPE", "MOV_WRITE_FIELD_TYPE"]),
        ("  u = ys == \"a\"\n  v = u ? 1 : 2", vec!["MOV_COMPARE_TYPE_MISMATCH"]),
        ("  u = coalesce(ys, \"x\")\n  write game-[:notes]-> { Title: u }", vec!["MOV_WRITE_FIELD_TYPE"]),
    ] {
        assert_eq!(codes(body), drawn, "{body}");
    }
    // The same shape with a number where text is compared draws the same.
    assert_eq!(codes("  write game-[:notes]-> { Title: \"t\", Size: 3 > \"a\" ? \"t\" : 1 }"), ["MOV_COMPARE_TYPE_MISMATCH", "MOV_WRITE_FIELD_TYPE"]);
}

/// The fix of a field read off a walk written in place, where one value is
/// taken: read off the walk's one record, `only(walk)?.Field`, never
/// unasked. Offered only where that read fits the place: an equality (an
/// ordering refuses the absent value the read may be), a field that takes
/// an absent value or is written set-if-empty. Each applied text checks
/// clean.
#[test]
fn a_walk_read_in_place_is_read_off_its_one_record_under_all() {
    let w = "monster-[:Lair]->.Title";
    let one = "only(monster-[:Lair]->)?.Title";
    for body in [
        format!("  v = {w} == \"x\""),
        format!("  v = \"x\" != {w}"),
        format!("  if ({w} == \"x\") {{\n    w = 1\n  }}"),
        format!("  write game-[:notes]-> {{ Title: \"t\", Body: {w} }}"),
        format!("  write game-[:notes]-> {{ Title: \"t\", Kind ?: {w} }}"),
        format!("  write deck-[:cards]-> {{ title: \"t\", note: {w} }}"),
        "  v = monster-[:Lair]->-[:Team]->.Title == \"x\"".to_string(),
    ] {
        let source = src(&body);
        let found = errors(&body);
        assert_eq!(found.len(), 1, "{body}: {found:#?}");
        let fix = found[0].fix.as_ref().unwrap_or_else(|| panic!("{body}: no fix"));
        assert_eq!(fix.get("safe"), None, "{body}");
        let after = applied(&source, &found[0]);
        let expected = source.replace("monster-[:Lair]->-[:Team]->.Title", "only(monster-[:Lair]->-[:Team]->)?.Title").replace(w, one);
        assert_eq!(after, expected, "{body}");
        let again: Vec<_> = told_of(&after).into_iter().filter(|d| d.severity.is_none()).collect();
        assert!(again.is_empty(), "{after}: {again:#?}");
    }
    assert_eq!(
        errors(&format!("  v = {w} == \"x\""))[0].message,
        format!("Can't compare a text[] to a text: {REMEDY}; where it holds one record, read the field off that one — `{one}`, so `listen-fire upgrade --all` applies it")
    );
    // No fix where the read would not fit: a required field, a field that
    // takes no absent value, an ordering, a member of another type; nor
    // where the list is no walk read in place.
    for body in [
        format!("  write game-[:notes]-> {{ Title: {w} }}"),
        format!("  write game-[:notes]-> {{ Title: \"t\", Kind: {w} }}"),
        format!("  write deck-[:cards]-> {{ title: {w} }}"),
        format!("  write game-[:notes]-> {{ Title: \"t\", Size: {w} }}"),
        format!("  v = {w} > \"x\""),
        format!("  v = {w} == 3"),
        "  v = monster-[:Lair]->.Tags == \"x\"".to_string(),
        "  v = ys == \"x\"".to_string(),
        "  lair = monster-[:Lair]->\n  v = lair.Title == \"x\"".to_string(),
        format!("  v = coalesce({w}, \"x\") == \"x\""),
        format!("  write game-[:notes]-> {{ Title: coalesce({w}, \"x\") }}"),
    ] {
        let found = errors(&body);
        assert!(!found.is_empty(), "{body}");
        assert!(found.iter().all(|d| d.fix.is_none()), "{body}: {found:#?}");
    }
}
