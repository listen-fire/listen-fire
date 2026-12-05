//! `listen to x-[s:E]-> { … }`: the block a listen fires, written on its
//! path. The parser lowers it to a function of one parameter, named by the
//! last hop's binder; the check types that parameter by what lands (the
//! walk's landing, or the type the listen states for an untyped one), as
//! TypeScript types a callback's parameter from where it is passed.
//!
//! - `chat`: Channels → Messages (announced) → Interactions (announced).
//! - `hooks`: Requests, a webhook's body its module never describes.

use movement_checker::CheckOptions;
use movement_parser::catalog::types::CatalogSnapshot;

const CATALOG: &str = r#"{"adapters":{
  "chat":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
    "Channel":{"properties":{"Name":"text"},
      "edges":{"Messages":{"target":"Message","listenable":true,"identity":"Id","delivery":"connection","carries":["Channels"],
        "capability":{"filter":"native","supportsLimit":false}}},
      "propertyCapabilities":{"Name":{"filterOperators":["eq"]}}},
    "Message":{"properties":{"Id":"text","Topic":"text","Text":"text"},
      "edges":{"Interactions":{"target":"Interaction","readable":false,"listenable":true,"identity":"Id","delivery":"connection","carries":["Channels","Messages"]}},
      "propertyCapabilities":{"Topic":{"filterOperators":["eq"]}}},
    "Interaction":{"properties":{"Id":"text","Value":"text"},"edges":{}}},
    "collections":{"Channels":{"target":"Channel","capability":{"filter":"native","supportsLimit":false}}},
    "writableRoots":{}}}},
  "hooks":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
    "Request":{"properties":{},"edges":{},"undescribed":true}},
    "collections":{"Requests":{"target":"Request","readable":false,"listenable":true,"delivery":"connection"}},
    "writableRoots":{}}}}
},"credentials":{},"plugins":{}}"#;

/// Five lines, so the source after it starts on line 6.
const PRELUDE: &str = "import { chat as chat_module, hooks as hooks_module } from adapters
chat = connect chat_module; hooks = connect hooks_module
node Payment {\n  amount: <number>\n}
";

fn options() -> CheckOptions<'static> {
    CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones }
}

fn check(source: &str) -> Vec<String> {
    let source = format!("{PRELUDE}{source}");
    let catalog = CatalogSnapshot::load(CATALOG).unwrap();
    movement_checker::check_source(&source, &catalog, options())
        .unwrap_or_else(|e| panic!("{source}: {e:?}"))
        .into_iter()
        .map(|d| format!("{} {}:{}-{}:{} {}", d.code, d.span.start.line, d.span.start.col, d.span.end.line, d.span.end.col, d.message))
        .collect()
}

fn codes(source: &str) -> Vec<String> {
    check(source).into_iter().map(|d| d.split(' ').next().unwrap_or_default().to_string()).collect()
}

const NONE: [&str; 0] = [];

#[test]
fn the_block_parses_lowers_and_checks() {
    let tree = movement_parser::parse_program("listen as \"vote\" to chat-[:Channels]->-[m:Messages]->-[i:Interactions]-> {\n  return i.Value\n}\n").expect("parses");
    let statements = tree["statements"].as_array().unwrap();
    assert_eq!(statements.len(), 2, "{tree}");
    assert_eq!((statements[0]["kind"].as_str(), statements[0]["movement"].as_str(), statements[0]["inline"].as_bool()), (Some("listen"), Some("vote"), Some(true)));
    let handler = &statements[1];
    assert_eq!((handler["kind"].as_str(), handler["name"].as_str(), handler["listenHandler"].as_bool()), (Some("movement"), Some("vote"), Some(true)));
    assert_eq!(handler["params"][0]["name"], "i");
    assert_eq!(handler["params"][0]["type"]["graph"], "chat");
    assert_eq!(handler["params"][0]["span"], serde_json::json!({ "start": { "line": 1, "col": 56 }, "end": { "line": 1, "col": 57 } }));
    assert_eq!(handler["body"][0]["kind"], "return");
    assert_eq!(codes("listen as \"vote\" to chat-[:Channels]->-[m:Messages]->-[i:Interactions]-> {\n  return i.Value\n}\n"), NONE);
}

#[test]
fn the_binder_is_typed_by_the_path() {
    // One hop and several: the binder is what the last one lands.
    assert_eq!(codes("listen to chat-[:Channels]->-[m:Messages WHERE m.Topic == \"lunch\"]-> {\n  return m.Text\n}\n"), NONE);
    assert_eq!(codes("listen to chat-[:Channels]->-[:Messages]->-[i:Interactions]-> {\n  x = i.Value\n  return x\n}\n"), NONE);
}

#[test]
fn a_wrong_field_on_the_binder_is_refused() {
    let found = check("listen to chat-[:Channels]->-[:Messages]->-[i:Interactions]-> {\n  return i.Topic\n}\n");
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].starts_with("MOV_UNKNOWN_PROPERTY 7:"), "{found:?}");
    assert!(found[0].contains("'Topic'") || found[0].contains("Topic"), "{found:?}");
    let found = check("listen to chat-[:Channels]->-[m:Messages]-> {\n  return m.Txt\n}\n");
    assert_eq!(found.len(), 1, "{found:?}");
}

#[test]
fn the_binder_is_typed_by_a_stated_landing() {
    assert_eq!(codes("listen to hooks-[p:Requests]-><Payment> {\n  return p.amount + 1\n}\n"), NONE);
    let found = check("listen to hooks-[p:Requests]-><Payment> {\n  return p.amout\n}\n");
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("amout"), "{found:?}");
}

#[test]
fn an_earlier_hop_s_binder_is_not_in_the_block() {
    // A listen fires its handler with what lands, alone: `m` is the
    // Message the WHERE tested, not something the handler is handed.
    let found = check("listen to chat-[:Channels]->-[m:Messages]->-[i:Interactions]-> {\n  return m.Text\n}\n");
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].starts_with("MOV_NAME_UNRESOLVED 7:"), "{found:?}");
    assert!(found[0].contains("a listen's block sees only the record that landed, named 'i' by the last hop's binder"), "{found:?}");
    // A name no hop binds gets no such hint.
    let found = check("listen to chat-[:Channels]->-[m:Messages]->-[i:Interactions]-> {\n  return z.Text\n}\n");
    assert!(found[0].starts_with("MOV_NAME_UNRESOLVED") && !found[0].contains("the last hop's binder"), "{found:?}");
    // Nor does a function written beside the listen.
    let found = check("listen to chat-[:Channels]->-[m:Messages]->-[i:Interactions]-> {\n  return i.Value\n}\nfunction f() { return m }\n");
    assert!(found.iter().all(|d| !d.contains("the last hop's binder")), "{found:?}");
}

#[test]
fn an_alias_that_is_a_built_in_s_name_is_refused() {
    // The block would be a function of that name: it would shadow the
    // built-in, or turn a call of the built-in into a call of the block.
    for alias in ["kg_exists", "KG_VALUE", "Extract_Value"] {
        let found = check(&format!("listen as \"{alias}\" to chat-[:Channels]->-[i:Messages]-> {{\n  return i.Id\n}}\n"));
        let refused: Vec<&String> = found.iter().filter(|d| d.starts_with("MOV_FUNCTION_NAME_COLLISION")).collect();
        assert_eq!(refused.len(), 1, "{alias}: {found:?}");
        assert!(refused[0].contains("is the built-in"), "{refused:?}");
    }
    // A core word is refused already, as any name is.
    assert!(codes("listen as \"count\" to chat-[:Channels]->-[i:Messages]-> {\n  return i.Id\n}\n").contains(&"MOV_V5_HIDES_BUILTIN".to_string()));
    assert_eq!(codes("listen as \"tally\" to chat-[:Channels]->-[i:Messages]-> {\n  return i.Id\n}\n"), NONE);
}

#[test]
fn a_handler_name_two_things_resolve_to_is_refused() {
    let found = check("listen as \"vote\" to chat-[:Channels]->-[i:Messages]-> {\n  return i.Id\n}\nlisten as \"vote\" to chat-[:Channels]->-[:Messages]->-[i:Interactions]-> {\n  return i.Id\n}\n");
    let clash: Vec<&String> = found.iter().filter(|d| d.starts_with("MOV_LISTEN_HANDLER_CLASH")).collect();
    assert_eq!(clash.len(), 1, "{found:?}");
    assert!(clash[0].contains("Two listens' blocks are both named 'vote'"), "{clash:?}");
    let found = check("function vote(i: <chat-[:Message]->>) { return i.Id }\nlisten as \"Vote\" to chat-[:Channels]->-[i:Messages]-> {\n  return i.Id\n}\n");
    assert_eq!(found.iter().filter(|d| d.starts_with("MOV_LISTEN_HANDLER_CLASH")).count(), 1, "{found:?}");
    assert!(found.iter().any(|d| d.contains("'Vote' names a listen's block, and 'vote' is a function")), "{found:?}");
    // Two listens on one path, with no alias: their names are one.
    let found = codes("listen to chat-[:Channels]->-[i:Messages]-> {\n  return i.Id\n}\nlisten to chat-[:Channels]->-[i:Messages]-> {\n  return i.Text\n}\n");
    assert!(found.contains(&"MOV_LISTEN_HANDLER_CLASH".to_string()), "{found:?}");
}

#[test]
fn nothing_else_calls_or_fires_the_block() {
    let found = check("listen as \"vote\" to chat-[:Channels]->-[i:Messages]-> {\n  return i.Id\n}\nfunction other(m: <chat-[:Message]->>) { return vote(m) }\nlisten to chat-[:Channels]->-[m:Messages WHERE m.Topic == \"x\"]-> fire other\n");
    assert!(found.iter().any(|d| d.starts_with("MOV_LISTEN_HANDLER_CALLED") && d.contains("'vote' is the block of a listen")), "{found:?}");
    let found = codes("listen as \"vote\" to chat-[:Channels]->-[i:Messages]-> {\n  return i.Id\n}\nlisten to chat-[:Channels]->-[:Messages]->-[:Interactions]-> fire vote\n");
    assert!(found.contains(&"MOV_LISTEN_HANDLER_CALLED".to_string()), "{found:?}");
}

#[test]
fn the_named_form_still_fires_a_function() {
    assert_eq!(codes("function vote(i: <chat-[:Interaction]->>) { return i.Value }\nlisten to chat-[:Channels]->-[:Messages]->-[:Interactions]-> fire vote\n"), NONE);
}

/// The graph draws the listen firing its block, as it draws one firing a
/// named function: the block is that function, by its name.
#[test]
fn the_story_draws_the_listen_firing_its_block() {
    let source = format!("{PRELUDE}listen as \"vote\" to chat-[:Channels]->-[:Messages]->-[i:Interactions]-> {{\n  return i.Value\n}}\n");
    let story = movement_checker::story::story_analysis_json(&source, CATALOG, options());
    let listens: Vec<&serde_json::Value> = story["nodes"].as_array().unwrap().iter().filter(|n| n["kind"] == "listen").collect();
    assert_eq!(listens.len(), 1, "{story}");
    assert_eq!((&listens[0]["fires"], &listens[0]["firesMovement"]), (&serde_json::json!("vote"), &serde_json::json!(true)), "{story}");
}
