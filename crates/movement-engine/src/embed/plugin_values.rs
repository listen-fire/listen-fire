//! A plugin is a function whose body a module provides, so the engine runs
//! it as a value wherever it runs a function: bound to a name and called,
//! handed to a list operation or a combinator, handed to a parameter typed as
//! a function, returned and called, and held across a wait. Each program
//! here is checked first (the run checks it again), and runs against a fake
//! module that answers every plugin from the config it is handed.

use serde_json::{Value as Json, json};

use super::test_time::block_on;
use super::*;

/// `@words/w`: `initials(name; separator?)`, `stamp(; separator?)` (no
/// required input), `join(acc, name; separator?)` for `reduce`,
/// `size(name; unit?)` for a sort's key, `say(v)` to hand a value out of the
/// run, and `fetch(url)`, which is priced. `initials` again under its bare
/// name, for an import of the plugin itself.
const CATALOG: &str = r#"{"adapters":{},"credentials":{},"plugins":{
  "@words/w/initials": { "args": ["name", "separator"], "requiredArgs": ["name"], "argTypes": { "name": "text", "separator": "text" }, "priced": false, "effects": {}, "output": { "kind": "value", "type": "text" }, "package": "@words/w", "name": "initials" },
  "@words/w/stamp": { "args": ["separator"], "argTypes": { "separator": "text" }, "priced": false, "effects": {}, "output": { "kind": "value", "type": "text" }, "package": "@words/w", "name": "stamp" },
  "@words/w/join": { "args": ["acc", "name", "separator"], "requiredArgs": ["acc", "name"], "argTypes": { "acc": "text", "name": "text", "separator": "text" }, "priced": false, "effects": {}, "output": { "kind": "value", "type": "text" }, "package": "@words/w", "name": "join" },
  "@words/w/size": { "args": ["name", "unit"], "requiredArgs": ["name"], "argTypes": { "name": "text", "unit": "text" }, "priced": false, "effects": {}, "output": { "kind": "value", "type": "number" }, "package": "@words/w", "name": "size" },
  "@words/w/pricey": { "args": ["separator"], "argTypes": { "separator": "text" }, "priced": true, "effects": {}, "output": { "kind": "value", "type": "text" }, "package": "@words/w", "name": "pricey" },
  "@words/w/say": { "args": ["v"], "requiredArgs": ["v"], "argTypes": { "v": "json" }, "priced": false, "effects": {}, "output": { "kind": "value", "type": "text" }, "package": "@words/w", "name": "say" },
  "@words/w/fetch": { "args": ["url"], "requiredArgs": ["url"], "argTypes": { "url": "text" }, "priced": true, "effects": {}, "output": { "kind": "value", "type": "text" }, "package": "@words/w", "name": "fetch" },
  "initials": { "args": ["name", "separator"], "requiredArgs": ["name"], "argTypes": { "name": "text", "separator": "text" }, "priced": false, "effects": {}, "output": { "kind": "value", "type": "text" } }
}}"#;

const HEAD: &str = "import { `@words/w` as words } from plugins\nimport { initials } from plugins\n\n";

const NOW: &str = "2026-12-23T12:00:00.000Z";

/// What the fake module was asked: the plugin as registered, and its config.
#[derive(Default)]
struct Words {
    asked: Vec<(String, Json)>,
    /// The `url` whose `fetch` answers only after the others have: members
    /// then finish out of the order they started in.
    slow_url: Option<String>,
    time: super::test_time::Time,
}

/// Pending for `polls` polls, then ready: an answer that arrives late.
struct Late<T>(usize, Option<T>);

impl<T: Unpin> std::future::Future for Late<T> {
    type Output = T;
    fn poll(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<T> {
        if self.0 == 0 {
            return std::task::Poll::Ready(self.1.take().expect("polled once after ready"));
        }
        self.0 -= 1;
        cx.waker().wake_by_ref();
        std::task::Poll::Pending
    }
}

impl Words {
    /// The configs the plugin whose registered name ends `plugin` was handed, in order.
    fn configs(&self, plugin: &str) -> Vec<Json> {
        self.asked.iter().filter(|(p, _)| p.ends_with(plugin)).map(|(_, config)| config.clone()).collect()
    }

    /// What the program handed `say`.
    fn said(&self) -> Vec<Json> {
        self.configs("say").into_iter().map(|config| config["v"].clone()).collect()
    }
}

fn initials_of(name: &str, separator: &str) -> String {
    name.split_whitespace().filter_map(|word| word.chars().next()).map(String::from).collect::<Vec<_>>().join(separator)
}

impl Modules for Words {
    fn invoke(&mut self, call: PluginCall) -> HostFuture<PluginReply> {
        let config = call.config.to_json();
        self.asked.push((call.plugin.clone(), config.clone()));
        let text = |key: &str| config.get(key).and_then(Json::as_str).unwrap_or_default().to_string();
        let separator = text("separator");
        let value = |value: Data| PluginReply { data: Some(Data::map([("value", value)])), ..PluginReply::default() };
        let reply = match call.plugin.rsplit('/').next().unwrap_or_default() {
            "initials" => value(Data::text(initials_of(&text("name"), &separator))),
            "stamp" => value(Data::text(format!("stamp{separator}"))),
            "join" => value(Data::text(format!("{}{separator}{}", text("acc"), initials_of(&text("name"), "")))),
            "size" => value(Data::Number(text("name").len() as f64)),
            "say" => value(Data::text("said")),
            "fetch" => PluginReply { data: Some(Data::map([("value", Data::text(format!("page {}", text("url"))))])), cost: vec![Cost { source: "plugin:fetch".into(), microdollars: 600.0 }], ..PluginReply::default() },
            "pricey" => PluginReply { data: Some(Data::map([("value", Data::text("p"))])), cost: vec![Cost { source: "plugin:pricey".into(), microdollars: 600.0 }], ..PluginReply::default() },
            other => panic!("no plugin {other}"),
        };
        if self.slow_url.is_some() && self.slow_url.as_deref() == config.get("url").and_then(Json::as_str) {
            let time = self.time.clone();
            return Box::pin(async move {
                time.sleep(5).await;
                Ok(reply)
            });
        }
        ready(Ok(reply))
    }
}

/// Timers and suspensions kept in memory, with the texts a park names.
#[derive(Default)]
struct Parks {
    timers: Vec<TimerPark>,
    suspended: Vec<(String, ParkedState)>,
    sources: Vec<String>,
}

impl Store for Parks {
    fn keeps_parks(&self) -> bool {
        true
    }
    fn commit_timer_park(&mut self, park: TimerPark) -> HostFuture<()> {
        self.timers.push(park);
        ready(Ok(()))
    }
    fn commit_suspension(&mut self, address: &str, state: ParkedState) -> HostFuture<()> {
        self.suspended.push((address.to_string(), state));
        ready(Ok(()))
    }
    fn save_source(&mut self, source: &str) -> HostFuture<String> {
        self.sources.push(source.to_string());
        ready(Ok((self.sources.len() - 1).to_string()))
    }
    fn load_source(&mut self, hash: &str) -> HostFuture<Option<String>> {
        ready(Ok(hash.parse::<usize>().ok().and_then(|i| self.sources.get(i).cloned())))
    }
}

fn catalog() -> Catalog {
    Catalog::from_json(CATALOG).unwrap()
}

/// The program: `before` at file level, then `m()` with `body`.
fn program(before: &str, body: &str) -> String {
    format!("{HEAD}{before}function m() {{\n{body}}}\n")
}

/// The run of `m()` started with no arguments.
fn input(source: &str) -> RunInput {
    let mut input = RunInput::new(source, Event::new("none", Data::Null), NOW).function("m").catalog(catalog());
    input.args = Some(Vec::new());
    input
}

fn errors(source: &str) -> Vec<String> {
    check(source, &catalog(), LANGUAGE_VERSION).into_iter().filter(|p| p.severity == Severity::Error).map(|p| format!("{} {}", p.code, p.message)).collect()
}

/// `source` checked clean, then run to its end: what the module was asked.
fn finished(source: &str) -> Words {
    assert_eq!(errors(source), Vec::<String>::new(), "{source}");
    let mut words = Words::default();
    let outcome = block_on(run(&mut Hosts::new().modules(&mut words), &input(source))).unwrap();
    assert!(matches!(outcome, Outcome::Finished(_)), "{outcome:?}\n{source}");
    words
}

#[test]
fn a_plugin_bound_to_a_name_is_called_through_it_by_either_spelling() {
    for held in ["words.initials", "initials"] {
        let words = finished(&program("", &format!("  f = {held}\n  a = f(\"Vireo Robotics\")\n  b = f(\"Vireo Robotics\", {{ separator: \".\" }})\n  out = words.say([a, b])\n")));
        assert_eq!(words.said(), vec![json!(["VR", "V.R"])], "{held}");
        assert_eq!(words.configs("initials"), vec![json!({ "name": "Vireo Robotics" }), json!({ "name": "Vireo Robotics", "separator": "." })], "{held}");
    }
}

#[test]
fn a_plugin_is_handed_to_map_and_each_member_is_its_one_argument() {
    for handed in ["words.initials", "initials"] {
        let words = finished(&program("", &format!("  r = map([\"Vireo Robotics\", \"Ada Lovelace\"], {handed})\n  out = words.say(r)\n")));
        assert_eq!(words.said(), vec![json!(["VR", "AL"])], "{handed}");
        // The options are left out: no member is shifted into them.
        assert_eq!(words.configs("initials"), vec![json!({ "name": "Vireo Robotics" }), json!({ "name": "Ada Lovelace" })], "{handed}");
    }
}

#[test]
fn reduce_and_sort_hand_a_plugin_their_values_by_position_and_leave_its_options_out() {
    let words = finished(&program("", "  r = reduce([\"Vireo Robotics\", \"Ada Lovelace\"], words.join, \"\")\n  out = words.say(r)\n"));
    assert_eq!(words.said(), vec![json!("VRAL")]);
    assert_eq!(words.configs("join"), vec![json!({ "acc": "", "name": "Vireo Robotics" }), json!({ "acc": "VR", "name": "Ada Lovelace" })]);
    let words = finished(&program("", "  r = Number.sort([\"Vireo Robotics\", \"Ada\"], words.size)\n  out = words.say(r)\n"));
    assert_eq!(words.said(), vec![json!(["Ada", "Vireo Robotics"])]);
    assert_eq!(words.configs("size"), vec![json!({ "name": "Vireo Robotics" }), json!({ "name": "Ada" })]);
}

#[test]
fn a_plugin_with_no_required_input_is_a_combinators_arm_and_its_options_are_left_out() {
    let words = finished(&program("", "  r = all(words.stamp, () => { return \"closure\" }, words.stamp)\n  out = words.say(r)\n"));
    assert_eq!(words.said(), vec![json!(["stamp", "closure", "stamp"])]);
    assert_eq!(words.configs("stamp"), vec![json!({}), json!({})]);
}

#[test]
fn a_plugin_is_handed_to_a_parameter_typed_as_a_function() {
    let using = "function use(g: <(n: <text>) => <text>>): <text> {\n  return g(\"Vireo Robotics\")\n}\n";
    for handed in ["words.initials", "initials"] {
        let words = finished(&program(using, &format!("  d = use({handed})\n  out = words.say(d)\n")));
        assert_eq!(words.said(), vec![json!("VR")], "{handed}");
    }
}

#[test]
fn a_plugin_is_returned_from_a_function_and_called() {
    for returned in ["words.initials", "initials"] {
        let pick = format!("function pick(): <(n: <text>) => <text>> {{\n  return {returned}\n}}\n");
        let words = finished(&program(&pick, "  p = pick()\n  d = p(\"Ada Lovelace\")\n  out = words.say(d)\n"));
        assert_eq!(words.said(), vec![json!("AL")], "{returned}");
    }
}

// ── held across a wait ──

/// `state` as plain JSON, off the eval wire.
fn plain(state: &ParkedState) -> Json {
    crate::env::json_of_js(&crate::env::decode(&state.0).unwrap())
}

/// Every descriptor a state holds under `name`, in any scope.
fn held(state: &Json, name: &str) -> Vec<Json> {
    fn walk(json: &Json, name: &str, out: &mut Vec<Json>) {
        match json {
            Json::Object(object) => {
                for (key, value) in object {
                    if (key == "bindings" || key == "captured") && let Some(found) = value.get(name) {
                        out.push(found.clone());
                    }
                    walk(value, name, out);
                }
            }
            Json::Array(items) => items.iter().for_each(|item| walk(item, name, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(state, name, &mut out);
    out
}

/// `source` run to its first `sleep`: the state its timer holds.
fn parked(source: &str) -> ParkedState {
    assert_eq!(errors(source), Vec::<String>::new(), "{source}");
    let (mut words, mut parks) = (Words::default(), Parks::default());
    let outcome = block_on(run(&mut Hosts::new().modules(&mut words).store(&mut parks), &input(source))).unwrap();
    assert!(matches!(outcome, Outcome::Parked(_)), "{outcome:?}");
    assert!(words.asked.is_empty(), "nothing is asked before the wait: {:?}", words.asked);
    parks.timers.pop().unwrap().state
}

/// The run resumed from `state` past its sleep, against `catalog`.
fn resumed(source: &str, state: &ParkedState, catalog: Catalog) -> (Outcome, Words) {
    let (mut words, mut parks) = (Words::default(), Parks::default());
    let input = input(source).catalog(catalog);
    let outcome = block_on(resume(&mut Hosts::new().modules(&mut words).store(&mut parks), &input, state, Wake::Timer)).unwrap();
    (outcome, words)
}

const HELD: &str = "  f = words.initials\n  await sleep(1h)\n  r = f(\"Vireo Robotics\")\n  out = words.say(r)\n";

#[test]
fn a_plugin_held_across_a_wait_is_parked_by_its_registered_name_and_called_on_resume() {
    let source = program("", HELD);
    let state = parked(&source);
    assert_eq!(held(&plain(&state), "f"), vec![json!({ "kind": "opaque", "what": "a plugin", "name": "f", "plugin": "@words/w/initials", "declared": held(&plain(&state), "f")[0]["declared"] })]);
    let (outcome, words) = resumed(&source, &state, catalog());
    assert!(matches!(outcome, Outcome::Finished(_)), "{outcome:?}");
    assert_eq!(words.said(), vec![json!("VR")]);
    assert_eq!(words.configs("initials"), vec![json!({ "name": "Vireo Robotics" })]);
}

#[test]
fn a_resume_whose_catalog_no_longer_has_the_held_plugin_fails_naming_it() {
    let source = program("", HELD);
    let state = parked(&source);
    let mut without: Json = serde_json::from_str(CATALOG).unwrap();
    without["plugins"].as_object_mut().unwrap().remove("@words/w/initials");
    let (outcome, words) = resumed(&source, &state, Catalog::from_json(&without.to_string()).unwrap());
    // The run's own check names it first (a host whose check passes it is
    // held to the engine's word, below).
    let Outcome::Failed(failure) = outcome else { panic!("{outcome:?}") };
    assert_eq!(failure.code.as_deref(), Some("MOVENG_CHECK"), "{failure:?}");
    assert!(failure.message.contains("`words` has no member `initials`"), "{failure:?}");
    assert!(words.asked.is_empty(), "no other plugin is called: {:?}", words.asked);
}

/// A run parked by 0.18.0, written by hand as that release's park writes it
/// (`crates/movement-engine/src/park.rs` at `v0.18.0`, which this tree's
/// matched but for the plugin's form): `g = twice` holds the function as a
/// closure over a copy of the file's scope, and the copy holds the plugin
/// under its import name, `{ kind: "opaque", what: "a plugin", name }`.
const PARKED_BY_0_18_0: &str = r#"["o",[["version",4.0],["address","s1"],["bindingName",null],["scopeChain",["l",[["o",[["bindings",["o",[["twice",["o",[["kind","movement"],["name","twice"]]]],["m",["o",[["kind","movement"],["name","m"]]]],["cron",["o",[["kind","instance"],["instance",["o",[["name","cron"],["adapterSlug","cron"]]]]]]],["manual",["o",[["kind","instance"],["instance",["o",[["name","manual"],["adapterSlug","manual"]]]]]]],["system",["o",[["kind","instance"],["instance",["o",[["name","system"],["adapterSlug","system"]]]]]]],["initials",["o",[["kind","opaque"],["what","a plugin"],["name","initials"]]]]]]]]],["o",[["bindings",["o",[["g",["o",[["kind","closure"],["closure","/statements/1"],["captured",["o",[["twice",["o",[["kind","movement"],["name","twice"]]]],["m",["o",[["kind","movement"],["name","m"]]]],["cron",["o",[["kind","instance"],["instance",["o",[["name","cron"],["adapterSlug","cron"]]]]]]],["manual",["o",[["kind","instance"],["instance",["o",[["name","manual"],["adapterSlug","manual"]]]]]]],["system",["o",[["kind","instance"],["instance",["o",[["name","system"],["adapterSlug","system"]]]]]]],["initials",["o",[["kind","opaque"],["what","a plugin"],["name","initials"]]]]]]],["declared",["o",[["at",["l",[7.0,3.0]]],["type",["o",[["live",true]]]]]]]]]]]]]]]]]],["heldTypes",1.0]]]"#;

/// The program `PARKED_BY_0_18_0` parked, on its `sleep`.
const TWICE: &str = "import { initials } from plugins\n\nfunction twice(n: <text>): <text> {\n  return initials(n)\n}\nfunction m() {\n  g = twice\n  await sleep(1h)\n  r = g(\"Vireo Robotics\")\n}\n";

fn parked_by_0_18_0() -> ParkedState {
    ParkedState(serde_json::from_str(PARKED_BY_0_18_0).unwrap())
}

#[test]
fn the_fixture_is_what_this_engine_parks_but_for_the_plugins_form() {
    let written = serde_json::to_string(&parked(TWICE).0).unwrap();
    let opaque = r#"["o",[["kind","opaque"],["what","a plugin"],["name","initials"]]]"#;
    assert_eq!(written, PARKED_BY_0_18_0.replace(opaque, r#"["o",[["kind","opaque"],["what","a plugin"],["name","initials"],["plugin","initials"]]]"#));
}

#[test]
fn a_run_parked_by_0_18_0_holding_a_plugin_under_its_import_name_resumes_and_calls_it() {
    let (outcome, words) = resumed(TWICE, &parked_by_0_18_0(), catalog());
    assert!(matches!(outcome, Outcome::Finished(_)), "{outcome:?}");
    assert_eq!(words.asked, vec![("initials".to_string(), json!({ "name": "Vireo Robotics" }))]);
}

/// The run resumed from `state` on the JSON route, its check answered clean
/// by the host (so the engine alone judges what the state holds), against
/// the catalog without `removed`: its `done`, and the plugins it asked.
fn resumed_past_a_clean_check(source: &str, state: &ParkedState, removed: &[&str]) -> (Json, Vec<String>) {
    let mut catalog: Json = serde_json::from_str(CATALOG).unwrap();
    for key in removed {
        catalog["plugins"].as_object_mut().unwrap().remove(*key);
    }
    let input = json!({
        "entry": "segment", "source": source, "languageVersion": LANGUAGE_VERSION, "segmentId": "g2", "serves": ["llm.transforms.invoke"],
        "now": NOW, "event": null, "movementName": "m", "args": [], "recording": { "level": "none" },
        "resume": { "state": state.0 }, "catalog": catalog,
    });
    let mut segment = crate::begin(&input.to_string()).unwrap();
    let mut asked = Vec::new();
    let mut step = segment.start().unwrap();
    loop {
        match step {
            crate::executor::Step::Done(done) => return (done, asked),
            crate::executor::Step::Pending(pending) => {
                let request = pending.into_iter().next().expect("a request to answer");
                let value = match (request.family, request.method.as_str()) {
                    ("check", "program") => json!({ "value": { "diagnostics": [], "stamps": [] } }),
                    ("clock", "now") => json!({ "value": { "nowIso": NOW } }),
                    ("control.cancel", _) => json!({ "value": false }),
                    ("trace", "append") => json!({}),
                    ("llm.transforms", "invoke") => {
                        asked.push(request.args["plugin"].as_str().unwrap_or_default().to_string());
                        json!({ "value": ["o", [["text", "asked"]]] })
                    }
                    other => panic!("unexpected {other:?}"),
                };
                step = segment.answer(request.id, crate::read_answer(&value.to_string()).unwrap()).unwrap();
            }
        }
    }
}

#[test]
fn a_held_plugin_the_catalog_no_longer_has_fails_the_resume_naming_it_in_either_form() {
    let (done, asked) = resumed_past_a_clean_check(&program("", HELD), &parked(&program("", HELD)), &["@words/w/initials"]);
    let failure = done.to_string();
    assert!(failure.contains("MOVENG_RUNTIME") && failure.contains("holds the plugin '@words/w/initials', which the catalog no longer has"), "{failure}");
    assert!(asked.is_empty(), "{asked:?}");
    // A bare name reaches the one plugin of that name in any package, so
    // both go.
    let (done, asked) = resumed_past_a_clean_check(TWICE, &parked_by_0_18_0(), &["initials", "@words/w/initials"]);
    let failure = done.to_string();
    assert!(failure.contains("MOVENG_RUNTIME") && failure.contains("holds the plugin 'initials', which the catalog no longer has"), "{failure}");
    assert!(asked.is_empty(), "{asked:?}");
}

// ── the cost cap ──

const FETCHED: &str = "  r = map([\"a\", \"b\"], words.fetch)\n  out = words.say(r)\n";

/// `source` run under a cap of 500 (each fetch costs 600), with `parks` if given.
fn capped(source: &str, parks: Option<&mut Parks>) -> (Outcome, Words) {
    capped_by(source, parks, Words::default())
}

fn capped_by(source: &str, parks: Option<&mut Parks>, mut words: Words) -> (Outcome, Words) {
    assert_eq!(errors(source), Vec::<String>::new(), "{source}");
    let mut input = input(source);
    input.cost_cap_microdollars = Some(500.0);
    let time = words.time.clone();
    let hosts = Hosts::new().modules(&mut words);
    let outcome = match parks {
        Some(parks) => time.block_on(run(&mut hosts.store(parks), &input)),
        None => time.block_on(run(&mut { hosts }, &input)),
    };
    (outcome.unwrap(), words)
}

#[test]
fn a_capped_run_refuses_the_second_members_call_through_a_plugin_value() {
    let (outcome, words) = capped(&program("", FETCHED), None);
    let Outcome::Failed(failure) = outcome else { panic!("{outcome:?}") };
    assert!(failure.message.contains("RunCostCapExceeded") && failure.message.contains("\"spentMicrodollars\":600.0"), "{failure:?}");
    assert_eq!(words.configs("fetch"), vec![json!({ "url": "a" })], "the second member's call is refused before the module is asked");
}

#[test]
fn a_run_paused_at_its_cap_inside_map_resumes_without_asking_the_answered_member_again() {
    let source = program("", FETCHED);
    let mut parks = Parks::default();
    let (outcome, words) = capped(&source, Some(&mut parks));
    assert!(matches!(outcome, Outcome::Parked(_)), "{outcome:?}");
    assert_eq!(words.configs("fetch"), vec![json!({ "url": "a" })]);
    let (address, state) = parks.suspended.pop().expect("the run suspends before the statement that would spend");
    assert_eq!(address, "s0");
    // The operator's resume, the usage reset: the statement runs again.
    let (mut words, mut parks) = (Words::default(), Parks::default());
    let outcome = block_on(resume(&mut Hosts::new().modules(&mut words).store(&mut parks), &input(&source), &state, Wake::Arrival)).unwrap();
    assert!(matches!(outcome, Outcome::Finished(_)), "{outcome:?}");
    assert_eq!(words.configs("fetch"), vec![json!({ "url": "b" })], "the first member's answer is handed back");
    assert_eq!(words.said(), vec![json!(["page a", "page b"])]);
}

/// Three members, two in flight at once, the first answering last: the cap is
/// met by the second while the first is in flight.
const FETCHED_TWO_AT_ONCE: &str = "  r = map([\"a\", \"b\", \"c\"], words.fetch, { concurrency: 2 })\n  out = words.say(r)\n";

#[test]
fn members_in_flight_together_each_keep_their_own_answer_across_a_pause_at_the_cap() {
    let source = program("", FETCHED_TWO_AT_ONCE);
    let mut parks = Parks::default();
    let time = super::test_time::Time::default();
    let (outcome, words) = capped_by(&source, Some(&mut parks), Words { slow_url: Some("a".into()), time, ..Words::default() });
    assert!(matches!(outcome, Outcome::Parked(_)), "{outcome:?}");
    let first_run: Vec<Json> = words.configs("fetch");
    assert!(first_run.contains(&json!({ "url": "a" })) && first_run.contains(&json!({ "url": "b" })) && !first_run.contains(&json!({ "url": "c" })), "{first_run:?}");
    let (_, state) = parks.suspended.pop().expect("the run suspends");
    let (mut words, mut parks) = (Words::default(), Parks::default());
    let outcome = block_on(resume(&mut Hosts::new().modules(&mut words).store(&mut parks), &input(&source), &state, Wake::Arrival)).unwrap();
    assert!(matches!(outcome, Outcome::Finished(_)), "{outcome:?}");
    assert_eq!(words.configs("fetch"), vec![json!({ "url": "c" })], "an answered member is not asked again");
    assert_eq!(words.said(), vec![json!(["page a", "page b", "page c"])], "each member has its own answer");
}

#[test]
fn a_plugin_arm_of_a_combinator_under_the_cap_is_refused_as_a_closure_arms_call_is() {
    // One arm at a time: the first arm's cost is charged before the second asks.
    for arms in ["words.pricey, words.pricey", "() => { return words.pricey() }, () => { return words.pricey() }"] {
        let (outcome, words) = capped(&program("", &format!("  r = all({arms}, {{ concurrency: 1 }})\n")), None);
        let Outcome::Failed(failure) = outcome else { panic!("{outcome:?}: {arms}") };
        assert!(failure.message.contains("RunCostCapExceeded") && failure.message.contains("\"spentMicrodollars\":600.0"), "{failure:?}: {arms}");
        assert_eq!(words.configs("pricey").len(), 1, "the second arm's call is refused before the module is asked: {arms}");
    }
}

/// The trace entries of every kind but a statement's, as plain JSON.
#[derive(Default)]
struct Traced(Vec<Json>);

impl Trace for Traced {
    fn append(&mut self, entries: Vec<Data>) -> HostFuture<()> {
        self.0.extend(entries.iter().map(Data::to_json));
        ready(Ok(()))
    }
}

fn plugin_entries(source: &str) -> Vec<Json> {
    assert_eq!(errors(source), Vec::<String>::new(), "{source}");
    let (mut words, mut traced) = (Words::default(), Traced::default());
    let outcome = block_on(run(&mut Hosts::new().modules(&mut words).trace(&mut traced), &input(source))).unwrap();
    assert!(matches!(outcome, Outcome::Finished(_)), "{outcome:?}");
    traced.0.into_iter().filter(|entry| entry["kind"] == json!("plugin") && entry["plugin"] != json!("@words/w/say")).collect()
}

#[test]
fn a_call_through_a_plugin_value_is_traced_as_a_statement_call_is() {
    let by_statement = plugin_entries(&program("", "  a = words.initials(\"Vireo Robotics\")\n  b = words.initials(\"Ada Lovelace\")\n"));
    assert_eq!(by_statement.len(), 2, "{by_statement:?}");
    for through in [
        "  f = words.initials\n  a = f(\"Vireo Robotics\")\n  b = f(\"Ada Lovelace\")\n",
        "  r = map([\"Vireo Robotics\", \"Ada Lovelace\"], words.initials)\n",
    ] {
        assert_eq!(plugin_entries(&program("", through)), by_statement, "{through}");
    }
}
