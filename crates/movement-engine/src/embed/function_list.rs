//! `embed::functions`: each function of a program with what it may do, for a
//! product that reads the list before running a function it was handed.

use super::*;

const CATALOG: &str = r#"{"adapters":{},"credentials":{},"plugins":{
  "luminance/currency":{"args":["amount","base","target","date"],"priced":false,"effects":{},"pure":true,
    "requiredArgs":["amount","base","target","date"],
    "argTypes":{"amount":"number","base":"text","target":"text","date":"date"},
    "output":{"kind":"value","type":"number"}}}}"#;

const REPORT: &str = "import { `luminance/currency` as convert } from plugins\n\nexport function check(): <boolean> {\n    usd = convert(100, \"PLN\", \"USD\", Date.today(\"Europe/London\"))\n    return usd >= 1000000\n}\n";

#[test]
fn a_program_with_one_function_answers_that_function_complete() {
    let catalog = Catalog::from_json(CATALOG).unwrap();
    let list = functions(REPORT, &catalog, LANGUAGE_VERSION).unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].name, "check");
    assert_eq!(list[0].returns.as_deref(), Some("boolean"));
    assert!(list[0].exported);
    assert!(list[0].effects.complete);
    assert!(list[0].effects.now);
    assert!(!list[0].effects.suspends);
    assert!(list[0].effects.writes.is_empty());
}

#[test]
fn a_program_with_an_error_answers_the_problems_check_gives() {
    let catalog = Catalog::from_json(CATALOG).unwrap();
    let source = "function broken(): <number> {\n  return \"text\"\n}\n";
    let asked = functions(source, &catalog, LANGUAGE_VERSION).unwrap_err();
    assert!(!asked.is_empty());
    assert_eq!(asked, check(source, &catalog, LANGUAGE_VERSION));
}

#[test]
fn a_source_that_does_not_parse_is_a_parse_problem() {
    let catalog = Catalog::from_json(CATALOG).unwrap();
    let problems = functions("function broken( {\n", &catalog, LANGUAGE_VERSION).unwrap_err();
    assert_eq!(problems[0].code, "MOV_PARSE");
}
