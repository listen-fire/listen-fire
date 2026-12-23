//! A last parameter written `name?` may be left out: the engine binds it
//! absent, wherever a function is called. The checker's word on such a
//! program is not asked here (the host answers the check with no findings),
//! so these hold the engine to the binding alone.

use serde_json::{Value as Json, json};

use crate::executor::Step;

const CATALOG: &str = r#"{"adapters":{},"credentials":{},"plugins":{}}"#;

const F: &str = "function f(a: <text>, o?: <number>): <text> {\n  return o == null ? \"none\" : \"some\"\n}\n";

fn text(value: &str) -> Json {
    json!(["o", [["kind", "value"], ["value", value]]])
}

struct Ran {
    done: Json,
    fired: Vec<Json>,
}

/// `entry` run from `args`, with `runs.fire` served; every fire is kept.
fn run(source: &str, entry: &str, args: Vec<Json>) -> Ran {
    let input = json!({
        "entry": "segment", "source": source, "languageVersion": movement_parser::version::LANGUAGE_VERSION, "segmentId": "g1", "serves": ["runs.fire"],
        "now": "2026-12-23T12:00:00.000Z", "event": null, "movementName": entry, "recordsReturned": true, "args": args,
        "recording": { "level": "none" }, "catalog": serde_json::from_str::<Json>(CATALOG).unwrap(),
    });
    let mut segment = crate::begin(&input.to_string()).unwrap();
    let mut fired = Vec::new();
    let mut step = segment.start().unwrap();
    // Arms run side by side: a request an earlier step raised may still wait.
    let mut outstanding = std::collections::VecDeque::new();
    loop {
        match step {
            Step::Done(done) => return Ran { done, fired },
            Step::Pending(pending) => {
                outstanding.extend(pending);
                let request = outstanding.pop_front().expect("a request to answer");
                let value = match (request.family, request.method.as_str()) {
                    ("check", "program") => json!({ "value": { "diagnostics": [], "stamps": [] } }),
                    ("control.cancel", _) => json!({ "value": false }),
                    ("trace", "append") => json!({}),
                    ("runs", "fire") => {
                        fired.push(request.args.clone());
                        json!({ "value": { "run": "r2" } })
                    }
                    other => panic!("unexpected {other:?}"),
                };
                let answer = crate::read_answer(&value.to_string()).unwrap();
                step = segment.answer(request.id, answer).unwrap();
            }
        }
    }
}

fn returned(source: &str) -> Json {
    let ran = run(source, "Go", vec![]);
    ran.done["result"].get("returned").cloned().unwrap_or_else(|| panic!("no value returned: {}", ran.done))
}

#[test]
fn a_call_that_leaves_out_the_optional_last_argument_binds_it_absent() {
    assert_eq!(returned(&format!("{F}function Go(): <text> {{\n  return f(\"a\")\n}}\n")), json!("none"));
}

#[test]
fn a_call_that_gives_the_optional_last_argument_binds_it() {
    assert_eq!(returned(&format!("{F}function Go(): <text> {{\n  return f(\"a\", 2)\n}}\n")), json!("some"));
}

#[test]
fn a_closure_value_with_an_optional_last_parameter_is_called_with_fewer_arguments() {
    let source = "function Go(): <text> {\n  g = (a, o?) => { return o == null ? \"none\" : \"some\" }\n  return g(\"a\")\n}\n";
    assert_eq!(returned(source), json!("none"));
    let source = source.replace("g(\"a\")", "g(\"a\", 1)");
    assert_eq!(returned(&source), json!("some"));
}

#[test]
fn a_function_typed_parameter_is_called_with_fewer_arguments() {
    let source = format!(
        "{F}function apply(h: <(a: <text>, o?: <number>) => <text>>): <text> {{\n  return h(\"a\")\n}}\nfunction Go(): <text> {{\n  return apply(f)\n}}\n"
    );
    assert_eq!(returned(&source), json!("none"));
    let source = "function apply(h: <(a: <text>, o?: <number>) => <text>>): <text> {\n  return h(\"a\")\n}\nfunction Go(): <text> {\n  g = (a, o?) => { return o == null ? \"none\" : \"some\" }\n  return apply(g)\n}\n";
    assert_eq!(returned(source), json!("none"));
}

#[test]
fn a_collection_function_binds_its_optional_last_parameter_absent_and_shifts_no_member_into_it() {
    let source = "function Go(): <text[]> {\n  g = (x, y?) => { return y == null ? \"none\" : \"some\" }\n  return map([\"a\", \"b\"], g)\n}\n";
    assert_eq!(returned(source), json!(["l", ["none", "none"]]));
    let source = "function Go(): <text[]> {\n  return map([\"a\", \"b\"], (x, y?) => { return y == null ? \"none\" : \"some\" })\n}\n";
    assert_eq!(returned(source), json!(["l", ["none", "none"]]));
}

#[test]
fn a_reduce_function_with_an_optional_third_parameter_binds_it_absent() {
    let source = "function Go(): <text> {\n  return reduce([\"a\", \"b\"], (acc, x, y?) => { return y == null ? \"${acc}${x}\" : \"?\" }, \"\")\n}\n";
    assert_eq!(returned(source), json!("ab"));
}

#[test]
fn a_fire_that_leaves_out_the_optional_last_argument_runs_and_sends_the_arguments_given() {
    let source = format!("{F}function Go() {{\n  fire f(\"a\")\n}}\n");
    let ran = run(&source, "Go", vec![]);
    assert!(ran.done.get("result").is_some(), "{}", ran.done);
    assert_eq!(ran.fired.len(), 1, "{:?}", ran.fired);
    let sent = &ran.fired[0]["args"];
    assert_eq!(sent.as_array().map(Vec::len), Some(1), "{sent}");
}

#[test]
fn a_run_started_with_one_argument_for_a_function_whose_last_parameter_is_optional_runs() {
    let ran = run(F, "f", vec![text("a")]);
    assert_eq!(ran.done["result"]["returned"], json!("none"), "{}", ran.done);
    let ran = run(F, "f", vec![text("a"), json!(["o", [["kind", "value"], ["value", 2]]])]);
    assert_eq!(ran.done["result"]["returned"], json!("some"), "{}", ran.done);
}

#[test]
fn too_few_required_arguments_still_fail_the_run() {
    let ran = run(&format!("{F}function Go(): <text> {{\n  return f()\n}}\n"), "Go", vec![]);
    let failure = ran.done.to_string();
    assert!(failure.contains("MOVENG_RUNTIME") && failure.contains("takes"), "{failure}");
    let ran = run(F, "f", vec![]);
    let failure = ran.done.to_string();
    assert!(failure.contains("MOVENG_RUNTIME") && failure.contains("takes"), "{failure}");
    let source = "function Go(): <text> {\n  g = (a, o?) => { return \"x\" }\n  return g()\n}\n";
    assert!(run(source, "Go", vec![]).done.to_string().contains("MOVENG_RUNTIME"));
}

#[test]
fn a_fire_is_judged_to_fit_with_the_optional_last_argument_left_out_and_not_with_a_required_one_left_out() {
    let target = crate::fire::FireTarget { source: F, function: "f", exported: false };
    let catalog = crate::embed::Catalog::from_json(CATALOG).unwrap();
    let arrived = |args: Vec<Json>| crate::fire::fire_fits(&target, catalog.snapshot(), &args);
    let verdict = arrived(vec![text("a")]);
    assert!(!matches!(&verdict, Err(crate::fire::FireRefusal::Misfit(m)) if m.contains("arguments, and")), "{verdict:?}");
    let verdict = arrived(vec![]);
    assert!(matches!(&verdict, Err(crate::fire::FireRefusal::Misfit(m)) if m.contains("takes 1 to 2 arguments, and 0 arrived")), "{verdict:?}");
}

const PING: &str = "function mark(w: <text>) {\n  return w\n}\nfunction ping(o?: <text>) {\n  fire mark(o == null ? \"none\" : \"some\")\n}\nfunction other() {\n  fire mark(\"x\")\n}\n";

/// What each arm's `fire` sent, in the order the fires happened.
fn marks(ran: &Ran) -> Vec<String> {
    let mut sent: Vec<String> = ran.fired.iter().map(|fire| fire["args"].to_string()).collect();
    sent.sort();
    sent
}

#[test]
fn a_named_function_whose_only_parameter_is_optional_is_an_arm_that_runs_with_it_absent() {
    for combinator in ["all", "race"] {
        let ran = run(&format!("{PING}function Go() {{\n  r = {combinator}(ping, other)\n  return 1\n}}\n"), "Go", vec![]);
        assert!(ran.done.get("failed").is_none(), "{combinator}: {}", ran.done);
        assert!(marks(&ran).iter().any(|sent| sent.contains("none")) || combinator == "race", "{combinator}: {:?}", ran.fired);
    }
}

#[test]
fn a_named_function_arm_with_one_required_parameter_is_still_refused() {
    let source = "function ping(o: <text>): <text> {\n  return o\n}\nfunction other(): <text> {\n  return \"x\"\n}\nfunction Go() {\n  r = all(ping, other)\n  return 1\n}\n";
    let failure = run(source, "Go", vec![]).done.to_string();
    assert!(failure.contains("'ping' takes 1 argument(s), and 'all' calls its arms with none"), "{failure}");
}

#[test]
fn an_all_arm_that_is_the_optional_function_reads_it_absent() {
    let ran = run(&format!("{PING}function Go() {{\n  r = all(ping, other)\n  return 1\n}}\n"), "Go", vec![]);
    let sent = marks(&ran);
    assert_eq!(sent.len(), 2, "{sent:?} {}", ran.done);
    assert!(sent[0].contains("none") && sent[1].contains("\"x\"") || sent[0].contains("\"x\"") && sent[1].contains("none"), "{sent:?}");
}

#[test]
fn a_closure_arm_with_an_optional_parameter_reads_it_absent() {
    let source = format!("{PING}function Go() {{\n  r = all((o?) => {{ fire mark(o == null ? \"none\" : \"some\") }}, other)\n  return 1\n}}\n");
    let sent = marks(&run(&source, "Go", vec![]));
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert!(sent.iter().any(|s| s.contains("none")), "{sent:?}");
}

const MARKED: &str = "  write d { Name: o == null ? \"none\" : \"some\" }\n";

fn handled(params: &str, body: &str) -> crate::write_refusal_tests::Ran {
    crate::write_refusal_tests::run_handler(params, body, None, |_, _, _| None, crate::write_refusal_tests::landed)
}

#[test]
fn a_listen_handler_with_an_optional_last_parameter_gets_the_arrival_and_the_parameter_absent() {
    let ran = handled("d: <crm0-[:Deal]->>, o?: <text>", MARKED);
    assert!(ran.completed(), "{}", ran.done);
    assert_eq!(ran.calls.iter().filter(|(m, _)| m == "updateRecord").map(|(_, a)| a["fields"].clone()).collect::<Vec<_>>(), [json!({ "Name": "none" })], "{}", ran.done);
}

#[test]
fn a_listen_handler_with_two_required_parameters_is_still_refused() {
    let ran = handled("d: <crm0-[:Deal]->>, o: <text>", MARKED);
    let failure = ran.done.to_string();
    assert!(failure.contains("takes 2 parameters") && failure.contains("a dispatched movement takes exactly one"), "{failure}");
}

#[test]
fn a_listen_handler_whose_only_parameter_is_optional_is_given_the_arrival() {
    let ran = handled("d?: <crm0-[:Deal]->>", "  write d { Name: \"seen\" }\n");
    assert!(ran.completed(), "{}", ran.done);
    assert_eq!(ran.calls.iter().filter(|(m, _)| m == "updateRecord").count(), 1, "{}", ran.done);
}

#[test]
fn a_fire_that_gives_the_optional_argument_as_an_explicit_null_sends_both_arguments() {
    let source = format!("{F}function Go() {{\n  fire f(\"a\", null)\n}}\n");
    let ran = run(&source, "Go", vec![]);
    assert!(ran.done.get("result").is_some(), "{}", ran.done);
    assert_eq!(ran.fired.len(), 1, "{:?}", ran.fired);
    assert_eq!(ran.fired[0]["args"].as_array().map(Vec::len), Some(2), "{}", ran.fired[0]["args"]);
}
