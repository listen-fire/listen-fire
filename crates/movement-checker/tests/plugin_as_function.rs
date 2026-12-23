//! A plugin is called as a function is, so a mistake in its arguments reads
//! as the same mistake against a function of the program: the same code, the
//! same severity and the same words, but for the callee's name. The plugin
//! takes one input by position, a record with typed members; the function
//! takes one parameter of that record type.

#[path = "support/sides.rs"]
mod sides;
use sides::check_source;
use movement_checker::CheckOptions;
use movement_parser::catalog::types::CatalogSnapshot;

const RECORD_INPUT: &str = r#"{"adapters":{},"credentials":{},"plugins":{
  "luminance/currency":{"args":["input"],"priced":false,"effects":{},"pure":true,"requiredArgs":["input"],
    "argTypes":{"input":{"kind":"dict","of":"json","shape":{"amount":"number","base":"text","target":"text","date":"date"}}},
    "output":{"kind":"value","type":"number"}}
}}"#;

const V5: &str = r#"{"adapters":{},"credentials":{},"plugins":{
  "research":{"args":["name","context","questions"],"priced":false,"requiredArgs":["name"],"argTypes":{"name":"text","context":"text","questions":"text"},"effects":{},"output":{"kind":"record","fields":{"summary":"text"}}},
  "linkedin_enrichment":{"args":["depth"],"priced":false,"fedArgs":[{"name":"text","required":true}],"requiredArgs":["depth"],"argTypes":{"depth":"number"}}
}}"#;

type Said = Vec<(String, bool, String)>;

fn all(catalog: &str, source: &str) -> Said {
    let catalog = CatalogSnapshot::load(catalog).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(source, &catalog, options).unwrap_or_else(|e| panic!("{source}: {e:?}")).into_iter().map(|d| (d.code.clone(), d.is_error(), d.message)).collect()
}

/// What `convert(<args>)` and `conv(<args>)` are each told, in programs that
/// differ only in the callee; the function's messages with its name swapped
/// for the plugin's.
fn side_by_side(args: &str) -> (Said, Said) {
    let program = |call: &str| {
        format!(
            "import {{ `luminance/currency` as convert }} from plugins\n\nfunction conv(input: <{{ amount: number, base: text, target: text, date: date }}>): <number> {{\n  return 1\n}}\n\nfunction go(): <number> {{\n  usd = {call}({args})\n  return usd\n}}\n"
        )
    };
    let plugin = all(RECORD_INPUT, &program("convert"));
    let function = all(RECORD_INPUT, &program("conv")).into_iter().map(|(code, error, message)| (code, error, message.replace("'conv'", "'convert'"))).collect();
    (plugin, function)
}

const DATE: &str = "date: Date.today(\"UTC\")";

#[test]
fn a_right_record_checks_clean_for_both() {
    let (plugin, function) = side_by_side(&format!("{{ amount: 100, base: \"PLN\", target: \"USD\", {DATE} }}"));
    assert_eq!(plugin, Said::new());
    assert_eq!(function, Said::new());
}

#[test]
fn a_member_of_the_wrong_type_reads_the_same() {
    let (plugin, function) = side_by_side(&format!("{{ amount: \"PLN\", base: \"PLN\", target: \"USD\", {DATE} }}"));
    assert_eq!(
        function,
        vec![(
            "MOV_CALL_ARG_TYPE".to_string(),
            true,
            "'convert' expects { amount: number, base: text, target: text, date: date } for 'input' (argument 1), and its key 'amount' takes number, but the value given for it is text".to_string()
        )]
    );
    assert_eq!(plugin, function);
}

#[test]
fn a_missing_member_reads_the_same() {
    let (plugin, function) = side_by_side(&format!("{{ amount: 100, base: \"PLN\", {DATE} }}"));
    assert_eq!(function.len(), 1, "{function:?}");
    assert!(function[0].2.ends_with("but this argument is missing the key 'target'"), "{}", function[0].2);
    assert_eq!(plugin, function);
}

#[test]
fn an_unknown_member_reads_the_same() {
    let (plugin, function) = side_by_side(&format!("{{ amount: 100, base: \"PLN\", target: \"USD\", {DATE}, rate: 2 }}"));
    assert_eq!(function.len(), 1, "{function:?}");
    assert!(function[0].2.ends_with(", which has no key 'rate' — did you mean 'date'?"), "{}", function[0].2);
    assert_eq!(plugin, function);
}

#[test]
fn four_values_by_position_give_the_same_type_error() {
    // The count is told apart (a plugin's own code, a function's arity);
    // the type of the first argument is the same mistake.
    let (plugin, function) = side_by_side("100, \"PLN\", \"USD\", Date.today(\"UTC\")");
    let typed = |said: Said| said.into_iter().filter(|(code, _, _)| code != "MOV_THROUGH_BAD_ARG" && code != "MOV_CALL_ARITY").collect::<Said>();
    let (plugin, function) = (typed(plugin), typed(function));
    assert_eq!(function.iter().map(|(code, error, _)| (code.as_str(), *error)).collect::<Vec<_>>(), vec![("MOV_CALL_ARG_TYPE", true)]);
    assert_eq!(plugin, function);
}

fn research(body: &str) -> String {
    format!("import {{ research }} from plugins\n\nfunction go(n: <text>) {{\n{body}\n}}\n")
}

/// A settings member is held as a member of a function's record parameter
/// whose members may be left out (`{ context?: text, questions?: text }`):
/// a wrong type is refused, `null` is not.
#[test]
fn a_settings_member_of_the_wrong_type_is_an_error() {
    assert_eq!(
        all(V5, &research("  r = research(n, { context: 5 })")),
        vec![(
            "MOV_CALL_ARG_TYPE".to_string(),
            true,
            "'research' expects { context?: text, questions?: text } (in its settings), and its key 'context' takes text, but the value given for it is number".to_string()
        )]
    );
    assert_eq!(all(V5, &research("  r = research(n, { context: null })")), Said::new());
}

#[test]
fn a_through_stage_reads_the_same() {
    let program = "import { research, linkedinEnrichment } from plugins\n\nfunction go(u: <text>, n: <text>, s: <text>) {\n  found = extract from [u] {\n    name: \"the name\"\n  } through [research(n, { context: 5 })] {\n    detail: \"more\"\n  }\n}\n";
    let found: Said = all(V5, program).into_iter().filter(|(code, _, _)| code != "MOV_EXTRACT_KEYWORD_RETIRED").collect();
    assert_eq!(
        found,
        vec![(
            "MOV_CALL_ARG_TYPE".to_string(),
            true,
            "'research' expects { context?: text, questions?: text } (in its settings), and its key 'context' takes text, but the value given for it is number".to_string()
        )]
    );
}
