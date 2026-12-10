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
    check_source(&source, &CatalogSnapshot::load(WORLD).unwrap(), options()).unwrap_or_else(|e| panic!("{source}: {e:?}")).into_iter().map(|d| (d.code, d.message)).collect()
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
}

#[test]
fn the_call_written_as_a_function_checks_clean() {
    assert_eq!(told("t = Text.lower(n.Title)"), vec![]);
}
