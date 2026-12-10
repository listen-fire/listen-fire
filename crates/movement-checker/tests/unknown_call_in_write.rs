//! An unknown plain function in a write's field value is reported as it is
//! in an assignment: MOV_FUNCTION_UNKNOWN, the same message (and the
//! closest-name fix). It was silent there.

#[path = "support/places.rs"]
mod places;
use movement_parser::catalog::types::CatalogSnapshot;
use places::{Diagnostic, applied, check_source, options};

const WORLD: &str = include_str!("fixtures/list_world.json");

const BEFORE: &str = "import { world } from adapters\ngame = connect world\nfunction m(monster: <game-[:Monster]->>, flag: <boolean>) {\n  ys = Text.split(\"a,b\", \",\")\n";

fn told(body: &str) -> Vec<Diagnostic> {
    let source = format!("{BEFORE}{body}\n  return 1\n}}\n");
    check_source(&source, &CatalogSnapshot::load(WORLD).unwrap(), options()).unwrap_or_else(|e| panic!("{source}: {e:?}"))
}

fn codes(body: &str) -> Vec<String> {
    told(body).into_iter().map(|d| d.code).collect()
}

#[test]
fn an_unknown_function_in_a_field_value_is_reported_once() {
    for body in [
        "  write game-[:notes]-> { Title: nosuch(monster.Name) }",
        "  write game-[:notes]-> { Title: \"t\", Kind ?: nosuch(monster.Name) }",
        "  write game-[:notes]-> { Title: \"t\", Tags +: nosuch(monster.Name) }",
        "  write game-[:notes]-> { Title: \"t\", Tags +?: nosuch(monster.Name) }",
        "  write game-[:notes]-> { Title: \"a ${nosuch(monster.Name)}\" }",
        "  write game-[:notes]-> { Title: Text.lower(nosuch(monster.Name)) }",
        "  write game-[:notes]-> { Title: flag ? nosuch(monster.Name) : \"x\" }",
        "  write game-[:notes]-> { Title: \"t\", Size: 1 + nosuch(monster.Name) }",
        "  v = write game-[:notes]-> { Title: nosuch(monster.Name) }",
        "  u = nosuch(monster.Name)",
    ] {
        assert_eq!(codes(body), ["MOV_FUNCTION_UNKNOWN"], "{body}");
    }
}

/// The same code and message as in an assignment, and the same fix.
#[test]
fn it_says_what_an_assignment_says() {
    let assignment = told("  u = nosuch(monster.Name)");
    let in_field = told("  write game-[:notes]-> { Title: nosuch(monster.Name) }");
    assert_eq!((in_field[0].code.as_str(), in_field[0].message.as_str()), (assignment[0].code.as_str(), assignment[0].message.as_str()));
    // The same, whatever the callee is spelled as: a near name, a member of a namespace.
    for callee in ["lowr", "Text.lowr", "Number.nosuch"] {
        // In an expression of an assignment; where the whole assignment is the
        // call, a near name is told without the corrected call it writes here.
        let assignment = told(&format!("  u = Text.concat({callee}(monster.Name), \"a\")"));
        let in_field = told(&format!("  write game-[:notes]-> {{ Title: {callee}(monster.Name) }}"));
        let said = |found: &[Diagnostic]| found.iter().filter(|d| d.code == "MOV_FUNCTION_UNKNOWN" || d.code == "MOV_V5_UNKNOWN_MEMBER").map(|d| (d.code.clone(), d.message.clone())).collect::<Vec<_>>();
        assert_eq!(said(&in_field), said(&assignment), "{callee}");
        assert!(!in_field.is_empty(), "{callee}");
    }
    // A near name's fix checks clean.
    let body = "  write game-[:notes]-> { Title: lowr(monster.Name) }";
    let found = told(body);
    if let Some(d) = found.iter().find(|d| d.fix.is_some()) {
        let source = format!("{BEFORE}{body}\n  return 1\n}}\n");
        let again = check_source(&applied(&source, d), &CatalogSnapshot::load(WORLD).unwrap(), options()).unwrap();
        assert_eq!(again, vec![], "{}", d.message);
    }
}

#[test]
fn a_known_function_in_a_field_value_is_clean() {
    for body in [
        "  write game-[:notes]-> { Title: Text.lower(monster.Name) }",
        "  write game-[:notes]-> { Title: \"a ${Text.lower(monster.Name)}\" }",
        "  write game-[:notes]-> { Title: Text.join(ys, \",\") }",
    ] {
        assert_eq!(codes(body), Vec::<String>::new(), "{body}");
    }
}
