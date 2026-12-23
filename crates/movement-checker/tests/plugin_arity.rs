//! How many arguments a plugin is called with reads as a function's count
//! does (`'f' takes 4 arguments, got 2`), then what only a plugin has: that
//! its inputs go by position, their names, and the settings record. One
//! record handed where several inputs are taken by position is told so once,
//! with the call written by position.

use movement_checker::{CheckOptions, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

/// The embedding product's plugin: four required inputs, taken by position.
const FOUR_INPUTS: &str = r#"{"adapters":{},"credentials":{},"plugins":{
  "luminance/currency":{"args":["amount","base","target","date"],"priced":false,"effects":{},"pure":true,
    "requiredArgs":["amount","base","target","date"],
    "argTypes":{"amount":"number","base":"text","target":"text","date":"date"},
    "output":{"kind":"value","type":"number"}},
  "luminance/rounded":{"args":["amount","places"],"priced":false,"effects":{},"pure":true,
    "requiredArgs":["amount"],"argTypes":{"amount":"number","places":"number"},
    "output":{"kind":"value","type":"number"}},
  "luminance/send":{"args":["payload","to"],"priced":false,"effects":{},"requiredArgs":["payload","to"],
    "argTypes":{"payload":"json","to":"text"},"output":{"kind":"value","type":"number"}},
  "luminance/post":{"args":["payload"],"priced":false,"effects":{},"requiredArgs":["payload"],
    "argTypes":{"payload":"json"},"output":{"kind":"value","type":"number"}},
  "luminance/oneRecord":{"args":["input"],"priced":false,"effects":{},"pure":true,"requiredArgs":["input"],
    "argTypes":{"input":{"kind":"dict","of":"json","shape":{"amount":"number","base":"text","target":"text","date":"date"}}},
    "output":{"kind":"value","type":"number"}}
}}"#;

type Said = Vec<(String, bool, String)>;

struct Checked {
    said: Said,
    fixes: Vec<Option<serde_json::Value>>,
}

fn check(call: &str) -> Checked {
    let source = format!(
        "import {{ `luminance/currency` as convert, `luminance/rounded` as rounded, `luminance/send` as send, `luminance/post` as post, `luminance/oneRecord` as oneRecord }} from plugins\n\nfunction go(): <boolean> {{\n  usd = {call}\n  return usd >= 1000000\n}}\n"
    );
    let catalog = CatalogSnapshot::load(FOUR_INPUTS).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    let found = check_source(&source, &catalog, options).unwrap_or_else(|e| panic!("{source}: {e:?}"));
    Checked { fixes: found.iter().map(|d| d.fix.clone()).collect(), said: found.into_iter().map(|d| (d.code.clone(), d.is_error(), d.message)).collect() }
}

fn said(code: &str, message: &str) -> (String, bool, String) {
    (code.to_string(), true, message.to_string())
}

const FOUR: &str = "'convert' takes 4 arguments by position (amount, base, target, date)";

#[test]
fn the_report_gives_one_diagnostic() {
    let found = check("convert({ amount: 100, base: \"PLN\", target: \"USD\", date: Date.today(\"UTC\") })");
    assert_eq!(found.said, vec![said("MOV_THROUGH_ARG_MISSING", &format!("{FOUR}, got 1, a record — write it by position: convert(100, \"PLN\", \"USD\", Date.today(\"UTC\"))"))]);
    let fix = found.fixes[0].as_ref().expect("the record's keys are exactly the inputs, so the rewrite is offered");
    assert_eq!(fix["edits"][0]["text"], "convert(100, \"PLN\", \"USD\", Date.today(\"UTC\"))");
}

#[test]
fn a_record_with_other_keys_shows_the_names() {
    let found = check("convert({ amount: 100, rate: 2 })");
    assert_eq!(found.said, vec![said("MOV_THROUGH_ARG_MISSING", &format!("{FOUR}, got 1, a record — write it by position: convert(amount, base, target, date)"))]);
    assert_eq!(found.fixes, vec![None]);
}

#[test]
fn too_few_counts_as_a_function_does() {
    let found = check("convert(100, \"PLN\")");
    assert_eq!(found.said, vec![said("MOV_THROUGH_ARG_MISSING", &format!("{FOUR}, got 2. It is missing 'target', 'date'"))]);
    let none = check("convert()");
    assert_eq!(none.said, vec![said("MOV_THROUGH_ARG_MISSING", &format!("{FOUR}, got 0. It is missing 'amount', 'base', 'target', 'date'"))]);
}

#[test]
fn too_many_is_one_diagnostic() {
    let found = check("convert(100, \"PLN\", \"USD\", Date.today(\"UTC\"), 5)");
    assert_eq!(found.said, vec![said("MOV_THROUGH_BAD_ARG", &format!("{FOUR}, got 5"))]);
    let more = check("convert(100, \"PLN\", \"USD\", Date.today(\"UTC\"), 5, 6, 7)");
    assert_eq!(more.said, vec![said("MOV_THROUGH_BAD_ARG", &format!("{FOUR}, got 7"))]);
}

#[test]
fn a_plugin_with_settings_says_so_when_given_too_many() {
    let found = check("rounded(1.5, { places: 1 }, 3)");
    assert_eq!(found.said, vec![said("MOV_THROUGH_BAD_ARG", "'rounded' takes 1 argument by position (amount), then its settings as one record, got 3")]);
    assert_eq!(check("rounded(1.5, { places: 1 })").said, Said::new());
}

#[test]
fn four_values_for_one_record_input_count_as_a_function_does() {
    let found = check("oneRecord(100, \"PLN\", \"USD\", Date.today(\"UTC\"))");
    assert_eq!(found.said[0], said("MOV_THROUGH_BAD_ARG", "'oneRecord' takes 1 argument by position (input), got 4"));
    assert_eq!(found.said.len(), 2, "{:?}", found.said);
}

#[test]
fn a_record_for_structured_data_is_its_argument() {
    assert_eq!(check("post({ a: 1 })").said, Said::new());
}

#[test]
fn a_record_for_the_first_of_several_structured_inputs_is_that_argument() {
    let found = check("send({ a: 1 })");
    assert_eq!(found.said, vec![said("MOV_THROUGH_ARG_MISSING", "'send' takes 2 arguments by position (payload, to), got 1. It is missing 'to'")]);
}

#[test]
fn a_record_for_the_owners_pattern_is_its_argument() {
    assert_eq!(check("oneRecord({ amount: 100, base: \"PLN\", target: \"USD\", date: Date.today(\"UTC\") })").said, Said::new());
}
