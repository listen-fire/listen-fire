//! Every quoted text a statement holds is read through the string literal's
//! one escape rule: the import path, a brand's name and an extract's tier as
//! much as a text choice. (A listen's alias is pinned in the checker's
//! `listen_traversal.rs`, where two of them collide.)

use serde_json::Value;

fn statements(source: &str) -> Value {
    let program = movement_parser::stmt::parse_program(source, false).unwrap_or_else(|e| panic!("{source}: {}", e.message));
    serde_json::to_value(&program.statements).unwrap()
}

#[test]
fn an_import_path_is_read_through_the_escape_rule() {
    let statements = statements("import { A } from \"./a\\nb\\\\c.mvt\"\n");
    assert_eq!(statements[0]["source"]["path"], "./a\nb\\c.mvt");
}

#[test]
fn a_brands_name_is_read_through_the_escape_rule() {
    let statements = statements("function f(r: <text & Brand<\"claim:a\\nb\\\\c\">>) {\n}\n");
    assert_eq!(statements[0]["params"][0]["type"]["brands"][0], "claim:a\nb\\c");
}

#[test]
fn a_listens_alias_is_read_through_the_escape_rule() {
    let statements = statements("listen as \"a\\qb\\\\c\" to crm-[:Company]-> fire f\n");
    assert_eq!(statements[0]["alias"], "aqb\\c");
}

#[test]
fn an_extracts_tier_is_read_through_the_escape_rule() {
    let statements = statements("found = extract \"qu\\ick\" from [m.Body] {\n  node company: \"each company named\" {\n    name: <text> \"its name\"\n  }\n}\n");
    assert_eq!(statements[0]["value"]["extract"]["tier"], "quick");
}
