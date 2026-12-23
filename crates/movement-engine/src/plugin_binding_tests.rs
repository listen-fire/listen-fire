//! A plugin call hands a module its inputs by name, read off the plugin's
//! declaration as a function's signature: required inputs by position, then
//! one optional options value of which only the declared keys are sent. The
//! checker's word on these programs is not asked (the host answers the check
//! with no findings): they hold the engine to the request alone.

use serde_json::{Value as Json, json};

use crate::executor::Step;

const CATALOG: &str = r#"{"adapters":{},"credentials":{},"plugins":{
  "research": { "args": ["name", "context", "questions"], "requiredArgs": ["name"], "priced": false, "output": { "kind": "value", "type": "text" } },
  "retrieve": { "args": ["email"], "fedArgs": [{ "name": "text", "required": true }], "priced": false, "output": { "kind": "value", "type": "text" } },
  "enrich": { "args": [], "fedByExtraction": true, "priced": false, "output": { "kind": "value", "type": "text" } }
}}"#;

const RESEARCH: &str = "import { research } from plugins\n";

/// What the module is asked: `config` and `extractedContext` as the wire holds them.
struct Asked {
    config: Json,
    extracted: Json,
}

fn run(source: &str) -> (Json, Vec<Asked>) {
    let input = json!({
        "entry": "segment", "source": source, "languageVersion": movement_parser::version::LANGUAGE_VERSION, "segmentId": "g1", "serves": ["llm.transforms.invoke"],
        "now": "2026-12-23T12:00:00.000Z", "event": null, "movementName": "Go", "recordsReturned": true, "args": [],
        "recording": { "level": "none" }, "catalog": serde_json::from_str::<Json>(CATALOG).unwrap(),
    });
    let mut segment = crate::begin(&input.to_string()).unwrap();
    let mut asked = Vec::new();
    let mut step = segment.start().unwrap();
    loop {
        match step {
            Step::Done(done) => return (done, asked),
            Step::Pending(pending) => {
                let request = pending.into_iter().next().expect("a request to answer");
                let value = match (request.family, request.method.as_str()) {
                    ("check", "program") => json!({ "value": { "diagnostics": [], "stamps": [] } }),
                    ("clock", "now") => json!({ "value": { "nowIso": "2026-12-23T12:00:00.000Z" } }),
                    ("control.cancel", _) => json!({ "value": false }),
                    ("trace", "append") => json!({}),
                    ("llm.transforms", "invoke") => {
                        asked.push(Asked { config: request.args["config"].clone(), extracted: request.args["extractedContext"].clone() });
                        json!({ "value": { "text": "ok" } })
                    }
                    other => panic!("unexpected {other:?}"),
                };
                let answer = crate::read_answer(&value.to_string()).unwrap();
                step = segment.answer(request.id, answer).unwrap();
            }
        }
    }
}

fn config(pairs: &[(&str, &str)]) -> Json {
    json!(["o", pairs.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>()])
}

fn asked_once(imports: &str, body: &str) -> Asked {
    let (done, mut asked) = run(&format!("{imports}function Go(): <text> {{\n{body}  return \"done\"\n}}\n"));
    assert_eq!(asked.len(), 1, "{done}");
    asked.remove(0)
}

#[test]
fn an_options_record_written_in_place_sends_its_declared_keys_after_the_positional_ones() {
    let asked = asked_once(RESEARCH, "  r = research(\"Acme\", { context: \"c\" })\n");
    assert_eq!(asked.config, config(&[("name", "Acme"), ("context", "c")]));
    assert_eq!(asked.extracted, json!(["o", []]));
}

#[test]
fn an_options_record_held_in_a_name_sends_only_the_keys_the_plugin_declares() {
    let asked = asked_once(RESEARCH, "  o = { context: \"c\", extra: 1 }\n  r = research(\"Acme\", o)\n");
    assert_eq!(asked.config, config(&[("name", "Acme"), ("context", "c")]));
}

#[test]
fn a_call_that_leaves_the_options_out_sends_the_positional_inputs_alone() {
    assert_eq!(asked_once(RESEARCH, "  r = research(\"Acme\")\n").config, config(&[("name", "Acme")]));
}

#[test]
fn an_absent_options_value_sends_none_of_its_keys() {
    assert_eq!(asked_once(RESEARCH, "  r = research(\"Acme\", null)\n").config, config(&[("name", "Acme")]));
}

#[test]
fn a_key_present_with_null_is_sent_as_null_and_a_key_left_out_is_not_sent() {
    let asked = asked_once(RESEARCH, "  r = research(\"Acme\", { context: null })\n");
    assert_eq!(asked.config, json!(["o", [["name", "Acme"], ["context", null]]]));
}

#[test]
fn an_options_record_with_a_spread_is_read_key_by_key() {
    let asked = asked_once(RESEARCH, "  base = { context: \"c\" }\n  r = research(\"Acme\", { ...base, questions: \"q\" })\n");
    assert_eq!(asked.config, config(&[("name", "Acme"), ("context", "c"), ("questions", "q")]));
}

#[test]
fn a_fed_input_is_a_positional_parameter_and_the_rest_are_options() {
    let asked = asked_once("import { retrieve } from plugins\n", "  r = retrieve(\"text\", { email: \"e\" })\n");
    assert_eq!(asked.config, config(&[("text", "text"), ("email", "e")]));
}

#[test]
fn a_plugin_fed_by_an_extraction_receives_the_record_as_its_extracted_context() {
    let asked = asked_once("import { enrich } from plugins\n", "  rec = { Name: \"Acme\" }\n  r = enrich(rec)\n");
    assert_eq!(asked.config, json!(["o", []]));
    assert_eq!(asked.extracted, config(&[("Name", "Acme")]));
}

#[test]
fn too_few_arguments_fail_the_run_naming_the_count() {
    let (done, asked) = run(&format!("{RESEARCH}function Go(): <text> {{\n  r = research()\n  return \"done\"\n}}\n"));
    assert!(asked.is_empty());
    let failure = done.to_string();
    assert!(failure.contains("MOVENG_RUNTIME") && failure.contains("takes 1 to 2 argument(s), got 0"), "{failure}");
}
