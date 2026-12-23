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
/// `size(name; unit?)` for a sort's key, `long(name; min?)` for a filter, `say(v)` to hand a value out of the
/// run, and `fetch(url)`, `append(acc, url)` and `weigh(name)`, which are priced. `initials` again under its bare
/// name, for an import of the plugin itself.
const CATALOG: &str = r#"{"adapters":{},"credentials":{},"plugins":{
  "@words/w/initials": { "args": ["name", "separator"], "requiredArgs": ["name"], "argTypes": { "name": "text", "separator": "text" }, "priced": false, "effects": {}, "output": { "kind": "value", "type": "text" }, "package": "@words/w", "name": "initials" },
  "@words/w/stamp": { "args": ["separator"], "argTypes": { "separator": "text" }, "priced": false, "effects": {}, "output": { "kind": "value", "type": "text" }, "package": "@words/w", "name": "stamp" },
  "@words/w/join": { "args": ["acc", "name", "separator"], "requiredArgs": ["acc", "name"], "argTypes": { "acc": "text", "name": "text", "separator": "text" }, "priced": false, "effects": {}, "output": { "kind": "value", "type": "text" }, "package": "@words/w", "name": "join" },
  "@words/w/size": { "args": ["name", "unit"], "requiredArgs": ["name"], "argTypes": { "name": "text", "unit": "text" }, "priced": false, "effects": {}, "output": { "kind": "value", "type": "number" }, "package": "@words/w", "name": "size" },
  "@words/w/pricey": { "args": ["separator"], "argTypes": { "separator": "text" }, "priced": true, "effects": {}, "output": { "kind": "value", "type": "text" }, "package": "@words/w", "name": "pricey" },
  "@words/w/say": { "args": ["v"], "requiredArgs": ["v"], "argTypes": { "v": "json" }, "priced": false, "effects": {}, "output": { "kind": "value", "type": "text" }, "package": "@words/w", "name": "say" },
  "@words/w/fetch": { "args": ["url"], "requiredArgs": ["url"], "argTypes": { "url": "text" }, "priced": true, "effects": {}, "output": { "kind": "value", "type": "text" }, "package": "@words/w", "name": "fetch" },
  "@words/w/append": { "args": ["acc", "url"], "requiredArgs": ["acc", "url"], "argTypes": { "acc": "text", "url": "text" }, "priced": true, "effects": {}, "output": { "kind": "value", "type": "text" }, "package": "@words/w", "name": "append" },
  "@words/w/long": { "args": ["name", "min"], "requiredArgs": ["name"], "argTypes": { "name": "text", "min": "number" }, "priced": false, "effects": {}, "output": { "kind": "value", "type": "boolean" }, "package": "@words/w", "name": "long" },
  "@words/w/weigh": { "args": ["name"], "requiredArgs": ["name"], "argTypes": { "name": "text" }, "priced": true, "effects": {}, "output": { "kind": "value", "type": "number" }, "package": "@words/w", "name": "weigh" },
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
        let short = call.plugin.rsplit('/').next().unwrap_or_default().to_string();
        if let Some(split) = short.find(|c: char| c.is_ascii_uppercase()).filter(|_| ["echo", "fold", "len", "arm"].iter().any(|k| short.starts_with(k))) {
            let (kind, key) = (&short[..split], short[split..].to_ascii_lowercase());
            let input = |at: usize| config.as_object().and_then(|o| o.values().nth(at)).and_then(Json::as_str).unwrap_or_default().to_string();
            let named = NAMED.iter().find(|(k, _)| *k == key.as_str()).map(|(_, n)| *n).unwrap_or_default();
            let given = config.get(named).and_then(Json::as_str).unwrap_or_default().to_string();
            let reply = match kind {
                "echo" => value(Data::text(given)),
                "fold" => value(Data::text(format!("{given}{}", text("item")))),
                "len" => value(Data::Number(given.len() as f64)),
                "arm" => value(Data::text("arm")),
                _ => value(Data::text(input(0))),
            };
            return ready(Ok(reply));
        }
        let reply = match short.as_str() {
            "initials" => value(Data::text(initials_of(&text("name"), &separator))),
            "stamp" => value(Data::text(format!("stamp{separator}"))),
            "join" => value(Data::text(format!("{}{separator}{}", text("acc"), initials_of(&text("name"), "")))),
            "size" => value(Data::Number(text("name").len() as f64)),
            "long" => value(Data::Bool(text("name").len() as f64 > config.get("min").and_then(Json::as_f64).unwrap_or(3.0))),
            "say" => value(Data::text("said")),
            "fetch" => PluginReply { data: Some(Data::map([("value", Data::text(format!("page {}", text("url"))))])), cost: vec![Cost { source: "plugin:fetch".into(), microdollars: 600.0 }], ..PluginReply::default() },
            "append" => PluginReply { data: Some(Data::map([("value", Data::text(format!("{}{}", text("acc"), text("url"))))])), cost: vec![Cost { source: "plugin:append".into(), microdollars: 600.0 }], ..PluginReply::default() },
            "weigh" => PluginReply { data: Some(Data::map([("value", Data::Number(text("name").len() as f64))])), cost: vec![Cost { source: "plugin:weigh".into(), microdollars: 600.0 }], ..PluginReply::default() },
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
    joins: Vec<(String, i64)>,
    exports: Vec<(String, BranchExport)>,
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
    fn record_join(&mut self, frame: &str, parked_children: i64) -> HostFuture<()> {
        match self.joins.iter_mut().find(|(f, _)| f == frame) {
            Some(join) => join.1 = parked_children,
            None => self.joins.push((frame.into(), parked_children)),
        }
        ready(Ok(()))
    }
    fn decrement_join(&mut self, frame: &str, _branch: &str, _leaf: &str) -> HostFuture<bool> {
        ready(match self.joins.iter_mut().find(|(f, _)| f == frame) {
            Some(join) => {
                join.1 -= 1;
                Ok(join.1 == 0)
            }
            None => Err("no such join".into()),
        })
    }
    fn persist_branch_export(&mut self, frame: &str, export: BranchExport) -> HostFuture<()> {
        self.exports.push((frame.into(), export));
        ready(Ok(()))
    }
    fn collect_branch_exports(&mut self, frame: &str) -> HostFuture<Vec<BranchExport>> {
        ready(Ok(self.exports.iter().filter(|(f, _)| f == frame).map(|(_, e)| e.clone()).collect()))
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

/// `CATALOG` without the plugins `removed`.
fn catalog_without(removed: &[&str]) -> Json {
    let mut catalog: Json = serde_json::from_str(CATALOG).unwrap();
    for key in removed {
        catalog["plugins"].as_object_mut().unwrap().remove(*key);
    }
    catalog
}

/// The run resumed from `state` on the JSON route, its check answered clean
/// by the host (so the engine alone judges what the state holds), against
/// `catalog`: its `done`, and the plugins it asked.
fn resumed_past_a_clean_check(source: &str, state: &ParkedState, catalog: Json) -> (Json, Vec<String>) {
    let input = json!({
        "entry": "segment", "source": source, "languageVersion": LANGUAGE_VERSION, "segmentId": "g2", "serves": ["llm.transforms.invoke"],
        "now": NOW, "event": null, "movementName": "m", "args": [], "recording": { "level": "none" },
        "resume": { "state": state.0 }, "catalog": catalog,
    });
    past_a_clean_check(&input)
}

/// The segment `input` begins run to its end, its host answering its check
/// clean: what it ended with, and each plugin it asked.
fn past_a_clean_check(input: &Json) -> (Json, Vec<String>) {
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
    let (done, asked) = resumed_past_a_clean_check(&program("", HELD), &parked(&program("", HELD)), catalog_without(&["@words/w/initials"]));
    let failure = done.to_string();
    assert!(failure.contains("MOVENG_RUNTIME") && failure.contains("holds the plugin '@words/w/initials', which the catalog no longer has"), "{failure}");
    assert!(asked.is_empty(), "{asked:?}");
    // A bare name reaches the one plugin of that name in any package, so
    // both go.
    let (done, asked) = resumed_past_a_clean_check(TWICE, &parked_by_0_18_0(), catalog_without(&["initials", "@words/w/initials"]));
    let failure = done.to_string();
    assert!(failure.contains("MOVENG_RUNTIME") && failure.contains("holds the plugin 'initials', which the catalog no longer has"), "{failure}");
    assert!(asked.is_empty(), "{asked:?}");
}

/// A bare name two packages now serve resumes to neither, and says why.
#[test]
fn a_held_bare_plugin_name_two_packages_now_serve_fails_the_resume_saying_so() {
    let mut catalog = catalog_without(&["initials"]);
    let mut other = catalog["plugins"]["@words/w/initials"].clone();
    other["package"] = json!("@other/o");
    catalog["plugins"]["@other/o/initials"] = other;
    let (done, asked) = resumed_past_a_clean_check(TWICE, &parked_by_0_18_0(), catalog);
    let failure = done.to_string();
    assert!(failure.contains("MOVENG_RUNTIME") && failure.contains("holds the plugin 'initials', which more than one package now serves (@other/o, @words/w)"), "{failure}");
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
    // The second member parks at its own call, as a function written in
    // place would; the op is a join holding its source and the first answer.
    let (address, state) = parks.suspended.pop().expect("the member suspends before the call that would spend");
    assert_eq!(address, "s0.c0.i1.s0");
    assert_eq!(parks.joins, vec![("s0.c0".to_string(), 1)]);
    // The operator's resume, the usage reset: the member's call runs again.
    let mut words = Words::default();
    let outcome = block_on(resume(&mut Hosts::new().modules(&mut words).store(&mut parks), &input(&source), &state, Wake::Arrival)).unwrap();
    assert!(matches!(outcome, Outcome::Finished(_)), "{outcome:?}");
    assert_eq!(words.configs("fetch"), vec![json!({ "url": "b" })], "the first member's answer is kept with the op");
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
    let (address, state) = parks.suspended.pop().expect("the run suspends");
    assert_eq!(address, "s0.c0.i2.s0");
    let mut words = Words::default();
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

// ── a resume whose source reads differently ──

const CRM_CATALOG: &str = r#"{
  "adapters": { "crm": { "constructionArgs": [], "canFire": true, "schemas": { "": {
    "positions": { "Company": { "properties": { "Name": "text" }, "edges": {} } },
    "collections": { "Companies": { "target": "Company" } }
  } } } },
  "credentials": {},
  "plugins": {}
}"#;

/// `CATALOG`'s plugins with `crm`, a system whose `Companies` it reads.
fn crm_catalog() -> Catalog {
    let mut catalog: Json = serde_json::from_str(CATALOG).unwrap();
    let crm: Json = serde_json::from_str(CRM_CATALOG).unwrap();
    catalog["adapters"] = crm["adapters"].clone();
    Catalog::from_json(&catalog.to_string()).unwrap()
}

/// A system whose `Companies` answer the names it is given, in that order,
/// so a second read can answer them in another.
struct Crm {
    names: Vec<&'static str>,
    reads: usize,
}

impl Adapters for Crm {
    fn resolve(&mut self, request: AdapterRequest) -> HostFuture<AdapterInstance> {
        assert_eq!(request.adapter_type, "crm");
        ready(Ok(AdapterInstance { id: "crm".into(), methods: ["resolveEntity", "getFieldValue", "getRelated", "describe"].map(String::from).to_vec() }))
    }

    fn call(&mut self, call: AdapterCall) -> HostFuture<AdapterReply> {
        ready(Ok(match call.method.as_str() {
            "getRelated" => {
                self.reads += 1;
                AdapterReply::ok(Data::List(
                    self.names
                        .iter()
                        .map(|name| {
                            Data::map([(
                                "position",
                                Data::map([
                                    ("recordType", Data::text("Company")),
                                    ("identity", Data::map([("kind", Data::text("stable")), ("recordId", Data::text(*name)), ("data", Data::map([("Name", Data::text(*name))]))])),
                                ]),
                            )])
                        })
                        .collect(),
                ))
            }
            "getFieldValue" => {
                let field = call.args.get("fieldId").and_then(Data::as_text).unwrap_or_default().to_string();
                let data = call.args.get("position").and_then(|p| p.get("identity")).and_then(|i| i.get("data")).cloned();
                AdapterReply::ok(data.and_then(|d| d.get(&field).cloned()).unwrap_or(Data::Null))
            }
            "describe" => AdapterReply::ok(Data::Null),
            "resolveEntity" => AdapterReply::ok(Data::map([("candidates", Data::List(Vec::new()))])),
            other => AdapterReply::error("adapter_error", format!("crm does not answer {other}")),
        }))
    }
}

/// What a run paused at its cap and then resumed did.
struct Resumed {
    /// Where the run suspended.
    address: String,
    /// What the module was asked before the pause, and on the resume.
    before: Vec<(String, Json)>,
    after: Vec<(String, Json)>,
    /// What `say` was handed on the resume.
    said: Vec<Json>,
    /// How many times the resume read `crm`.
    reads: usize,
}

/// `body` in `m()` over `crm`: run under the cap until it pauses (the first
/// read of `Companies` answers `first`), then resumed with the cap lifted
/// against the same store (the second read answers `second`).
fn paused_then_resumed_over_a_reordered_read(body: &str, first: Vec<&'static str>, second: Vec<&'static str>) -> Resumed {
    let source = format!("import {{ `@words/w` as words }} from plugins\nimport {{ crm }} from adapters\n\ncrm0 = connect crm\n\nfunction m() {{\n{body}}}\n");
    let problems: Vec<String> = check(&source, &crm_catalog(), LANGUAGE_VERSION).into_iter().filter(|p| p.severity == Severity::Error).map(|p| format!("{} {}", p.code, p.message)).collect();
    assert_eq!(problems, Vec::<String>::new(), "{source}");
    let mut input = RunInput::new(source.clone(), Event::new("none", Data::Null), NOW).function("m").catalog(crm_catalog());
    input.args = Some(Vec::new());
    let (mut words, mut parks, mut crm) = (Words::default(), Parks::default(), Crm { names: first, reads: 0 });
    let mut capped = input.clone();
    capped.cost_cap_microdollars = Some(500.0);
    let outcome = block_on(run(&mut Hosts::new().modules(&mut words).adapters(&mut crm).store(&mut parks), &capped)).unwrap();
    assert!(matches!(outcome, Outcome::Parked(_)), "{outcome:?}\n{body}");
    let before = words.asked;
    let (address, state) = parks.suspended.pop().expect("the run suspends at its cap");
    let (mut words, mut crm) = (Words::default(), Crm { names: second, reads: 0 });
    let outcome = block_on(resume(&mut Hosts::new().modules(&mut words).adapters(&mut crm).store(&mut parks), &input, &state, Wake::Arrival)).unwrap();
    assert!(matches!(outcome, Outcome::Finished(_)), "{outcome:?}\n{body}");
    Resumed { address, before, said: words.said(), after: words.asked.into_iter().filter(|(plugin, _)| !plugin.ends_with("/say")).collect(), reads: crm.reads }
}

fn asked(plugin: &str, config: Json) -> (String, Json) {
    (format!("@words/w/{plugin}"), config)
}

/// The review's case: a member stopped at the cap parks at its own call, as
/// a member of a function written in place does, and its op keeps the
/// source it read and the members already answered. So the resume reads
/// nothing again, hands each member its own answer, and asks the module
/// only for the member that was stopped. Before, the statement ran again,
/// read the source again (`b`, `a`) and handed member 0 the answer of `a`:
/// `["page a", "page a"]`, with `a` asked twice.
#[test]
fn a_resume_after_the_cap_hands_each_member_of_a_reread_source_its_own_answer() {
    for function in ["words.fetch", "(n) => { return words.fetch(n) }"] {
        let resumed = paused_then_resumed_over_a_reordered_read(&format!("  r = map(crm0-[c:Companies]->.Name, {function})\n  out = words.say(r)\n"), vec!["a", "b"], vec!["b", "a"]);
        assert_eq!(resumed.address, "s0.c0.i1.s0", "{function}");
        assert_eq!(resumed.before, vec![asked("fetch", json!({ "url": "a" }))], "{function}");
        assert_eq!(resumed.after, vec![asked("fetch", json!({ "url": "b" }))], "{function}");
        assert_eq!(resumed.said, vec![json!(["page a", "page b"])], "{function}");
        assert_eq!(resumed.reads, 0, "the source is kept with the op: {function}");
    }
}

/// `reduce` keeps its source and each member's answer as `map` does: the
/// second member is handed what the first carried. (A fold asks its source
/// for an order, so the read is ordered here.)
#[test]
fn a_resumed_reduce_over_a_plugin_carries_the_kept_answer_to_the_kept_member() {
    for function in ["words.append", "(acc, n) => { return words.append(acc, n) }"] {
        let resumed = paused_then_resumed_over_a_reordered_read(&format!("  r = reduce(crm0-[c:Companies ORDER BY c.Name]->.Name, {function}, \"\")\n  out = words.say(r)\n"), vec!["a", "b"], vec!["b", "a"]);
        assert_eq!(resumed.address, "s0.c0.i1.s0", "{function}");
        assert_eq!(resumed.before, vec![asked("append", json!({ "acc": "", "url": "a" }))], "{function}");
        assert_eq!(resumed.after, vec![asked("append", json!({ "acc": "a", "url": "b" }))], "{function}");
        assert_eq!(resumed.said, vec![json!("ab")], "{function}");
        assert_eq!(resumed.reads, 0, "{function}");
    }
}

/// A sort's key over a plugin: each member keeps its own weight, so the
/// order is the members' own whatever a second read would answer.
#[test]
fn a_resumed_sort_by_a_plugin_keeps_each_members_own_key() {
    for function in ["words.weigh", "(n) => { return words.weigh(n) }"] {
        let resumed = paused_then_resumed_over_a_reordered_read(&format!("  r = Number.sort(crm0-[c:Companies]->.Name, {function})\n  out = words.say(r)\n"), vec!["aaa", "b"], vec!["b", "aaa"]);
        assert_eq!(resumed.address, "s0.c0.i1.s0", "{function}");
        assert_eq!(resumed.before, vec![asked("weigh", json!({ "name": "aaa" }))], "{function}");
        assert_eq!(resumed.after, vec![asked("weigh", json!({ "name": "b" }))], "{function}");
        assert_eq!(resumed.said, vec![json!(["b", "aaa"])], "{function}");
        assert_eq!(resumed.reads, 0, "{function}");
    }
}

/// A combinator's plugin arm stopped at the cap parks at its own call, as a
/// closure arm does: the arm already answered is kept, and is not asked
/// again.
#[test]
fn a_resumed_combinator_keeps_its_answered_plugin_arm() {
    for arms in ["words.pricey, words.stamp, words.pricey", "() => { return words.pricey() }, () => { return words.stamp() }, () => { return words.pricey() }"] {
        let resumed = paused_then_resumed_over_a_reordered_read(&format!("  r = all({arms}, {{ concurrency: 1 }})\n  out = words.say(r)\n"), vec![], vec![]);
        assert_eq!(resumed.address, "s0.b2.s0", "{arms}");
        assert_eq!(resumed.before, vec![asked("pricey", json!({})), asked("stamp", json!({}))], "{arms}");
        assert_eq!(resumed.after, vec![asked("pricey", json!({}))], "{arms}");
        assert_eq!(resumed.said, vec![json!(["p", "stamp", "p"])], "{arms}");
    }
}

/// A `suspendAt` address naming a member's call suspends the member there,
/// as it would a member of a function written in place: the module is asked
/// for the members before it only.
#[test]
fn a_suspend_at_address_naming_a_plugin_members_call_suspends_there() {
    for function in ["words.fetch", "(n) => { return words.fetch(n) }"] {
        let source = program("", &format!("  r = map([\"a\", \"b\"], {function})\n  out = words.say(r)\n"));
        let input = json!({
            "entry": "segment", "source": source, "languageVersion": LANGUAGE_VERSION, "segmentId": "g1",
            "serves": ["llm.transforms.invoke", "park.sink.commitSuspension", "park.sink.recordJoin", "park.sink.persistBranchExport"],
            "now": NOW, "event": null, "movementName": "m", "args": [], "recording": { "level": "none" },
            "catalog": serde_json::from_str::<Json>(CATALOG).unwrap(), "suspendAt": ["s0.c0.i1.s0"],
        });
        let mut segment = crate::begin(&input.to_string()).unwrap();
        let (mut asked, mut suspended) = (Vec::new(), Vec::new());
        let mut step = segment.start().unwrap();
        let done = loop {
            match step {
                crate::executor::Step::Done(done) => break done,
                crate::executor::Step::Pending(pending) => {
                    let request = pending.into_iter().next().expect("a request to answer");
                    let value = match (request.family, request.method.as_str()) {
                        ("check", "program") => json!({ "value": { "diagnostics": [], "stamps": [] } }),
                        ("clock", "now") => json!({ "value": { "nowIso": NOW } }),
                        ("control.cancel", _) => json!({ "value": false }),
                        ("trace", "append") => json!({}),
                        ("park.sink", method) => {
                            if method == "commitSuspension" {
                                suspended.push(request.args["address"].as_str().unwrap_or_default().to_string());
                            }
                            json!({ "value": null })
                        }
                        ("llm.transforms", "invoke") => {
                            asked.push(request.args["plugin"].as_str().unwrap_or_default().to_string());
                            json!({ "value": ["o", [["value", "page"]]] })
                        }
                        other => panic!("unexpected {other:?}"),
                    };
                    step = segment.answer(request.id, crate::read_answer(&value.to_string()).unwrap()).unwrap();
                }
            }
        };
        assert_eq!(suspended, vec!["s0.c0.i1.s0".to_string()], "{function}: {done}");
        assert_eq!(asked, vec!["@words/w/fetch".to_string()], "{function}: {done}");
    }
}

// ── a plugin whose argument names are no program's identifiers ──

/// Each name a module may give its required argument that a program could
/// not write as a name: two keywords and a dashed one, by the plugin's suffix.
const NAMED: [(&str, &str); 3] = [("end", "end"), ("in", "in"), ("dash", "user-id")];

fn upper(key: &str) -> String {
    let mut chars = key.chars();
    chars.next().map(|c| c.to_ascii_uppercase().to_string() + chars.as_str()).unwrap_or_default()
}

/// `CATALOG` with, for each of `NAMED`: `echo_<k>(<n>)` and `len_<k>(<n>)` for
/// `map` and a sort, `fold_<k>(<n>, item)` for `reduce`, `arm_<k>(; <n>?)` for an arm.
fn named_catalog() -> Json {
    let mut catalog: Json = serde_json::from_str(CATALOG).unwrap();
    let plugins = catalog["plugins"].as_object_mut().unwrap();
    for (key, name) in NAMED {
        let entry = |plugin: &str, args: Json, required: Json, output: &str| {
            json!({ "args": args, "requiredArgs": required, "argTypes": {}, "priced": false, "effects": {}, "output": { "kind": "value", "type": output }, "package": "@words/w", "name": plugin })
        };
        for (plugin, args, required, output) in [
            (format!("echo{}", upper(key)), json!([name]), json!([name]), "text"),
            (format!("len{}", upper(key)), json!([name]), json!([name]), "number"),
            (format!("fold{}", upper(key)), json!([name, "item"]), json!([name, "item"]), "text"),
            (format!("arm{}", upper(key)), json!([name]), json!([]), "text"),
        ] {
            plugins.insert(format!("@words/w/{plugin}"), entry(&plugin, args, required, output));
        }
    }
    catalog
}

/// `source` checked and run to its end under `catalog`: what `say` was
/// handed, or what stopped it.
fn said_under(source: &str, catalog: &Json) -> Result<Vec<Json>, String> {
    let catalog = Catalog::from_json(&catalog.to_string()).unwrap();
    let problems: Vec<String> = check(source, &catalog, LANGUAGE_VERSION).into_iter().filter(|p| p.severity == Severity::Error).map(|p| format!("{} {}", p.code, p.message)).collect();
    if !problems.is_empty() {
        return Err(format!("check: {problems:?}"));
    }
    let mut words = Words::default();
    match block_on(run(&mut Hosts::new().modules(&mut words), &input(source).catalog(catalog))).unwrap() {
        Outcome::Finished(_) => Ok(words.said()),
        other => Err(format!("{other:?}")),
    }
}

/// A module's argument names are its data: one a program could not write as
/// a name (`end` and `in` are keywords, `user-id` reads as a subtraction) is
/// no name of the function that stands for the plugin. Before, `map` failed
/// "invalid expression … Unexpected END" for `end`, and "'user' is not in
/// scope" for `user-id`.
#[test]
fn a_plugin_whose_argument_no_program_could_name_runs_as_every_kind_of_function() {
    let catalog = named_catalog();
    for (key, _) in NAMED {
        let k = upper(key);
        for (body, said) in [
            (format!("  r = words.echo{k}(\"a\")\n"), json!("a")),
            (format!("  r = map([\"a\", \"b\"], words.echo{k})\n"), json!(["a", "b"])),
            (format!("  r = reduce([\"a\", \"b\"], words.fold{k}, \"\")\n"), json!("ab")),
            (format!("  r = Number.sort([\"ccc\", \"a\"], words.len{k})\n"), json!(["a", "ccc"])),
            (format!("  r = all(words.arm{k}, words.arm{k})\n"), json!(["arm", "arm"])),
        ] {
            let source = program("", &format!("{body}  out = words.say(r)\n"));
            assert_eq!(said_under(&source, &catalog), Ok(vec![said]), "{source}");
        }
    }
}

/// The function's parameters are named so none hides the name the call is
/// made by, here the engine's own first choice.
#[test]
fn a_plugin_held_under_the_engines_first_parameter_name_is_still_the_one_called() {
    let source = program("", "  p0 = words.echoEnd\n  r = map([\"a\", \"b\"], p0)\n  out = words.say(r)\n");
    assert_eq!(said_under(&source, &named_catalog()), Ok(vec![json!(["a", "b"])]));
}

/// The engine's names are its own, so a module that renamed its argument
/// between the park and the resume is asked under its new name. Before, the
/// resume named the parameter from the new catalog: "'address' is not in scope".
#[test]
fn a_member_parked_inside_a_plugin_resumes_after_the_module_renamed_its_argument() {
    let source = program("", FETCHED);
    let mut parks = Parks::default();
    let (outcome, _) = capped(&source, Some(&mut parks));
    assert!(matches!(outcome, Outcome::Parked(_)), "{outcome:?}");
    let (_, state) = parks.suspended.pop().unwrap();
    let mut renamed: Json = serde_json::from_str(CATALOG).unwrap();
    renamed["plugins"]["@words/w/fetch"]["args"] = json!(["address"]);
    renamed["plugins"]["@words/w/fetch"]["requiredArgs"] = json!(["address"]);
    renamed["plugins"]["@words/w/fetch"]["argTypes"] = json!({ "address": "text" });
    let mut words = Words::default();
    let input = input(&source).catalog(Catalog::from_json(&renamed.to_string()).unwrap());
    let outcome = block_on(resume(&mut Hosts::new().modules(&mut words).store(&mut parks), &input, &state, Wake::Arrival)).unwrap();
    assert!(matches!(outcome, Outcome::Finished(_)), "{outcome:?}");
    assert_eq!(words.configs("fetch"), vec![json!({ "address": "b" })]);
}

/// A resume calls the plugin the park held and no other: one the catalog no
/// longer has fails naming it, and nothing is asked, whether the operation
/// names the plugin through its import or through a name holding it.
#[test]
fn a_member_parked_inside_a_plugin_the_catalog_no_longer_has_fails_its_resume_naming_it() {
    for body in [FETCHED, "  f = words.fetch\n  r = map([\"a\", \"b\"], f)\n  out = words.say(r)\n"] {
        let source = program("", body);
        let mut parks = Parks::default();
        let (outcome, _) = capped(&source, Some(&mut parks));
        assert!(matches!(outcome, Outcome::Parked(_)), "{outcome:?}");
        let (_, state) = parks.suspended.pop().unwrap();
        let without = Catalog::from_json(&catalog_without(&["@words/w/fetch"]).to_string()).unwrap();
        let mut words = Words::default();
        let outcome = block_on(resume(&mut Hosts::new().modules(&mut words).store(&mut parks), &input(&source).catalog(without), &state, Wake::Arrival)).unwrap();
        let Outcome::Failed(failure) = outcome else { panic!("{outcome:?}") };
        assert!(failure.message.contains("`words` has no member `fetch`"), "{failure:?}\n{body}");
        assert!(words.asked.is_empty(), "{:?}", words.asked);
    }
}

/// The same refusal where the engine alone judges: the host answers the check
/// clean, so the resume reaches the engine's own lookup of the plugin the
/// parked member was calling, which must name it and ask nothing.
#[test]
fn a_member_parked_inside_a_plugin_the_catalog_no_longer_has_is_refused_by_the_engine_naming_it() {
    // By its import the callee is looked up by the program's own name; held
    // in a name, by the registered name the park wrote.
    for (body, refused) in [(FETCHED, "'words.fetch' is not in scope"), ("  f = words.fetch\n  r = map([\"a\", \"b\"], f)\n  out = words.say(r)\n", "holds the plugin '@words/w/fetch', which the catalog no longer has")] {
        let source = program("", body);
        let mut parks = Parks::default();
        let (outcome, _) = capped(&source, Some(&mut parks));
        assert!(matches!(outcome, Outcome::Parked(_)), "{outcome:?}");
        let (_, state) = parks.suspended.pop().unwrap();
        let (done, asked) = resumed_past_a_clean_check(&source, &state, catalog_without(&["@words/w/fetch"]));
        let failure = done.to_string();
        assert!(failure.contains("MOVENG_RUNTIME") && failure.contains(refused), "{failure}\n{body}");
        assert!(asked.is_empty(), "{asked:?}\n{body}");
    }
}

/// A plugin handed where a function with a different number of required
/// arguments is expected is refused in the function's words, as a function
/// written in place would be, and nothing is asked: the member is neither
/// dropped nor shifted into the plugin's options.
#[test]
fn a_plugin_with_no_required_argument_or_with_two_is_refused_as_map_s_function() {
    for (body, words_of_the_function) in [
        ("words.stamp", "MOV_CALL_ARG_TYPE 'words.stamp' expects { separator?: text } | null for 'options' (argument 1), but each member 'map' hands it is text"),
        ("words.join", "MOV_COLLECTION_OP_ARITY 'map' calls its function with one member at a time, and this one takes 2 or 3"),
    ] {
        let source = program("", &format!("  r = map([\"a\", \"b\"], {body})\n  out = words.say(r)\n"));
        let found = errors(&source);
        assert!(found.len() == 1 && found[0].starts_with(words_of_the_function), "{body}: {found:?}");
        let mut words = Words::default();
        let outcome = block_on(run(&mut Hosts::new().modules(&mut words), &input(&source))).unwrap();
        let Outcome::Failed(failure) = outcome else { panic!("{outcome:?}") };
        assert_eq!(failure.code.as_deref(), Some("MOVENG_CHECK"), "{failure:?}");
        assert!(words.asked.is_empty(), "{body}: {:?}", words.asked);
    }
}

/// The function a parameter typed as a function receives is the one that call
/// handed, so a member parked inside the first call resumes into its plugin,
/// not the second call's.
#[test]
fn a_function_handed_two_different_plugins_runs_each_call_with_its_own_and_resumes_into_the_first() {
    let each = "function each(g: <(n: <text>) => <text>>): <text[]> {\n  return map([\"a\", \"b\"], g)\n}\n";
    let source = program(each, "  x = each(words.fetch)\n  y = each(words.initials)\n  out = words.say([x, y])\n");
    let mut parks = Parks::default();
    let (outcome, words) = capped(&source, Some(&mut parks));
    assert!(matches!(outcome, Outcome::Parked(_)), "{outcome:?}");
    assert_eq!(words.asked.len(), 1, "{:?}", words.asked);
    let (_, state) = parks.suspended.pop().unwrap();
    let mut words = Words::default();
    let outcome = block_on(resume(&mut Hosts::new().modules(&mut words).store(&mut parks), &input(&source), &state, Wake::Arrival)).unwrap();
    assert!(matches!(outcome, Outcome::Finished(_)), "{outcome:?}");
    assert_eq!(words.configs("fetch"), vec![json!({ "url": "b" })]);
    assert_eq!(words.configs("initials"), vec![json!({ "name": "a" }), json!({ "name": "b" })]);
    assert_eq!(words.said(), vec![json!([["page a", "page b"], ["a", "b"]])]);
}

/// `statement` (binding `r`) after `a = words.size("x")` and `n = a + 1`, run
/// to its pause at the cap, then resumed under a catalog where `size` now
/// outputs text, so `n = a + 1`, code the run has passed, no longer checks:
/// whether the park said the type of every value it holds (`heldTypes`), how
/// the resume ended, and what the module was asked on it.
fn resumed_after_passed_code_changed(statement: &str) -> (bool, Outcome, Words) {
    let source = program("", &format!("  a = words.size(\"x\")\n  n = a + 1\n  r = {statement}\n  out = words.say([n, r])\n"));
    let mut parks = Parks::default();
    let (outcome, _) = capped(&source, Some(&mut parks));
    assert!(matches!(outcome, Outcome::Parked(_)), "{outcome:?}\n{statement}");
    let (_, state) = parks.suspended.pop().unwrap();
    let typed = plain(&state)["heldTypes"] == json!(1);
    let mut changed: Json = serde_json::from_str(CATALOG).unwrap();
    changed["plugins"]["@words/w/size"]["output"]["type"] = json!("text");
    let mut words = Words::default();
    let input = input(&source).catalog(Catalog::from_json(&changed.to_string()).unwrap());
    let outcome = block_on(resume(&mut Hosts::new().modules(&mut words).store(&mut parks), &input, &state, Wake::Arrival)).unwrap();
    (typed, outcome, words)
}

/// A plugin handed as a function resumes as the function written in place
/// for it does: its park says the type of every value it holds, so the
/// resume's check is the one that forgives code the run has passed, and the
/// run finishes asking only the member that was stopped.
#[test]
fn a_member_parked_after_the_catalog_changed_code_the_run_had_passed_resumes_in_either_form() {
    let cases = [
        ("map([\"a\", \"b\"], (x) => words.fetch(x))", "map([\"a\", \"b\"], words.fetch)", "fetch"),
        ("reduce([\"a\", \"b\"], (acc, x) => words.append(acc, x), \"\")", "reduce([\"a\", \"b\"], words.append, \"\")", "append"),
        ("Number.sort([\"aaa\", \"b\"], (x) => words.weigh(x))", "Number.sort([\"aaa\", \"b\"], words.weigh)", "weigh"),
        ("all(() => { return words.pricey() }, () => { return words.pricey() }, { concurrency: 1 })", "all(words.pricey, words.pricey, { concurrency: 1 })", "pricey"),
    ];
    let mut differ = Vec::new();
    for (in_place, plugin, priced) in cases {
        let ended = |statement: &str| {
            let (typed, outcome, words) = resumed_after_passed_code_changed(statement);
            let ended = match outcome {
                Outcome::Finished(_) => "Finished".to_string(),
                other => format!("{other:?}"),
            };
            (typed, ended, words.configs(priced), words.said())
        };
        let written = ended(in_place);
        assert_eq!((written.0, written.1.as_str()), (true, "Finished"), "{in_place}");
        let handed = ended(plugin);
        if handed != written {
            differ.push(format!("{plugin}: {handed:?}\n  where {in_place}: {written:?}"));
        }
    }
    assert!(differ.is_empty(), "{}", differ.join("\n"));
}

/// `statement`'s members parked inside `fetch` under a catalog whose `url`
/// is declared `parked` (or not declared), resumed under one whose `url` is
/// `resumed`: how the run ended, and what `fetch` was asked.
fn resumed_after_fetch_input_changed(statement: &str, parked: Option<Json>, resumed: Option<Json>) -> AfterChange {
    let declared = |ty: Option<Json>| {
        let mut catalog: Json = serde_json::from_str(CATALOG).unwrap();
        let types = &mut catalog["plugins"]["@words/w/fetch"]["argTypes"];
        match ty {
            Some(ty) => types["url"] = ty,
            None => *types = json!({}),
        }
        Catalog::from_json(&catalog.to_string()).unwrap()
    };
    let source = program("", &format!("  r = {statement}\n  out = words.say(r)\n"));
    let before = declared(parked);
    let refused: Vec<String> = check(&source, &before, LANGUAGE_VERSION).into_iter().filter(|p| p.severity == Severity::Error).map(|p| p.message).collect();
    assert_eq!(refused, Vec::<String>::new(), "{source}");
    let mut input = input(&source).catalog(before);
    input.cost_cap_microdollars = Some(500.0);
    let mut parks = Parks::default();
    let mut words = Words::default();
    let outcome = block_on(run(&mut Hosts::new().modules(&mut words).store(&mut parks), &input)).unwrap();
    assert!(matches!(outcome, Outcome::Parked(_)), "{outcome:?}\n{statement}");
    let (_, state) = parks.suspended.pop().unwrap();
    let saved = held(&plain(&state), "p0").iter().map(|p0| p0["declared"]["type"].clone()).collect();
    let mut words = Words::default();
    let input = input.catalog(declared(resumed));
    let outcome = block_on(resume(&mut Hosts::new().modules(&mut words).store(&mut parks), &input, &state, Wake::Arrival)).unwrap();
    let ended = match outcome {
        Outcome::Finished(_) => "Finished".to_string(),
        other => format!("{other:?}"),
    };
    AfterChange { ended, asked: words.configs("fetch"), saved }
}

/// How a resumed run ended, what `fetch` was asked, and the type its park
/// saved for the engine's parameter.
#[derive(Debug, PartialEq)]
struct AfterChange {
    ended: String,
    asked: Vec<Json>,
    saved: Vec<Json>,
}

/// A plugin member parked under one catalog resumes under another as the
/// function written in place for it does: where the plugin's input narrows
/// (`json` to `text`) and the members are text, and where the input has no
/// declared type, which the park saves as a value of no known type.
#[test]
fn a_plugin_member_resumes_as_the_function_written_in_place_when_its_input_type_changed_or_was_never_declared() {
    let in_place = "map([\"a\", \"b\"], (x) => words.fetch(x))";
    let plugin = "map([\"a\", \"b\"], words.fetch)";
    for (parked, resumed, saved) in [(Some(json!("json")), Some(json!("text")), json!({ "field": "json" })), (None, None, json!({ "field": null }))] {
        let written = resumed_after_fetch_input_changed(in_place, parked.clone(), resumed.clone());
        assert_eq!((written.ended.as_str(), &written.asked), ("Finished", &vec![json!({ "url": "b" })]), "{parked:?} then {resumed:?}");
        let handed = resumed_after_fetch_input_changed(plugin, parked.clone(), resumed.clone());
        assert_eq!((handed.ended, handed.asked), (written.ended, written.asked), "{parked:?} then {resumed:?}");
        assert_eq!(handed.saved, vec![saved], "{parked:?}");
    }
}

/// A plugin's input of a composite declared type is saved in the catalog's
/// form, which is the form the checker writes a list of text in, and reads
/// back on resume.
#[test]
fn a_plugin_member_of_a_list_input_saves_the_catalogs_form_and_resumes() {
    let list = json!({ "kind": "list", "of": "text" });
    let resumed = resumed_after_fetch_input_changed("map([[\"a\"], [\"b\"]], words.fetch)", Some(list.clone()), Some(list.clone()));
    assert_eq!(resumed.saved, vec![json!({ "field": list })]);
    assert_eq!(serde_json::to_value(movement_checker::types::field::Ty::List { of: std::rc::Rc::new(movement_checker::types::field::Ty::Text), unordered: false }.to_schema()).unwrap(), list);
    assert_eq!(resumed.ended, "Finished");
}

/// What the park of a member stopped inside a plugin saves for the engine's
/// parameter: declared where the program wrote the plugin as the function,
/// with the type of the plugin's input it is handed on to.
#[test]
fn a_plugin_members_parameter_is_saved_where_the_plugin_is_written_as_its_input_type() {
    let source = program("", FETCHED);
    let mut parks = Parks::default();
    let (outcome, _) = capped(&source, Some(&mut parks));
    assert!(matches!(outcome, Outcome::Parked(_)), "{outcome:?}");
    let (_, state) = parks.suspended.pop().unwrap();
    let state = plain(&state);
    let declared: Vec<Json> = held(&state, "p0").iter().map(|p0| p0["declared"].clone()).collect();
    assert_eq!(declared, vec![json!({ "at": [5, 23], "type": { "field": "text" } })], "{state}");
    assert_eq!(state["heldTypes"], json!(1));
}

/// What a reader of the run sees of a plugin member, recorded with values:
/// the member's parameter set under the engine's name (`p0`), then the
/// plugin's own entry, its arguments under the plugin's names.
#[test]
fn a_plugin_members_call_is_traced_as_a_closure_members_is() {
    let source = program("", "  r = map([\"Vireo Robotics\"], words.initials)\n");
    assert_eq!(errors(&source), Vec::<String>::new());
    let (mut words, mut traced) = (Words::default(), Traced::default());
    let outcome = block_on(run(&mut Hosts::new().modules(&mut words).trace(&mut traced), &input(&source).recording(Recording::values()))).unwrap();
    assert!(matches!(outcome, Outcome::Finished(_)), "{outcome:?}");
    let read: Vec<Json> = traced.0.iter().filter(|e| e["kind"] != json!("recording")).map(|e| {
        let mut e = e.clone();
        e.as_object_mut().unwrap().remove("place");
        e
    }).collect();
    assert_eq!(read, vec![
        json!({ "kind": "call", "callee": "m", "frame": "", "args": {} }),
        json!({ "kind": "statement", "address": "s0" }),
        json!({ "kind": "block", "address": "s0.c0", "root": "map", "positions": 1.0, "recorded": 1.0 }),
        json!({ "kind": "assign", "address": "s0.c0.i0", "name": "p0", "value": { "value": "Vireo Robotics" } }),
        json!({ "kind": "assign", "address": "s0.c0.i0", "name": "p1", "value": { "value": null } }),
        json!({ "kind": "statement", "address": "s0.c0.i0.s0" }),
        json!({ "kind": "plugin", "address": "s0.c0.i0.s0", "plugin": "@words/w/initials", "args": { "name": { "value": "Vireo Robotics" } }, "result": { "value": "VR" }, "returned": "value", "fields": ["value"], "durationMs": 0.0 }),
        json!({ "kind": "assign", "address": "s0", "name": "r", "value": { "value": ["VR"] } }),
    ]);
}

// ── a plugin and its twin function, in every place a function is handed ──

/// The twin of each plugin the table hands: a function of the program with
/// the plugin's signature, whose body calls the plugin with what it was
/// handed, so what the module is asked is what the twin was bound.
const TWINS: &str = "function tinitials(name: <text>, options?: <{ separator?: text }>): <text> {\n  return words.initials(name, options)\n}\n\
function tstamp(options?: <{ separator?: text }>): <text> {\n  return words.stamp(options)\n}\n\
function tlong(name: <text>, options?: <{ min?: number }>): <boolean> {\n  return words.long(name, options)\n}\n\
function tsize(name: <text>, options?: <{ unit?: text }>): <number> {\n  return words.size(name, options)\n}\n\
function tjoin(acc: <text>, name: <text>, options?: <{ separator?: text }>): <text> {\n  return words.join(acc, name, options)\n}\n\
function use(g: <(n: <text>) => <text>>): <text> {\n  return g(\"Vireo Robotics\")\n}\n";

/// Each place, with `@initials`, `@stamp`, `@long`, `@size` and `@join`
/// standing for the callee: the plugin, or its twin.
const PLACES: [(&str, &str); 16] = [
    ("map, one required input", "  r = map([\"Vireo Robotics\", \"Ada Lovelace\"], @initials)\n"),
    ("map, every input optional", "  r = map([{ separator: \".\" }, { separator: \"-\" }], @stamp)\n"),
    ("filter", "  r = filter([\"Ada\", \"Vireo Robotics\"], @long)\n"),
    ("a sort", "  r = Number.sort([\"Vireo Robotics\", \"Ada\"], @size)\n"),
    ("reduce, the member in the options' place", "  r = reduce([{ separator: \".\" }, { separator: \"-\" }], @initials, \"Ada Lovelace\")\n"),
    ("reduce, two required inputs", "  r = reduce([\"Vireo Robotics\", \"Ada Lovelace\"], @join, \"\")\n"),
    ("groupBy", "  r = List.groupBy([\"Vireo Robotics\", \"Ada Lovelace\"], @initials)\n"),
    ("keyBy", "  r = List.keyBy([\"Vireo Robotics\", \"Ada Lovelace\"], @initials)\n"),
    ("all", "  r = all(@stamp, @stamp)\n"),
    ("race", "  r = race(@stamp)\n"),
    ("a parameter typed as a function", "  r = use(@initials)\n"),
    ("held in a name, then handed", "  g = @initials\n  r = map([\"Vireo Robotics\"], g)\n"),
    ("called through a name, with options", "  g = @initials\n  r = g(\"Vireo Robotics\", { separator: \".\" })\n"),
    ("called directly, every input optional, with options", "  r = @stamp({ separator: \".\" })\n"),
    ("returned from a function", "  r = use(pick())\n"),
    ("map inside a closure's body", "  h = (xs: <text[]>) => map(xs, @initials)\n  r = h([\"Ada Lovelace\"])\n"),
];

/// `place` with every callee the plugin (`words.<name>`) or its twin (`t<name>`).
fn with_callees(place: &str, twin: bool) -> String {
    ["initials", "stamp", "long", "size", "join"].iter().fold(place.to_string(), |text, name| {
        text.replace(&format!("@{name}"), &if twin { format!("t{name}") } else { format!("words.{name}") })
    })
}

/// What the program said, and what each plugin was asked, in order.
fn told_and_asked(place: &str, twin: bool) -> (Vec<Json>, Vec<(String, Json)>) {
    let pick = format!("function pick(): <(n: <text>) => <text>> {{\n  return {}\n}}\n", if twin { "tinitials" } else { "words.initials" });
    let source = program(&format!("{TWINS}{pick}"), &format!("{}  out = words.say(r)\n", with_callees(place, twin)));
    let words = finished(&source);
    let asked = words.asked.iter().filter(|(plugin, _)| !plugin.ends_with("/say")).cloned().collect();
    (words.said(), asked)
}

/// A plugin handed where a function runs is bound as its twin function is:
/// the same values reach the module, and the program is handed the same
/// answer. Before, `reduce` dropped the member it hands a plugin's options
/// (`{ name: "Ada Lovelace" }`, where the twin sends the separator too), and
/// `map` over a plugin whose inputs are all optional sent none.
#[test]
fn a_plugin_is_bound_as_its_twin_function_is_wherever_a_function_is_handed() {
    let differ: Vec<String> = PLACES
        .iter()
        .filter_map(|(place, written)| {
            let (plugin, twin) = (told_and_asked(written, false), told_and_asked(written, true));
            (plugin != twin).then(|| format!("{place}: plugin {plugin:?}, twin {twin:?}"))
        })
        .collect();
    assert!(differ.is_empty(), "{differ:#?}");
}

/// Two runs parked at their cap, each inside a plugin whose inputs are all
/// optional, by the engine before a plugin handed as a function took its
/// options: its function then had no parameter (`() => words.pricey()`), so
/// the park holds none. Each entry: the body of `m`, what the module was
/// asked before the park, and the store as the park left it.
const PARKED_BEFORE_OPTIONS: &str = include_str!("plugin_parks_before_options.json");

/// The store a fixture entry holds.
fn parks_of(entry: &Json) -> (Parks, ParkedState) {
    let pairs = |key: &str| entry[key].as_array().unwrap().clone();
    let mut parks = Parks {
        sources: pairs("sources").iter().map(|s| s.as_str().unwrap().to_string()).collect(),
        joins: pairs("joins").iter().map(|j| (j[0].as_str().unwrap().to_string(), j[1].as_i64().unwrap())).collect(),
        exports: pairs("exports")
            .iter()
            .map(|e| (e[0].as_str().unwrap().to_string(), BranchExport { branch_address: e[1].as_str().unwrap().to_string(), branch_index: e[2].as_i64().unwrap(), exports: BranchExports(e[3].clone()) }))
            .collect(),
        ..Parks::default()
    };
    let suspended = pairs("suspended");
    let state = ParkedState(suspended[0][1].clone());
    parks.suspended.clear();
    (parks, state)
}

/// A member, and an arm, parked inside a plugin's call before its function
/// took the plugin's options resume under this engine: the options the park
/// holds no value for are absent, as they were when it parked, so the
/// resumed call asks what the parked one would have.
#[test]
fn a_run_parked_inside_a_plugin_before_its_function_took_the_options_resumes() {
    let fixtures: Vec<Json> = serde_json::from_str(PARKED_BEFORE_OPTIONS).unwrap();
    let mut ended = Vec::new();
    for entry in &fixtures {
        let source = program("", entry["body"].as_str().unwrap());
        let (mut parks, state) = parks_of(entry);
        let mut words = Words::default();
        let outcome = block_on(resume(&mut Hosts::new().modules(&mut words).store(&mut parks), &input(&source), &state, Wake::Arrival)).unwrap();
        ended.push((matches!(outcome, Outcome::Finished(_)), words.configs("pricey"), words.said()));
    }
    assert_eq!(ended, vec![(true, vec![json!({})], vec![json!(["p", "p"])]), (true, vec![json!({})], vec![json!(["p", "p"])])]);
}

/// A call written by name reaches the engine only past a host that answers
/// the check clean, which refuses it (MOV_V5_SPELLING): the engine fails it
/// in its own words and asks the module nothing.
#[test]
fn a_plugin_call_written_by_name_past_a_clean_check_fails_and_asks_nothing() {
    let source = program("", "  r = words.initials(name: \"Vireo Robotics\")\n");
    assert!(errors(&source).iter().any(|e| e.starts_with("MOV_V5_SPELLING")), "{:?}", errors(&source));
    let input = json!({
        "entry": "segment", "source": source, "languageVersion": LANGUAGE_VERSION, "segmentId": "g1", "serves": ["llm.transforms.invoke"],
        "now": NOW, "event": null, "movementName": "m", "args": [], "recording": { "level": "none" }, "catalog": serde_json::from_str::<Json>(CATALOG).unwrap(),
    });
    let (done, asked) = past_a_clean_check(&input);
    assert!(done.to_string().contains("'words.initials' is called with arguments by name — the checker should have caught this"), "{done}");
    assert!(asked.is_empty(), "{asked:?}");
}
