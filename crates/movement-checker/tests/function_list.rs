//! The check answer's list of functions (`movement_checker::functions`):
//! each top level function of the program, its parameters and return type,
//! and what it may do. A host reads it before running a function as a check
//! that must not wait or change anything; `complete: false` tells it the
//! check could not follow every call, so it treats the function as able to
//! do anything.

use serde_json::{Value as Json, json};

use movement_checker::CheckOptions;
use movement_checker::answer::Asked;
use movement_checker::check_answer_json;
use movement_checker::story::story_analysis_json;

const STORY_CATALOG: &str = include_str!("fixtures/story/catalog.json");

/// The embedding product's plugin, its four inputs required and taken by position.
const CURRENCY_CATALOG: &str = r#"{"adapters":{},"credentials":{},"plugins":{
  "luminance/currency":{"args":["amount","base","target","date"],"priced":false,"effects":{},"pure":true,
    "requiredArgs":["amount","base","target","date"],
    "argTypes":{"amount":"number","base":"text","target":"text","date":"date"},
    "output":{"kind":"value","type":"number"}}}}"#;

const REPORT: &str = "import { `luminance/currency` as convert } from plugins\n\nexport function check(): <boolean> {\n    usd = convert(100, \"PLN\", \"USD\", Date.today(\"Europe/London\"))\n    return usd >= 1000000\n}\n";

const CRM: &str = "import { `@lf/attio` as attio } from adapters\nimport { acme } from credentials\n\ncrm = connect attio using acme\n\n";

fn options() -> CheckOptions<'static> {
    CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones }
}

fn answer(source: &str, catalog: &str, functions: bool) -> Json {
    let answer = check_answer_json(source, catalog, options(), Asked { functions, ..Asked::default() });
    assert!(answer.get("error").is_none(), "{answer}");
    answer
}

fn functions(source: &str, catalog: &str) -> Vec<Json> {
    let answer = answer(source, catalog, true);
    let errors: Vec<&Json> = answer["diagnostics"].as_array().unwrap().iter().filter(|d| d.get("severity").is_none()).collect();
    assert!(errors.is_empty(), "{source}: {errors:?}");
    answer["functions"].as_array().unwrap_or_else(|| panic!("no function list: {answer}")).clone()
}

fn entry(source: &str, catalog: &str, name: &str) -> Json {
    functions(source, catalog).into_iter().find(|f| f["name"] == name).unwrap_or_else(|| panic!("no entry for {name}"))
}

fn effects(source: &str, catalog: &str, name: &str) -> Json {
    entry(source, catalog, name)["effects"].clone()
}

fn crm(body: &str) -> String {
    format!("{CRM}{body}")
}

const WRITER: &str = "function note(title: <text>) {\n  write crm-[:Companies]-> { Name: title }\n}\n";

const LINKER: &str = "function wire(a: <crm-[:People]->>, b: <crm-[:Companies]->>) {\n  link a -[:Company]-> b\n}\n";

#[test]
fn the_report_s_check_reads_the_clock_and_nothing_else() {
    let list = functions(REPORT, CURRENCY_CATALOG);
    assert_eq!(
        list,
        [json!({
            "name": "check",
            "parameters": [],
            "returns": "boolean",
            "exported": true,
            "effects": { "suspends": false, "writes": [], "links": [], "reads": [], "ai": false, "now": true, "fires": [], "complete": true },
        })]
    );
}

#[test]
fn a_function_that_awaits_suspends() {
    let source = "function wait_a_day() {\n  await sleep(1d)\n}\n";
    assert_eq!(
        effects(source, CURRENCY_CATALOG, "wait_a_day"),
        json!({ "suspends": true, "writes": [], "links": [], "reads": [], "ai": false, "now": false, "fires": [], "complete": true })
    );
}

#[test]
fn a_function_that_writes_names_the_connection() {
    assert_eq!(
        effects(&crm(WRITER), STORY_CATALOG, "note"),
        json!({ "suspends": false, "writes": ["crm"], "links": [], "reads": [], "ai": false, "now": false, "fires": [], "complete": true })
    );
}

#[test]
fn a_function_that_links_names_it_under_links_only() {
    let source = crm(LINKER);
    assert_eq!(
        effects(&source, STORY_CATALOG, "wire"),
        json!({ "suspends": false, "writes": [], "links": ["crm"], "reads": [], "ai": false, "now": false, "fires": [], "complete": true })
    );
    // The story's row still counts a link as a write, and names it apart too.
    let story = story_analysis_json(&source, STORY_CATALOG, options());
    let row = story["symbols"].as_array().unwrap().iter().find(|s| s["name"] == "wire").expect("the row")["effects"].clone();
    assert_eq!(row["writes"], json!(["crm"]), "{row}");
    assert_eq!(row["links"], json!(["crm"]), "{row}");
}

#[test]
fn a_function_takes_on_what_the_functions_it_calls_do() {
    let source = crm(&format!("{WRITER}\nfunction go(t: <text>) {{\n  note(t)\n}}\n"));
    assert_eq!(
        effects(&source, STORY_CATALOG, "go"),
        json!({ "suspends": false, "writes": ["crm"], "links": [], "reads": [], "ai": false, "now": false, "fires": [], "complete": true })
    );
}

#[test]
fn a_fire_is_named_and_adds_nothing_else() {
    let source = crm(&format!("{WRITER}\nfunction go(t: <text>) {{\n  fire note(t)\n}}\n\nfunction outer(t: <text>) {{\n  go(t)\n}}\n"));
    let none_but_note = json!({ "suspends": false, "writes": [], "links": [], "reads": [], "ai": false, "now": false, "fires": ["note"], "complete": true });
    assert_eq!(effects(&source, STORY_CATALOG, "go"), none_but_note);
    assert_eq!(effects(&source, STORY_CATALOG, "outer"), none_but_note, "a fire in a function called is the caller's too");
    let story = story_analysis_json(&source, STORY_CATALOG, options());
    let row = story["symbols"].as_array().unwrap().iter().find(|s| s["name"] == "outer").expect("the row")["effects"].clone();
    assert_eq!(row["fires"], json!(["note"]), "{row}");
}

#[test]
fn a_plugin_that_declares_no_effects_leaves_it_incomplete() {
    // `summarise` declares no `effects`: nothing says what it does.
    let source = "import { summarise } from plugins\n\nfunction brief(t: <text>) {\n  summarise(t)\n}\n";
    assert_eq!(
        effects(source, STORY_CATALOG, "brief"),
        json!({ "suspends": false, "writes": [], "links": [], "reads": [], "ai": false, "now": false, "fires": [], "complete": false })
    );
}

#[test]
fn a_plugin_s_declared_effects_are_its_caller_s() {
    let source = "import { fetchUrl } from plugins\n\nfunction page(u: <text>) {\n  p = fetchUrl(u)\n}\n";
    assert_eq!(
        effects(source, STORY_CATALOG, "page"),
        json!({ "suspends": false, "writes": [], "links": [], "reads": ["the web"], "ai": false, "now": false, "fires": [], "complete": true })
    );
}

#[test]
fn a_call_into_an_imported_function_leaves_it_incomplete() {
    // Until calls into a library are followed, the check cannot say what this one does.
    let catalog = r#"{"adapters":{},"credentials":{},"plugins":{},"files":{"lib/a":{"source":"export function helper(t: <text>): <text> {\n  return t\n}"}}}"#;
    let source = "import { helper } from \"lib/a\"\n\nfunction go(t: <text>) {\n  x = helper(t)\n}\n";
    let list = functions(source, catalog);
    assert_eq!(list.iter().map(|f| f["name"].clone()).collect::<Vec<_>>(), [json!("go")], "a library's functions are not listed");
    assert_eq!(
        list[0]["effects"],
        json!({ "suspends": false, "writes": [], "links": [], "reads": [], "ai": false, "now": false, "fires": [], "complete": false })
    );
}

#[test]
fn a_listen_s_block_is_not_listed() {
    let source = "import { `@lf/email` as email } from adapters\n\ninbox = connect email\n\nlisten to inbox-[m:Emails]-> fire Seen {\n  x = m.Subject\n}\n\nfunction named() {\n  return 1\n}\n";
    let names: Vec<Json> = functions(source, STORY_CATALOG).iter().map(|f| f["name"].clone()).collect();
    assert_eq!(names, [json!("named")]);
}

#[test]
fn an_undeclared_return_is_the_type_the_body_hands_back() {
    let source = "function greet(n: <text>) {\n  return \"hello ${n}\"\n}\n\nfunction quiet() {\n  x = 1\n}\n";
    let list = functions(source, CURRENCY_CATALOG);
    assert_eq!(list[0]["returns"], json!("text"), "{list:?}");
    assert_eq!(list[0]["exported"], json!(false));
    assert!(list[1].get("returns").is_none(), "a function that returns nothing has no return type: {list:?}");
}

#[test]
fn asking_for_the_list_changes_nothing_else() {
    let sources: Vec<(String, &str)> = vec![
        (REPORT.to_string(), CURRENCY_CATALOG),
        (crm(WRITER), STORY_CATALOG),
        (crm(LINKER), STORY_CATALOG),
        (crm(&format!("{WRITER}\nfunction go(t: <text>) {{\n  fire note(t)\n}}\n")), STORY_CATALOG),
        ("function wait_a_day() {\n  await sleep(1d)\n}\n".to_string(), CURRENCY_CATALOG),
    ];
    for (source, catalog) in sources {
        let asked = answer(&source, catalog, true);
        let unasked = answer(&source, catalog, false);
        assert_eq!(asked["diagnostics"], unasked["diagnostics"], "{source}");
        assert_eq!(asked["stamps"], unasked["stamps"], "{source}");
        assert!(unasked.get("functions").is_none(), "{source}: the list is written only when asked");
        let mut without = asked.clone();
        without.as_object_mut().unwrap().remove("functions");
        assert_eq!(without, unasked, "{source}");
    }
}

#[test]
fn parameters_are_listed_with_their_declared_types() {
    let source = crm("function f(a: <text>, b: <crm-[:Companies]->>) {\n  return a\n}\n");
    assert_eq!(entry(&source, STORY_CATALOG, "f")["parameters"], json!([{ "name": "a", "type": "text" }, { "name": "b", "type": "crm-[:Companies]->" }]));
}

#[test]
fn a_function_handed_by_name_to_a_list_operation_is_followed() {
    let source = crm("function noted(t: <text>): <text> {\n  write crm-[:Companies]-> { Name: t }\n  return t\n}\n\nfunction each(xs: <text[]>) {\n  s = map(xs, noted)\n}\n");
    assert_eq!(
        effects(&source, STORY_CATALOG, "each"),
        json!({ "suspends": false, "writes": ["crm"], "links": [], "reads": [], "ai": false, "now": false, "fires": [], "complete": true })
    );
}

#[test]
fn a_function_handed_by_name_to_a_combinator_is_followed() {
    let source = crm("function arm() {\n  write crm-[:Companies]-> { Name: \"x\" }\n}\n\nfunction raced() {\n  r = race(arm, () => { await sleep(1d) })\n}\n");
    assert_eq!(
        effects(&source, STORY_CATALOG, "raced"),
        json!({ "suspends": true, "writes": ["crm"], "links": [], "reads": [], "ai": false, "now": false, "fires": [], "complete": true })
    );
}

#[test]
fn a_call_inside_an_expression_or_a_closure_is_followed() {
    let noted = "function noted(t: <text>): <text> {\n  write crm-[:Companies]-> { Name: t }\n  return t\n}\n";
    let source = crm(&format!(
        "{noted}\nfunction compared(t: <text>): <boolean> {{\n  return noted(t) == \"x\"\n}}\n\nfunction mapped(xs: <text[]>) {{\n  s = map(xs, (x) => noted(x))\n}}\n"
    ));
    let writes_crm = json!({ "suspends": false, "writes": ["crm"], "links": [], "reads": [], "ai": false, "now": false, "fires": [], "complete": true });
    assert_eq!(effects(&source, STORY_CATALOG, "compared"), writes_crm);
    assert_eq!(effects(&source, STORY_CATALOG, "mapped"), writes_crm);
}

#[test]
fn an_imported_function_named_as_a_list_operation_s_function_leaves_it_incomplete() {
    let catalog = r#"{"adapters":{},"credentials":{},"plugins":{},"files":{"lib/a":{"source":"export function helper(t: <text>): <text> {\n  return t\n}"}}}"#;
    let source = "import { helper } from \"lib/a\"\n\nfunction each(xs: <text[]>) {\n  s = map(xs, helper)\n}\n";
    assert_eq!(effects(source, catalog, "each")["complete"], json!(false));
}

// A function reached through a value. The rule: an entry is complete only
// when every call in the function has a known target. A declared function
// named as a value counts as a call to it; a call through a value whose
// closure is neither a declared function nor written in this function
// leaves the entry incomplete.

/// The answer's error diagnostics' codes, for a program that is refused.
fn error_codes(answer: &Json) -> Vec<String> {
    answer["diagnostics"].as_array().unwrap().iter().filter(|d| d.get("severity").is_none()).map(|d| d["code"].as_str().unwrap_or("").to_string()).collect()
}

const WRITES_CRM: fn(bool) -> Json = |complete| json!({ "suspends": false, "writes": ["crm"], "links": [], "reads": [], "ai": false, "now": false, "fires": [], "complete": complete });

#[test]
fn a_function_bound_to_a_name_and_called_through_it_counts() {
    let source = crm(&format!("{WRITER}\nfunction go(t: <text>) {{\n  f = note\n  f(t)\n}}\n"));
    assert_eq!(effects(&source, STORY_CATALOG, "go"), WRITES_CRM(true));
}

#[test]
fn a_function_that_waits_bound_to_a_name_and_called_through_it_suspends() {
    let source = "function wait_a_day() {\n  await sleep(1d)\n}\n\nfunction go() {\n  f = wait_a_day\n  f()\n}\n";
    assert_eq!(effects(source, CURRENCY_CATALOG, "go")["suspends"], json!(true));
}

#[test]
fn a_call_through_a_parameter_leaves_it_incomplete() {
    let noted = "function noted(t: <text>): <text> {\n  write crm-[:Companies]-> { Name: t }\n  return t\n}\n";
    let source = crm(&format!("{noted}\nfunction run(h: <(t: <text>) => <text>>) {{\n  return h(\"x\")\n}}\n\nfunction m() {{\n  run(noted)\n}}\n"));
    assert_eq!(effects(&source, STORY_CATALOG, "run")["complete"], json!(false), "run calls what it is handed");
    assert_eq!(effects(&source, STORY_CATALOG, "m"), WRITES_CRM(false), "m names noted, and folds run");
}

#[test]
fn a_closure_bound_at_the_top_of_the_file_handed_on_leaves_it_incomplete() {
    let source = crm("g = (t: <text>) => {\n  write crm-[:Companies]-> { Name: t }\n  return t\n}\n\nfunction run(h: <(t: <text>) => <text>>) {\n  return h(\"x\")\n}\n\nfunction m() {\n  run(g)\n}\n\nfunction k() {\n  f = g\n  f(\"y\")\n}\n");
    assert_eq!(effects(&source, STORY_CATALOG, "m")["complete"], json!(false));
    assert_eq!(effects(&source, STORY_CATALOG, "k")["complete"], json!(false), "the closure is written outside k");
}

#[test]
fn a_closure_returned_by_a_call_and_called_leaves_it_incomplete() {
    // The closure is written in `mk`, so `mk`'s entry counts its write; the
    // caller cannot tell which closure the call hands back.
    let source = crm("function mk() {\n  return () => {\n    write crm-[:Companies]-> { Name: \"x\" }\n    await sleep(1d)\n  }\n}\n\nfunction go() {\n  h = mk()\n  h()\n}\n");
    assert_eq!(effects(&source, STORY_CATALOG, "go")["complete"], json!(false));
    assert_eq!(effects(&source, STORY_CATALOG, "go")["writes"], json!(["crm"]));
}

#[test]
fn a_closure_written_in_place_counts_called_or_not() {
    let bound = crm("function keep() {\n  h = (t: <text>) => {\n    write crm-[:Companies]-> { Name: t }\n    return t\n  }\n}\n");
    assert_eq!(effects(&bound, STORY_CATALOG, "keep"), WRITES_CRM(true), "bound and never called");
    let called = crm("function call() {\n  h = (t: <text>) => {\n    write crm-[:Companies]-> { Name: t }\n    return t\n  }\n  x = h(\"y\")\n}\n");
    assert_eq!(effects(&called, STORY_CATALOG, "call"), WRITES_CRM(true), "bound and called");
}

#[test]
fn a_closure_written_in_place_that_waits_and_is_called_suspends() {
    let source = "function go() {\n  h = () => {\n    await sleep(1d)\n  }\n  h()\n}\n";
    assert_eq!(effects(source, CURRENCY_CATALOG, "go")["suspends"], json!(true));
}

#[test]
fn a_function_kept_in_a_record_or_a_list_is_refused() {
    for body in ["  r = { h: note }\n", "  l = [note]\n"] {
        let source = crm(&format!("{WRITER}\nfunction go(t: <text>) {{\n{body}}}\n"));
        let answer = answer(&source, STORY_CATALOG, true);
        assert!(error_codes(&answer).iter().any(|c| c == "MOV_CLOSURE_NOT_DATA"), "{source}: {:?}", error_codes(&answer));
        let go = answer["functions"].as_array().unwrap().iter().find(|f| f["name"] == "go").unwrap().clone();
        assert_eq!(go["effects"]["complete"], json!(false), "{source}");
    }
}

#[test]
fn a_fire_through_a_value_is_refused_and_leaves_it_incomplete() {
    let source = crm(&format!("{WRITER}\nfunction go(t: <text>) {{\n  h = note\n  fire h(t)\n}}\n"));
    let answer = answer(&source, STORY_CATALOG, true);
    assert!(error_codes(&answer).iter().any(|c| c == "MOV_FIRE_NOT_FUNCTION"), "{:?}", error_codes(&answer));
    let go = answer["functions"].as_array().unwrap().iter().find(|f| f["name"] == "go").unwrap().clone();
    assert_eq!(go["effects"]["complete"], json!(false));
}

#[test]
fn a_function_whose_body_fails_to_check_is_incomplete() {
    let source = "function broken() {\n  x = nowhere + 1\n}\n\nfunction fine() {\n  return 1\n}\n";
    let answer = answer(source, CURRENCY_CATALOG, true);
    assert!(!error_codes(&answer).is_empty(), "the program has an error");
    for f in answer["functions"].as_array().unwrap() {
        assert_eq!(f["effects"]["complete"], json!(false), "with an error in the file, no entry is complete: {f}");
    }
}

#[test]
fn a_built_in_called_as_a_statement_is_refused_and_bound_counts() {
    let statement = "function look(p: <text>) {\n  File.read(p)\n}\n";
    assert_eq!(error_codes(&answer(statement, CURRENCY_CATALOG, true)), ["MOV_BUILTIN_UNUSED"]);
    let bound = "function look(p: <file>) {\n  x = File.read(p)\n}\n";
    assert_eq!(effects(bound, CURRENCY_CATALOG, "look")["reads"], json!(["files"]));
}

#[test]
fn the_list_is_the_same_text_every_time() {
    let source = crm(&format!(
        "{WRITER}\n{LINKER}\nimport {{ fetchUrl }} from plugins\n\nfunction fa(t: <text>) {{\n  p = fetchUrl(t)\n  fire note(t)\n}}\n\nfunction fb(t: <text>) {{\n  note(t)\n  fire fa(t)\n}}\n\nfunction fc(t: <text>, x: <crm-[:People]->>, y: <crm-[:Companies]->>) {{\n  fire note(t)\n  fire fa(t)\n  fb(t)\n  wire(x, y)\n}}\n"
    ));
    let first = answer(&source, STORY_CATALOG, true)["functions"].to_string();
    for _ in 0..20 {
        assert_eq!(answer(&source, STORY_CATALOG, true)["functions"].to_string(), first);
    }
    let c = effects(&source, STORY_CATALOG, "fc");
    assert_eq!(c["fires"], json!(["fa", "note"]), "each array is sorted, not in the order written: {c}");
}
