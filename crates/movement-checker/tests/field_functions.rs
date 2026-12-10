//! A function a write's destination field offers (its describe's
//! `functions`, carried as the write shape's `fieldFunctions`) is called by
//! its bare name as that field's value, anywhere inside it but a closure's
//! body, as the engine runs it. Anywhere else the name is unknown: MOV_FUNCTION_UNKNOWN, saying
//! which field offers it.

#[path = "support/places.rs"]
mod places;
use movement_parser::catalog::types::CatalogSnapshot;
use places::{Diagnostic, check_source, options};

const WORLD: &str = include_str!("fixtures/list_world.json");

/// The world, its Note's `Title` and `Kind` offering `SHOUT`, and `Data`
/// offering `count`, a function of the language.
fn world() -> CatalogSnapshot {
    let mut world: serde_json::Value = serde_json::from_str(WORLD).unwrap();
    world["adapters"]["world"]["schemas"][""]["writableRoots"]["Note"]["fieldFunctions"] =
        serde_json::json!({ "Title": ["SHOUT"], "Kind": ["SHOUT"], "Data": ["count"] });
    world["adapters"]["world"]["schemas"][""]["supportsInPlaceUpdate"] = serde_json::json!(true);
    CatalogSnapshot::load(&world.to_string()).unwrap()
}

const BEFORE: &str = "import { world } from adapters\ngame = connect world\nfunction m(monster: <game-[:Monster]->>, flag: <boolean>) {\n  ys = Text.split(\"a,b\", \",\")\n";

fn told_in(body: &str, catalog: &CatalogSnapshot) -> Vec<Diagnostic> {
    let source = format!("{BEFORE}{body}\n  return 1\n}}\n");
    check_source(&source, catalog, options()).unwrap_or_else(|e| panic!("{source}: {e:?}"))
}

fn told(body: &str) -> Vec<Diagnostic> {
    told_in(body, &world())
}

fn codes(body: &str) -> Vec<String> {
    told(body).into_iter().map(|d| d.code).collect()
}

#[test]
fn a_function_the_field_offers_is_its_value_in_a_create_an_update_and_a_fill() {
    for body in [
        "  write game-[:notes]-> { Title: SHOUT(\"say hi\", monster.Name) }",
        "  write game-[:notes]-> { Title: SHOUT(\"say hi\") }",
        // Compared as the engine compares the names: lower cased.
        "  write game-[:notes]-> { Title: shout(\"say hi\") }",
        "  write game-[:notes]-> { Title: Shout(\"say hi\") }",
        // Anywhere inside the value: the engine binds them to all of it.
        "  write game-[:notes]-> { Title: Text.lower(SHOUT(\"say hi\")) }",
        "  write game-[:notes]-> { Title: \"a ${SHOUT(\"say hi\")}\" }",
        "  write game-[:notes]-> { Title: \"t\", Kind ?: SHOUT(\"say hi\") }",
        "  v = write game-[:notes]-> { Title: SHOUT(\"say hi\") }",
        "  n = write game-[:notes]-> { Title: \"a\" }\n  write n { Title: SHOUT(\"say hi\", monster.Name) }",
        "  n = write game-[:notes]-> { Title: \"a\" }\n  write n { Kind ?: SHOUT(\"say hi\") }",
    ] {
        assert_eq!(codes(body), Vec::<String>::new(), "{body}");
    }
}

#[test]
fn its_arguments_are_checked_as_any_expression() {
    assert_eq!(codes("  write game-[:notes]-> { Title: SHOUT(\"say hi\", nosuch(monster.Name)) }"), ["MOV_FUNCTION_UNKNOWN"]);
    assert_eq!(codes("  write game-[:notes]-> { Title: SHOUT(\"say hi\", monster.Nme) }").len(), 1);
}

#[test]
fn elsewhere_it_is_unknown_and_the_message_says_where_it_runs() {
    let elsewhere = "'SHOUT' is no function of the language: it is offered by 'Kind' of Note, 'Title' of Note, and runs only as the value written to the field that offers it. Call it in that field's value, or call a function of the language here (see handbook: front#functions-not-methods)";
    for body in [
        // Another field of the same write, which offers nothing.
        "  write game-[:notes]-> { Title: \"t\", Tags +: SHOUT(\"say hi\") }",
        "  write game-[:notes]-> { Title: \"t\", Status: SHOUT(\"say hi\") }",
        // An assignment, a condition, an argument of a call outside a write.
        "  u = SHOUT(\"say hi\")",
        "  u = Text.lower(SHOUT(\"say hi\"))",
        "  if (SHOUT(\"say hi\") == \"x\") {\n    write game-[:notes]-> { Title: \"t\" }\n  }",
    ] {
        let found = told(body);
        let said: Vec<(&str, &str)> = found.iter().map(|d| (d.code.as_str(), d.message.as_str())).collect();
        assert_eq!(said, [("MOV_FUNCTION_UNKNOWN", elsewhere)], "{body}");
        assert!(found[0].fix.is_none(), "{body}");
    }
}

/// A catalog no field of which offers it: the plain unknown message, as
/// before.
#[test]
fn a_name_nothing_offers_is_the_plain_unknown_function() {
    let plain = CatalogSnapshot::load(WORLD).unwrap();
    let body = "  write game-[:notes]-> { Title: SHOUT(\"say hi\") }";
    let found = told_in(body, &plain);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].code, "MOV_FUNCTION_UNKNOWN");
    assert!(found[0].message.starts_with("Unknown function 'SHOUT'"), "{}", found[0].message);
}

/// A field that offers a name the language has: the language's function
/// runs (the engine runs a built-in first), and is checked as the
/// language's. `count` of a list is a number, which a text field refuses.
#[test]
fn the_language_s_function_wins_over_one_the_field_offers() {
    assert_eq!(codes("  write game-[:notes]-> { Title: \"t\", Data: count(ys) }"), Vec::<String>::new());
    assert_eq!(codes("  write game-[:notes]-> { Title: \"t\", Data: count(1, 2, 3) }"), ["MOV_BUILTIN_ARGS"]);
}

/// The member form the handbook once taught (`game.SHOUT(…)`) names no
/// function: the engine binds a field's functions to plain calls only, and
/// the check refuses the member call.
#[test]
fn a_member_call_of_an_offered_name_is_refused() {
    let found = told("  write game-[:notes]-> { Title: game.SHOUT(\"say hi\") }");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].code, "MOV_FUNCTION_UNKNOWN");
    assert!(found[0].message.starts_with("'game.SHOUT(…)' runs 'SHOUT' in 'game', and 'SHOUT' is no built-in"), "{}", found[0].message);
}

/// In a condition's arm inside the value it is taken, as the engine runs
/// it when the arm is; inside a closure's body it is refused, since the
/// engine runs a closure's body with no write field (the engine's
/// `field_function_values` tests pin both).
#[test]
fn a_condition_s_arm_takes_it_and_a_closure_s_body_does_not() {
    assert_eq!(codes("  write game-[:notes]-> { Title: flag ? SHOUT(\"say hi\") : \"plain\" }"), Vec::<String>::new());
    for body in [
        "  write game-[:notes]-> { Title: Text.join(map(ys, (y) => SHOUT(y)), \",\") }",
        "  write game-[:notes]-> { Title: Text.join(map(ys, (y) => flag ? SHOUT(y) : y), \",\") }",
    ] {
        assert_eq!(codes(body), ["MOV_FUNCTION_UNKNOWN"], "{body}");
    }
}
