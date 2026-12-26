//! The corrected call the method message prints (", here `Text.upper(x)`")
//! is cut from the slot's written text by the call's offsets. Where the
//! offsets might not line up (a text part, a closure, a WHERE, a line with
//! a multi byte character before it, a later line of the expression) the
//! printed form is put in place of the call and the program checks clean; or
//! there is no form.

#[path = "support/places.rs"]
mod places;
use movement_parser::catalog::types::CatalogSnapshot;
use places::{Diagnostic, check_source, options};

const WORLD: &str = include_str!("fixtures/list_world.json");

const BEFORE: &str = "import { world } from adapters\ngame = connect world\nfunction m(monster: <game-[:Monster]->>, note: <game-[:Note]->>, flag: <boolean>) {\n  ys = Text.split(\"a,b\", \",\")\n";

fn source(body: &str) -> String {
    format!("{BEFORE}{body}\n  return 1\n}}\n")
}

fn told(source: &str) -> Vec<Diagnostic> {
    // The read off the connection is warned as filtered here (hop_read.rs
    // pins that warning); these rows are about something else.
    check_source(source, &CatalogSnapshot::load(WORLD).unwrap(), options()).unwrap_or_else(|e| panic!("{source}: {e:?}")).into_iter().filter(|d| d.code != "MOV_HOP_FILTER_ENGINE").collect()
}

/// The form `message` prints, if it prints one.
fn printed(message: &str) -> Option<&str> {
    let (_, after) = message.split_once(", here `")?;
    Some(after.split_once('`')?.0)
}

/// `call` written in `body` draws the method refusal once; the form it
/// prints, put in place of `call`, checks clean. `form` is what is printed
/// (None: no form is printed).
fn row(body: &str, call: &str, form: Option<&str>) {
    let source = source(body);
    // (A call that is refused answers no type, so a function it is the
    // argument of may say it cannot tell; that is not the form's.)
    let found: Vec<Diagnostic> = told(&source).into_iter().filter(|d| d.code != "MOV_BUILTIN_ARG_TYPE").collect();
    assert_eq!(found.len(), 1, "{body}: {found:?}");
    assert_eq!(found[0].code, "MOV_FUNCTION_UNKNOWN", "{body}");
    assert_eq!(printed(&found[0].message), form, "{body}: {}", found[0].message);
    if let Some(form) = form {
        let again = told(&source.replace(call, form));
        assert_eq!(again, vec![], "{body} with `{form}` for `{call}`");
    }
}

#[test]
fn a_form_printed_for_a_call_in_each_place_is_the_call_as_written() {
    // The call alone, then inside a text part, and in a write's field value.
    row("  x = monster.Name.upper()", "monster.Name.upper()", Some("Text.upper(monster.Name)"));
    row("  x = \"${monster.Name.upper()}\"", "monster.Name.upper()", Some("Text.upper(monster.Name)"));
    row("  x = \"a ${monster.Name.upper()} b\"", "monster.Name.upper()", Some("Text.upper(monster.Name)"));
    row("  write game-[:notes]-> { Title: \"a ${monster.Name.upper()}\" }", "monster.Name.upper()", Some("Text.upper(monster.Name)"));
    row("  write game-[:notes]-> { Title: monster.Name.upper() }", "monster.Name.upper()", Some("Text.upper(monster.Name)"));
    row("  zs = monster.Name.split(\",\")", "monster.Name.split(\",\")", Some("Text.split(monster.Name, \",\")"));
    // After a multi byte character on the same line (UTF-16: one unit for é, two for the emoji).
    row("  x = Text.concat(\"é🙂\", monster.Name.upper())", "monster.Name.upper()", Some("Text.upper(monster.Name)"));
    row("  x = \"é🙂 ${monster.Name.upper()}\"", "monster.Name.upper()", Some("Text.upper(monster.Name)"));
    row("  write game-[:notes]-> { Title: \"é🙂\", Kind: monster.Name.upper() }", "monster.Name.upper()", Some("Text.upper(monster.Name)"));
    // On the second line of an expression that is written over several lines.
    row("  x = Text.concat(\n    \"a\",\n    monster.Name.upper()\n  )", "monster.Name.upper()", Some("Text.upper(monster.Name)"));
    row("  x = Text.concat(\"é🙂\",\n    \"é🙂 ${monster.Name.upper()}\")", "monster.Name.upper()", Some("Text.upper(monster.Name)"));
    // A newline inside the text itself, before the call.
    row("  x = \"é🙂\nline ${monster.Name.upper()}\"", "monster.Name.upper()", Some("Text.upper(monster.Name)"));
    row("  write game-[:notes]-> { Title: \"a\n${\"é🙂 ${monster.Name.upper()}\"}\" }", "monster.Name.upper()", Some("Text.upper(monster.Name)"));
    // The call first, the multi byte character after it.
    row("  x = Text.concat(monster.Name.upper(), \"é🙂\")", "monster.Name.upper()", Some("Text.upper(monster.Name)"));
    row("  write game-[:notes]-> {\n    Title: \"t\",\n    Kind: monster.Name.upper()\n  }", "monster.Name.upper()", Some("Text.upper(monster.Name)"));
}

/// A member in more than one namespace (`split` is in `Text` and in `List`)
/// takes the namespace of the type the call is made on.
#[test]
fn a_member_in_two_namespaces_prints_the_form_of_the_receivers_type() {
    row("  zs = note.Tags.split(1)", "note.Tags.split(1)", Some("List.split(note.Tags, 1)"));
    row("  zs = monster.Name.split(\",\")", "monster.Name.split(\",\")", Some("Text.split(monster.Name, \",\")"));
}

/// Where the type of the receiver is not known, no one namespace is picked:
/// the message names each that has the member.
#[test]
fn a_member_in_two_namespaces_on_a_receiver_of_no_known_type_names_each_namespace() {
    let found = told(&source("  zs = note.Data.split(1)"));
    let found: Vec<Diagnostic> = found.into_iter().filter(|d| d.code != "MOV_BUILTIN_ARG_TYPE").collect();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].code, "MOV_FUNCTION_UNKNOWN");
    let message = &found[0].message;
    assert!(message.contains("`Text.split`") && message.contains("`List.split`"), "{message}");
    assert_eq!(printed(message), None, "{message}");
}

/// In a closure body and a WHERE.
#[test]
fn the_form_in_a_closure_or_a_where_is_the_call_as_written_or_absent() {
    row("  v = map(monster-[:Lair]->, (x) => x.Title.lower())", "x.Title.lower()", Some("Text.lower(x.Title)"));
    row("  v = map(monster-[:Lair]->, (x) => \"é🙂 ${x.Title.lower()}\")", "x.Title.lower()", Some("Text.lower(x.Title)"));
    row("  v = only(game-[n:notes WHERE n.Title.lower() == \"a\"]->)", "n.Title.lower()", None);
}
