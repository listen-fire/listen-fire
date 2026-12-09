//! A waiting run's `fire` statements against the project's current text
//! (`fires_fit_json`): a run that waits on an old text starts a new run of
//! the function it fires on the current one, so a function gone or no
//! longer taking the run's values fails that fire. Each test builds the
//! request by hand: the run's saved texts, the places of the fires it can
//! still reach, and the current texts.
//!
//! `crm`: `Companies` → `Company` and `People` → `Person`; a connection
//! may be made with a `region`.

use movement_checker::fires_fit::fires_fit_json;
use serde_json::{Value as Json, json};

const ADAPTERS: &str = r#"{"crm":{"canFire":false,"constructionArgs":[{"name":"region","kind":"position","required":false}],"schemas":{"":{"positions":{
    "Company":{"properties":{"Name":"text","Stage":{"kind":"enum","options":["lead","won"],"open":{}}},"edges":{}},
    "Person":{"properties":{"Name":"text"},"edges":{}}},
    "collections":{"Companies":{"target":"Company"},"People":{"target":"Person"}},
    "writableRoots":{}}}}}"#;

/// Two lines, so a test's own text starts on line 3.
const HEAD: &str = "import { crm as crm_module } from adapters\nc = connect crm_module\n";

fn catalog(files: Json) -> Json {
    json!({ "adapters": serde_json::from_str::<Json>(ADAPTERS).unwrap(), "credentials": {}, "plugins": {}, "files": files })
}

fn with_head(text: &str) -> String {
    format!("{HEAD}{text}")
}

/// A fire at `at` in the run's root text.
fn at(line: usize, col: usize) -> Json {
    json!({ "at": [line, col] })
}

struct Waiting {
    source: String,
    files: Json,
    resume: Option<Json>,
    fires: Vec<Json>,
}

fn waiting(old: &str, fires: Vec<Json>) -> Waiting {
    Waiting { source: with_head(old), files: json!({}), resume: None, fires }
}

fn ask(waiting: Waiting, own: Option<&str>, current_files: Json) -> Json {
    let mut asked = json!({ "source": waiting.source, "files": waiting.files, "fires": waiting.fires });
    if let Some(resume) = waiting.resume {
        asked["resume"] = resume;
    }
    let request = json!({ "catalog": catalog(current_files), "own": own.map(with_head), "waiting": asked });
    let answer = fires_fit_json(&request.to_string());
    assert!(answer.get("error").is_none(), "{answer:#}");
    answer
}

fn findings(answer: &Json) -> &Vec<Json> {
    answer["findings"].as_array().unwrap_or_else(|| panic!("findings: {answer:#}"))
}

fn counts(answer: &Json) -> (u64, u64) {
    (answer["compared"].as_u64().unwrap(), answer["unjudged"].as_u64().unwrap())
}

fn message(finding: &Json) -> &str {
    finding["message"].as_str().unwrap()
}

const GO_FIRES_DECIDE: &str = "function Decide(d: <text>) { }\nfunction Go() {\n  fire Decide(\"x\")\n}\n";

#[test]
fn a_fire_whose_function_is_gone_is_missing() {
    let answer = ask(waiting(GO_FIRES_DECIDE, vec![at(5, 3)]), Some("function Go() { }\n"), json!({}));
    assert_eq!(counts(&answer), (1, 0), "{answer:#}");
    assert_eq!(
        findings(&answer),
        &vec![json!({
            "at": [5, 3],
            "function": "Decide",
            "fails": "MOVENG_FIRE_MISSING",
            "target": {},
            "message": "`Decide` is no longer declared in this file",
        })]
    );
    // The project no longer has the run's own file at all.
    let gone = ask(waiting(GO_FIRES_DECIDE, vec![at(5, 3)]), None, json!({}));
    assert_eq!(findings(&gone).len(), 1, "{gone:#}");
    assert_eq!(findings(&gone)[0]["fails"], "MOVENG_FIRE_MISSING");
    assert!(message(&findings(&gone)[0]).contains("`Decide`"), "{gone:#}");
}

#[test]
fn a_fire_whose_arguments_still_fit_gives_no_finding() {
    let answer = ask(waiting(GO_FIRES_DECIDE, vec![at(5, 3)]), Some(GO_FIRES_DECIDE), json!({}));
    assert_eq!((findings(&answer).len(), counts(&answer)), (0, (1, 0)), "{answer:#}");
    // Moved and re-ordered around, still taking text.
    let moved = "function Go() {\n  x = 1\n}\n\nfunction Decide(d: <text>) {\n  y = d\n}\n";
    let answer = ask(waiting(GO_FIRES_DECIDE, vec![at(5, 3)]), Some(moved), json!({}));
    assert_eq!((findings(&answer).len(), counts(&answer)), (0, (1, 0)), "{answer:#}");
}

/// A run of `Go` holding `a` (typed `<A>` by the old text) fires
/// `Decide(a)`; `now` is the current text.
const FIRES_A: &str = "function Decide(x: <A>) { }\nfunction Go(a: <A>) {\n  fire Decide(a)\n}\n";

fn fires_a(old_type: &str, now_type: &str) -> Json {
    let old = format!("type A = <{old_type}>\n{FIRES_A}");
    let now = format!("type A = <{now_type}>\nfunction Decide(x: <A>) {{ }}\n");
    ask(waiting(&old, vec![at(6, 3)]), Some(&now), json!({}))
}

#[test]
fn a_widened_parameter_still_fits() {
    let answer = fires_a("\"a\" | \"b\"", "\"a\" | \"b\" | \"c\"");
    assert_eq!((findings(&answer).len(), counts(&answer)), (0, (1, 0)), "{answer:#}");
}

#[test]
fn reordered_options_still_fit() {
    let answer = fires_a("\"a\" | \"b\"", "\"b\" | \"a\"");
    assert_eq!((findings(&answer).len(), counts(&answer)), (0, (1, 0)), "{answer:#}");
}

#[test]
fn a_narrowed_parameter_is_a_misfit_naming_the_value_no_longer_taken() {
    let old = "type A = <\"yes\" | \"no\" | \"maybe\">\nfunction Decide(deal: <text>, answer: <A>) { }\nfunction Go(a: <A>) {\n  fire Decide(\"d\", a)\n}\n";
    let now = "type A = <\"yes\" | \"no\">\nfunction Decide(deal: <text>, answer: <A>) { }\n";
    let answer = ask(waiting(old, vec![at(6, 3)]), Some(now), json!({}));
    assert_eq!(counts(&answer), (1, 0), "{answer:#}");
    let found = findings(&answer);
    assert_eq!(found.len(), 1, "{answer:#}");
    let finding = &found[0];
    assert_eq!(
        (&finding["fails"], &finding["function"], &finding["parameter"], &finding["argument"], &finding["target"], &finding["at"]),
        (&json!("MOVENG_FIRE_MISFIT"), &json!("Decide"), &json!("answer"), &json!(2), &json!({ "at": [4, 1] }), &json!([6, 3])),
        "{answer:#}"
    );
    assert_eq!(message(finding), "argument 2 can be `\"maybe\"`, which the parameter `answer` of `Decide` no longer takes (it takes `\"yes\" | \"no\"`)");
    // A literal is the one value it is: one still taken fits.
    let literal = "type A = <\"yes\" | \"no\" | \"maybe\">\nfunction Decide(answer: <A>) { }\nfunction Go() {\n  fire Decide(\"yes\")\n}\n";
    let answer = ask(waiting(literal, vec![at(6, 3)]), Some("type A = <\"yes\" | \"no\">\nfunction Decide(answer: <A>) { }\n"), json!({}));
    assert_eq!((findings(&answer).len(), counts(&answer)), (0, (1, 0)), "{answer:#}");
    // A kind the parameter no longer takes is named as a kind.
    let answer = ask(waiting(GO_FIRES_DECIDE, vec![at(5, 3)]), Some("function Decide(d: <number>) { }\n"), json!({}));
    assert_eq!(findings(&answer).len(), 1, "{answer:#}");
    assert_eq!(message(&findings(&answer)[0]), "argument 1 can be `\"x\"`, which the parameter `d` of `Decide` no longer takes (it takes `number`)");
}

#[test]
fn a_list_of_options_follows_the_same_rule() {
    let old = "type A = <\"a\" | \"b\">\nfunction Decide(xs: <A[]>) { }\nfunction Go(xs: <A[]>) {\n  fire Decide(xs)\n}\n";
    let now = |options: &str| format!("type A = <{options}>\nfunction Decide(xs: <A[]>) {{ }}\n");
    let widened = ask(waiting(old, vec![at(6, 3)]), Some(&now("\"b\" | \"a\" | \"c\"")), json!({}));
    assert_eq!((findings(&widened).len(), counts(&widened)), (0, (1, 0)), "{widened:#}");
    let narrowed = ask(waiting(old, vec![at(6, 3)]), Some(&now("\"a\" | \"c\"")), json!({}));
    let found = findings(&narrowed);
    assert_eq!((found.len(), counts(&narrowed)), (1, (1, 0)), "{narrowed:#}");
    assert!(message(&found[0]).contains("\"b\""), "{}", message(&found[0]));
}

#[test]
fn text_and_date_are_one_kind_at_a_fire() {
    for (was, is) in [("text", "date"), ("date", "text"), ("datetime", "date"), ("text", "datetime")] {
        let old = format!("function Decide(d: <{was}>) {{ }}\nfunction Go(t: <{was}>) {{\n  fire Decide(t)\n}}\n");
        let now = format!("function Decide(d: <{is}>) {{ }}\n");
        let answer = ask(waiting(&old, vec![at(5, 3)]), Some(&now), json!({}));
        assert_eq!((findings(&answer).len(), counts(&answer)), (0, (1, 0)), "{was} → {is}: {answer:#}");
    }
}

#[test]
fn a_brand_added_to_a_parameter_is_judged_by_its_base() {
    let now = "function Decide(d: <text & Brand<\"claim:email/address\">>) { }\n";
    let answer = ask(waiting(GO_FIRES_DECIDE, vec![at(5, 3)]), Some(now), json!({}));
    assert_eq!((findings(&answer).len(), counts(&answer)), (0, (1, 0)), "{answer:#}");
}

#[test]
fn a_warning_is_never_a_finding() {
    // `Stage` is an open option set: a run may hold a value the list does
    // not know, which the call check only warns of.
    let old = "function Decide(s: <text>) { }\nfunction Go() {\n  c-[co:Companies]-> {\n    fire Decide(co.Stage)\n  }\n}\n";
    let answer = ask(waiting(old, vec![at(6, 5)]), Some("function Decide(s: <text>) { }\n"), json!({}));
    assert_eq!((findings(&answer).len(), counts(&answer)), (0, (1, 0)), "{answer:#}");
    // Every listed value still taken, and what else the run may hold not
    // known: neither a finding nor a fit.
    let listed = "type S = <\"won\" | \"lead\">\nfunction Decide(s: <S>) { }\n";
    let answer = ask(waiting(old, vec![at(6, 5)]), Some(listed), json!({}));
    assert_eq!((findings(&answer).len(), counts(&answer)), (0, (0, 1)), "{answer:#}");
    // A listed value no longer taken is a finding.
    let narrowed = "type S = <\"lead\">\nfunction Decide(s: <S>) { }\n";
    let answer = ask(waiting(old, vec![at(6, 5)]), Some(narrowed), json!({}));
    assert_eq!(findings(&answer).len(), 1, "{answer:#}");
    assert!(message(&findings(&answer)[0]).contains("`\"won\"`"), "{answer:#}");
}

#[test]
fn a_changed_argument_count_is_a_misfit() {
    let old = "function Decide(d: <text>, e: <text>) { }\nfunction Go() {\n  fire Decide(\"x\", \"y\")\n}\n";
    let answer = ask(waiting(old, vec![at(5, 3)]), Some("function Decide(d: <text>) { }\n"), json!({}));
    let found = findings(&answer);
    assert_eq!(found.len(), 1, "{answer:#}");
    assert_eq!(found[0]["fails"], "MOVENG_FIRE_MISFIT");
    assert_eq!(found[0]["target"], json!({ "at": [3, 1] }));
    assert!(found[0].get("parameter").is_none() && found[0].get("argument").is_none(), "{answer:#}");
    assert_eq!(message(&found[0]), "`Decide` takes 1 argument, and this fire passes 2");
}

#[test]
fn a_record_of_another_record_type_is_a_misfit() {
    let old = "function Decide(co: <c-[:Companies]->>) { }\nfunction Go() {\n  c-[co:Companies]-> {\n    fire Decide(co)\n  }\n}\n";
    let same = ask(waiting(old, vec![at(6, 5)]), Some(old), json!({}));
    assert_eq!((findings(&same).len(), counts(&same)), (0, (1, 0)), "{same:#}");
    let now = "function Decide(p: <c-[:People]->>) { }\n";
    let answer = ask(waiting(old, vec![at(6, 5)]), Some(now), json!({}));
    let found = findings(&answer);
    assert_eq!(found.len(), 1, "{answer:#}");
    assert_eq!((&found[0]["fails"], &found[0]["parameter"], &found[0]["argument"]), (&json!("MOVENG_FIRE_MISFIT"), &json!("p"), &json!(1)), "{answer:#}");
    let said = message(&found[0]);
    assert!(said.contains("Company") && said.contains("Person") && said.contains("`p`"), "{said}");
}

const LIBRARY: &str = "export function settle(d: <text>) { }\nfunction note(n: <text>) { }\nexport function intake(name: <text>) {\n  fire note(name)\n}\n";
const IMPORTS_SETTLE: &str = "import { settle } from \"lib/decide\"\nfunction Go() {\n  fire settle(\"x\")\n}\n";

fn library_waiting(fires: Vec<Json>) -> Waiting {
    Waiting { files: json!({ "lib/decide": { "source": LIBRARY } }), ..waiting(IMPORTS_SETTLE, fires) }
}

#[test]
fn a_fire_into_a_library_is_compared_against_the_librarys_current_text() {
    let fires = vec![at(5, 3), json!({ "file": "lib/decide", "at": [4, 3] })];
    let same = ask(library_waiting(fires.clone()), Some(IMPORTS_SETTLE), json!({ "lib/decide": { "source": LIBRARY } }));
    assert_eq!((findings(&same).len(), counts(&same)), (0, (2, 0)), "a file fires its own unexported function: {same:#}");

    let changed = LIBRARY.replace("settle(d: <text>)", "settle(d: <number>)").replace("note(n: <text>)", "note(n: <number>)");
    let answer = ask(library_waiting(fires), Some(IMPORTS_SETTLE), json!({ "lib/decide": { "source": changed } }));
    let found = findings(&answer);
    assert_eq!(found.len(), 2, "{answer:#}");
    assert_eq!(
        (&found[0]["at"], found[0].get("file"), &found[0]["function"], &found[0]["target"], &found[0]["parameter"]),
        (&json!([5, 3]), None, &json!("settle"), &json!({ "file": "lib/decide", "at": [1, 1] }), &json!("d")),
        "{answer:#}"
    );
    assert_eq!(
        (&found[1]["at"], &found[1]["file"], &found[1]["function"], &found[1]["target"]),
        (&json!([4, 3]), &json!("lib/decide"), &json!("note"), &json!({ "file": "lib/decide", "at": [2, 1] })),
        "{answer:#}"
    );

    // The library is no longer in the project.
    let gone = ask(library_waiting(vec![at(5, 3)]), Some(IMPORTS_SETTLE), json!({}));
    assert_eq!(findings(&gone).len(), 1, "{gone:#}");
    assert_eq!((&findings(&gone)[0]["fails"], &findings(&gone)[0]["target"]), (&json!("MOVENG_FIRE_MISSING"), &json!({ "file": "lib/decide" })));
}

#[test]
fn a_library_function_no_longer_exported_is_missing() {
    let unexported = LIBRARY.replace("export function settle", "function settle");
    let answer = ask(library_waiting(vec![at(5, 3)]), Some(IMPORTS_SETTLE), json!({ "lib/decide": { "source": unexported } }));
    let found = findings(&answer);
    assert_eq!(found.len(), 1, "{answer:#}");
    assert_eq!((&found[0]["fails"], &found[0]["target"]), (&json!("MOVENG_FIRE_MISSING"), &json!({ "file": "lib/decide", "at": [1, 1] })), "{answer:#}");
    assert!(message(&found[0]).contains("`settle`") && message(&found[0]).contains("export"), "{}", message(&found[0]));
}

#[test]
fn a_fire_not_asked_about_is_not_compared() {
    let old = "function Decide(d: <text>) { }\nfunction Go() {\n  fire Decide(\"x\")\n  fire Decide(\"y\")\n}\n";
    let answer = ask(waiting(old, vec![at(6, 3)]), Some("function Go() { }\n"), json!({}));
    assert_eq!(counts(&answer), (1, 0), "{answer:#}");
    assert_eq!(findings(&answer).iter().map(|f| f["at"].clone()).collect::<Vec<_>>(), [json!([6, 3])]);
    let none = ask(waiting(old, vec![]), Some("function Go() { }\n"), json!({}));
    assert_eq!((findings(&none).len(), counts(&none)), (0, (0, 0)), "{none:#}");
}

#[test]
fn a_held_value_is_compared_with_its_saved_type() {
    let text = "type A = <\"yes\" | \"no\">\nfunction Decide(answer: <A>) { }\nfunction Go(a: <A>) {\n  b = a\n  fire Decide(b)\n}\n";
    let today = ask(waiting(text, vec![at(7, 3)]), Some(text), json!({}));
    assert_eq!((findings(&today).len(), counts(&today)), (0, (1, 0)), "{today:#}");
    let saved = json!({ "field": { "kind": "enum", "options": ["yes", "no", "maybe"] } });
    let held = Waiting {
        resume: Some(json!({ "past": [{ "at": [6, 3] }], "held": [{ "at": [6, 3], "name": "b", "types": [saved] }] })),
        ..waiting(text, vec![at(7, 3)])
    };
    let answer = ask(held, Some(text), json!({}));
    let found = findings(&answer);
    assert_eq!(found.len(), 1, "{answer:#}");
    assert_eq!((&found[0]["fails"], &found[0]["parameter"]), (&json!("MOVENG_FIRE_MISFIT"), &json!("answer")));
    assert!(message(&found[0]).contains("\"maybe\""), "{}", message(&found[0]));
}

#[test]
fn a_narrower_held_value_still_fits() {
    let text = "type A = <\"yes\" | \"no\" | \"maybe\">\nfunction Decide(answer: <A>) { }\nfunction Go(a: <A>) {\n  b = a\n  fire Decide(b)\n}\n";
    let saved = json!({ "field": { "kind": "enum", "options": ["no", "yes"] } });
    let held = Waiting {
        resume: Some(json!({ "past": [{ "at": [6, 3] }], "held": [{ "at": [6, 3], "name": "b", "types": [saved] }] })),
        ..waiting(text, vec![at(7, 3)])
    };
    let answer = ask(held, Some(text), json!({}));
    assert_eq!((findings(&answer).len(), counts(&answer)), (0, (1, 0)), "{answer:#}");
}

const DECIDES_ON_A_COMPANY: &str = "function Decide(co: <c-[:Companies]->>) { }\n";

#[test]
fn a_node_the_run_built_handed_to_a_system_record_parameter_is_a_misfit() {
    let old = "function Decide(co: <c-[:Companies]->>) { }\nfunction Go() {\n  fire Decide(node { Name: \"x\" })\n}\n";
    let answer = ask(waiting(old, vec![at(5, 3)]), Some(DECIDES_ON_A_COMPANY), json!({}));
    assert_eq!(counts(&answer), (1, 0), "{answer:#}");
    let found = findings(&answer);
    assert_eq!(found.len(), 1, "{answer:#}");
    assert_eq!((&found[0]["fails"], &found[0]["parameter"]), (&json!("MOVENG_FIRE_MISFIT"), &json!("co")), "{answer:#}");
    assert!(message(&found[0]).contains("node the run built"), "{answer:#}");
}

/// A `<Deal>` parameter may hold a system's record that stands for the
/// node (the engine's own judgement of a fire into `Go`), and that record
/// fits a record parameter of its system; or the node's own data, which
/// does not. Which, the types do not say.
#[test]
fn a_declared_nodes_record_handed_to_a_system_record_parameter_is_unjudged() {
    let old = "node Deal {\n  Name: <text>\n}\nfunction Decide(co: <c-[:Companies]->>) { }\nfunction Go(d: <Deal>) {\n  fire Decide(d)\n}\n";
    let answer = ask(waiting(old, vec![at(8, 3)]), Some(DECIDES_ON_A_COMPANY), json!({}));
    assert_eq!((findings(&answer).len(), counts(&answer)), (0, (0, 1)), "{answer:#}");
}

#[test]
fn a_dry_run_is_no_part_of_a_systems_address() {
    let text = |connect: &str| format!("d = connect crm_module {connect}\nfunction Decide(co: <d-[:Companies]->>) {{ }}\nfunction Go() {{\n  d-[co:Companies]-> {{\n    fire Decide(co)\n  }}\n}}\n");
    let old = text("{ region: \"eu\", dry_run: true }");
    let now = "d = connect crm_module { region: \"eu\" }\nfunction Decide(co: <d-[:Companies]->>) { }\n".to_string();
    let answer = ask(waiting(&old, vec![at(7, 5)]), Some(&now), json!({}));
    assert_eq!((findings(&answer).len(), counts(&answer)), (0, (1, 0)), "{answer:#}");
    // Another region is another system.
    let elsewhere = now.replace("\"eu\"", "\"us\"");
    let answer = ask(waiting(&old, vec![at(7, 5)]), Some(&elsewhere), json!({}));
    assert_eq!(findings(&answer).len(), 1, "{answer:#}");
}

#[test]
fn an_untyped_parameter_and_an_unresolved_one_are_told_apart() {
    let untyped = ask(waiting(GO_FIRES_DECIDE, vec![at(5, 3)]), Some("function Decide(d) { }\n"), json!({}));
    assert_eq!(findings(&untyped).len(), 1, "{untyped:#}");
    assert!(message(&findings(&untyped)[0]).contains("has no type"), "{untyped:#}");
    let unresolved = ask(waiting(GO_FIRES_DECIDE, vec![at(5, 3)]), Some("function Decide(d: <Nosuch>) { }\n"), json!({}));
    assert_eq!((findings(&unresolved).len(), counts(&unresolved)), (0, (0, 1)), "{unresolved:#}");
}

#[test]
fn a_record_of_a_system_with_no_address_is_unjudged_not_a_misfit() {
    let text = "region = \"eu\"\nd = connect crm_module { region: region }\nfunction Decide(co: <d-[:Companies]->>) { }\nfunction Go() {\n  d-[co:Companies]-> {\n    fire Decide(co)\n  }\n}\n";
    let answer = ask(waiting(text, vec![at(8, 5)]), Some(text), json!({}));
    assert_eq!((findings(&answer).len(), counts(&answer)), (0, (0, 1)), "{answer:#}");
    // The same text with the system's address written as a literal compares.
    let addressed = text.replace("{ region: region }", "{ region: \"eu\" }");
    let answer = ask(waiting(&addressed, vec![at(8, 5)]), Some(&addressed), json!({}));
    assert_eq!((findings(&answer).len(), counts(&answer)), (0, (1, 0)), "{answer:#}");
}

#[test]
fn an_old_text_that_no_longer_checks_still_reports_its_fires() {
    let old = "function Broken() {\n  x = nosuch\n}\nfunction Decide(d: <text>) { }\nfunction Go() {\n  fire Decide(\"x\")\n  fire Decide(alsonosuch)\n}\n";
    let now = "function Decide(d: <number>) { }\n";
    let answer = ask(waiting(old, vec![at(8, 3), at(9, 3)]), Some(now), json!({}));
    assert_eq!(counts(&answer), (1, 1), "{answer:#}");
    let found = findings(&answer);
    assert_eq!(found.len(), 1, "{answer:#}");
    assert_eq!((&found[0]["at"], &found[0]["fails"]), (&json!([8, 3]), &json!("MOVENG_FIRE_MISFIT")), "{answer:#}");
    // A function gone is gone whatever its arguments were.
    let gone = ask(waiting(old, vec![at(8, 3), at(9, 3)]), Some("function Go() { }\n"), json!({}));
    assert_eq!((findings(&gone).len(), counts(&gone)), (2, (2, 0)), "{gone:#}");
}

#[test]
fn malformed_waiting_files_are_named_in_the_error() {
    let request = json!({ "catalog": catalog(json!({})), "own": null, "waiting": { "source": "", "files": { "lib/x": 3 }, "fires": [] } });
    let answer = fires_fit_json(&request.to_string());
    let said = answer["error"]["message"].as_str().unwrap_or_else(|| panic!("{answer:#}"));
    assert!(said.contains("waiting.files") && said.contains("lib/x"), "{said}");
}

#[test]
fn a_request_that_does_not_read_is_refused() {
    let answer = fires_fit_json("{\"catalog\": 1}");
    assert!(answer["error"]["message"].as_str().is_some_and(|m| !m.is_empty()), "{answer:#}");
}
