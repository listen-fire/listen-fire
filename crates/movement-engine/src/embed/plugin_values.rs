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
            other => panic!("no plugin {other}"),
        };
        ready(Ok(reply))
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
