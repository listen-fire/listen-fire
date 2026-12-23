//! A plugin's input that it does not take by position is a member of its
//! settings record, held as a member that may be left out (`k?: T`) of a
//! function's record parameter is: by the same routine, with the same
//! verdict, and where refused the same words but for the callee's name and
//! its parameter, which may be left out ("| null for 'options' (argument 2)").

#[path = "support/sides.rs"]
mod sides;
use sides::check_source;
use movement_checker::CheckOptions;
use movement_parser::catalog::types::CatalogSnapshot;

type Said = Vec<(String, bool, String)>;

fn one(code: &str, message: &str) -> Said {
    vec![(code.to_string(), true, message.to_string())]
}

const SETTINGS: &str = r#"{"adapters":{},"credentials":{},"plugins":{
  "research":{"args":["name","context","questions"],"priced":false,"requiredArgs":["name"],"argTypes":{"name":"text","context":"text","questions":"text"},"effects":{},"output":{"kind":"record","fields":{"summary":"text"}}},
  "open_ended":{"args":["name","anything","data"],"priced":false,"requiredArgs":["name","anything","data"],"argTypes":{"name":"text","data":"json"},"effects":{},"output":{"kind":"value","type":"text"}}
}}"#;

fn said_in(catalog: &str, source: &str) -> Said {
    let catalog = CatalogSnapshot::load(catalog).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(source, &catalog, options).unwrap_or_else(|e| panic!("{source}: {e:?}")).into_iter().filter(|d| d.is_error()).map(|d| (d.code.clone(), d.is_error(), d.message)).collect()
}

/// What a plugin's settings record `{ context: <value> }` is told, beside
/// what a function's record parameter `o: <{ context?: text, questions?: text }>`
/// is told for the same record, its name and place swapped for the plugin's.
/// `None` leaves the record out.
fn optional_side_by_side(value: Option<&str>) -> (Said, Said) {
    let program = |call: &str| {
        format!(
            "import {{ research }} from plugins\n\nfunction f(n: <text>, o: <{{ context?: text, questions?: text }}>): <number> {{\n  return 1\n}}\n\nfunction go(n: <text>, t: <text>, m: <text | null>) {{\n  r = {call}\n  return r\n}}\n"
        )
    };
    let (plugin_call, function_call) = match value {
        Some(value) => (format!("research(n, {{ context: {value} }})"), format!("f(n, {{ context: {value} }})")),
        None => ("research(n)".to_string(), "f(n, {})".to_string()),
    };
    let plugin = said_in(SETTINGS, &program(&plugin_call));
    let function = said_in(SETTINGS, &program(&function_call))
        .into_iter()
        .map(|(code, error, message)| (code, error, message.replace("'f'", "'research'").replace(" for 'o' (argument 2)", " | null for 'options' (argument 2)")))
        .collect();
    (plugin, function)
}

#[test]
fn an_optional_input_left_out_is_accepted_as_a_functions_optional_member_is() {
    let (plugin, function) = optional_side_by_side(None);
    assert_eq!(function, Said::new());
    assert_eq!(plugin, function);
}

#[test]
fn an_optional_input_given_its_type_is_accepted_as_a_functions_optional_member_is() {
    let (plugin, function) = optional_side_by_side(Some("t"));
    assert_eq!(function, Said::new());
    assert_eq!(plugin, function);
}

#[test]
fn an_optional_input_given_a_value_that_may_be_absent_is_accepted_as_a_functions_optional_member_is() {
    let (plugin, function) = optional_side_by_side(Some("m"));
    assert_eq!(function, Said::new());
    assert_eq!(plugin, function);
}

#[test]
fn an_optional_input_given_null_is_accepted_as_a_functions_optional_member_is() {
    let (plugin, function) = optional_side_by_side(Some("null"));
    assert_eq!(function, Said::new());
    assert_eq!(plugin, function);
}

#[test]
fn an_optional_input_of_the_wrong_type_is_refused_as_a_functions_optional_member_is() {
    let (plugin, function) = optional_side_by_side(Some("5"));
    assert_eq!(
        function,
        one("MOV_CALL_ARG_TYPE", "'research' expects { context?: text, questions?: text } | null for 'options' (argument 2), and its key 'context' takes text, but the value given for it is number")
    );
    assert_eq!(plugin, function);
}

/// A through stage's settings member is the plain call's: `null` for an
/// optional input is accepted in both, and a wrong type is told in the same
/// words.
#[test]
fn a_through_stage_settings_member_is_told_as_a_plain_calls_is() {
    let stage = |settings: &str| {
        let program = format!(
            "import {{ research }} from plugins\n\nfunction go(u: <text>, n: <text>) {{\n  found = extract from [u] {{\n    name: \"the name\"\n  }} through [research(n, {settings})] {{\n    detail: \"more\"\n  }}\n}}\n"
        );
        said_in(SETTINGS, &program).into_iter().filter(|(code, _, _)| code != "MOV_EXTRACT_KEYWORD_RETIRED").collect::<Said>()
    };
    let plain = |settings: &str| said_in(SETTINGS, &format!("import {{ research }} from plugins\n\nfunction go(n: <text>) {{\n  r = research(n, {settings})\n  return r\n}}\n"));
    for settings in ["{ context: null }", "{ context: 5 }"] {
        assert_eq!(stage(settings), plain(settings), "{settings}");
    }
    assert_eq!(stage("{ context: null }"), Said::new());
}

/// An input with no declared type (an open input) and one declared `json`
/// take any value, as before: nothing about them has a type to hold the
/// value to.
#[test]
fn an_untyped_and_a_json_input_take_any_value() {
    let call = |value: &str| said_in(SETTINGS, &format!("import {{ openEnded }} from plugins\n\nfunction go(n: <text>) {{\n  r = openEnded(n, {value}, {value})\n  return r\n}}\n"));
    for value in ["n", "5", "null", "{ a: 1, b: n }", "[1, 2]"] {
        assert_eq!(call(value), Said::new(), "{value}");
    }
}
