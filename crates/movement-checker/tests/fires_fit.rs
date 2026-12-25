//! A waiting run's `fire` statements against the project's current text
//! (`fires_fit_json`): a run that waits on an old text starts a new run of
//! the function it fires on the current one, so a function gone or no
//! longer taking the run's values fails that fire. Each test builds the
//! request by hand: the run's saved texts, the places of the fires it can
//! still reach, and the current texts.
//!
//! `crm`: `Companies` → `Company` and `People` → `Person`; a connection
//! may be made with a `region`. `pipeline`: `Deals`, whose `Stage` is a
//! choice of "Won" or "Lost" (and `Phase` the same, open), `Bases` whose
//! records lead to them, and `Ops`, a type only written to.

use movement_checker::fires_fit::fires_fit_json;
use serde_json::{Value as Json, json};

const ADAPTERS: &str = r#"{"crm":{"canFire":false,"constructionArgs":[{"name":"region","kind":"position","required":false}],"schemas":{"":{"positions":{
    "Company":{"properties":{"Name":"text","Stage":{"kind":"enum","options":["lead","won"],"open":{}}},"edges":{}},
    "Person":{"properties":{"Name":"text"},"edges":{}}},
    "collections":{"Companies":{"target":"Company"},"People":{"target":"Person"}},
    "writableRoots":{}}}},
    "keyed":{"canFire":false,"constructionArgs":[{"name":"key","kind":"credential","required":false}],"schemas":{
    "true":{"positions":{"Company":{"properties":{"Name":"text"},"edges":{}}},"collections":{"Companies":{"target":"Company"}},"writableRoots":{}},
    "false":{"positions":{"Company":{"properties":{"Name":"text"},"edges":{}}},"collections":{"Companies":{"target":"Company"}},"writableRoots":{}}}},
    "pipeline":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
    "Base":{"properties":{"Name":"text"},"edges":{"Deals":{"target":"tblB"}}},
    "tblB":{"properties":{"Name":"text","Stage":{"kind":"enum","options":["Won","Lost"]},"Phase":{"kind":"enum","options":["Won","Lost"],"open":{}}},"edges":{},"displayName":"Deals"}},
    "collections":{"Bases":{"target":"Base"},"Deals":{"target":"tblB"}},
    "writableRoots":{"Ops":{"fields":{"Note":"text"},"requiredFields":[],"resultShape":{"externalId":"text"}}}}}}}"#;

/// Two lines, so a test's own text starts on line 3.
const HEAD: &str = "import { crm as crm_module, keyed as keyed_module } from adapters\nc = connect crm_module\n";

fn catalog(files: Json) -> Json {
    json!({ "adapters": serde_json::from_str::<Json>(ADAPTERS).unwrap(), "credentials": {"true": {"adapters": ["keyed"]}, "false": {"adapters": ["keyed"]}}, "plugins": {}, "files": files })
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
        assert_eq!((findings(&answer).len(), counts(&answer), unchanged(&answer)), (0, (1, 0), 1), "{was} → {is}: {answer:#}");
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

/// A parameter the current text adds as optional is left out by an old
/// fire, as a call may leave it out; too many is still a misfit.
#[test]
fn a_fire_may_leave_out_an_optional_last_parameter() {
    let added = "function Decide(d: <text>, note?: <text>) { }\n";
    let answer = ask(waiting(GO_FIRES_DECIDE, vec![at(5, 3)]), Some(added), json!({}));
    assert_eq!(findings(&answer).len(), 0, "{answer:#}");
    let old = "function Decide(d: <text>, e: <text>, f: <text>) { }\nfunction Go() {\n  fire Decide(\"x\", \"y\", \"z\")\n}\n";
    let answer = ask(waiting(old, vec![at(5, 3)]), Some(added), json!({}));
    assert_eq!(findings(&answer).iter().map(message).collect::<Vec<_>>(), ["`Decide` takes 1 or 2 arguments, and this fire passes 3"], "{answer:#}");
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

/// A fired record written inline (`only(…)`) is judged as one held in a
/// name is: the one record an argument hands over (0.17).
#[test]
fn a_fired_record_written_inline_is_judged() {
    let old = "function Decide(co: <c-[:Companies]-> | null>) { }\nfunction Go() {\n  fire Decide(only(c-[:Companies]->))\n}\n";
    let same = ask(waiting(old, vec![at(5, 3)]), Some(old), json!({}));
    assert_eq!((findings(&same).len(), counts(&same)), (0, (1, 0)), "{same:#}");
    let now = "function Decide(p: <c-[:People]-> | null>) { }\n";
    let answer = ask(waiting(old, vec![at(5, 3)]), Some(now), json!({}));
    let found = findings(&answer);
    assert_eq!(found.len(), 1, "{answer:#}");
    assert_eq!(&found[0]["fails"], &json!("MOVENG_FIRE_MISFIT"), "{answer:#}");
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
    // `A` changed (a function left alone is not judged at all).
    let now = text.replace("<\"yes\" | \"no\">", "<\"yes\" | \"no\" | \"perhaps\">");
    let answer = ask(held, Some(&now), json!({}));
    let found = findings(&answer);
    assert_eq!(found.len(), 1, "{answer:#}");
    assert_eq!((&found[0]["fails"], &found[0]["parameter"]), (&json!("MOVENG_FIRE_MISFIT"), &json!("answer")));
    assert!(message(&found[0]).contains("\"maybe\""), "{}", message(&found[0]));
}

/// One request, with and without its `resume`: the held value's freshly
/// derived type fits the current `Decide`, its saved type does not.
#[test]
fn the_resume_member_changes_the_verdict() {
    let text = "type A = <\"yes\" | \"no\">\nfunction Decide(answer: <A>) { }\nfunction Go(a: <A>) {\n  b = a\n  fire Decide(b)\n}\n";
    let now = text.replace("<\"yes\" | \"no\">", "<\"yes\" | \"no\" | \"perhaps\">");
    let fresh = ask(waiting(text, vec![at(7, 3)]), Some(&now), json!({}));
    assert_eq!((findings(&fresh).len(), counts(&fresh)), (0, (1, 0)), "{fresh:#}");
    let saved = json!({ "field": { "kind": "enum", "options": ["yes", "no", "maybe"] } });
    let held = Waiting {
        resume: Some(json!({ "past": [{ "at": [6, 3] }], "held": [{ "at": [6, 3], "name": "b", "types": [saved] }] })),
        ..waiting(text, vec![at(7, 3)])
    };
    let answer = ask(held, Some(&now), json!({}));
    assert_eq!((findings(&answer).len(), counts(&answer)), (1, (1, 0)), "{answer:#}");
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

/// `Decide` now takes a Company of another system than `c`'s.
const DECIDES_ON_A_COMPANY: &str = "e = connect crm_module { region: \"eu\" }\nfunction Decide(co: <e-[:Companies]->>) { }\n";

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

// ── what the engine's judgement does, arm by arm ──

/// A run of `Go` holding `v` (typed `<was>`) fires `Decide(v)`; the
/// current `Decide` takes `<is>`. `types` are declared in both texts.
fn hands(types: &str, was: &str, is: &str) -> Json {
    let old = format!("{types}function Decide(d: <{was}>) {{ }}\nfunction Go(v: <{was}>) {{\n  fire Decide(v)\n}}\n");
    let now = format!("{types}function Decide(d: <{is}>) {{ }}\n");
    let line = types.matches('\n').count() + 5;
    ask(waiting(&old, vec![at(line, 3)]), Some(&now), json!({}))
}

/// (findings, compared, unjudged)
fn verdict(answer: &Json) -> (usize, u64, u64) {
    let (compared, unjudged) = counts(answer);
    (findings(answer).len(), compared, unjudged)
}

const FITS: (usize, u64, u64) = (0, 1, 0);
const REFUSED: (usize, u64, u64) = (1, 1, 0);
const UNJUDGED: (usize, u64, u64) = (0, 0, 1);

#[test]
fn an_object_parameter_is_judged_key_by_key() {
    // fire.rs `object_misfit`: a key left out is judged as null (540),
    // which only `json` takes (477).
    let answer = hands("", "{a: text}", "{a: text, b: number}");
    assert_eq!(verdict(&answer), REFUSED, "{answer:#}");
    assert!(message(&findings(&answer)[0]).contains("`b`"), "{answer:#}");
    // 539: a key left out where it may be.
    assert_eq!(verdict(&hands("", "{a: text}", "{a: text, b?: number}")), FITS);
    // A key that may be absent where it must be present: null at 540.
    assert_eq!(verdict(&hands("", "{a: text, b?: number}", "{a: text, b: number}")), REFUSED);
    // 539: null where the key is optional.
    assert_eq!(verdict(&hands("", "{a: text, b?: number}", "{a: text, b?: number}")), FITS);
    let old = "function Decide(d: <{a: text, b?: number}>) { }\nfunction Go() {\n  fire Decide({ a: \"x\", b: null })\n}\n";
    let answer = ask(waiting(old, vec![at(5, 3)]), Some(old), json!({}));
    assert_eq!(verdict(&answer), FITS, "{answer:#}");
    // Keys the parameter does not declare are not read (535-544).
    assert_eq!(verdict(&hands("", "{a: text, z: boolean}", "{a: text}")), FITS);
}

#[test]
fn a_map_with_no_known_keys_against_a_required_key_is_unjudged() {
    // fire.rs 540: whether the map holds `a`, its type does not say.
    let text = |param: &str| format!("function Decide(d: <{param}>) {{ }}\nfunction Go(xs: <text[]>) {{\n  m = List.keyBy(xs, (s) => s)\n  fire Decide(m)\n}}\n");
    let old = text("{a: text}");
    let answer = ask(waiting(&old, vec![at(6, 3)]), Some(&text("{a: text, z?: text}")), json!({}));
    assert_eq!(verdict(&answer), UNJUDGED, "{answer:#}");
    // 539, 541: every key optional, each value judged.
    let optional = text("{a?: text}");
    let answer = ask(waiting(&old, vec![at(6, 3)]), Some(&optional), json!({}));
    assert_eq!(verdict(&answer), FITS, "{answer:#}");
    let numbers = text("{a?: number}");
    let answer = ask(waiting(&old, vec![at(6, 3)]), Some(&numbers), json!({}));
    assert_eq!(verdict(&answer), REFUSED, "{answer:#}");
}

#[test]
fn json_takes_any_data_and_no_file_or_systems_record() {
    // listen_landing.rs `ValueKind::fits` 81: `Any` takes every value.
    for was in ["text", "number", "{a: text, b?: number}", "number[]", "json"] {
        assert_eq!(verdict(&hands("", was, "json")), FITS, "{was}");
    }
    // fire.rs 530: a file is no data.
    assert_eq!(verdict(&hands("", "file", "json")), REFUSED);
    // 530: a system's record meets no value type.
    let old = "function Decide(co: <c-[:Companies]->>) { }\nfunction Go() {\n  c-[co:Companies]-> {\n    fire Decide(co)\n  }\n}\n";
    for now in ["function Decide(co: <json>) { }\n", "function Decide(co: <{Name: text}>) { }\n"] {
        let answer = ask(waiting(old, vec![at(6, 5)]), Some(now), json!({}));
        assert_eq!(verdict(&answer), REFUSED, "{now}: {answer:#}");
    }
}

#[test]
fn a_file_parameter_takes_only_a_file() {
    // fire.rs 480: only a file fits; data falls to 530.
    assert_eq!(verdict(&hands("", "file", "file")), FITS);
    assert_eq!(verdict(&hands("", "text", "file")), REFUSED);
    assert_eq!(verdict(&hands("", "file", "text")), REFUSED);
}

#[test]
fn a_tuple_is_judged_item_by_item() {
    // fire.rs 523: each item of the list that arrives judged on its own. A
    // parameter is never a tuple, so a tuple meets only a list, which has
    // no length to mismatch.
    let text = |param: &str, items: &str| format!("function Decide(d: <{param}>) {{ }}\nfunction Go() {{\n  fire Decide([{items}])\n}}\n");
    let old = text("json", "\"x\", 1");
    let answer = ask(waiting(&old, vec![at(5, 3)]), Some(&text("text[]", "")), json!({}));
    assert_eq!(verdict(&answer), REFUSED, "{answer:#}");
    assert!(message(&findings(&answer)[0]).contains("a list holding a number"), "{answer:#}");
    let old = text("json", "\"x\", \"y\"");
    let answer = ask(waiting(&old, vec![at(5, 3)]), Some(&text("text[]", "")), json!({}));
    assert_eq!(verdict(&answer), FITS, "{answer:#}");
}

// ── a node the run built, handed to a declared node ──

/// `fire Decide(node { Name: "x" })`, `Decide` taking a `<Deal>` declared
/// `node Deal { Name: <text> }`; `deal` is the current declaration's body.
fn a_built_node_meets(deal: &str) -> Json {
    let old = "node Deal {\n  Name: <text>\n}\nfunction Decide(d: <Deal>) { }\nfunction Go() {\n  fire Decide(node { Name: \"x\" })\n}\n";
    let now = format!("node Deal {{\n{deal}}}\nfunction Decide(d: <Deal>) {{ }}\n");
    ask(waiting(old, vec![at(8, 3)]), Some(&now), json!({}))
}

// The engine sends a node the run built as its fields (fire.rs 569), and
// judges them against a declared node only by kind (listen_landing.rs
// `PayloadNode::misfits` 115-137, `ValueKind::of` 60-67).

#[test]
fn a_node_the_run_built_meets_a_node_that_gained_an_optional_field() {
    // 123: a nullable field may be missing.
    let answer = a_built_node_meets("  Name: <text>\n  Amount: <number | null>\n");
    assert_eq!(verdict(&answer), FITS, "{answer:#}");
}

#[test]
fn a_node_the_run_built_meets_a_node_whose_field_went_from_text_to_date() {
    // 62: text, date and datetime are one kind.
    // (With a field that may be missing added, so that the node changed.)
    let answer = a_built_node_meets("  Name: <date>\n  Note: <text | null>\n");
    assert_eq!((verdict(&answer), unchanged(&answer)), (FITS, 0), "{answer:#}");
    // Alone, the node still changed (a record of a system would be held to the
    // exact field types), so it is judged, and the built node fits by kind.
    let answer = a_built_node_meets("  Name: <date>\n");
    assert_eq!((verdict(&answer), unchanged(&answer)), (FITS, 0), "{answer:#}");
}

#[test]
fn a_node_the_run_built_meets_a_node_that_gained_a_brand_on_a_field() {
    // A node's field cannot be written with a brand: the current text does
    // not parse, so neither the engine nor the comparison finds `Decide`.
    let answer = a_built_node_meets("  Name: <text & Brand<\"claim:email/address\">>\n");
    assert_eq!(findings(&answer)[0]["fails"], "MOVENG_FIRE_MISSING", "{answer:#}");
    // The nearest case: listen_landing.rs 65, a field's type the kinds do
    // not name takes any value, as a brand's would.
    for any in ["json", "file"] {
        let answer = a_built_node_meets(&format!("  Name: <{any}>\n"));
        assert_eq!((verdict(&answer), unchanged(&answer)), (FITS, 0), "{any}: {answer:#}");
    }
}

#[test]
fn a_node_the_run_built_meets_a_node_that_gained_a_required_field() {
    // 124: a field that is not nullable and is missing.
    let answer = a_built_node_meets("  Name: <text>\n  Amount: <number>\n");
    assert_eq!(verdict(&answer), REFUSED, "{answer:#}");
    assert!(message(&findings(&answer)[0]).contains("`Amount`"), "{answer:#}");
}

#[test]
fn a_node_the_run_built_meets_a_node_whose_field_changed_kind() {
    // 125: a field of another kind.
    let answer = a_built_node_meets("  Name: <number>\n");
    assert_eq!(verdict(&answer), REFUSED, "{answer:#}");
    assert!(message(&findings(&answer)[0]).contains("`Name`"), "{answer:#}");
}

#[test]
fn a_shaped_value_meets_a_declared_node_by_kind() {
    // fire.rs 481-484: data against a node, by the same rule.
    let deal = |body: &str| format!("node Deal {{\n{body}}}\n");
    let answer = hands(&deal("  Name: <text>\n"), "{Name: text}", "Deal");
    assert_eq!(verdict(&answer), FITS, "{answer:#}");
    let old = "node Deal {\n  Name: <text>\n}\nfunction Decide(d: <{Name: text}>) { }\nfunction Go(v: <{Name: text}>) {\n  fire Decide(v)\n}\n";
    let now = "node Deal {\n  Name: <date>\n  Amount: <number | null>\n}\nfunction Decide(d: <Deal>) { }\n";
    assert_eq!(verdict(&ask(waiting(old, vec![at(8, 3)]), Some(now), json!({}))), FITS);
    let now = "node Deal {\n  Name: <text>\n  Amount: <number>\n}\nfunction Decide(d: <Deal>) { }\n";
    assert_eq!(verdict(&ask(waiting(old, vec![at(8, 3)]), Some(now), json!({}))), REFUSED);
}

#[test]
fn a_quoted_and_an_unquoted_construction_argument_are_one_system() {
    // fire.rs 424: `System::of` compares each construction argument
    // unquoted (write.rs `unquote_construction_arg`).
    let text = |region: &str| format!("d = connect crm_module {{ region: {region} }}\nfunction Decide(co: <d-[:Companies]->>) {{ }}\nfunction Go() {{\n  d-[co:Companies]-> {{\n    fire Decide(co)\n  }}\n}}\n");
    let answer = ask(waiting(&text("1"), vec![at(7, 5)]), Some(&text("\"1\"")), json!({}));
    assert_eq!(verdict(&answer), FITS, "{answer:#}");
    let answer = ask(waiting(&text("\"1\""), vec![at(7, 5)]), Some(&text("1")), json!({}));
    assert_eq!(verdict(&answer), FITS, "{answer:#}");
    let answer = ask(waiting(&text("1"), vec![at(7, 5)]), Some(&text("\"2\"")), json!({}));
    assert_eq!(verdict(&answer), REFUSED, "{answer:#}");
    // The engine compares `1e3` and `"1e3"` as one; the checker reads the
    // first as the number 1000, so it cannot say.
    let answer = ask(waiting(&text("1e3"), vec![at(7, 5)]), Some(&text("\"1e3\"")), json!({}));
    assert_eq!(verdict(&answer), UNJUDGED, "{answer:#}");
}

#[test]
fn a_parameter_that_names_a_connection_with_no_walk_is_a_misfit() {
    // fire.rs 282, 313-326: a type with no hops is read as a node's name,
    // and a connection is none, so every fire to it is refused. (`<c.Company>`
    // no longer parses, so `<c>` is the one such spelling.)
    let old = "function Decide(co: <c-[:Companies]->>) { }\nfunction Go() {\n  c-[co:Companies]-> {\n    fire Decide(co)\n  }\n}\n";
    let answer = ask(waiting(old, vec![at(6, 5)]), Some("function Decide(co: <c>) { }\n"), json!({}));
    assert_eq!(verdict(&answer), REFUSED, "{answer:#}");
    assert_eq!(
        message(&findings(&answer)[0]),
        "the parameter `co` of `Decide` names the connection `c` without a walk to its records, and a fire can hand such a parameter nothing"
    );
}

// ── fix round 3 ──

/// How many of the compared fires named a function the change left alone.
fn unchanged(answer: &Json) -> u64 {
    answer["unchanged"].as_u64().unwrap_or_else(|| panic!("unchanged: {answer:#}"))
}

/// A run of `Go` holding `v` (typed `<argument>`) fires `Decide(v)`, which
/// takes a `<Deal>`; `was` and `is` are `Deal`'s body in the old text and
/// the current one.
fn hands_to_deal(argument: &str, was: &str, is: &str) -> Json {
    let old = format!("node Deal {{\n{was}}}\nfunction Decide(d: <Deal>) {{ }}\nfunction Go(v: <{argument}>) {{\n  fire Decide(v)\n}}\n");
    let now = format!("node Deal {{\n{is}}}\nfunction Decide(d: <Deal>) {{ }}\n");
    let line = was.matches('\n').count() + 7;
    ask(waiting(&old, vec![at(line, 3)]), Some(&now), json!({}))
}

/// `Deal`'s body after a change that takes every object it took before.
const GAINED_A_NOTE: &str = "  Name: <text>\n  Note: <text | null>\n";

#[test]
fn an_object_holding_a_file_handed_to_a_node_is_not_a_fit() {
    // A value holding a file anywhere is saved as one (park.rs
    // `serialize_binding`, `recordValue`), arrives as a held map
    // (fire.rs `Arrived::of_value`), and a held map meets a declared node in
    // no arm of `Wanted::misfit` (530): refused, whatever the node declares.
    let answer = hands_to_deal("{Name: text, f: file}", "  Name: <text>\n", GAINED_A_NOTE);
    assert_eq!(verdict(&answer), REFUSED, "{answer:#}");
    assert!(message(&findings(&answer)[0]).contains("a file"), "{answer:#}");
    // Deep inside a list it is still held.
    assert_eq!(verdict(&hands_to_deal("{Name: text, fs: file[], g: {f: file}}", "  Name: <text>\n", GAINED_A_NOTE)), REFUSED);
    // A file the object may hold, or may not: neither.
    for may in ["{Name: text, f?: file}", "{Name: text, fs: file[]}"] {
        assert_eq!(verdict(&hands_to_deal(may, "  Name: <text>\n", GAINED_A_NOTE)), UNJUDGED, "{may}");
    }
}

#[test]
fn an_object_holding_a_record_handed_to_a_node_is_not_a_fit() {
    let old = "node Deal {\n  Name: <text>\n}\nfunction Decide(d: <Deal>) { }\nfunction Go() {\n  c-[co:Companies]-> {\n    fire Decide({ Name: \"x\", co: co })\n  }\n}\n";
    let now = "node Deal {\n  Name: <text>\n  Note: <text | null>\n}\nfunction Decide(d: <Deal>) { }\n";
    let answer = ask(waiting(old, vec![at(9, 5)]), Some(now), json!({}));
    assert_eq!(verdict(&answer), REFUSED, "{answer:#}");
    assert!(message(&findings(&answer)[0]).contains("a record"), "{answer:#}");
}

// What a change breaks: a function the change left alone is never reported.

#[test]
fn an_unchanged_function_is_never_reported_whatever_its_arguments() {
    // `json` admits null, which a field that may not be missing refuses; but
    // neither the node nor the function changed.
    let text = "node Deal {\n  Raw: <json>\n}\nfunction Decide(d: <Deal>) { }\nfunction Go(v: <{Raw: json}>) {\n  fire Decide(v)\n}\n";
    let answer = ask(waiting(text, vec![at(8, 3)]), Some(text), json!({}));
    assert_eq!((verdict(&answer), unchanged(&answer)), (FITS, 1), "{answer:#}");
    // Moved, with other code around it: still the same function.
    let moved = "function Other() { }\nfunction Decide(d: <Deal>) {\n  x = 1\n}\nnode Deal {\n  Raw: <json>\n}\n";
    let answer = ask(waiting(text, vec![at(8, 3)]), Some(moved), json!({}));
    assert_eq!((verdict(&answer), unchanged(&answer)), (FITS, 1), "{answer:#}");
}

#[test]
fn an_unchanged_function_with_an_uncomparable_argument_is_not_unjudged() {
    // `co` is of a system known only within one check; the parameter's
    // system has the same address in both texts.
    let text = "region = \"eu\"\nd = connect crm_module { region: region }\ne = connect crm_module { region: \"eu\" }\nfunction Decide(co: <e-[:Companies]->>) { }\nfunction Go() {\n  d-[co:Companies]-> {\n    fire Decide(co)\n  }\n}\n";
    let answer = ask(waiting(text, vec![at(9, 5)]), Some(text), json!({}));
    assert_eq!((verdict(&answer), unchanged(&answer)), (FITS, 1), "{answer:#}");
    // The parameter's own system with no address: whether it is the same,
    // nothing says, so the fire is judged, and cannot be.
    let unaddressed = text.replace("<e-[:Companies]->>", "<d-[:Companies]->>");
    let answer = ask(waiting(&unaddressed, vec![at(9, 5)]), Some(&unaddressed), json!({}));
    assert_eq!((verdict(&answer), unchanged(&answer)), (UNJUDGED, 0), "{answer:#}");
}

#[test]
fn a_type_alias_that_changed_its_options_is_a_change() {
    let answer = fires_a("\"a\" | \"b\"", "\"a\"");
    assert_eq!((verdict(&answer), unchanged(&answer)), (REFUSED, 0), "{answer:#}");
}

#[test]
fn a_declared_node_that_gained_a_required_field_is_a_change() {
    let answer = a_built_node_meets("  Name: <text>\n  Amount: <number>\n");
    assert_eq!((verdict(&answer), unchanged(&answer)), (REFUSED, 0), "{answer:#}");
    // Its base, through `extends`, gaining one is a change too.
    let old = "node Base {\n  Name: <text>\n}\nnode Deal extends Base {\n}\nfunction Decide(d: <Deal>) { }\nfunction Go() {\n  fire Decide(node { Name: \"x\" })\n}\n";
    let now = "node Base {\n  Name: <text>\n  Amount: <number>\n}\nnode Deal extends Base {\n}\nfunction Decide(d: <Deal>) { }\n";
    let answer = ask(waiting(old, vec![at(10, 3)]), Some(now), json!({}));
    assert_eq!((verdict(&answer), unchanged(&answer)), (REFUSED, 0), "{answer:#}");
    assert!(message(&findings(&answer)[0]).contains("`Amount`"), "{answer:#}");
}

#[test]
fn a_renamed_alias_with_the_same_options_is_unchanged() {
    // An open option set every listed value of which is taken: unjudged
    // when the parameter changed, nothing to say when it did not.
    let old = "type S = <\"won\" | \"lead\">\nfunction Decide(s: <S>) { }\nfunction Go() {\n  c-[co:Companies]-> {\n    fire Decide(co.Stage)\n  }\n}\n";
    let renamed = "type T = <\"won\" | \"lead\">\nfunction Decide(s: <T>) { }\n";
    let answer = ask(waiting(old, vec![at(7, 5)]), Some(renamed), json!({}));
    assert_eq!((verdict(&answer), unchanged(&answer)), (FITS, 1), "{answer:#}");
    // The same name with other options is a change.
    let widened = "type S = <\"won\" | \"lead\" | \"lost\">\nfunction Decide(s: <S>) { }\n";
    let answer = ask(waiting(old, vec![at(7, 5)]), Some(widened), json!({}));
    assert_eq!((verdict(&answer), unchanged(&answer)), (UNJUDGED, 0), "{answer:#}");
}

#[test]
fn a_function_whose_other_parameter_changed_is_judged_whole() {
    let old = "type S = <\"won\" | \"lead\">\nfunction Decide(s: <S>, n: <text>) { }\nfunction Go() {\n  c-[co:Companies]-> {\n    fire Decide(co.Stage, \"x\")\n  }\n}\n";
    let same = ask(waiting(old, vec![at(7, 5)]), Some(old), json!({}));
    assert_eq!((verdict(&same), unchanged(&same)), (FITS, 1), "{same:#}");
    let now = "type S = <\"won\" | \"lead\">\nfunction Decide(s: <S>, n: <json>) { }\n";
    let answer = ask(waiting(old, vec![at(7, 5)]), Some(now), json!({}));
    assert_eq!((verdict(&answer), unchanged(&answer)), (UNJUDGED, 0), "{answer:#}");
}

#[test]
fn a_library_function_that_lost_its_export_is_still_missing() {
    // The function's parameters are as they were: only the export changed.
    let unexported = LIBRARY.replace("export function settle", "function settle");
    let answer = ask(library_waiting(vec![at(5, 3)]), Some(IMPORTS_SETTLE), json!({ "lib/decide": { "source": unexported } }));
    assert_eq!((findings(&answer).len(), unchanged(&answer)), (1, 0), "{answer:#}");
    assert_eq!(findings(&answer)[0]["fails"], "MOVENG_FIRE_MISSING", "{answer:#}");
    // Still exported, and unchanged.
    let answer = ask(library_waiting(vec![at(5, 3)]), Some(IMPORTS_SETTLE), json!({ "lib/decide": { "source": LIBRARY } }));
    assert_eq!((verdict(&answer), unchanged(&answer)), (FITS, 1), "{answer:#}");
}

// Null where a field or a parameter may not be missing, said plainly.

#[test]
fn json_into_a_node_field_that_may_not_be_missing_says_null() {
    let answer = hands_to_deal("{Name: text, Raw: json}", "  Name: <text>\n", "  Name: <text>\n  Raw: <json>\n");
    assert_eq!(verdict(&answer), REFUSED, "{answer:#}");
    assert_eq!(message(&findings(&answer)[0]), "`Raw` of argument 1 can be null, which the field `Raw` of `Deal` refuses");
    // A field that may be missing takes it.
    let answer = hands_to_deal("{Name: text, Raw: json}", "  Name: <text>\n", "  Name: <text>\n  Raw: <json | null>\n");
    assert_eq!(verdict(&answer), FITS, "{answer:#}");
}

#[test]
fn an_absent_value_into_a_parameter_says_null() {
    let old = "function Decide(d: <json>) { }\nfunction Go(v: <{a?: text}>) {\n  fire Decide(v.a)\n}\n";
    let answer = ask(waiting(old, vec![at(5, 3)]), Some("function Decide(d: <text>) { }\n"), json!({}));
    assert_eq!(verdict(&answer), REFUSED, "{answer:#}");
    assert_eq!(message(&findings(&answer)[0]), "argument 1 can be null, which the parameter `d` of `Decide` refuses");
}

// A system's address as the engine reads it.

/// A run of `Go` reading a Company of `d`, connected `{ connect }` in the
/// old text and `{ now }` in the current one, fires `Decide(co)`.
fn hands_a_company(connect: &str, now: &str) -> Json {
    let text = |args: &str| format!("d = connect crm_module {{ {args} }}\nfunction Decide(co: <d-[:Companies]->>) {{ }}\nfunction Go() {{\n  d-[co:Companies]-> {{\n    fire Decide(co)\n  }}\n}}\n");
    ask(waiting(&text(connect), vec![at(7, 5)]), Some(&text(now)), json!({}))
}

#[test]
fn a_single_quoted_construction_argument_cannot_be_compared() {
    // The engine compares the text written, taking off double quotes only
    // (write.rs `unquote_construction_arg`): `'eu'` stays `'eu'`, another
    // system than `"eu"`.
    assert_eq!(verdict(&hands_a_company("region: 'eu'", "region: \"eu\"")), UNJUDGED);
    assert_eq!(verdict(&hands_a_company("region: \"eu\"", "region: 'eu'")), UNJUDGED);
}

#[test]
fn a_credentials_argument_is_no_part_of_a_systems_address() {
    // `crm` names no credential argument, so the engine reads `credentials`
    // as the credential (run.rs `instance_binding_of`), never as part of the
    // construction; a literal is no credential's name.
    let answer = hands_a_company("region: \"eu\", credentials: \"x\"", "region: \"eu\", credentials: \"y\"");
    assert_eq!(verdict(&answer), FITS, "{answer:#}");
    assert_eq!(verdict(&hands_a_company("region: \"eu\", credentials: \"x\"", "region: \"us\", credentials: \"x\"")), REFUSED);
}

// Arms not yet reached by a test.

#[test]
fn an_extraction_handed_to_a_declared_node_is_judged_by_kind() {
    let text = |deal: &str| format!("node Deal {{\n{deal}}}\nfunction Decide(d: <Deal>) {{ }}\nfunction Go(t: <text>) {{\n  found = extract from [t] {{ Name: \"its name\" }}\n  fire Decide(found)\n}}\n");
    let old = text("  Name: <text>\n");
    let ok = ask(waiting(&old, vec![at(9, 3)]), Some(&text("  Name: <date>\n  Note: <text | null>\n")), json!({}));
    assert_eq!(verdict(&ok), FITS, "{ok:#}");
    let gained = ask(waiting(&old, vec![at(9, 3)]), Some(&text("  Name: <text>\n  Amount: <number>\n")), json!({}));
    assert_eq!(verdict(&gained), REFUSED, "{gained:#}");
    assert!(message(&findings(&gained)[0]).contains("`Amount`"), "{gained:#}");
}

#[test]
fn a_nested_node_is_judged_only_where_it_may_be_there() {
    // listen_landing.rs 131-135: a nested node is judged where the object
    // has its key; missing, it is not.
    let deal = |inner: &str| format!("  Name: <text>\n  node Lines {{\n{inner}  }}\n");
    let fine = hands_to_deal("{Name: text}", &deal("    Sku: <text>\n"), &deal("    Sku: <number>\n"));
    assert_eq!(verdict(&fine), FITS, "{fine:#}");
    // The object has a key of the nested node's name: what it holds there is
    // not judged by kind here.
    let held = hands_to_deal("{Name: text, Lines: json}", &deal("    Sku: <text>\n"), &deal("    Sku: <number>\n"));
    assert_eq!(verdict(&held), UNJUDGED, "{held:#}");
}

#[test]
fn an_imported_node_is_read_from_its_library() {
    let library = |body: &str| format!("export node Deal {{\n{body}}}\n");
    let text = "import { Deal } from \"lib/deal\"\nfunction Decide(d: <Deal>) { }\nfunction Go() {\n  fire Decide(node { Name: \"x\" })\n}\n";
    let now = "import { Deal } from \"lib/deal\"\nfunction Decide(d: <Deal>) { }\n";
    let old_files = json!({ "lib/deal": { "source": library("  Name: <text>\n") } });
    let fires = || Waiting { files: old_files.clone(), ..waiting(text, vec![at(6, 3)]) };
    let same = ask(fires(), Some(now), old_files.clone());
    assert_eq!((verdict(&same), unchanged(&same)), (FITS, 1), "{same:#}");
    let gained = ask(fires(), Some(now), json!({ "lib/deal": { "source": library("  Name: <text>\n  Amount: <number>\n") } }));
    assert_eq!((verdict(&gained), unchanged(&gained)), (REFUSED, 0), "{gained:#}");
    // A base that no longer resolves: the engine refuses every fire to it
    // (fire.rs `unresolved_node`), and this comparison has no reading of it.
    let unresolved = ask(fires(), Some(now), json!({ "lib/deal": { "source": "export node Deal extends Gone {\n  Name: <text>\n}\n" } }));
    assert_eq!(verdict(&unresolved), UNJUDGED, "{unresolved:#}");
}

#[test]
fn a_landing_on_a_node_the_run_built_is_unjudged_against_a_node() {
    // Its fields are what a write sets there, which the types do not say.
    let old = "node Company {\n  name: <text>\n}\nfunction Decide(d: <Company>) { }\nfunction Go() {\n  deduped = node { companies: <Company> order by arrival }\n  landed = write deduped-[:companies]-> { name: \"Acme\" }\n  fire Decide(landed)\n}\n";
    let now = |body: &str| format!("node Company {{\n{body}}}\nfunction Decide(d: <Company>) {{ }}\n");
    let same = ask(waiting(old, vec![at(10, 3)]), Some(&now("  name: <text>\n")), json!({}));
    assert_eq!((verdict(&same), unchanged(&same)), (FITS, 1), "{same:#}");
    for body in ["  name: <text>\n  thesis: <text>\n", "  name: <number>\n"] {
        let answer = ask(waiting(old, vec![at(10, 3)]), Some(&now(body)), json!({}));
        assert_eq!(verdict(&answer), UNJUDGED, "{body}: {answer:#}");
    }
}

// ── fix round 4: a declared node is "the same" only where it is read exactly ──

/// A run of `Go` reads a Company of `c` and fires `Decide(co)`, which takes a
/// `<Deal>`; `extra` is declared in both texts, `was` and `is` are `Deal`'s body.
fn a_company_meets_deal(extra: &str, was: &str, is: &str) -> Json {
    let text = |deal: &str| format!("{extra}node Deal {{\n{deal}}}\nfunction Decide(d: <Deal>) {{ }}\nfunction Go() {{\n  e = connect crm_module {{ region: \"eu\" }}\n  e-[co:Companies]-> {{\n    fire Decide(co)\n  }}\n}}\n");
    let line = extra.matches('\n').count() + was.matches('\n').count() + 9;
    ask(waiting(&text(was), vec![at(line, 5)]), Some(&text(is)), json!({}))
}

#[test]
fn a_node_field_that_went_from_text_to_date_is_a_change() {
    let answer = a_company_meets_deal("", "  Name: <text>\n", "  Name: <date>\n");
    // The engine holds a system's record to the exact field types: text into
    // date is refused.
    assert_eq!((verdict(&answer), unchanged(&answer)), (REFUSED, 0), "{answer:#}");
}

#[test]
fn a_node_whose_field_names_another_node_is_never_unchanged() {
    let both = "node Person {\n  Name: <text>\n}\n";
    let deal = "  Name: <text>\n  Owner: <Person | null>\n";
    let answer = a_company_meets_deal(both, deal, deal);
    // The check types a node's field by no node, so the engine reads no
    // kind for `Owner` and refuses every fire to `Deal`
    // (`Checked::field_type`): unjudged, as for a node that does not resolve.
    assert_eq!((verdict(&answer), unchanged(&answer)), (UNJUDGED, 0), "{answer:#}");
}

#[test]
fn a_node_whose_field_names_a_type_alias_is_never_unchanged() {
    let both = "type Stage = <\"lead\" | \"won\">\n";
    let deal = "  Name: <text>\n  Stage: <Stage | null>\n";
    let answer = a_company_meets_deal(both, deal, deal);
    // Judged in full: the nullable field may be missing, so the record fits.
    assert_eq!((verdict(&answer), unchanged(&answer)), (FITS, 0), "{answer:#}");
}

#[test]
fn a_node_with_only_plain_fields_written_identically_is_unchanged() {
    let deal = "  Name: <text>\n  Amount: <number | null>\n";
    let answer = a_company_meets_deal("", deal, deal);
    assert_eq!(unchanged(&answer), 1, "{answer:#}");
}

#[test]
fn a_node_that_became_nullable_in_one_field_is_a_change() {
    let answer = a_company_meets_deal("", "  Name: <text>\n", "  Name: <text | null>\n");
    assert_eq!(unchanged(&answer), 0, "{answer:#}");
}

#[test]
fn a_node_renamed_with_the_same_fields_is_a_change() {
    let old = "node Deal {\n  Name: <text>\n}\nfunction Decide(d: <Deal>) { }\nfunction Go() {\n  c-[co:Companies]-> {\n    fire Decide(co)\n  }\n}\n";
    let now = "node Offer {\n  Name: <text>\n}\nfunction Decide(d: <Offer>) { }\n";
    let answer = ask(waiting(old, vec![at(9, 5)]), Some(now), json!({}));
    assert_eq!(unchanged(&answer), 0, "{answer:#}");
}

#[test]
fn credentials_true_and_false_are_two_systems() {
    let text = |key: &str| format!("k = connect keyed_module {{ key: {key} }}\nfunction Decide(co: <k-[:Companies]->>) {{ }}\nfunction Go() {{\n  k-[co:Companies]-> {{\n    fire Decide(co)\n  }}\n}}\n");
    let answer = ask(waiting(&text("true"), vec![at(7, 5)]), Some(&text("false")), json!({}));
    assert_eq!((verdict(&answer), unchanged(&answer)), (REFUSED, 0), "{answer:#}");
    // The same name is the same system.
    let same = ask(waiting(&text("true"), vec![at(7, 5)]), Some(&text("true")), json!({}));
    assert_eq!(unchanged(&same), 1, "{same:#}");
}

#[test]
fn a_date_argument_meets_a_text_parameter_of_a_changed_function() {
    // The second parameter changes, so the short cut does not apply and the
    // fire is judged in full: text, date and datetime are one kind to the run time.
    let old = "function Decide(d: <text>, n: <number>) { }\nfunction Go(v: <date>) {\n  fire Decide(v, 1)\n}\n";
    let now = "function Decide(d: <text>, n: <json>) { }\n";
    let answer = ask(waiting(old, vec![at(5, 3)]), Some(now), json!({}));
    assert_eq!((verdict(&answer), unchanged(&answer)), (FITS, 0), "{answer:#}");
}

/// `<text | null>` (0.17): a parameter that may be absent takes a value
/// that may be absent, as the engine takes null for it; one that no longer
/// may be absent refuses it; a value of another kind is judged as before.
#[test]
fn a_parameter_that_may_be_absent_takes_an_absent_value() {
    let old = "function Decide(d: <text | null>) { }\nfunction Go(t: <text | null>) {\n  fire Decide(t)\n}\n";
    let taken = ask(waiting(old, vec![at(5, 3)]), Some("function Decide(d: <text | null>) { }\n"), json!({}));
    assert_eq!((findings(&taken).len(), counts(&taken)), (0, (1, 0)), "{taken:#}");
    let null = "function Decide(d: <text | null>) { }\nfunction Go() {\n  fire Decide(null)\n}\n";
    let taken = ask(waiting(null, vec![at(5, 3)]), Some("function Decide(d: <text | null>) { }\n"), json!({}));
    assert_eq!((findings(&taken).len(), counts(&taken)), (0, (1, 0)), "{taken:#}");
    let refused = ask(waiting(old, vec![at(5, 3)]), Some("function Decide(d: <text>) { }\n"), json!({}));
    assert_eq!((findings(&refused).len(), counts(&refused)), (1, (1, 0)), "{refused:#}");
    assert!(message(&findings(&refused)[0]).contains("can be null"), "{refused:#}");
    let kind = ask(waiting(old, vec![at(5, 3)]), Some("function Decide(d: <number | null>) { }\n"), json!({}));
    assert_eq!((findings(&kind).len(), counts(&kind)), (1, (1, 0)), "{kind:#}");
    // The record plane: a record that may be absent, into a record type that may be.
    let record = "function Decide(r: <c-[:Companies]-> | null>) { }\nfunction Go(r: <c-[:Companies]-> | null>) {\n  fire Decide(r)\n}\n";
    let taken = ask(waiting(record, vec![at(5, 3)]), Some("function Decide(r: <c-[:Companies]-> | null>) { }\n"), json!({}));
    assert_eq!((findings(&taken).len(), counts(&taken)), (0, (1, 0)), "{taken:#}");
    let other = ask(waiting(record, vec![at(5, 3)]), Some("function Decide(r: <c-[:People]-> | null>) { }\n"), json!({}));
    assert_eq!((findings(&other).len(), counts(&other)), (1, (1, 0)), "{other:#}");
}

// ── a list of records: each member judged as a record parameter is ──

/// A run of `Go` holding `xs` (typed `<was>`) fires `Decide(xs)`; the
/// current `Decide` takes `<is>`.
fn fires_a_list(was: &str, is: &str) -> Json {
    hands("node Entry {\n  Name: <text>\n}\n", was, is)
}

#[test]
fn a_list_of_records_still_fits_when_its_type_is_unchanged() {
    for (was, is) in [
        ("c-[:Companies]->[]", "c-[:Companies]->[]"),
        ("c-[:Companies]->[]", "(c-[:Companies]-> | null)[]"),
        ("c-[:Companies]->[]", "(c-[:Companies]-> | c-[:People]->)[]"),
        ("(c-[:Companies]-> | null)[]", "(c-[:Companies]-> | null)[]"),
        ("c-[:Companies]->[][]", "c-[:Companies]->[][]"),
        ("{ cs: c-[:Companies]->[] }", "{ cs: c-[:Companies]->[] }"),
    ] {
        let answer = fires_a_list(was, is);
        assert_eq!(verdict(&answer), FITS, "{was} → {is}: {answer:#}");
    }
}

#[test]
fn a_list_of_records_narrowed_to_another_type_is_a_misfit() {
    for (was, is) in [
        ("c-[:Companies]->[]", "c-[:People]->[]"),
        ("(c-[:Companies]-> | null)[]", "c-[:Companies]->[]"),
        ("(c-[:Companies]-> | c-[:People]->)[]", "c-[:Companies]->[]"),
        ("c-[:Companies]->[][]", "c-[:People]->[][]"),
        ("{ cs: c-[:Companies]->[] }", "{ cs: c-[:People]->[] }"),
        ("c-[:Companies]->[]", "text[]"),
        ("c-[:Companies]->[]", "c-[:Companies]->"),
    ] {
        let answer = fires_a_list(was, is);
        assert_eq!(verdict(&answer), REFUSED, "{was} → {is}: {answer:#}");
        assert!(message(&findings(&answer)[0]).contains("no longer takes") || message(&findings(&answer)[0]).contains("takes `"), "{answer:#}");
    }
    let answer = fires_a_list("c-[:Companies]->[]", "c-[:People]->[]");
    let said = message(&findings(&answer)[0]);
    assert!(said.contains("no longer takes") && said.contains("Company") && said.contains("Person"), "{said}");
}

/// A list of another system's records is a misfit; its system's records,
/// connected again by another name, fit.
#[test]
fn a_list_of_records_is_judged_by_its_system() {
    let other = "e = connect crm_module { region: \"eu\" }\n";
    let old = format!("{other}function Decide(cs: <c-[:Companies]->[]>) {{ }}\nfunction Go(cs: <c-[:Companies]->[]>) {{\n  fire Decide(cs)\n}}\n");
    let elsewhere = ask(waiting(&old, vec![at(6, 3)]), Some(&format!("{other}function Decide(cs: <e-[:Companies]->[]>) {{ }}\n")), json!({}));
    assert_eq!(verdict(&elsewhere), REFUSED, "{elsewhere:#}");
    let renamed = ask(waiting(&old, vec![at(6, 3)]), Some("d = connect crm_module\nfunction Decide(cs: <d-[:Companies]->[]>) { }\n"), json!({}));
    assert_eq!(verdict(&renamed), FITS, "{renamed:#}");
}

/// A system's record stands for a declared node by its structure, in a list
/// as alone. A list of a node is judged as a node parameter is: by the
/// node's structure into the same node, and in doubt into a system's
/// records, which the node's data never fits and a record standing for it may.
#[test]
fn a_list_of_records_meets_a_list_of_a_node() {
    assert_eq!(verdict(&fires_a_list("c-[:Companies]->[]", "Entry[]")), FITS);
    let old = "node Entry {\n  Name: <text>\n}\nnode Other {\n  Size: <number>\n}\nfunction Decide(es: <Entry[]>) { }\nfunction Go(cs: <c-[:Companies]->[]>) {\n  fire Decide(cs)\n}\n";
    let answer = ask(waiting(old, vec![at(11, 3)]), Some("node Other {\n  Size: <number>\n}\nfunction Decide(es: <Other[]>) { }\n"), json!({}));
    assert_eq!(verdict(&answer), REFUSED, "{answer:#}");
    assert_eq!(verdict(&fires_a_list("Entry[]", "Entry[]")), FITS);
    assert_eq!(verdict(&fires_a_list("Entry[]", "c-[:Companies]->[]")), UNJUDGED);
}

/// A node the run built, in a list, arrives as data, which a list of a
/// system's records never takes.
#[test]
fn a_node_the_run_built_in_a_list_misfits_a_list_of_a_system_s_records() {
    let old = "function Decide(cs: <c-[:Companies]->[]>) { }\nfunction Go() {\n  n = node { Name: \"x\" }\n  fire Decide([n])\n}\n";
    let answer = ask(waiting(old, vec![at(6, 3)]), Some(old), json!({}));
    assert_eq!(verdict(&answer), REFUSED, "{answer:#}");
}

// ── a declared node's field, read as the check typed it ──
//
// The engine's fire reads each field of the node it holds data to by the
// type the check resolved for it (movement-engine `listen_landing.rs`,
// `Owner::field_kind`; the forms are its `written_types_tests`), so the
// comparison does too.

/// The declarations the current text's node reads its field by.
const FORMS_PRELUDE: &str = "import { pipeline as pipeline_module } from adapters\npipeline = connect pipeline_module\n\
    type Kind = <\"A\" | \"B\">\n\
    type Choice = <\"Won\" | \"Lost\">\n\
    type T = <text>\n\
    type S = <pipeline-[:Deals]->.Stage>\n\
    type A = <pipeline-[b:Bases WHERE b.Name == \"Ops\"]->-[:Deals]->.Stage>\n\
    type SS = <S>\n\
    type K2 = <Kind>\n\
    type N = <pipeline-[:Deals]->.Stage | null>\n\
    type BN = <pipeline-[:Bases]->.Name>\n\
    node Note {\n  Text: <text>\n}\n";

/// A run of `Go` holding `v` (typed `<argument>`; `W` is the one value
/// "Won", `P` the one value "Pending") fires `Decide(v)`, which took a
/// `Found` whose `Stage` was `json`; `now` is the current text.
fn hands_to_found(argument: &str, now: &str, current_files: Json) -> Json {
    let old = format!("type W = <\"Won\">\ntype P = <\"Pending\">\nnode Found {{\n  Stage: <json>\n}}\nfunction Decide(d: <Found>) {{ }}\nfunction Go(v: <{argument}>) {{\n  fire Decide(v)\n}}\n");
    ask(waiting(&old, vec![at(10, 3)]), Some(now), current_files)
}

/// The current text: `Found`'s `Stage` typed `<stage>`.
fn found_typed(stage: &str) -> String {
    format!("{FORMS_PRELUDE}node Found {{\n  Stage: <{stage}>\n}}\nfunction Decide(d: <Found>) {{ }}\n")
}

#[test]
fn a_fire_outside_a_borrowed_choice_is_refused_as_outside_a_declared_one() {
    let declared = hands_to_found("{Stage: P}", &found_typed("Choice"), json!({}));
    assert_eq!(verdict(&declared), REFUSED, "{declared:#}");
    assert_eq!(findings(&declared)[0]["fails"], "MOVENG_FIRE_MISFIT", "{declared:#}");
    for borrowed in ["S", "pipeline-[:Deals]->.Stage", "A"] {
        let outside = hands_to_found("{Stage: P}", &found_typed(borrowed), json!({}));
        assert_eq!(verdict(&outside), REFUSED, "<{borrowed}>: {outside:#}");
        assert_eq!(findings(&outside)[0]["fails"], findings(&declared)[0]["fails"], "<{borrowed}>: {outside:#}");
        assert!(message(&findings(&outside)[0]).contains("`Stage` is `\"Pending\"`"), "<{borrowed}>: {outside:#}");
        let inside = hands_to_found("{Stage: W}", &found_typed(borrowed), json!({}));
        assert_eq!(verdict(&inside), FITS, "<{borrowed}>: {inside:#}");
    }
}

/// What the check says a field takes: text, or one of some options, and
/// whether it may be absent; nothing it types (it refuses the form, and the
/// engine every fire to the node); or a form no node field is written in
/// (the text does not parse, and neither finds the function).
enum Takes {
    Text(bool),
    OneOf(&'static [&'static str], bool),
    Refused,
    Unparsed,
}

#[test]
fn each_form_of_a_node_field_is_judged_at_a_fire_as_the_engine_reads_it() {
    let won_lost: &[&str] = &["Won", "Lost"];
    let a_b: &[&str] = &["A", "B"];
    let forms: [(&str, Takes); 22] = [
        ("text", Takes::Text(false)),
        ("\"Won\" | \"Lost\"", Takes::Unparsed),
        ("Kind", Takes::OneOf(a_b, false)),
        ("Note", Takes::Refused),
        ("pipeline-[:Deals]->.Stage", Takes::OneOf(won_lost, false)),
        ("pipeline-[:Deals]->.Phase", Takes::Text(false)),
        ("pipeline-[:Bases]->.Name", Takes::Text(false)),
        ("pipeline-[:Ops]->.Note", Takes::Text(false)),
        ("pipeline-[b:Bases WHERE b.Name == \"Ops\"]->-[:Deals]->.Stage", Takes::Unparsed),
        ("T", Takes::Text(false)),
        ("S", Takes::OneOf(won_lost, false)),
        ("A", Takes::OneOf(won_lost, false)),
        ("SS", Takes::OneOf(won_lost, false)),
        ("K2", Takes::OneOf(a_b, false)),
        ("BN", Takes::Text(false)),
        ("text[]", Takes::Unparsed),
        ("S[]", Takes::Unparsed),
        ("text | null", Takes::Text(true)),
        ("Kind | null", Takes::OneOf(a_b, true)),
        ("pipeline-[:Deals]->.Stage | null", Takes::OneOf(won_lost, true)),
        ("S | null", Takes::OneOf(won_lost, true)),
        ("N", Takes::OneOf(won_lost, true)),
    ];
    // (the argument's type, the value it holds in `Stage`: none where it has no `Stage`)
    let probes: [(&str, Option<&str>); 5] = [("{Stage: W}", Some("Won")), ("{Stage: P}", Some("Pending")), ("{Stage: number}", None), ("{Stage: text}", None), ("{Name: text}", None)];
    let mut differ = Vec::new();
    for (form, takes) in &forms {
        for (argument, value) in probes {
            let expected = match takes {
                Takes::Refused => UNJUDGED,
                Takes::Unparsed => REFUSED,
                _ if argument == "{Name: text}" => match takes {
                    Takes::Text(absent) | Takes::OneOf(_, absent) if *absent => FITS,
                    _ => REFUSED,
                },
                _ if argument == "{Stage: number}" => REFUSED,
                Takes::Text(_) => FITS,
                Takes::OneOf(options, _) => match value {
                    Some(value) if options.contains(&value) => FITS,
                    _ => REFUSED,
                },
            };
            let answer = hands_to_found(argument, &found_typed(form), json!({}));
            let missing = answer["findings"][0]["fails"] == "MOVENG_FIRE_MISSING";
            if verdict(&answer) != expected || missing != matches!(takes, Takes::Unparsed) {
                differ.push(format!("<{form}> handed {argument}: expected {expected:?}, judged {:?}: {}", verdict(&answer), answer["findings"]));
            }
        }
    }
    assert!(differ.is_empty(), "{differ:#?}");
}

#[test]
fn a_field_of_an_imported_node_or_a_base_is_read_as_its_own_file_s_check_typed_it() {
    let library = json!({ "lib/found": { "source": "type T = <text>\nexport node Found {\n  Stage: <T>\n}\nexport node Base {\n  Stage: <T>\n}\n" } });
    let imported = "import { Found } from \"lib/found\"\nfunction Decide(d: <Found>) { }\n";
    let extends = "type T = <text>\nnode Base {\n  Stage: <T>\n}\nnode Found extends Base {\n}\nfunction Decide(d: <Found>) { }\n";
    let extends_imported = "import { Base } from \"lib/found\"\nnode Found extends Base {\n}\nfunction Decide(d: <Found>) { }\n";
    for now in [imported, extends, extends_imported] {
        assert_eq!(verdict(&hands_to_found("{Stage: number}", now, library.clone())), REFUSED, "{now}");
        assert_eq!(verdict(&hands_to_found("{Stage: text}", now, library.clone())), FITS, "{now}");
    }
}
