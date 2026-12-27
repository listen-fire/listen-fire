//! The check reads a statement's span off the statement itself; the tree a
//! host and the run read says the same span, for every statement of every
//! handbook program and of each function's body.

use std::path::Path;

use movement_parser::ast::Statement;
use movement_parser::util::form::form_of_text;
use serde_json::Value as Json;

fn each_statement<'s>(statements: &'s [Statement], out: &mut Vec<&'s Statement>) {
    for statement in statements {
        out.push(statement);
        if let Statement::Movement(function) = statement {
            each_statement(&function.body, out);
        }
    }
}

#[test]
fn every_statement_says_the_span_its_tree_says() {
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("../movement-language/tests/handbook/programs.json");
    let programs: Vec<Json> = serde_json::from_str(&std::fs::read_to_string(corpus).unwrap()).unwrap();
    let mut compared = 0;
    for program in &programs {
        let source = program["source"].as_str().unwrap();
        let Ok(parsed) = movement_parser::stmt::parse_program(&form_of_text(source), false) else { continue };
        let mut statements = Vec::new();
        each_statement(&parsed.statements, &mut statements);
        for statement in statements {
            let tree = serde_json::to_value(statement).unwrap();
            assert_eq!(tree.get("span"), Some(&serde_json::to_value(statement.span()).unwrap()), "{}: {tree}", statement.kind());
            compared += 1;
        }
    }
    assert!(compared > 500, "{compared} statements compared");
}
