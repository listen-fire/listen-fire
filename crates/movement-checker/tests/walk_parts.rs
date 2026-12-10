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
    (analysis.type_text(id), analysis.symbol(id).types.many_valued.is_some())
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


const LEAD: &str = "A list is not written into text, and this part is a list";

/// The message a walk read in no particular order draws, `one` the read off
/// one record it names.
fn in_no_order(one: &str) -> String {
    format!("{LEAD}: it comes back in no particular order: where it holds one record, read the field off that one — `{one}`, which fails the run where there are more; otherwise order it first (`ORDER BY` on the hop it is read from), then join it with `Text.join`")
}

/// The one diagnostic `body` draws.
fn refused(body: &str) -> Diagnostic {
    let found = said(body);
    assert_eq!(found.len(), 1, "{body}: {found:#?}");
    found.into_iter().next().unwrap()
}

/// A field read off a name bound to a walk is the walk read: one value for
/// each record the walk lands on (movement-engine embed::walk_parts). Written
/// as a part, it is refused as the read in place is, with the same message.
/// Where the walk is ordered, it is joined, as in place.
#[test]
fn a_field_read_off_a_name_bound_to_a_walk_is_refused_as_the_walk_read_is() {
    let d = refused("  lair = monster-[:Lair]->\n  s = \"${lair.Title}\"");
    assert_eq!((d.code.as_str(), d.message.as_str()), ("MOV_TEXT_PART_LIST", in_no_order_fixed("only(lair)?.Title").as_str()));
    let walked = refused("  s = \"${monster-[:Lair]->.Title}\"");
    assert_eq!(walked.message, in_no_order_fixed("only(monster-[:Lair]->)?.Title"));
    // Text.concat given it: the same refusal.
    let d = refused("  lair = monster-[:Lair]->\n  s = Text.concat(\"a\", lair.Title)");
    assert_eq!(d.message, in_no_order_fixed("only(lair)?.Title").replace(LEAD, "Text.concat takes text in every argument, and argument 2 is a list"));
    // Ordered: the join, unasked, as in place.
    let d = refused("  lair = monster-[n:Lair ORDER BY n.Title]->\n  s = \"${lair.Title}\"");
    assert_eq!(d.message, format!("{LEAD}: join it first — `Text.join(lair.Title, \",\")`"));
    assert!(is_safe(&d));
    let after = applied(&src("  lair = monster-[n:Lair ORDER BY n.Title]->\n  s = \"${lair.Title}\""), &d);
    assert!(after.contains("  s = \"${Text.join(lair.Title, \",\")}\""), "{after}");
    assert_eq!(told_of(&after), vec![]);
    // A list of records written down is read the same way.
    let d = refused("  ns = [monster]\n  s = \"${ns.Name}\"");
    assert_eq!(d.message, format!("{LEAD}: join it first — `Text.join(ns.Name, \",\")`"));
}

/// Outside a text part the read off the name is typed as it was: one value
/// (`what_the_checker_types_each_form_of_a_walk_read_as`). A comparison, a
/// field written and a text function given it check clean, as before.
#[test]
fn outside_a_text_part_the_read_off_the_name_is_as_it_was() {
    for body in [
        "  lair = monster-[:Lair]->\n  v = lair.Title == \"x\"",
        "  lair = monster-[:Lair]->\n  v = write game-[:notes]-> { Title: lair.Title }",
        "  lair = monster-[:Lair]->\n  v = Text.lower(lair.Title)",
        "  lair = monster-[:Lair]->\n  v = \"${only(lair)?.Title}\"",
        "  lair = monster-[:Lair]->\n  v = \"${coalesce(lair.Title, \"unknown\")}\"",
    ] {
        assert_eq!(said(body), vec![], "{body}");
    }
    // A function of a list reads it as the list it is, as it reads the walk
    // read in place: `Text.sort` of it was refused ("this is text").
    assert_eq!(said("  lair = monster-[:Lair]->\n  v = Text.sort(lair.Title)"), vec![]);
}

/// The message a walk read in no particular order draws where the read off
/// one record is the fix, which `--all` applies.
fn in_no_order_fixed(one: &str) -> String {
    in_no_order(one).replace("which fails the run where there are more;", "which fails the run where there are more, so `listen-fire upgrade --all` applies it;")
}

/// A walk read in no particular order, written as a part: the fix reads the
/// field off the one record the walk lands on, two insertions around the
/// walk (`only(` before it, `)?` after it), never unasked, as it fails the
/// run where the walk lands on more than one record. The program it makes
/// checks clean.
#[test]
fn a_walk_read_in_no_order_is_read_off_one_record_under_all() {
    for (body, one, after) in [
        ("  s = \"${monster-[:Lair]->.Title}\"", "only(monster-[:Lair]->)?.Title", "  s = \"${only(monster-[:Lair]->)?.Title}\""),
        ("  lair = monster-[:Lair]->\n  s = \"${lair.Title}\"", "only(lair)?.Title", "  lair = monster-[:Lair]->\n  s = \"${only(lair)?.Title}\""),
        ("  s = \"${monster-[n:Lair WHERE n.Title != \"x\"]->.Title}\"", "only(monster-[n:Lair WHERE n.Title != \"x\"]->)?.Title", "  s = \"${only(monster-[n:Lair WHERE n.Title != \"x\"]->)?.Title}\""),
        ("  s = \"${monster-[:Lair]->-[:Team]->.Title}\"", "only(monster-[:Lair]->-[:Team]->)?.Title", "  s = \"${only(monster-[:Lair]->-[:Team]->)?.Title}\""),
        ("  s = \"${monster-[:Lair]->.`Full Name`}\"", "only(monster-[:Lair]->)?.`Full Name`", "  s = \"${only(monster-[:Lair]->)?.`Full Name`}\""),
        ("  s = \"héllo 🙂 ${monster-[:Lair]->.Title}!\"", "only(monster-[:Lair]->)?.Title", "  s = \"héllo 🙂 ${only(monster-[:Lair]->)?.Title}!\""),
        ("  s = \"a ${ monster-[:Lair]->.Title } b\"", "only(monster-[:Lair]->)?.Title", "  s = \"a ${ only(monster-[:Lair]->)?.Title } b\""),
    ] {
        let d = refused(body);
        assert_eq!((d.code.as_str(), d.message.as_str()), ("MOV_TEXT_PART_LIST", in_no_order_fixed(one).as_str()), "{body}");
        assert!(!is_safe(&d), "{body}");
        let fixed = applied(&src(body), &d);
        assert_eq!(fixed, src(after), "{body}");
        assert_eq!(told_of(&fixed), vec![], "{fixed}");
    }
    // Two walk parts in one text: two diagnostics, made in one pass.
    let source = src("  s = \"${monster-[:Lair]->.Title} and ${monster-[:Lair]->-[:Team]->.Title}\"");
    let found = told_of(&source);
    assert_eq!(found.len(), 2, "{found:#?}");
    let mut once = source.clone();
    for d in found.iter().rev() {
        once = applied(&once, d);
    }
    assert_eq!(once, src("  s = \"${only(monster-[:Lair]->)?.Title} and ${only(monster-[:Lair]->-[:Team]->)?.Title}\""));
    assert_eq!(told_of(&once), vec![]);
    // Over CRLF.
    let source = src("  lair = monster-[:Lair]->\r\n  s = \"Lair: ${lair.Title}\"").replace('\n', "\r\n").replace("\r\r\n", "\r\n");
    let found = told_of(&source);
    assert_eq!(found.len(), 1, "{found:#?}");
    let fixed = applied(&source, &found[0]);
    assert!(fixed.contains("  s = \"Lair: ${only(lair)?.Title}\"\r\n"), "{fixed}");
    assert_eq!(told_of(&fixed), vec![]);
}

/// `Text.concat` given a walk read in no particular order: the same
/// refusal, and the same fix where it checks clean.
#[test]
fn text_concat_of_a_walk_read_is_the_same_refusal() {
    for (body, after) in [
        ("  s = Text.concat(\"a\", monster-[:Lair]->.Title)", "  s = Text.concat(\"a\", only(monster-[:Lair]->)?.Title)"),
        ("  lair = monster-[:Lair]->\n  s = Text.concat(\"a\", lair.Title, \"b\")", "  lair = monster-[:Lair]->\n  s = Text.concat(\"a\", only(lair)?.Title, \"b\")"),
    ] {
        let d = refused(body);
        assert!(d.message.starts_with("Text.concat takes text in every argument, and argument 2 is a list: it comes back in no particular order: "), "{}", d.message);
        assert!(!is_safe(&d));
        let fixed = applied(&src(body), &d);
        assert_eq!(fixed, src(after));
        assert_eq!(told_of(&fixed), vec![], "{fixed}");
    }
}

/// A name bound to a walk read is the walk read: the same answer as in
/// place. In no particular order, no join is offered (`Text.join` of the
/// read in place is refused for its order, MOV_FOLD_NEEDS_ORDER), and
/// `--all` reads the one record's value; ordered, the join, unasked.
#[test]
fn a_name_bound_to_a_walk_read_is_refused_as_the_read_in_place_is() {
    let body = "  names = monster-[:Lair]->.Title\n  s = \"${names}\"";
    let d = refused(body);
    assert_eq!(d.message, in_no_order_fixed("only(names)"));
    assert!(!is_safe(&d));
    let fixed = applied(&src(body), &d);
    assert_eq!(fixed, src("  names = monster-[:Lair]->.Title\n  s = \"${only(names)}\""));
    assert_eq!(told_of(&fixed), vec![]);
    // A second name for it, and Text.concat given it: the same.
    let d = refused("  names = monster-[:Lair]->.Title\n  again = names\n  s = Text.concat(\"a\", again)");
    assert_eq!(d.message, in_no_order_fixed("only(again)").replace(LEAD, "Text.concat takes text in every argument, and argument 2 is a list"));
    // Ordered: the join, unasked.
    let body = "  names = monster-[n:Lair ORDER BY n.Title]->.Title\n  s = \"${names}\"";
    let d = refused(body);
    assert_eq!(d.message, format!("{LEAD}: join it first — `Text.join(names, \",\")`"));
    assert!(is_safe(&d));
    assert_eq!(told_of(&applied(&src(body), &d)), vec![]);
}

/// Not refused: a fold of a walk read, its count and the read off its one
/// record, each one value.
#[test]
fn a_fold_of_a_walk_read_is_one_value() {
    for body in [
        "  s = \"${first(monster-[n:Lair ORDER BY n.Title LIMIT 1]->.Title)}\"",
        "  s = \"${count(monster-[:Lair]->.Title)} notes\"",
        "  s = \"${only(monster-[:Lair]->)?.Title}\"",
        "  s = \"${only(monster-[:Lair]->.Title)}\"",
    ] {
        assert_eq!(said(body), vec![], "{body}");
    }
}

/// Inside a walk's brackets a field is read as one record's, so a walk
/// read written there as a part is not refused, off the hop's alias or off
/// a record outside: what it is today, pinned (a hole: the read is many
/// values there too).
#[test]
fn a_walk_read_as_a_part_inside_walk_brackets_is_not_refused() {
    for body in [
        "  x = game-[n:notes WHERE n.Title == \"${monster-[:Lair]->.Title}\"]->",
        "  x = game-[n:notes WHERE n.Title == \"${n-[:Team]->.Title}\"]->",
        "  game-[n:notes WHERE n.Title == \"${n-[:Team]->.Title}\"]-> {\n    x = 1\n  }",
    ] {
        assert_eq!(said(body), vec![], "{body}");
    }
}
