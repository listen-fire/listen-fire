//! A plugin is a function whose body a module provides: a call of it is
//! checked exactly as a call of a function of the program with the same
//! signature is. Each case below is one call, written once, against a plugin
//! and against its twin function (`twin(amount, base, options?)`), both
//! called `twin`, in programs that differ only in the line that brings
//! `twin` in: the diagnostics, codes, words, places and fixes, are equal.
//! A plugin held in a name is the same function value its twin is, so a
//! call through the name is told what a call through the twin's name is.
//! What only a plugin has is what crossing to a module asks of a value, and
//! it is kept on purpose:
//! - a record whose fields the program holds, handed to structured data, is
//!   taken and sent as its fields, where a function's `<json>` parameter
//!   refuses a record; by position and as a key of the options record alike;
//! - a record of a system handed to structured data, and a record or a file
//!   inside a value, are refused;
//! - a write or a node written in place, and a closure written in place, are
//!   refused in words of their own;
//! - a pure plugin may stand in a listen's filter or a wait's WHERE;
//! - the remedy "declare the type as one that may be absent" is a function's
//!   only, as a plugin's declaration is its module's, not the caller's.

#[path = "support/sides.rs"]
mod sides;
use movement_checker::CheckOptions;
use movement_parser::catalog::types::CatalogSnapshot;

const CATALOG: &str = r#"{"adapters":{},"credentials":{},"plugins":{
  "luminance/convert":{"args":["amount","base","note","round","mode"],"priced":false,"effects":{},"pure":true,
    "requiredArgs":["amount","base"],
    "argTypes":{"amount":"number","base":"text","note":"text","round":"number","mode":{"kind":"enum","options":["fast","slow"]}},
    "output":{"kind":"value","type":"number"}},
  "@lf/pdf/render":{"args":["text","pageSize","margin","name"],"priced":false,"argTypes":{"text":"text","pageSize":{"kind":"enum","options":["a4","letter"]},"margin":"number","name":"text"},
    "requiredArgs":["text"],"effects":{},"output":{"kind":"value","type":"file"},"package":"@lf/pdf","name":"render"},
  "research":{"args":["name","context","questions"],"priced":false,"requiredArgs":["name"],"argTypes":{"name":"text","context":"text","questions":"text"},"effects":{},"output":{"kind":"record","fields":{"summary":"text"}}},
  "luminance/post":{"args":["q","data"],"priced":false,"effects":{},"requiredArgs":["q"],"argTypes":{"q":"text","data":"json"},"output":{"kind":"value","type":"text"}},
  "luminance/postd":{"args":["data"],"priced":false,"effects":{},"requiredArgs":["data"],"argTypes":{"data":"json"},"output":{"kind":"value","type":"number"}},
  "luminance/tagp":{"args":["tags"],"priced":false,"effects":{},"requiredArgs":["tags"],"argTypes":{"tags":{"kind":"list","of":"text"}},"output":{"kind":"value","type":"number"}},
  "luminance/tago":{"args":["tags"],"priced":false,"effects":{},"requiredArgs":[],"argTypes":{"tags":{"kind":"list","of":"text"}},"output":{"kind":"value","type":"number"}},
  "luminance/ini":{"args":["name","separator"],"priced":false,"effects":{},"requiredArgs":["name"],"argTypes":{"name":"text","separator":"text"},"output":{"kind":"value","type":"text"}},
  "luminance/stamp":{"args":["separator"],"priced":false,"effects":{},"requiredArgs":[],"argTypes":{"separator":"text"},"output":{"kind":"value","type":"text"}},
  "luminance/long":{"args":["name","min"],"priced":false,"effects":{},"requiredArgs":["name"],"argTypes":{"name":"text","min":"number"},"output":{"kind":"value","type":"boolean"}},
  "luminance/size":{"args":["name","unit"],"priced":false,"effects":{},"requiredArgs":["name"],"argTypes":{"name":"text","unit":"text"},"output":{"kind":"value","type":"number"}},
  "luminance/logit":{"args":["v"],"priced":false,"effects":{},"requiredArgs":["v"],"argTypes":{"v":"text"}},
  "luminance/join":{"args":["acc","name","separator"],"priced":false,"effects":{},"requiredArgs":["acc","name"],"argTypes":{"acc":"text","name":"text","separator":"text"},"output":{"kind":"value","type":"text"}}
}}"#;

/// The plugin, and its twin: each on one line, so every place below it is
/// the same in both programs.
const PLUGIN: &str = "import { `luminance/convert` as twin } from plugins";
const TWIN: &str = "function twin(amount: <number>, base: <text>, options?: <{ note?: text, round?: number, mode?: \"fast\" | \"slow\" }>): <number> { return 1 }";

/// A diagnostic as a test compares it.
type Said = Vec<(String, bool, String, (usize, usize), Option<serde_json::Value>)>;

fn said(source: &str) -> Said {
    said_by(source, sides::check_source)
}

type Check = fn(&str, &CatalogSnapshot, CheckOptions) -> Result<Vec<movement_checker::Diagnostic>, movement_checker::ParseRefusal>;

fn said_by(source: &str, check: Check) -> Said {
    let catalog = CatalogSnapshot::load(CATALOG).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check(source, &catalog, options)
        .unwrap_or_else(|e| panic!("{source}: {e:?}"))
        .into_iter()
        .map(|d| (d.code.clone(), d.is_error(), d.message, (d.span.start.line, d.span.start.col), d.fix))
        .collect()
}

/// The places a call is written, around `call`, after `setup`.
fn places(setup: &str, call: &str) -> Vec<(&'static str, String)> {
    let head = "function go(n: <number>, t: <text>, m: <number | null>, o: <{ note?: text }>, mo: <{ note?: text } | null>): <number> {";
    vec![
        ("a statement", format!("{head}\n{setup}  x = {call}\n  return 1\n}}\n")),
        ("nested in an expression", format!("{head}\n{setup}  x = {call} + 1\n  return x\n}}\n")),
        ("inside a closure's body", format!("{head}\n{setup}  g = (k: <number>) => {call}\n  return g(1)\n}}\n")),
        ("through a value", format!("{head}\n{setup}  v = twin\n  x = {}\n  return 1\n}}\n", call.replacen("twin(", "v(", 1))),
    ]
}

/// Each case, written once: what is set up before it, and the call.
const CASES: [(&str, &str, &str); 21] = [
    ("options left out", "", "twin(n, t)"),
    ("options as a literal", "", "twin(n, t, { note: t, round: 2 })"),
    ("options held in a name", "", "twin(n, t, o)"),
    ("options empty", "", "twin(n, t, {})"),
    ("options with a spread", "  base = { note: t }\n", "twin(n, t, { ...base, round: 2 })"),
    ("options with a string key", "", "twin(n, t, { \"note\": t })"),
    ("too few", "", "twin(n)"),
    ("too many", "", "twin(n, t, {}, 1)"),
    ("a positional argument of the wrong type", "", "twin(t, t)"),
    ("a value that may be absent, by position", "", "twin(m, t)"),
    ("an options member of the wrong type", "", "twin(n, t, { round: t })"),
    ("an unknown options key", "", "twin(n, t, { nte: t })"),
    ("an options value that may be absent", "", "twin(n, t, mo)"),
    ("plain text where choices are taken", "", "twin(n, t, { mode: t })"),
    ("a named argument", "", "twin(amount: n, base: t, note: t)"),
    ("one record for the arguments by position", "", "twin({ amount: n, base: t })"),
    ("a record that shares no key with the options", "  z = { zz: 1 }\n", "twin(n, t, z)"),
    ("an options key naming a parameter by position", "", "twin(n, t, { amount: n })"),
    ("a record value for text, by position", "", "twin(n, { a: 1 })"),
    ("a record value for an options key that takes text", "", "twin(n, t, { note: { a: 1 } })"),
    ("a call that hands back nothing", "  none = (k: <number>) => {\n    y = k\n  }\n", "twin(none(1), t)"),
];

/// What a case is told, for the plugin and for its twin, at one place. A
/// value that may be absent is mended alike, but for the twin's remedy of
/// declaring its own parameter's type otherwise: a plugin's declaration is
/// its module's, not the caller's to change.
fn both(source: &str) -> (Said, Said) {
    const REDECLARE: &str = " or declare the type as one that may be absent: <number | null>";
    let function = said(&format!("{TWIN}\n{source}")).into_iter().map(|(code, error, message, at, fix)| (code, error, message.replace(REDECLARE, ""), at, fix)).collect();
    (said(&format!("{PLUGIN}\n{source}")), function)
}

/// What a case is told for a plugin and for its twin, each brought in by its
/// own line: the plugin's, then the twin function's.
fn both_of((plugin, twin): (&str, &str), source: &str) -> (Said, Said) {
    (said(&format!("{plugin}\n{source}")), said(&format!("{twin}\n{source}")))
}

#[test]
fn a_plugin_call_is_told_what_its_twin_function_call_is_told() {
    for (case, setup, call) in CASES {
        // A call written by name parses only as a statement of its own.
        let places = places(setup, call).into_iter().filter(|(place, _)| case != "a named argument" || *place == "a statement");
        for (place, source) in places {
            let (plugin, function) = both(&source);
            assert_eq!(plugin, function, "{case}, {place}:\n{source}");
        }
    }
}

/// The cases that check clean, and those that do not, for the plugin and for
/// its twin each: so the table compares refusals, not two silences.
#[test]
fn the_table_holds_clean_calls_and_refused_ones() {
    let clean = |side: fn(&(Said, Said)) -> &Said| -> Vec<&str> {
        CASES.iter().filter(|(_, setup, call)| side(&both(&places(setup, call)[0].1)).iter().all(|(_, error, ..)| !error)).map(|(case, ..)| *case).collect()
    };
    let expected = ["options left out", "options as a literal", "options held in a name", "options empty", "options with a spread", "options with a string key", "an options value that may be absent"];
    assert_eq!(clean(|(plugin, _)| plugin), expected);
    assert_eq!(clean(|(_, function)| function), expected);
}

fn codes(said: &Said) -> Vec<&str> {
    said.iter().filter(|(_, error, ..)| *error).map(|(code, ..)| code.as_str()).collect()
}

fn told(setup: &str, call: &str) -> Said {
    both(&places(setup, call)[0].1).0
}

#[test]
fn the_count_is_the_functions_arity() {
    let few = told("", "twin(n)");
    assert_eq!(codes(&few), ["MOV_CALL_ARITY", "MOV_CALL_ARG_MISSING"]);
    assert_eq!(few[0].2, "'twin' takes 2 or 3 arguments (the last, 'options', may be left out), got 1");
    assert_eq!(few[1].2, "'twin' is missing the argument 'base' — pass one argument per parameter, in order: twin(amount, base)");
    let many = told("", "twin(n, t, {}, 1)");
    assert_eq!(codes(&many), ["MOV_CALL_ARITY"]);
    assert_eq!(many[0].2, "'twin' takes 2 or 3 arguments (the last, 'options', may be left out), got 4");
}

#[test]
fn one_record_for_several_arguments_is_told_once_at_the_tail_of_the_arity() {
    let found = told("", "twin({ amount: n, base: t })");
    assert_eq!(codes(&found), ["MOV_CALL_ARITY"]);
    assert_eq!(found[0].2, "'twin' takes 2 or 3 arguments (the last, 'options', may be left out), got 1, a record — write it by position: twin(n, t)");
}

#[test]
fn an_options_key_is_held_as_a_functions_record_parameter_holds_it() {
    let unknown = told("", "twin(n, t, { nte: t })");
    assert_eq!(codes(&unknown), ["MOV_CALL_ARG_TYPE"]);
    assert!(unknown[0].2.ends_with(", which has no key 'nte' — did you mean 'note'?"), "{}", unknown[0].2);
    let positional = told("", "twin(n, t, { amount: n })");
    assert_eq!(codes(&positional), ["MOV_CALL_ARG_TYPE"]);
    assert!(positional[0].2.contains("for 'options' (argument 3)"), "{}", positional[0].2);
}

#[test]
fn a_named_call_is_rewritten_by_position_with_its_options_in_a_record() {
    let found = told("", "twin(amount: n, base: t, note: t)");
    let fixes: Vec<_> = found.iter().filter(|(code, ..)| code == "MOV_V5_SPELLING").map(|(.., fix)| fix.as_ref().map(|f| f["edits"][0]["text"].clone())).collect();
    assert_eq!(fixes, vec![Some(serde_json::json!("n, t, { note: t }"))]);
}

/// The plugin's call alone: what crossing to a module asks of a value.
fn plugin_said(setup: &str, call: &str) -> Said {
    said(&format!("{PLUGIN}\n{}", places(setup, call)[0].1))
}

/// A record value (`{ … }`) handed where text is declared is the function's
/// fit's to refuse, in its words; the wire refuses only what the fit takes
/// but a module cannot read: a value whose type is not known that may be a
/// record value, where text is taken.
#[test]
fn what_crosses_to_a_module_is_held_to_more_than_a_function_asks() {
    let record_for_text = plugin_said("", "twin(n, { a: 1 })");
    assert_eq!(codes(&record_for_text), ["MOV_CALL_ARG_TYPE"]);
    assert_eq!(record_for_text[0].2, "'twin' expects text for 'base' (argument 2), but this argument is { a: number }");
    let member_for_text = plugin_said("", "twin(n, t, { note: { a: 1 } })");
    assert_eq!(codes(&member_for_text), ["MOV_CALL_ARG_TYPE"]);
    assert_eq!(member_for_text[0].2, "'twin' expects { note?: text, round?: number, mode?: \"fast\" | \"slow\" } | null for 'options' (argument 3), and its key 'note' takes text, but the value given for it is { a: number }");
    let closure = said_by(&format!("{PLUGIN}\n{}", places("", "twin((x) => x, t)")[0].1), movement_checker::check_source);
    assert_eq!(codes(&closure), ["MOV_CALL_ARG_TYPE"]);
    assert_eq!(closure[0].2, "The argument for 'amount' (argument 1) to 'twin' is a function written in place, and a plugin takes a value, not a function");
}

fn pdf(body: &str) -> Said {
    said(&format!("import {{ `@lf/pdf` as pdf }} from plugins\nfunction go(t: <text>) {{\n{body}\n}}\n"))
}

#[test]
fn the_words_of_a_plugins_options_are_the_functions() {
    let found = pdf("  doc = pdf.render(t, 1)");
    assert_eq!(codes(&found), ["MOV_CALL_ARG_TYPE"]);
    assert_eq!(found[0].2, "'pdf.render' expects { pageSize?: \"a4\" | \"letter\", margin?: number, name?: text } | null for 'options' (argument 2), but this argument is number");
    let research = said("import { research } from plugins\nfunction go(n: <text>) {\n  r = research(n, { context: 1 })\n}\n");
    assert_eq!(codes(&research), ["MOV_CALL_ARG_TYPE"]);
    assert_eq!(research[0].2, "'research' expects { context?: text, questions?: text } | null for 'options' (argument 2), and its key 'context' takes text, but the value given for it is number");
}

#[test]
fn options_are_an_ordinary_argument() {
    let research = |body: &str| said(&format!("import {{ research }} from plugins\nfunction go(n: <text>, s: <text>) {{\n{body}\n}}\n"));
    for body in [
        "  o = { context: s }\n  r = research(n, o)",
        "  base = { context: s }\n  r = research(n, { ...base, questions: \"q\" })",
        "  r = research(n, { \"context\": s })",
        "  r = research(n, null)",
    ] {
        assert_eq!(codes(&research(body)), Vec::<&str>::new(), "{body}");
    }
    assert_eq!(codes(&pdf("  doc = pdf.render(t, {})")), Vec::<&str>::new());
}

#[test]
fn what_crosses_to_a_module_through_a_value_is_held_as_a_direct_call_is() {
    let told = |said: Said| said.into_iter().filter(|(_, error, ..)| *error).map(|(code, _, message, ..)| (code, message.replace("'v'", "'twin'"))).collect::<Vec<_>>();
    for call in ["twin(n, { a: 1 })", "twin(n, t, { note: { a: 1 } })", "twin(n, t, { note: { a: 1 }, round: t })"] {
        let direct = told(plugin_said("", call));
        let through = told(said(&format!("{PLUGIN}\n{}", places("", call)[3].1)));
        assert!(!direct.is_empty(), "{call}");
        assert_eq!(through, direct, "{call}");
    }
}

/// Where a function of the program hands back nothing, its call handed as an
/// argument is no value, for a plugin and for a function alike (TypeScript
/// refuses a `void` for a typed parameter).
#[test]
fn a_call_that_hands_back_nothing_is_no_argument_for_either() {
    let none = "function none(k: <number>) {\n  y = k\n}\n";
    for (place, source) in places("", "twin(none(1), t)") {
        let (plugin, function) = both(&format!("{none}{source}"));
        assert!(codes(&function).contains(&"MOV_CALL_RETURNS_NOTHING"), "{place}: {function:?}");
        assert_eq!(plugin, function, "{place}");
    }
    let itself = "function go(t: <text>) {\n  h = (k: <number>) => {\n    y = twin(h(k), t)\n  }\n  h(1)\n}\n";
    let (plugin, function) = both(itself);
    assert!(codes(&function).contains(&"MOV_CALL_RETURNS_NOTHING"), "{function:?}");
    assert_eq!(plugin, function);
}

/// A record of a program's own node, handed where text is declared: the
/// function's words, for a plugin too.
#[test]
fn a_record_for_a_value_type_is_told_in_the_functions_words() {
    let source = "node Entry {\n  name: <text>\n}\nfunction go(e: <Entry>, n: <number>): <number> {\n  x = twin(n, e)\n  return 1\n}\n";
    let (plugin, function) = both(source);
    assert_eq!(codes(&function), ["MOV_CALL_ARG_TYPE"]);
    assert_eq!(plugin, function);
}

/// A record whose fields the program holds, handed to structured data, is
/// taken and sent as its fields (a wire rule): by position, and as a key of
/// the options record, written in place or held in a name.
#[test]
fn a_record_in_hand_is_taken_by_structured_data_by_position_and_in_the_options() {
    let head = "import { `luminance/post` as post, `luminance/postd` as postd } from plugins\nnode Entry {\n  name: <text>\n}\nfunction go(r: <Entry>): <text> {\n";
    for body in ["  a = postd(r)\n", "  a = post(\"a\", { data: r })\n", "  o = { data: r }\n  a = post(\"a\", o)\n"] {
        let found = said(&format!("{head}{body}  return \"x\"\n}}\n"));
        assert_eq!(codes(&found), Vec::<&str>::new(), "{body}");
    }
}

/// A member of the options record refused at the wire is told there, and the
/// rest of the record is still told what the function's fit tells it: here
/// a key the plugin does not take.
#[test]
fn a_member_refused_at_the_wire_leaves_the_rest_of_the_options_told() {
    let found = said("import { `luminance/post` as post } from plugins\nfunction go(f: <file>): <text> {\n  a = post(\"a\", { data: { x: f }, nte: 1 })\n  return a\n}\n");
    let errors: Vec<&str> = found.iter().filter(|(_, error, ..)| *error).map(|(_, _, message, ..)| message.as_str()).collect();
    assert_eq!(errors.len(), 2, "{found:?}");
    assert!(errors[0].starts_with("'post' takes structured data for 'data', and 'data.x' is file — a file, not a value."), "{}", errors[0]);
    assert_eq!(errors[1], "'post' expects { data?: json } | null for 'options' (argument 2), which has no key 'nte'");
}

/// What a plugin's input of structured data and a function's `<json>`
/// parameter are each brought in by.
const POST: (&str, &str) = ("import { `luminance/postd` as postd } from plugins", "function postd(data: <json>): <number> { return 1 }");

/// Structured data taken by position takes `null`, and refuses a value that
/// may be absent, as a function's `<json>` parameter does.
#[test]
fn structured_data_by_position_takes_absence_as_a_functions_json_takes_it() {
    for (call, refused) in [("postd(null)", false), ("postd(m)", true)] {
        let (plugin, function) = both_of(POST, &places("", call)[0].1);
        let function = function.into_iter().map(|(code, error, message, at, fix)| (code, error, message.replace(" or declare the type as one that may be absent: <json | null>", ""), at, fix)).collect::<Said>();
        assert_eq!(codes(&function).len(), usize::from(refused), "{call}: {function:?}");
        assert_eq!(plugin, function, "{call}");
    }
}

/// A plugin taking a list of text by position, and one taking it as a key of
/// its options record; and their twin functions, a line each.
const TAGS: (&str, &str) = (
    "import { `luminance/tagp` as tagp } from plugins\nimport { `luminance/tago` as tago } from plugins",
    "function tagp(tags: <text[]>): <number> { return 1 }\nfunction tago(options?: <{ tags?: text[] }>): <number> { return 1 }",
);

/// A list handed for a list of text is told what its twin function's call
/// is told, by position and as a key of the options record alike: crossing
/// to a module adds nothing to what the function's fit refused, in either form.
#[test]
fn a_list_for_text_is_told_alike_by_position_and_as_an_options_key() {
    let head = "node Person {\n  phone: <text | null>\n  mobile: <text | null>\n}\nfunction go(r: <Person>, f: <file>, t: <text>): <number> {\n";
    for list in ["[r.phone, r.mobile]", "[r, t]", "[t, f]", "[t, t]"] {
        for call in [format!("tagp({list})"), format!("tago({{ tags: {list} }})")] {
            let (plugin, function) = both_of(TAGS, &format!("{head}  x = {call}\n  return 1\n}}\n"));
            assert_eq!(plugin, function, "{call}");
        }
    }
}

/// A record that may be absent, handed to structured data by position, is
/// refused as any value that may be absent is: what is sent is its fields,
/// structured data, which may then be absent.
#[test]
fn a_record_that_may_be_absent_is_refused_by_structured_data() {
    let found = said("import { `luminance/postd` as postd } from plugins\nnode Entry {\n  name: <text>\n}\nfunction go(r: <Entry | null>): <number> {\n  a = postd(r)\n  return a\n}\n");
    assert_eq!(codes(&found), ["MOV_CALL_ARG_TYPE"]);
    assert_eq!(found[0].2, "'postd' expects json for 'data' (argument 1), but this argument may be absent — fill it first ('x ?? …')");
}

/// Plugins handed where a function runs, and their twin functions: a line
/// each, so every place below them is the same in both programs.
const HANDED: (&str, &str) = (
    "import { `luminance/ini` as ini } from plugins\nimport { `luminance/stamp` as stamp } from plugins\nimport { `luminance/long` as long } from plugins\nimport { `luminance/size` as size } from plugins\nimport { `luminance/join` as join } from plugins",
    "function ini(name: <text>, options?: <{ separator?: text }>): <text> { return name }\nfunction stamp(options?: <{ separator?: text }>): <text> { return \"s\" }\nfunction long(name: <text>, options?: <{ min?: number }>): <boolean> { return true }\nfunction size(name: <text>, options?: <{ unit?: text }>): <number> { return 1 }\nfunction join(acc: <text>, name: <text>, options?: <{ separator?: text }>): <text> { return acc }",
);

/// Functions that take, hand on and return a function, the same in both programs.
const USING: &str = "function use(g: <(n: <text>) => <text>>): <text> {\n  return g(\"a\")\n}\nfunction pick(): <(n: <text>) => <text>> {\n  return ini\n}\nfunction take(g: <(n: <text>) => <text>>) {\n  y = g(\"a\")\n}\n";

/// Each place a function is handed, with whether it checks clean: a callee
/// that fits, and one that does not.
const HANDED_PLACES: [(&str, &str, &str, bool); 21] = [
    ("map, one required input", "", "  x = map([\"a\"], ini)", true),
    ("map, a member that does not fit", "", "  x = map([1], ini)", false),
    ("map, every input optional, a record member", "", "  x = map([{ separator: \".\" }], stamp)", true),
    ("map, every input optional, a text member", "", "  x = map([\"a\"], stamp)", false),
    ("filter", "", "  x = filter([\"a\"], long)", true),
    ("a sort", "", "  x = Number.sort([\"a\"], size)", true),
    ("reduce, the member in the options' place", "", "  x = reduce([{ separator: \".\" }], ini, \"Ada\")", true),
    ("reduce, a member that does not fit the options", "", "  x = reduce([\"a\"], ini, \"\")", false),
    ("reduce, two required inputs", "", "  x = reduce([\"a\"], join, \"\")", true),
    ("groupBy", "", "  x = List.groupBy([\"a\"], ini)", true),
    ("keyBy", "", "  x = List.keyBy([\"a\"], ini)", true),
    ("all", "", "  x = all(stamp, stamp)", true),
    ("race", "", "  x = race(stamp, stamp)", true),
    ("an arm that requires an input", "", "  x = all(ini)", false),
    ("a parameter typed as a function", "", "  x = use(ini)", true),
    ("a parameter typed as a function, one that does not fit", "", "  x = use(join)", false),
    ("returned from a function", "", "  p = pick()\n  x = p(\"a\")", true),
    ("returned where it does not fit", "function pickStamp(): <(n: <text>) => <text>> {\n  return stamp\n}\n", "  p = pickStamp()\n  x = p(\"a\")", false),
    ("handed to a fired function", "", "  fire take(ini)\n  x = \"a\"", false),
    ("held in a name, then handed", "", "  g = ini\n  x = map([\"a\"], g)", true),
    ("inside a closure's body", "", "  h = (xs: <text[]>) => map(xs, ini)\n  x = h([\"a\"])", true),
];

/// A plugin handed where a function runs is told what its twin function is
/// told there: the same diagnostics, codes, words, places and fixes, for a
/// callee that fits and for one that does not.
#[test]
fn a_plugin_handed_where_a_function_runs_is_told_what_its_twin_is_told() {
    let mut differ = Vec::new();
    for (place, before, body, clean) in HANDED_PLACES {
        let source = format!("{USING}{before}function go() {{\n{body}\n}}\n");
        let (plugin, twin) = both_of(HANDED, &source);
        if plugin != twin {
            differ.push(format!("{place}:\n  plugin {plugin:?}\n  twin {twin:?}"));
        }
        assert_eq!(codes(&twin).is_empty(), clean, "{place}: {twin:?}");
    }
    assert!(differ.is_empty(), "{}", differ.join("\n"));
}

/// A plugin is no function of a file, so a fire cannot start a run of it; a
/// fire of its twin, a function of the program, can.
#[test]
fn a_fire_starts_a_function_of_the_program_and_not_a_plugin() {
    let (plugin, twin) = both_of(HANDED, &format!("{USING}function go() {{\n  fire ini(\"a\")\n}}\n"));
    assert_eq!(codes(&twin), Vec::<&str>::new());
    assert_eq!(codes(&plugin).len(), 1, "{plugin:?} {twin:?}");
}

/// A system's records, written and read, and plugins taking structured data
/// by position and as an options key, and text.
const WIRE: &str = r#"{"adapters":{"crm":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{"Company":{"properties":{"Name":"text"},"edges":{}}},"collections":{"Companies":{"target":"Company"}},"writableRoots":{"Company":{"fields":{"Name":"text"},"requiredFields":[],"resultShape":{"externalId":"text"}}}}}}},"credentials":{},"plugins":{
  "luminance/post":{"args":["q","data"],"priced":false,"effects":{},"requiredArgs":["q"],"argTypes":{"q":"text","data":"json"},"output":{"kind":"value","type":"text"}},
  "luminance/postd":{"args":["data"],"priced":false,"effects":{},"requiredArgs":["data"],"argTypes":{"data":"json"},"output":{"kind":"value","type":"number"}},
  "luminance/ini":{"args":["name"],"priced":false,"effects":{},"requiredArgs":["name"],"argTypes":{"name":"text"},"output":{"kind":"value","type":"text"}}
}}"#;

/// The errors of `body`, in a function holding a system's record `c`.
fn wire_errors(body: &str) -> Vec<(String, String)> {
    let catalog = CatalogSnapshot::load(WIRE).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    let head = "import { crm as crm_module } from adapters\ncrm = connect crm_module\nimport { `luminance/post` as post, `luminance/postd` as postd, `luminance/ini` as ini } from plugins\nnode Entry {\n  name: <text>\n}\n";
    let source = format!("{head}function go(c: <crm-[:Company]->>) {{\n{body}\n  return 1\n}}\n");
    // Read without the two sided guard: these refusals are in words of their own.
    movement_checker::check_source(&source, &catalog, options).unwrap_or_else(|e| panic!("{source}: {e:?}")).into_iter().filter(|d| d.is_error()).map(|d| (d.code, d.message)).collect()
}

/// What a value crossing to a module is refused with tells the user the form
/// that works now, by position: each remedy, written as it says with the
/// program's own names, checks clean. Before, each named the argument
/// (`'data: r.name'`), a form a call by position refuses.
#[test]
fn each_remedy_at_the_wire_written_as_it_says_checks_clean() {
    let mut differ = Vec::new();
    for (refused, remedy, written) in [
        ("  x = postd(write crm-[:Companies]-> { Name: \"a\" })", "Run the write first ('r = write …') and pass 'r' or one of its fields ('r.name') in its place", "  r = write crm-[:Companies]-> { Name: \"a\" }\n  x = postd(r)\n  y = postd(r.Name)"),
        ("  x = ini(write crm-[:Companies]-> { Name: \"a\" })", "Run the write first ('r = write …') and pass one of its fields ('r.name') in its place", "  r = write crm-[:Companies]-> { Name: \"a\" }\n  x = ini(r.Name)"),
        ("  x = ini(node { name: \"n\" })", "Pass one of the values it would hold in its place", "  x = ini(\"n\")"),
        ("  x = postd(c)", "Pass a dict of the fields it needs in its place ('{ name: r.name, … }')", "  x = postd({ Name: c.Name })"),
        ("  x = post(\"q\", { data: c })", "Pass a dict of the fields it needs in its place ('{ name: r.name, … }')", "  x = post(\"q\", { data: { Name: c.Name } })"),
    ] {
        let told = wire_errors(refused);
        let clean = wire_errors(written);
        if !(told.len() == 1 && told[0].1.ends_with(remedy) && clean.is_empty()) {
            differ.push(format!("{refused}: {told:?}\n  {written}: {clean:?}"));
        }
    }
    assert!(differ.is_empty(), "{}", differ.join("\n"));
}

/// A plugin that declares no output, and its twin, a function that returns nothing.
const LOGIT: (&str, &str) = ("import { `luminance/logit` as logit } from plugins", "function logit(v: <text>) { y = v }");

/// A call whose answer is used, of a callee that hands nothing back, is told
/// what a function's call is told, but for the remedy of adding a 'return',
/// which is a function's only: a plugin's declaration is its module's.
#[test]
fn a_call_of_a_plugin_that_hands_nothing_back_is_told_what_a_functions_is() {
    const ADD_RETURN: &str = "Add a 'return' to 'logit', or call it as a statement.";
    const STATEMENT: &str = "Call it as a statement.";
    // In a closure's concise body the call runs as a statement, as
    // TypeScript's `() => g()` is `void` when `g` is, and the closure's call
    // is the one whose answer is used.
    let places = places("", "logit(t)").into_iter();
    for (place, source) in places.chain([("an argument", "function go(t: <text>): <number> {\n  x = convert(logit(t))\n  return 1\n}\nfunction convert(s: <text>): <number> { return 1 }\n".to_string())]) {
        let (plugin, twin) = both_of(LOGIT, &source);
        let twin: Said = twin.into_iter().map(|(code, error, message, at, fix)| (code, error, message.replace(ADD_RETURN, STATEMENT), at, fix)).collect();
        assert!(codes(&twin).contains(&"MOV_CALL_RETURNS_NOTHING"), "{place}: {twin:?}");
        if place == "inside a closure's body" {
            assert!(twin.iter().any(|said| said.2 == "'g' returns nothing, so there is no value to bind — a call's value is what it returns. Add a 'return' to 'g', or call it as a statement."), "{twin:?}");
        }
        assert_eq!(plugin, twin, "{place}");
    }
}

/// A callee that hands nothing back, handed to a list operation, is told
/// what its twin function is told.
#[test]
fn a_plugin_that_hands_nothing_back_handed_to_a_list_operation_is_told_what_its_twin_is() {
    let mut differ = Vec::new();
    for body in ["  x = map([\"a\"], logit)", "  x = filter([\"a\"], logit)", "  map([\"a\"], logit)"] {
        let source = format!("{}\nfunction go(): <number> {{\n{body}\n  return 1\n}}\n", "");
        let (plugin, twin) = both_of(LOGIT, &source);
        if plugin != twin {
            differ.push(format!("{body}:\n  plugin {plugin:?}\n  twin {twin:?}"));
        }
    }
    assert!(differ.is_empty(), "{}", differ.join("\n"));
}
