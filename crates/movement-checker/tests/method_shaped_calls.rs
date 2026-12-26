//! There are no methods: a function is called by its name, with the value as
//! an argument (`Text.lower(n.Title)`). A call after a read (`n.Title.lower("a")`)
//! is lowered as a function inside the read's chain, so the checker refuses
//! it where the call stands, with MOV_FUNCTION_UNKNOWN, once.

use movement_parser::catalog::types::CatalogSnapshot;

#[path = "support/places.rs"]
mod places;
use places::{check_source, options};

const WORLD: &str = include_str!("fixtures/list_world.json");

/// `n` is one note, `monster` one monster whose `Lair` holds many notes.
fn told(body: &str) -> Vec<(String, String)> {
    let source = format!("import {{ world }} from adapters\ngame = connect world\nfunction m(monster: <game-[:Monster]->>, n: <game-[:notes]->>) {{\n  {body}\n  return 1\n}}\n");
    // The read off the connection is warned as filtered here (hop_read.rs pins it).
    check_source(&source, &CatalogSnapshot::load(WORLD).unwrap(), options()).unwrap_or_else(|e| panic!("{source}: {e:?}")).into_iter().filter(|d| d.code != "MOV_HOP_FILTER_ENGINE").map(|d| (d.code, d.message)).collect()
}

const AFTER_A_READ: &str = "'….lower(…)' calls 'lower' on what a read gives, and there are no methods: a dot on a record or a walk reads a field. A function is called by its name, with the value as an argument (see handbook: front#functions-not-methods)";

#[test]
fn a_call_after_a_read_is_refused_once_where_it_stands() {
    for body in [
        "t = n.Title.lower(\"a\")",
        "t = monster-[:Lair]->.Title.lower(\"a\")",
        "t = monster.Name.lower(\"a\")",
        "t = n.Size > 1 ? n.Title.lower(\"a\") : \"b\"",
    ] {
        let found = told(body);
        assert_eq!(found, vec![("MOV_FUNCTION_UNKNOWN".to_string(), AFTER_A_READ.to_string())], "{body}");
    }
}

/// The argument is read where the lowering put it, inside the read's own
/// chain, so a name that is no field is told as a field of the record: a
/// second, true fault (the name is nothing), worded as that read.
#[test]
fn an_undefined_argument_draws_its_own_refusal_beside_the_call() {
    for body in ["t = n.Title.lower(undefinedName)", "t = monster-[:Lair]->.Title.lower(undefinedName)"] {
        let codes: Vec<String> = told(body).into_iter().map(|d| d.0).collect();
        assert_eq!(codes, ["MOV_FUNCTION_UNKNOWN", "MOV_UNKNOWN_PROPERTY"], "{body}");
    }
}

#[test]
fn the_other_method_shaped_forms_were_refused_already() {
    let found = told("t = n.Title.Text.lower(\"a\")");
    assert_eq!(found.iter().map(|d| d.0.as_str()).collect::<Vec<_>>(), ["MOV_EXPR_PARSE"]);
    assert!(found[0].1.starts_with("TEXT has no function Text.lower()"), "{}", found[0].1);
    let on_a_name = told("t = n.lower()");
    assert_eq!(on_a_name.iter().map(|d| d.0.as_str()).collect::<Vec<_>>(), ["MOV_FUNCTION_UNKNOWN"]);
    assert!(on_a_name[0].1.starts_with("'n.lower(…)' runs 'lower' in 'n'"), "{}", on_a_name[0].1);
    // `n` is a list of notes, which `Text.lower` takes none of: the message names no form.
    assert!(!on_a_name[0].1.contains("lower(n)"), "{}", on_a_name[0].1);
}

#[test]
fn the_call_written_as_a_function_checks_clean() {
    assert_eq!(told("t = Text.lower(n.Title)"), vec![]);
}

const AFTER_A_READ_HERE: &str = "'….lower(…)' calls 'lower' on what a read gives, and there are no methods: a dot on a record or a walk reads a field. A function is called by its name, with the value as an argument, here `Text.lower(monster.Name)` (see handbook: front#functions-not-methods)";

/// The method rule applies inside a write's field value, in every way a
/// field is written, and in each other place an expression stands.
#[test]
fn a_call_after_a_read_is_refused_in_every_place_an_expression_stands() {
    for body in [
        // A write's field value.
        "write game-[:notes]-> { Title: monster.Name.lower(\"a\") }",
        "write game-[:notes]-> { Title: monster-[:Lair]->.Title.lower(\"a\") }",
        "write game-[:notes]-> { Title: \"x\", Kind ?: monster.Name.lower(\"a\") }",
        "write game-[:notes]-> { Title: \"x\", Tags +: monster.Name.lower(\"a\") }",
        "write game-[:notes]-> { Title: \"a ${monster.Name.lower(\"a\")}\" }",
        "write game-[:notes]-> { Title: \"x\", Tags +: \"a ${monster.Name.upper()}\" }",
        // Every other place.
        "v = only(game-[c:notes WHERE c.Title.lower() == \"a\"]->)",
        "v = game-[c:notes ORDER BY c.Title.lower()]->",
        "v = \"${monster.Name.upper()}\"",
        "v = map(monster-[:Lair]->, (x) => x.Title.lower())",
        "game-[c:notes WHERE c.Title.lower() == \"a\"]-> {\n    q = 1\n  }",
        "game-[:notes]-> {\n    q = monster.Name.lower(\"a\")\n  }",
        "v = count(monster.Name.lower(\"a\"))",
        "if (monster.Name.lower(\"a\") == \"a\") {\n    return 2\n  }",
    ] {
        let found = told(body);
        assert_eq!(found.iter().filter(|d| d.0 == "MOV_FUNCTION_UNKNOWN").count(), 1, "{body}: {found:?}");
        assert_eq!(found.len(), 1, "{body}: {found:?}");
        assert!(found[0].1.starts_with("'….") && found[0].1.contains("there are no methods"), "{body}: {found:?}");
    }
}

#[test]
fn a_call_after_a_read_in_a_listen_head_and_in_a_return_is_refused() {
    let listen = "import { world } from adapters\ngame = connect world\nlisten to game-[c:notes WHERE c.Title.lower() == \"a\"]-> fire Took {\n  return 1\n}\n";
    let found: Vec<String> = check_source(listen, &CatalogSnapshot::load(WORLD).unwrap(), options()).unwrap().into_iter().map(|d| d.code).collect();
    assert_eq!(found.iter().filter(|c| *c == "MOV_FUNCTION_UNKNOWN").count(), 1, "{found:?}");
    let returned = "import { world } from adapters\ngame = connect world\nfunction m(monster: <game-[:Monster]->>) {\n  return monster.Name.lower(\"a\")\n}\n";
    let found: Vec<String> = check_source(returned, &CatalogSnapshot::load(WORLD).unwrap(), options()).unwrap().into_iter().map(|d| d.code).collect();
    assert_eq!(found.iter().filter(|c| *c == "MOV_FUNCTION_UNKNOWN").count(), 1, "{found:?}");
}

/// The call on a name in a write field is refused as it is outside one.
#[test]
fn a_dotted_call_on_a_name_is_refused_in_a_write_field() {
    let found = told("s = monster.Name\n  write game-[:notes]-> { Title: s.lower() }");
    assert_eq!(found.iter().map(|d| d.0.as_str()).collect::<Vec<_>>(), ["MOV_FUNCTION_UNKNOWN"]);
    assert!(found[0].1.contains("Call a function by name ('Text.lower(s)')"), "{}", found[0].1);
}

/// The form a message prints is the program's own text in the table's
/// spelling, and checks clean once it stands where the call was.
#[test]
fn the_method_message_names_the_function_it_means_and_the_form_checks_clean() {
    let one = |body: &str| told(body).into_iter().map(|d| d.1).collect::<Vec<_>>();
    // A plain read.
    assert_eq!(one("t = monster.Name.lower()"), [AFTER_A_READ_HERE]);
    assert_eq!(told("t = Text.lower(monster.Name)"), vec![]);
    // A walk read over an edge that holds exactly one.
    let message = &one("t = monster-[:Den]->.Title.upper()")[0];
    assert!(message.contains(", here `Text.upper(monster-[:Den]->.Title)`"), "{message}");
    assert_eq!(told("t = Text.upper(monster-[:Den]->.Title)"), vec![]);
    // A written argument follows the value.
    let message = &one("t = monster.Name.split(\",\")")[0];
    assert!(message.contains(", here `Text.split(monster.Name, \",\")`"), "{message}");
    assert_eq!(told("t = Text.split(monster.Name, \",\")"), vec![]);
    // A name two namespaces have takes the namespace of the value's type.
    let message = &one("t = monster.Flag.toText()")[0];
    assert!(message.contains(", here `Boolean.toText(monster.Flag)`"), "{message}");
    // `reverse` is a member of `Text` and of `List`: a text is turned around by `Text.reverse`.
    let message = &one("t = monster.Name.reverse()")[0];
    assert!(message.contains(", here `Text.reverse(monster.Name)`"), "{message}");
}

/// No form where there is none to offer: a name no function has, a name two
/// families have, more arguments than the function takes, a list where the
/// function takes one text, a value that may be absent.
#[test]
fn the_method_message_names_no_function_where_none_is_one() {
    for body in [
        "t = monster.Name.nosuch()",
        "t = monster.Name.sort()",
        "t = monster.Name.includes(\"a\")",
        "t = monster.Name.lower(\"a\")",
        "t = monster.Name.split(\",\", 3, 4)",
        "t = monster-[:Lair]->.Title.lower()",
        "t = monster-[:Home]->.Title.lower()",
    ] {
        let found = told(body);
        assert_eq!(found.len(), 1, "{body}: {found:?}");
        assert!(!found[0].1.contains("here `"), "{body}: {}", found[0].1);
    }
}

/// A message only: no fix is attached (the rewrite needs the value's type
/// to be the function's, which the message has judged but a fix would not
/// re-check).
#[test]
fn the_method_refusal_attaches_no_fix() {
    let source = "import { world } from adapters\ngame = connect world\nfunction m(monster: <game-[:Monster]->>) {\n  t = monster.Name.lower()\n  return t\n}\n";
    let found = check_source(source, &CatalogSnapshot::load(WORLD).unwrap(), options()).unwrap();
    assert!(found.iter().all(|d| d.fix.is_none()), "{found:?}");
}

/// `s.lower()` on a name: the message prints the table's spelling, never a
/// bare `lower(s)` (a retired spelling), and none where the table has none.
#[test]
fn the_dotted_call_on_a_name_prints_the_current_spelling_or_none() {
    let found = told("s = monster.Name\n  t = s.lower()");
    assert!(found[0].1.contains("Call a function by name ('Text.lower(s)'), or a closure"), "{}", found[0].1);
    assert!(!found[0].1.contains("'lower(s)'"));
    assert_eq!(told("s = monster.Name\n  t = Text.lower(s)"), vec![]);
    let found = told("s = monster.Name\n  t = s.split(\",\")");
    assert!(found[0].1.contains("('Text.split(s, \",\")')"), "{}", found[0].1);
    assert_eq!(told("s = monster.Name\n  t = Text.split(s, \",\")"), vec![]);
    for body in ["s = monster.Name\n  t = s.nosuch()", "t = monster.lower()", "s = monster.Name\n  t = s.sort()"] {
        let found = told(body);
        assert!(found[0].1.contains("Call a function by name, or a closure"), "{body}: {}", found[0].1);
    }
}
