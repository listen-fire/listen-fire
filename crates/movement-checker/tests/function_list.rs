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
fn a_parameter_that_may_be_left_out_is_listed_as_optional() {
    let source = "function f(a: <text>, o?: <{ k?: text }>) {\n  return a\n}\n";
    assert_eq!(entry(source, STORY_CATALOG, "f")["parameters"], json!([{ "name": "a", "type": "text" }, { "name": "o", "type": "{ k?: text }", "optional": true }]));
}

/// A program with no optional parameter is listed in the text it was
/// listed in before a parameter could be optional.
#[test]
fn a_list_with_no_optional_parameter_is_the_text_it_was() {
    let listed = answer(&calling_program(), STORY_CATALOG, true)["functions"].to_string();
    assert_eq!(listed, include_str!("fixtures/function_list/calling_program.json").trim_end());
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

/// Four functions that write, link, fire and call one another.
fn calling_program() -> String {
    crm(&format!(
        "{WRITER}\n{LINKER}\nimport {{ fetchUrl }} from plugins\n\nfunction fa(t: <text>) {{\n  p = fetchUrl(t)\n  fire note(t)\n}}\n\nfunction fb(t: <text>) {{\n  note(t)\n  fire fa(t)\n}}\n\nfunction fc(t: <text>, x: <crm-[:People]->>, y: <crm-[:Companies]->>) {{\n  fire note(t)\n  fire fa(t)\n  fb(t)\n  wire(x, y)\n}}\n"
    ))
}

#[test]
fn the_list_is_the_same_text_every_time() {
    let source = calling_program();
    let first = answer(&source, STORY_CATALOG, true)["functions"].to_string();
    for _ in 0..20 {
        assert_eq!(answer(&source, STORY_CATALOG, true)["functions"].to_string(), first);
    }
    let c = effects(&source, STORY_CATALOG, "fc");
    assert_eq!(c["fires"], json!(["fa", "note"]), "each array is sorted, not in the order written: {c}");
}

// A function imported from another file. Its library is checked in its own
// file scope, with its own connections, so what it does is followed into
// that file. A connection or a function another file declares is named by
// that file's path as the import writes it, a colon, and its name there:
// the program's own `crm` and a library's `crm` may be two systems.

/// `lib/a` and `lib/b`, each connecting its own `crm`; `lib/a` imports `lib/b`.
const LIB_A: &str = "import { `@lf/attio` as attio } from adapters\nimport { acme } from credentials\nimport { summarise } from plugins\nimport { helper } from \"lib/b\"\n\ncrm = connect attio using acme\n\nexport function note(title: <text>) {\n  write crm-[:Companies]-> { Name: title }\n}\n\nexport function noted(t: <text>): <text> {\n  write crm-[:Companies]-> { Name: t }\n  return t\n}\n\nexport function idle(t: <text>): <text> {\n  return t\n}\n\nexport function brief(t: <text>) {\n  summarise(t)\n}\n\nexport function starts(t: <text>) {\n  fire note(t)\n}\n\nexport function runs(h: <(t: <text>) => <text>>) {\n  return h(\"x\")\n}\n\nexport function deeper(t: <text>) {\n  helper(t)\n}\n";

const LIB_B: &str = "import { `@lf/attio` as attio } from adapters\nimport { acme } from credentials\n\ncrm = connect attio using acme\n\nexport function helper(t: <text>) {\n  write crm-[:People]-> { Name: t }\n}\n";

/// The story fixtures' catalog with `files` holding `libraries`.
fn with_files(libraries: &[(&str, &str)]) -> String {
    let mut catalog: Json = serde_json::from_str(STORY_CATALOG).unwrap();
    catalog["files"] = libraries.iter().map(|(path, source)| (path.to_string(), json!({ "source": source }))).collect::<serde_json::Map<_, _>>().into();
    catalog.to_string()
}

fn libraries() -> String {
    with_files(&[("lib/a", LIB_A), ("lib/b", LIB_B)])
}

fn importing(names: &str, body: &str) -> String {
    format!("import {{ {names} }} from \"lib/a\"\n\n{body}")
}

fn row(writes: &[&str], fires: &[&str], complete: bool) -> Json {
    json!({ "suspends": false, "writes": writes, "links": [], "reads": [], "ai": false, "now": false, "fires": fires, "complete": complete })
}

#[test]
fn a_call_into_an_imported_function_takes_on_what_it_does() {
    let source = importing("note", "function go(t: <text>) {\n  note(t)\n}\n");
    let list = functions(&source, &libraries());
    assert_eq!(list.iter().map(|f| f["name"].clone()).collect::<Vec<_>>(), [json!("go")], "a library's functions are not listed");
    assert_eq!(list[0]["effects"], row(&["lib/a:crm"], &[], true));
}

#[test]
fn an_imported_function_named_as_a_value_counts() {
    let catalog = libraries();
    let bound = importing("note", "function go(t: <text>) {\n  f = note\n  f(t)\n}\n");
    assert_eq!(effects(&bound, &catalog, "go"), row(&["lib/a:crm"], &[], true), "bound to a name and called through it");
    let mapped = importing("noted", "function each(xs: <text[]>) {\n  s = map(xs, noted)\n}\n");
    assert_eq!(effects(&mapped, &catalog, "each"), row(&["lib/a:crm"], &[], true), "handed to map");
    let handed = importing("noted", "function run(h: <(t: <text>) => <text>>) {\n  return h(\"x\")\n}\n\nfunction m() {\n  run(noted)\n}\n");
    assert_eq!(effects(&handed, &catalog, "m"), row(&["lib/a:crm"], &[], false), "handed to a function that calls its parameter");
    assert_eq!(effects(&handed, &catalog, "run")["complete"], json!(false));
}

#[test]
fn an_imported_function_that_calls_another_file_s_function_is_followed_two_files_deep() {
    let source = importing("deeper", "function d(t: <text>) {\n  deeper(t)\n}\n");
    assert_eq!(effects(&source, &libraries(), "d"), row(&["lib/b:crm"], &[], true));
}

#[test]
fn an_imported_function_that_calls_its_own_parameter_leaves_it_incomplete() {
    let source = importing("runs, idle", "function r() {\n  x = runs(idle)\n}\n");
    assert_eq!(effects(&source, &libraries(), "r"), row(&[], &[], false));
}

#[test]
fn an_imported_function_that_calls_a_plugin_with_no_effects_leaves_it_incomplete() {
    let source = importing("brief", "function b(t: <text>) {\n  brief(t)\n}\n");
    assert_eq!(effects(&source, &libraries(), "b"), row(&[], &[], false));
}

#[test]
fn a_fire_of_an_imported_function_names_its_file() {
    let catalog = libraries();
    let fired = importing("note", "function s(t: <text>) {\n  fire note(t)\n}\n");
    assert_eq!(effects(&fired, &catalog, "s"), row(&[], &["lib/a:note"], true), "fired from the program");
    let aliased = "import { note as n } from \"lib/a\"\n\nfunction s(t: <text>) {\n  fire n(t)\n}\n";
    assert_eq!(effects(aliased, &catalog, "s"), row(&[], &["lib/a:note"], true), "by the name its file declares it, not the alias");
    let inside = importing("starts", "function s(t: <text>) {\n  starts(t)\n}\n");
    assert_eq!(effects(&inside, &catalog, "s"), row(&[], &["lib/a:note"], true), "fired inside the library");
}

#[test]
fn an_imported_function_is_told_from_a_local_one_of_the_same_name() {
    let source = crm(&format!(
        "import {{ note as lib_note, starts }} from \"lib/a\"\n\n{WRITER}\nfunction both(t: <text>) {{\n  note(t)\n  lib_note(t)\n  fire note(t)\n  starts(t)\n}}\n"
    ));
    assert_eq!(effects(&source, &libraries(), "both"), row(&["crm", "lib/a:crm"], &["lib/a:note", "note"], true));
}

#[test]
fn a_library_imported_and_never_called_adds_nothing() {
    let source = importing("note", "function quiet() {\n  return 1\n}\n");
    assert_eq!(effects(&source, &libraries(), "quiet"), row(&[], &[], true));
}

#[test]
fn an_error_in_an_imported_file_leaves_every_entry_incomplete() {
    let broken = "export function bad(t: <text>) {\n  x = nowhere + 1\n}\n\nexport function fine(t: <text>) {\n  return t\n}\n";
    let catalog = with_files(&[("lib/e", broken)]);
    let source = "import { bad, fine } from \"lib/e\"\n\nfunction calls_bad(t: <text>) {\n  bad(t)\n}\n\nfunction calls_fine(t: <text>) {\n  x = fine(t)\n}\n\nfunction neither() {\n  return 1\n}\n";
    let answer = answer(source, &catalog, true);
    assert!(!error_codes(&answer).is_empty(), "the library's error is the program's");
    for f in answer["functions"].as_array().unwrap() {
        assert_eq!(f["effects"]["complete"], json!(false), "{f}");
    }
}

#[test]
fn a_cycle_of_imports_leaves_every_entry_incomplete() {
    let c = "import { d } from \"lib/d\"\n\nexport function c(t: <text>) {\n  d(t)\n}\n";
    let d = "import { c } from \"lib/c\"\n\nexport function d(t: <text>) {\n  c(t)\n}\n";
    let catalog = with_files(&[("lib/c", c), ("lib/d", d)]);
    let source = "import { c } from \"lib/c\"\n\nfunction go(t: <text>) {\n  c(t)\n}\n";
    let answer = answer(source, &catalog, true);
    assert!(error_codes(&answer).iter().any(|code| code == "MOV_IMPORT_CYCLE"), "{:?}", error_codes(&answer));
    for f in answer["functions"].as_array().unwrap() {
        assert_eq!(f["effects"]["complete"], json!(false), "{f}");
    }
}

#[test]
fn following_an_import_changes_nothing_else_in_the_answer_or_the_story() {
    let catalog = libraries();
    let sources = [
        importing("note", "function go(t: <text>) {\n  note(t)\n}\n"),
        importing("noted", "function each(xs: <text[]>) {\n  s = map(xs, noted)\n}\n"),
        importing("starts, deeper", "function s(t: <text>) {\n  fire starts(t)\n  deeper(t)\n}\n"),
    ];
    for source in &sources {
        let asked = answer(source, &catalog, true);
        let mut without = asked.clone();
        without.as_object_mut().unwrap().remove("functions");
        assert_eq!(without, answer(source, &catalog, false), "{source}");
        // The story keeps the program's own text and rows: a call into a
        // library leaves its row partial there, as in 0.18.0.
        let story = story_analysis_json(source, &catalog, options());
        assert_eq!(story["writes"], json!([]), "{source}: the story writes no library's writes");
        let caller = story["symbols"].as_array().unwrap().iter().find(|s| s["kind"] == "movement" && s.get("effects").is_some()).expect("the caller's row")["effects"].clone();
        assert_eq!(caller["partial"], json!(true), "{source}: {caller}");
        assert_eq!(caller["writes"], json!([]), "{source}: {caller}");
    }
}

#[test]
fn a_span_in_another_file_is_never_taken_for_one_inside_the_caller() {
    // The library's closure is written on lines 5 to 7 of its own file, and
    // the program's `go` spans lines 3 to 9 of its: the numbers overlap.
    let library = "import { `@lf/attio` as attio } from adapters\nimport { acme } from credentials\ncrm = connect attio using acme\nexport function mk() {\n  return () => {\n    write crm-[:Companies]-> { Name: \"x\" }\n  }\n}\nexport function note(t: <text>) {\n  write crm-[:Companies]-> { Name: t }\n}\n";
    let catalog = with_files(&[("lib/m", library)]);
    let returned = "import { mk } from \"lib/m\"\n\nfunction go() {\n  h = mk()\n  h()\n  x = 1\n  y = 2\n  z = 3\n}\n";
    assert_eq!(effects(returned, &catalog, "go"), row(&["lib/m:crm"], &[], false), "the closure is written in another file");
    // `note` is declared on lines 9 to 11 of the library; `go` spans 3 to 12.
    let named = "import { note } from \"lib/m\"\n\nfunction go(t: <text>) {\n  f = note\n  f(t)\n  a = 1\n  b = 2\n  c = 3\n  d = 4\n  e = 5\n  g = 6\n}\n";
    assert_eq!(effects(named, &catalog, "go"), row(&["lib/m:crm"], &[], true), "the function is its library's, by file and span");
}

#[test]
fn an_import_written_inside_a_function_is_followed() {
    let source = "function go(t: <text>) {\n  import { note } from \"lib/a\"\n  f = note\n  f(t)\n}\n";
    assert_eq!(effects(source, &libraries(), "go"), row(&["lib/a:crm"], &[], true));
}

// From the second review of the rule that an entry is complete only when
// every call has a known target.

#[test]
fn a_wait_in_a_closure_written_in_place_counts_through_an_alias() {
    let called = "function go() {\n  h = () => {\n    await sleep(1d)\n  }\n  g = h\n  g()\n}\n";
    assert_eq!(effects(called, CURRENCY_CATALOG, "go")["suspends"], json!(true), "called through another name");
    let mapped = "function go(xs: <text[]>) {\n  h = (x: <text>) => {\n    await sleep(1d)\n    return x\n  }\n  s = map(xs, h)\n}\n";
    assert_eq!(effects(mapped, CURRENCY_CATALOG, "go")["suspends"], json!(true), "handed to map");
    let never = "function go() {\n  h = () => {\n    await sleep(1d)\n  }\n}\n";
    assert_eq!(effects(never, CURRENCY_CATALOG, "go")["suspends"], json!(true), "written in place and never called, as a write is counted");
}
/// A chat whose messages a run may wait on, and two plugins of one package
/// a wait's `WHERE` may call, which the host judges: one declares a write,
/// one declares nothing.
fn judging_catalog() -> String {
    let schema = json!({
        "positions": { "Message": { "properties": { "Text": "text" }, "edges": {} } },
        "collections": { "Messages": { "target": "Message" } },
        "writableRoots": {}
    });
    let judge = |effects: Option<Json>| {
        let mut plugin = json!({ "args": ["t"], "priced": false, "requiredArgs": ["t"], "argTypes": { "t": "text" }, "output": { "kind": "value", "type": "boolean" }, "package": "@test/judge" });
        if let Some(effects) = effects {
            plugin["effects"] = effects;
        }
        plugin
    };
    json!({
        "adapters": { "chat": { "canFire": false, "constructionArgs": [], "schemas": { "": schema } } },
        "credentials": {},
        "plugins": { "writes_ledger": judge(Some(json!({ "writes": ["ledger"] }))), "says_nothing": judge(None) }
    })
    .to_string()
}

#[test]
fn a_plugin_called_in_a_wait_s_where_counts() {
    let catalog = judging_catalog();
    let source = |member: &str| format!("import {{ `@test/judge` as j }} from plugins\nimport {{ chat }} from adapters\nc = connect chat\n\nfunction f() {{\n  a = await c-[m:Messages WHERE j.{member}(m.Text)]->\n}}\n");
    let writes = effects(&source("writesLedger"), &catalog, "f");
    assert_eq!(writes["writes"], json!(["ledger"]), "a plugin that declares a write: {writes}");
    let unknown = effects(&source("saysNothing"), &catalog, "f");
    assert_eq!(unknown["complete"], json!(false), "a plugin that declares nothing: {unknown}");
}

#[test]
fn a_function_that_folds_in_a_row_that_is_not_complete_is_not_complete() {
    let chain = "import { summarise } from plugins\n\nfunction a(t: <text>) {\n  summarise(t)\n}\n\nfunction b(t: <text>) {\n  a(t)\n}\n\nfunction c(t: <text>) {\n  b(t)\n}\n";
    for name in ["a", "b", "c"] {
        assert_eq!(effects(chain, STORY_CATALOG, name)["complete"], json!(false), "{name}, two levels up");
    }
    let cycle = "import { summarise } from plugins\n\nfunction p(t: <text>, n: <number>) {\n  if (n > 0) {\n    q(t, n - 1)\n  }\n}\n\nfunction q(t: <text>, n: <number>) {\n  summarise(t)\n  p(t, n)\n}\n\nfunction r(t: <text>) {\n  p(t, 1)\n}\n";
    for name in ["p", "q", "r"] {
        assert_eq!(effects(cycle, STORY_CATALOG, name)["complete"], json!(false), "{name}, through a cycle");
    }
}

#[test]
fn each_array_is_sorted_by_name() {
    let source = "import { `@lf/attio` as attio } from adapters\nimport { acme, acme_main } from credentials\n\nzeta = connect attio using acme\nalpha = connect attio using acme_main\n\nfunction f(z1: <zeta-[:People]->>, z2: <zeta-[:Companies]->>, a1: <alpha-[:People]->>, a2: <alpha-[:Companies]->>) {\n  write zeta-[:Companies]-> { Name: \"z\" }\n  write alpha-[:Companies]-> { Name: \"a\" }\n  link z1 -[:Company]-> z2\n  link a1 -[:Company]-> a2\n  zs = zeta-[:Companies]->\n  as = alpha-[:Companies]->\n  return count(zs) + count(as)\n}\n";
    let f = effects(source, STORY_CATALOG, "f");
    for member in ["writes", "links", "reads"] {
        assert_eq!(f[member], json!(["alpha", "zeta"]), "{member}: {f}");
    }
}

#[test]
fn a_plugin_called_inside_an_expression_counts() {
    let declared = "import { fetchUrl } from plugins\n\nfunction g(u: <text>): <boolean> {\n  return fetchUrl(u) == \"x\"\n}\n";
    assert_eq!(effects(declared, STORY_CATALOG, "g")["reads"], json!(["the web"]));
    let unknown = "import { `@test/judge` as j } from plugins\n\nfunction g(t: <text>): <boolean> {\n  return j.saysNothing(t) == true\n}\n";
    assert_eq!(effects(unknown, &judging_catalog(), "g")["complete"], json!(false));
}

// A plugin named without being called where it is written: as a stage of an
// extraction, or as a value. Three plugins: one declares a write, one a wait,
// one nothing.

fn named_plugins_catalog() -> String {
    let plugin = |effects: Option<Json>| {
        let mut plugin = json!({ "args": ["t"], "priced": false, "requiredArgs": ["t"], "argTypes": { "t": "text" }, "output": { "kind": "value", "type": "text" } });
        if let Some(effects) = effects {
            plugin["effects"] = effects;
        }
        plugin
    };
    json!({
        "adapters": {},
        "credentials": {},
        "plugins": { "writes_ledger": plugin(Some(json!({ "writes": ["ledger"] }))), "waits_a_day": plugin(Some(json!({ "suspend": true }))), "says_nothing": plugin(None) }
    })
    .to_string()
}

const NAMED_PLUGINS: &str = "import { writesLedger, waitsADay, saysNothing } from plugins\n\n";

#[test]
fn a_plugin_as_an_extraction_s_stage_is_refused_and_no_entry_is_complete() {
    let catalog = named_plugins_catalog();
    for plugin in ["writesLedger", "waitsADay", "saysNothing"] {
        let stage = format!("found = extract from [t] through [{plugin}(t)] {{ summary: \"s\" }}");
        let source = format!("{NAMED_PLUGINS}function direct(t: <text>) {{\n  {stage}\n}}\n\nfunction aliased(t: <text>) {{\n  h = () => {{\n    {stage}\n  }}\n  g = h\n  g()\n}}\n");
        let answer = answer(&source, &catalog, true);
        // The refusal is the only error: the stage's plugin is known and fits.
        assert_eq!(error_codes(&answer), ["MOV_EXTRACT_KEYWORD_RETIRED", "MOV_EXTRACT_KEYWORD_RETIRED"], "{plugin}");
        let list = answer["functions"].as_array().unwrap();
        assert_eq!(list.len(), 2, "{plugin}: {list:?}");
        for f in list {
            assert_eq!(f["effects"]["complete"], json!(false), "{plugin}: {f}");
        }
    }
}

#[test]
fn a_plugin_named_as_a_value_counts_by_its_declared_effects() {
    let catalog = named_plugins_catalog();
    for (plugin, declared) in [
        ("writesLedger", Some(json!({ "suspends": false, "writes": ["ledger"], "links": [], "reads": [], "ai": false, "now": false, "fires": [], "complete": true }))),
        ("waitsADay", Some(json!({ "suspends": true, "writes": [], "links": [], "reads": [], "ai": false, "now": false, "fires": [], "complete": true }))),
        ("saysNothing", None),
    ] {
        let source = format!(
            "{NAMED_PLUGINS}function direct(t: <text>): <text> {{\n  f = {plugin}\n  return f(t)\n}}\n\nfunction mapped(xs: <text[]>) {{\n  s = map(xs, {plugin})\n}}\n\nfunction aliased(t: <text>): <text> {{\n  h = (u: <text>) => {{\n    f = {plugin}\n    return f(u)\n  }}\n  g = h\n  return g(t)\n}}\n"
        );
        let answer = answer(&source, &catalog, true);
        assert_eq!(error_codes(&answer), Vec::<String>::new(), "{plugin}");
        let list = answer["functions"].as_array().unwrap();
        assert_eq!(list.len(), 3, "{plugin}: {list:?}");
        for f in list {
            match &declared {
                Some(row) => assert_eq!(&f["effects"], row, "{plugin}: {f}"),
                None => assert_eq!(f["effects"]["complete"], json!(false), "{plugin}: {f}"),
            }
        }
    }
}

// Imports the review found untested.

#[test]
fn two_aliases_of_one_library_give_one_set_of_names() {
    let source = "import { note as one } from \"lib/a\"\nimport { note as two } from \"lib/a\"\n\nfunction go(t: <text>) {\n  one(t)\n  two(t)\n  fire one(t)\n  fire two(t)\n}\n";
    assert_eq!(effects(source, &libraries(), "go"), row(&["lib/a:crm"], &["lib/a:note"], true));
}

/// `lib/x` and `lib/y`, each connecting its own `crm` and declaring `note`.
fn twin_libraries() -> String {
    let library = |edge: &str| format!("import {{ `@lf/attio` as attio }} from adapters\nimport {{ acme }} from credentials\n\ncrm = connect attio using acme\n\nexport function note(t: <text>) {{\n  write crm-[:{edge}]-> {{ Name: t }}\n}}\n");
    with_files(&[("lib/x", &library("Companies")), ("lib/y", &library("People"))])
}

#[test]
fn the_same_function_name_in_two_libraries_is_two_functions() {
    let source = "import { note as xn } from \"lib/x\"\nimport { note as yn } from \"lib/y\"\n\nfunction go(t: <text>) {\n  xn(t)\n  yn(t)\n  fire xn(t)\n  fire yn(t)\n}\n";
    assert_eq!(effects(source, &twin_libraries(), "go"), row(&["lib/x:crm", "lib/y:crm"], &["lib/x:note", "lib/y:note"], true));
}

#[test]
fn a_library_that_imports_the_program_back_is_a_cycle_and_no_entry_is_complete() {
    // The program is saved as `main`; the library it imports imports `main`.
    let program = "import { c } from \"lib/c\"\n\nexport function go(t: <text>) {\n  c(t)\n}\n";
    let c = "import { go } from \"main\"\n\nexport function c(t: <text>) {\n  go(t)\n}\n";
    let catalog = with_files(&[("main", program), ("lib/c", c)]);
    let answer = answer(program, &catalog, true);
    assert!(error_codes(&answer).iter().any(|code| code == "MOV_IMPORT_CYCLE"), "{:?}", error_codes(&answer));
    for f in answer["functions"].as_array().unwrap() {
        assert_eq!(f["effects"]["complete"], json!(false), "{f}");
    }
}

#[test]
fn a_library_file_that_is_missing_is_an_error_and_no_entry_is_complete() {
    let source = "import { gone } from \"lib/missing\"\n\nfunction go(t: <text>) {\n  gone(t)\n}\n\nfunction other() {\n  return 1\n}\n";
    let answer = answer(source, &libraries(), true);
    assert!(error_codes(&answer).iter().any(|code| code == "MOV_IMPORT_FILE_UNRESOLVED"), "{:?}", error_codes(&answer));
    let list = answer["functions"].as_array().unwrap();
    assert_eq!(list.len(), 2, "{list:?}");
    for f in list {
        assert_eq!(f["effects"]["complete"], json!(false), "{f}");
    }
}

#[test]
fn a_call_three_files_deep_is_followed() {
    let p = "import { q } from \"lib/q\"\n\nexport function p(t: <text>) {\n  q(t)\n}\n";
    let q = "import { r } from \"lib/r\"\n\nexport function q(t: <text>) {\n  r(t)\n}\n";
    let catalog = with_files(&[("lib/p", p), ("lib/q", q), ("lib/r", LIB_B.replace("helper", "r").as_str())]);
    let source = "import { p } from \"lib/p\"\n\nfunction go(t: <text>) {\n  p(t)\n}\n";
    assert_eq!(effects(source, &catalog, "go"), row(&["lib/r:crm"], &[], true));
}

#[test]
fn a_wait_inside_an_imported_function_is_the_caller_s() {
    let library = "export function later() {\n  await sleep(1d)\n}\n";
    let catalog = with_files(&[("lib/w", library)]);
    let source = "import { later } from \"lib/w\"\n\nfunction go() {\n  later()\n}\n";
    assert_eq!(
        effects(source, &catalog, "go"),
        json!({ "suspends": true, "writes": [], "links": [], "reads": [], "ai": false, "now": false, "fires": [], "complete": true })
    );
}

#[test]
fn asking_for_the_list_changes_no_diagnostic_or_type_of_a_program_that_imports_two_libraries() {
    let catalog = with_files(&[("lib/a", LIB_A), ("lib/b", LIB_B), ("lib/w", "export function later(t: <text>): <text> {\n  await sleep(1d)\n  return t\n}\n")]);
    let sources = [
        "import { noted, deeper } from \"lib/a\"\nimport { later } from \"lib/w\"\n\nfunction go(t: <text>): <text> {\n  a = noted(t)\n  deeper(a)\n  f = later\n  return f(a)\n}\n\nfunction each(xs: <text[]>) {\n  s = map(xs, noted)\n  w = map(s, (x) => later(x))\n  return w\n}\n",
        // An error in the program: the answer carries diagnostics to compare.
        "import { noted } from \"lib/a\"\nimport { later } from \"lib/w\"\n\nfunction go(t: <text>) {\n  a = noted(t) + nowhere\n  b = later(a)\n}\n",
    ];
    for source in sources {
        let asked = |functions: bool| check_answer_json(source, &catalog, options(), Asked { functions, bindings: true, ..Asked::default() });
        let mut with = asked(true);
        assert!(with.get("functions").is_some(), "{source}");
        with.as_object_mut().unwrap().remove("functions");
        assert_eq!(with, asked(false), "{source}");
    }
}

