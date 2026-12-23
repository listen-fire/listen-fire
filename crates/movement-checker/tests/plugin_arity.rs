//! How many arguments a plugin is called with reads as a function's count
//! does (`'f' takes 4 arguments, got 2`). One record handed where several
//! inputs are taken by position is told so once, with the call written by
//! position, wherever the call is written.

#[path = "support/sides.rs"]
mod sides;
use sides::check_source;
use movement_checker::CheckOptions;
use movement_parser::catalog::types::CatalogSnapshot;

/// The embedding product's plugin: four required inputs, taken by position;
/// and a system whose orders a listen and a wait read.
const FOUR_INPUTS: &str = r#"{"adapters":{"shop":{"canFire":true,"constructionArgs":[],"schemas":{"":{"positions":{
  "Order":{"properties":{"Amount":"number","Note":"text"},"edges":{"Items":{"target":"Order","readable":false,"listenable":true,"delivery":"connection"}}}},
  "collections":{"Orders":{"target":"Order","listenable":true,"delivery":"connection"}},"writableRoots":{}}}}},
  "credentials":{},"plugins":{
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
    "output":{"kind":"value","type":"number"}},
  "luminance/kitRecord":{"args":["input"],"priced":false,"effects":{},"pure":true,"requiredArgs":["input"],
    "argTypes":{"input":{"kind":"dict","of":"json"}},"output":{"kind":"value","type":"number"}},
  "luminance/untyped":{"args":["input"],"priced":false,"effects":{},"pure":true,"requiredArgs":["input"],
    "output":{"kind":"value","type":"number"}},
  "luminance/shapedThenText":{"args":["input","to"],"priced":false,"effects":{},"pure":true,"requiredArgs":["input","to"],
    "argTypes":{"input":{"kind":"dict","of":"json","shape":{"amount":"number"}},"to":"text"},"output":{"kind":"value","type":"number"}},
  "luminance/kitThenText":{"args":["input","to"],"priced":false,"effects":{},"pure":true,"requiredArgs":["input","to"],
    "argTypes":{"input":{"kind":"dict","of":"json"},"to":"text"},"output":{"kind":"value","type":"number"}},
  "luminance/untypedThenText":{"args":["input","to"],"priced":false,"effects":{},"pure":true,"requiredArgs":["input","to"],
    "argTypes":{"to":"text"},"output":{"kind":"value","type":"number"}}
}}"#;

const IMPORTS: &str = "import { `luminance/currency` as convert, `luminance/rounded` as rounded, `luminance/send` as send, `luminance/post` as post, `luminance/oneRecord` as oneRecord, `luminance/kitRecord` as kitRecord, `luminance/untyped` as untyped, `luminance/shapedThenText` as shapedThenText, `luminance/kitThenText` as kitThenText, `luminance/untypedThenText` as untypedThenText } from plugins\nimport { shop } from adapters\nco = connect shop\nfunction f(o: <co-[:Order]->>) { return o.Note }\nlisten to co-[:Orders]-> fire f\n";

/// The record a call is handed through a name.
const RATE: &str = "r: <{ amount: number, base: text, target: text, date: date }>";

type Said = Vec<(String, bool, String)>;

struct Checked {
    said: Said,
    fixes: Vec<Option<serde_json::Value>>,
}

fn checked(source: &str) -> Checked {
    let catalog = CatalogSnapshot::load(FOUR_INPUTS).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    let found = check_source(source, &catalog, options).unwrap_or_else(|e| panic!("{source}: {e:?}"));
    Checked { fixes: found.iter().map(|d| d.fix.clone()).collect(), said: found.into_iter().map(|d| (d.code.clone(), d.is_error(), d.message)).collect() }
}

fn check(call: &str) -> Checked {
    checked(&format!("{IMPORTS}\nfunction go({RATE}): <boolean> {{\n  usd = {call}\n  return usd >= 1000000\n}}\n"))
}

fn said(code: &str, message: &str) -> (String, bool, String) {
    (code.to_string(), true, message.to_string())
}

const FOUR: &str = "'convert' takes 4 arguments";

fn record_said(written: &str) -> (String, bool, String) {
    said("MOV_CALL_ARITY", &format!("{FOUR}, got 1, a record — write it by position: {written}"))
}

const BY_NAME: &str = "convert(amount, base, target, date)";

const MISSING_TWO: &str = "'convert' is missing arguments 'target', 'date' — pass one argument per parameter, in order: convert(amount, base, target, date)";

const ROUNDED_THREE: &str = "'rounded' takes 1 or 2 arguments (the last, 'options', may be left out), got 3";

/// Each place a plugin's call is written: a statement, inside a larger
/// expression, a `through [ … ]` stage, a listen's filter, a wait's WHERE.
fn places(call: &str) -> Vec<(&'static str, String)> {
    vec![
        ("statement", format!("{IMPORTS}function go({RATE}): <boolean> {{\n  usd = {call}\n  return usd >= 5\n}}\n")),
        ("expression", format!("{IMPORTS}function go({RATE}): <boolean> {{\n  return {call} >= 5\n}}\n")),
        ("stage", format!("{IMPORTS}function go(u: <text>, {RATE}) {{\n  found = extract from [u] {{\n    name: \"the name\"\n  }} through [{call}] {{\n    detail: \"more\"\n  }}\n  return found\n}}\n")),
        ("filter", format!("{IMPORTS}listen to co-[o:Orders WHERE {call} >= 5]-> fire f\n")),
        ("where", format!("{IMPORTS}function go(p: <co-[:Order]->>) {{\n  x = await new p-[i:Items WHERE {call} >= 5]->\n  return x.Note\n}}\n")),
    ]
}

/// What a place says of a plugin's count and of its arguments' types: what
/// it says of anything else (a stage's keyword retired, a clock read in a
/// WHERE, a call that reads nothing of the record it filters) is another
/// rule's.
fn about_the_call(source: &str) -> Said {
    const ABOUT: [&str; 3] = ["MOV_CALL_ARITY", "MOV_CALL_ARG_MISSING", "MOV_CALL_ARG_TYPE"];
    checked(source).said.into_iter().filter(|(code, _, _)| ABOUT.contains(&code.as_str())).collect()
}

/// `call` written in every place says exactly `expected` of the call.
fn said_everywhere(call: &str, expected: &Said) {
    for (place, source) in places(call) {
        assert_eq!(&about_the_call(&source), expected, "{place}:\n{source}");
    }
}

const REPORT: &str = "convert({ amount: 100, base: \"PLN\", target: \"USD\", date: Date.today(\"UTC\") })";

#[test]
fn the_report_gives_one_diagnostic() {
    let found = check(REPORT);
    assert_eq!(found.said, vec![record_said("convert(100, \"PLN\", \"USD\", Date.today(\"UTC\"))")]);
    assert_eq!(found.fixes, vec![None], "the call is shown in the text, not offered as a rewrite");
}

#[test]
fn the_report_reads_the_same_wherever_the_call_is_written() {
    said_everywhere(REPORT, &vec![record_said("convert(100, \"PLN\", \"USD\", Date.today(\"UTC\"))")]);
}

#[test]
fn a_key_written_as_a_string_is_the_key_written_bare() {
    let call = "convert({ \"amount\": 100, \"base\": \"PLN\", \"target\": \"USD\", \"date\": Date.today(\"UTC\") })";
    assert_eq!(check(call).said, vec![record_said("convert(100, \"PLN\", \"USD\", Date.today(\"UTC\"))")]);
    said_everywhere(call, &vec![record_said("convert(100, \"PLN\", \"USD\", Date.today(\"UTC\"))")]);
}

#[test]
fn a_spread_shows_the_names() {
    assert_eq!(check("convert({ ...r })").said, vec![record_said(BY_NAME)]);
    said_everywhere("convert({ ...{ amount: 1 } })", &vec![record_said(BY_NAME)]);
}

/// A record value handed where several arguments are taken by position is
/// told the one thing that is wrong, as for a record written in place: the
/// record is its inputs. A function's call is told the same.
#[test]
fn a_record_through_a_name_is_told_as_a_record() {
    assert_eq!(check("convert(r)").said, vec![record_said(BY_NAME)]);
    for (place, source) in places("convert(r)").into_iter().filter(|(place, _)| matches!(*place, "statement" | "expression" | "stage")) {
        assert_eq!(about_the_call(&source), vec![record_said(BY_NAME)], "{place}");
    }
}

#[test]
fn a_function_handed_a_record_through_a_name_is_told_as_a_plugin_is() {
    let found = checked("function conv(amount: <number>, base: <text>, target: <text>, date: <date>): <number> {\n  return amount\n}\n\nfunction go(r: <{ amount: number }>): <number> {\n  return conv(r)\n}\n");
    let codes: Vec<&str> = found.said.iter().map(|(code, _, _)| code.as_str()).collect();
    assert_eq!(codes, ["MOV_CALL_ARITY"], "{:?}", found.said);
    assert_eq!(found.said[0].2, "'conv' takes 4 arguments, got 1, a record — write it by position: conv(amount, base, target, date)");
}

#[test]
fn a_record_with_other_keys_shows_the_names() {
    let found = check("convert({ amount: 100, rate: 2 })");
    assert_eq!(found.said, vec![record_said(BY_NAME)]);
    assert_eq!(found.fixes, vec![None]);
}

#[test]
fn a_record_missing_a_member_shows_the_names() {
    assert_eq!(check("convert({ amount: 100, base: \"PLN\", target: \"USD\" })").said, vec![record_said(BY_NAME)]);
}

#[test]
fn a_record_with_a_key_twice_shows_the_names() {
    let found = check("convert({ amount: 100, amount: 5, base: \"PLN\", target: \"USD\", date: Date.today(\"UTC\") })");
    assert!(found.said.contains(&record_said(BY_NAME)), "{:?}", found.said);
    assert_eq!(found.said.iter().filter(|(code, _, _)| code == "MOV_CALL_ARITY").count(), 1, "{:?}", found.said);
}

#[test]
fn the_call_by_position_takes_the_inputs_order_not_the_records() {
    let found = check("convert({ date: Date.today(\"UTC\"), target: \"USD\", amount: 100, base: \"PLN\" })");
    assert_eq!(found.said, vec![record_said("convert(100, \"PLN\", \"USD\", Date.today(\"UTC\"))")]);
}

#[test]
fn each_member_is_shown_as_written() {
    let comma = check("convert({ amount: 100, base: Text.concat(\"P\", \"LN\"), target: \"USD\", date: Date.today(\"UTC\") })");
    assert_eq!(comma.said, vec![record_said("convert(100, Text.concat(\"P\", \"LN\"), \"USD\", Date.today(\"UTC\"))")]);
    let nested = check("convert({ amount: { n: 1, m: 2 }, base: \"PLN\", target: \"USD\", date: Date.today(\"UTC\") })");
    assert_eq!(nested.said, vec![record_said("convert({ n: 1, m: 2 }, \"PLN\", \"USD\", Date.today(\"UTC\"))")]);
    let quote = check("convert({ amount: 100, base: \"P\\\"LN\", target: \"USD\", date: Date.today(\"UTC\") })");
    assert_eq!(quote.said, vec![record_said("convert(100, \"P\\\"LN\", \"USD\", Date.today(\"UTC\"))")]);
    let newline = check("convert({ amount: 100, base: \"P\\nLN\", target: \"USD\", date: Date.today(\"UTC\") })");
    assert_eq!(newline.said, vec![record_said("convert(100, \"P\\nLN\", \"USD\", Date.today(\"UTC\"))")]);
}

#[test]
fn a_member_written_over_several_lines_shows_the_names() {
    let found = check("convert({ amount: 100, base: Text.concat(\n    \"P\",\n    \"LN\"), target: \"USD\", date: Date.today(\"UTC\") })");
    assert_eq!(found.said, vec![record_said(BY_NAME)]);
}

/// The call by position is shown up to 200 characters; past that, with the
/// inputs' names.
#[test]
fn a_long_call_by_position_shows_the_names() {
    let shown = |base_len: usize| format!("convert(100, \"{}\", \"USD\", Date.today(\"UTC\"))", "P".repeat(base_len));
    let at_most = 200 - shown(0).chars().count();
    let call = |base_len: usize| format!("convert({{ amount: 100, base: \"{}\", target: \"USD\", date: Date.today(\"UTC\") }})", "P".repeat(base_len));
    assert_eq!(shown(at_most).chars().count(), 200);
    assert_eq!(check(&call(at_most)).said, vec![record_said(&shown(at_most))]);
    assert_eq!(check(&call(at_most + 1)).said, vec![record_said(BY_NAME)]);
}

#[test]
fn too_few_counts_as_a_function_does() {
    let found = check("convert(100, \"PLN\")");
    assert_eq!(found.said, vec![said("MOV_CALL_ARITY", &format!("{FOUR}, got 2")), said("MOV_CALL_ARG_MISSING", MISSING_TWO)]);
    let none = check("convert()");
    assert_eq!(
        none.said,
        vec![said("MOV_CALL_ARITY", &format!("{FOUR}, got 0")), said("MOV_CALL_ARG_MISSING", "'convert' is missing arguments 'amount', 'base', 'target', 'date' — pass one argument per parameter, in order: convert(amount, base, target, date)")]
    );
}

#[test]
fn too_many_is_one_diagnostic() {
    let found = check("convert(100, \"PLN\", \"USD\", Date.today(\"UTC\"), 5)");
    assert_eq!(found.said, vec![said("MOV_CALL_ARITY", &format!("{FOUR}, got 5"))]);
    let more = check("convert(100, \"PLN\", \"USD\", Date.today(\"UTC\"), 5, 6, 7)");
    assert_eq!(more.said, vec![said("MOV_CALL_ARITY", &format!("{FOUR}, got 7"))]);
}

#[test]
fn a_through_stage_counts_in_the_same_words() {
    let stage = |call: &str| about_the_call(&places(call).into_iter().find(|(place, _)| *place == "stage").unwrap().1);
    assert_eq!(stage("convert(100, \"PLN\")"), vec![said("MOV_CALL_ARITY", &format!("{FOUR}, got 2")), said("MOV_CALL_ARG_MISSING", MISSING_TWO)]);
    assert_eq!(stage("convert(100, \"PLN\", \"USD\", Date.today(\"UTC\"), 5)"), vec![said("MOV_CALL_ARITY", &format!("{FOUR}, got 5"))]);
    assert_eq!(stage("rounded(1.5, { places: 1 }, 3)"), vec![said("MOV_CALL_ARITY", ROUNDED_THREE)]);
}

#[test]
fn a_plugin_with_settings_says_so_when_given_too_many() {
    let found = check("rounded(1.5, { places: 1 }, 3)");
    assert_eq!(found.said, vec![said("MOV_CALL_ARITY", ROUNDED_THREE)]);
    assert_eq!(check("rounded(1.5, { places: 1 })").said, Said::new());
}

/// A call inside a listen's filter or a wait's WHERE takes its options as
/// a call anywhere else does.
#[test]
fn a_call_in_a_where_takes_its_options_as_a_statement_does() {
    let expected = Said::new();
    for (place, source) in places("rounded(1.5, { places: 1 })").into_iter().filter(|(place, _)| matches!(*place, "filter" | "where")) {
        assert_eq!(about_the_call(&source), expected, "{place}");
    }
}

/// Its options add nothing to what a pure plugin's call in a listen's
/// filter is told. In a wait's WHERE nothing is said of its count or its
/// arguments' types; the WHERE is refused as a wait's, because a record
/// written in place is not of the shape a wait judges against each candidate.
#[test]
fn a_pure_plugins_options_in_a_where_are_accepted() {
    let errors = |source: &str| checked(source).said.into_iter().filter(|(_, error, _)| *error).collect::<Said>();
    let in_place = |call: &str, at: &str| places(call).into_iter().find(|(place, _)| *place == at).unwrap().1;
    assert_eq!(errors(&in_place("rounded(1.5, { places: 1 })", "filter")), errors(&in_place("rounded(1.5)", "filter")));
    // Unfiltered: nothing of the call's count or types, only the rules of a
    // call in a walk's WHERE. They refuse the record written in place, as they refuse it in
    // the twin function's call (whose WHERE is refused besides for calling a
    // function: its own words).
    let nested = |callee: &str| said("MOV_CALL_NESTED", &format!("'{callee}(…)' runs once where it is written, and a walk's WHERE, ORDER BY and settings are read once per landing — bind it first, then use the name: `answer = {callee}(…)`"));
    assert_eq!(errors(&in_place("rounded(1.5)", "where")), vec![nested("rounded")]);
    let plugin = errors(&in_place("rounded(1.5, { places: 1 })", "where"));
    let twin = "function twin(amount: <number>, options?: <{ places?: number }>): <number> {\n  return amount\n}\n";
    let function = errors(&format!("{twin}{}", in_place("twin(1.5, { places: 1 })", "where")));
    let impure = said("MOV_AWAIT_IMPURE_WHERE", "The WHERE on '-[:Items]->' has to run in the app (it uses exists or a call), which an 'await' can't do — its condition is evaluated against each candidate without re-running the movement. Narrow it with a pure predicate over the awaited record's own fields.");
    assert_eq!(plugin, vec![nested("rounded"), impure]);
    assert_eq!(function.iter().map(|(code, ..)| code.as_str()).collect::<Vec<_>>(), ["MOV_CALL_NESTED", "MOV_AWAIT_IMPURE_WHERE"]);
    assert_eq!(function[0], nested("twin"));
}

#[test]
fn four_values_for_one_record_input_count_as_a_function_does() {
    let found = check("oneRecord(100, \"PLN\", \"USD\", Date.today(\"UTC\"))");
    assert_eq!(found.said[0], said("MOV_CALL_ARITY", "'oneRecord' takes 1 argument, got 4"));
    assert_eq!(found.said.len(), 2, "{:?}", found.said);
}

#[test]
fn a_record_for_structured_data_is_its_argument() {
    assert_eq!(check("post({ a: 1 })").said, Said::new());
}

#[test]
fn a_record_for_the_first_of_several_structured_inputs_is_that_argument() {
    let found = check("send({ a: 1 })");
    assert_eq!(found.said, vec![said("MOV_CALL_ARITY", "'send' takes 2 arguments, got 1"), said("MOV_CALL_ARG_MISSING", "'send' is missing the argument 'to' — pass one argument per parameter, in order: send(payload, to)")]);
}

#[test]
fn a_record_for_the_owners_pattern_is_its_argument() {
    assert_eq!(check("oneRecord({ amount: 100, base: \"PLN\", target: \"USD\", date: Date.today(\"UTC\") })").said, Said::new());
}

/// An input declared as open data, as a record type, as the record a module
/// built with the kit declares, or with no type: a record is its argument.
#[test]
fn a_record_is_the_argument_of_an_input_that_takes_one() {
    for call in ["post({ a: 1 })", "oneRecord({ amount: 1, base: \"a\", target: \"b\", date: Date.today(\"UTC\") })", "kitRecord({ a: 1 })", "untyped({ a: 1 })"] {
        assert_eq!(check(call).said, Said::new(), "{call}");
    }
    for (callee, call) in [("send", "send({ a: 1 })"), ("shapedThenText", "shapedThenText({ amount: 1 })"), ("kitThenText", "kitThenText({ a: 1 })"), ("untypedThenText", "untypedThenText({ a: 1 })")] {
        let first = if callee == "send" { "payload" } else { "input" };
        let expected = vec![
            said("MOV_CALL_ARITY", &format!("'{callee}' takes 2 arguments, got 1")),
            said("MOV_CALL_ARG_MISSING", &format!("'{callee}' is missing the argument 'to' — pass one argument per parameter, in order: {callee}({first}, to)")),
        ];
        assert_eq!(check(call).said, expected, "{call}");
    }
}

/// A wait's WHERE, with `condition` as the whole of what it tests.
fn waiting(condition: &str) -> String {
    format!("{IMPORTS}function go(p: <co-[:Order]->>) {{\n  x = await new p-[i:Items WHERE {condition}]->\n  return x.Note\n}}\n")
}

const A: &str = "convert({ amount: 100, base: \"PLN\", target: \"USD\", date: Date.today(\"UTC\") })";
const B: &str = "convert({ amount: 200, base: \"EUR\", target: \"USD\", date: Date.today(\"UTC\") })";

#[test]
fn a_wrong_call_beside_another_whose_record_names_other_members_shows_its_own_text() {
    let said = about_the_call(&waiting(&format!("{A} >= 5 AND oneRecord({{ amount: 1 }}) >= 5")));
    assert_eq!(said, vec![record_said("convert(100, \"PLN\", \"USD\", Date.today(\"UTC\"))")]);
}

/// The text of a call is found by the members written in its record, so two
/// calls whose records name the same members cannot be told apart in one
/// WHERE: each diagnostic falls back to the inputs' names.
#[test]
fn two_calls_whose_records_name_the_same_members_in_a_where_show_the_names_for_each() {
    let said = about_the_call(&waiting(&format!("{A} >= 5 AND {B} >= 5")));
    assert_eq!(said, vec![record_said(BY_NAME), record_said(BY_NAME)]);
}

#[test]
fn text_that_is_not_ascii_before_the_call_in_a_where_does_not_move_its_text() {
    let said = about_the_call(&waiting(&format!("i.Note == \"日本é\" AND {A} >= 5")));
    assert_eq!(said, vec![record_said("convert(100, \"PLN\", \"USD\", Date.today(\"UTC\"))")]);
    let said = about_the_call(&waiting("i.Note == \"é\" AND convert({ amount: 1, base: \"é\", target: \"USD\", date: Date.today(\"UTC\") }) >= 5"));
    assert_eq!(said, vec![record_said("convert(1, \"é\", \"USD\", Date.today(\"UTC\"))")]);
}

/// An error inside a record's own member is not dropped when the call is
/// told to be written by position: it is told beside it, as it is once the
/// call is written by position.
#[test]
fn an_error_inside_the_record_is_told_beside_the_one_diagnostic() {
    let inside = check("convert({ amount: nope, base: \"PLN\", target: \"USD\", date: Date.today(\"UTC\") })").said;
    assert_eq!(inside.len(), 2, "{inside:?}");
    assert_eq!(inside[0].0, "MOV_CALL_ARITY");
    assert_eq!(inside[1].0, "MOV_NAME_UNRESOLVED");
    let by_position = check("convert(nope, \"PLN\", \"USD\", Date.today(\"UTC\"))").said;
    assert_eq!(by_position.iter().map(|d| d.0.as_str()).collect::<Vec<_>>(), ["MOV_NAME_UNRESOLVED"]);
}
