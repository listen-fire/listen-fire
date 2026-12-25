//! `listen to x-[s:E]-> fire Name { … }`: the function a listen fires,
//! declared on it. The parser lowers it to a function `Name` of one
//! parameter, the last hop's binder; the check types that parameter by what
//! lands (the walk's landing, or the type the listen states for an untyped
//! one), as TypeScript types a callback's parameter from where it is passed.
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
fn a_bare_block_is_refused_with_the_named_form() {
    let refused = movement_parser::parse_program("listen as \"vote\" to chat-[:Channels]->-[i:Messages]-> {\n  return i.Id\n}\n").expect_err("a bare block is refused");
    let message = refused["message"].as_str().unwrap_or_default().to_string();
    assert!(message.contains("write 'listen to chat-[:Channels]->-[i:Messages]-> fire Name { … }'"), "{message}");
}

#[test]
fn the_block_parses_lowers_and_checks() {
    let tree = movement_parser::parse_program("listen as \"Votes in\" to chat-[:Channels]->-[m:Messages]->-[i:Interactions]-> fire Tally {\n  return i.Value\n}\n").expect("parses");
    let statements = tree["statements"].as_array().unwrap();
    assert_eq!(statements.len(), 2, "{tree}");
    assert_eq!((statements[0]["kind"].as_str(), statements[0]["movement"].as_str(), statements[0]["inline"].as_bool()), (Some("listen"), Some("Tally"), Some(true)));
    // `as "…"` is the listen's label; it names nothing.
    assert_eq!(statements[0]["alias"], "Votes in");
    let handler = &statements[1];
    assert_eq!((handler["kind"].as_str(), handler["name"].as_str(), handler["listenHandler"].as_bool()), (Some("movement"), Some("Tally"), Some(true)));
    assert_eq!(handler["params"][0]["name"], "i");
    assert_eq!(handler["params"][0]["type"]["graph"], "chat");
    assert_eq!(handler["params"][0]["span"], serde_json::json!({ "start": { "line": 1, "col": 60 }, "end": { "line": 1, "col": 61 } }));
    assert_eq!(handler["body"][0]["kind"], "return");
    assert_eq!(codes("listen as \"Votes in\" to chat-[:Channels]->-[m:Messages]->-[i:Interactions]-> fire Tally {\n  return i.Value\n}\n"), NONE);
    // A backticked name, as a `function` may have.
    let tree = movement_parser::parse_program("listen to chat-[:Channels]->-[i:Messages]-> fire `Vote count` { return i.Id }\n").expect("parses");
    assert_eq!(tree["statements"][1]["name"], "Vote count");
    assert_eq!(codes("listen to chat-[:Channels]->-[i:Messages]-> fire `Vote count` { return i.Id }\n"), NONE);
}

#[test]
fn the_binder_is_typed_by_the_path() {
    // One hop and several: the binder is what the last one lands.
    assert_eq!(codes("listen to chat-[:Channels]->-[m:Messages WHERE m.Topic == \"lunch\"]-> fire Lunch {\n  return m.Text\n}\n"), NONE);
    assert_eq!(codes("listen to chat-[:Channels]->-[:Messages]->-[i:Interactions]-> fire Tally {\n  x = i.Value\n  return x\n}\n"), NONE);
}

#[test]
fn a_wrong_field_on_the_binder_is_refused() {
    let found = check("listen to chat-[:Channels]->-[:Messages]->-[i:Interactions]-> fire Tally {\n  return i.Topic\n}\n");
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].starts_with("MOV_UNKNOWN_PROPERTY 7:"), "{found:?}");
    assert!(found[0].contains("Topic"), "{found:?}");
    let found = check("listen to chat-[:Channels]->-[m:Messages]-> fire Read {\n  return m.Txt\n}\n");
    assert_eq!(found.len(), 1, "{found:?}");
}

#[test]
fn the_binder_is_typed_by_a_stated_landing() {
    assert_eq!(codes("listen to hooks-[p:Requests]-><Payment> fire Paid {\n  return p.amount + 1\n}\n"), NONE);
    let found = check("listen to hooks-[p:Requests]-><Payment> fire Paid {\n  return p.amout\n}\n");
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("amout"), "{found:?}");
}

#[test]
fn an_earlier_hop_s_binder_is_not_in_the_block() {
    // A listen fires its handler with what lands, alone: `m` is the
    // Message the WHERE tested, not something the handler is handed.
    let found = check("listen to chat-[:Channels]->-[m:Messages]->-[i:Interactions]-> fire Tally {\n  return m.Text\n}\n");
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].starts_with("MOV_NAME_UNRESOLVED 7:"), "{found:?}");
    assert!(found[0].contains("a listen's block sees only the record that landed, named 'i' by the last hop's binder"), "{found:?}");
    // A name no hop binds gets no such hint.
    let found = check("listen to chat-[:Channels]->-[m:Messages]->-[i:Interactions]-> fire Tally {\n  return z.Text\n}\n");
    assert!(found[0].starts_with("MOV_NAME_UNRESOLVED") && !found[0].contains("the last hop's binder"), "{found:?}");
    // Nor does a function written beside the listen.
    let found = check("listen to chat-[:Channels]->-[m:Messages]->-[i:Interactions]-> fire Tally {\n  return i.Value\n}\nfunction f() { return m }\n");
    assert!(found.iter().all(|d| !d.contains("the last hop's binder")), "{found:?}");
}

#[test]
fn the_name_is_held_to_the_rules_of_a_function_s() {
    // A function of that name, before the listen or after it.
    let block = "listen to chat-[:Channels]->-[i:Messages]-> fire Intake {\n  return i.Id\n}\n";
    let function = "function Intake(i: <chat-[:Message]->>) { return i.Id }\n";
    for source in [format!("{function}{block}"), format!("{block}{function}")] {
        let found = check(&source);
        let duplicate: Vec<&String> = found.iter().filter(|d| d.starts_with("MOV_DUPLICATE_DECL")).collect();
        assert_eq!(duplicate.len(), 1, "{source}: {found:?}");
        assert!(duplicate[0].contains("'Intake' is already declared as a function"), "{duplicate:?}");
    }
    // A second listen's block of that name.
    let found = check(&format!("{block}listen to chat-[:Channels]->-[:Messages]->-[i:Interactions]-> fire Intake {{\n  return i.Value\n}}\n"));
    assert_eq!(found.iter().filter(|d| d.starts_with("MOV_DUPLICATE_DECL")).count(), 1, "{found:?}");
    // One name in any letter case.
    let found = codes(&format!("function intake(i: <chat-[:Message]->>) {{ return i.Id }}\n{block}"));
    assert!(found.contains(&"MOV_FUNCTION_NAME_COLLISION".to_string()), "{found:?}");
    // A built-in's name, in any letter case, and a core word.
    for name in ["kg_exists", "KG_VALUE", "Extract_Value"] {
        let found = check(&format!("listen to chat-[:Channels]->-[i:Messages]-> fire {name} {{\n  return i.Id\n}}\n"));
        let refused: Vec<&String> = found.iter().filter(|d| d.starts_with("MOV_FUNCTION_NAME_COLLISION")).collect();
        assert_eq!(refused.len(), 1, "{name}: {found:?}");
        assert!(refused[0].contains("is the built-in"), "{refused:?}");
    }
    assert!(codes("listen to chat-[:Channels]->-[i:Messages]-> fire count {\n  return i.Id\n}\n").contains(&"MOV_V5_HIDES_BUILTIN".to_string()));
    // Two listens may share a label: it names nothing, so only the
    // listens' own rule on labels applies.
    let found = codes("listen as \"Votes\" to chat-[:Channels]->-[i:Messages]-> fire Votes {\n  return i.Id\n}\n");
    assert_eq!(found, NONE);
}

#[test]
fn nothing_else_calls_or_fires_the_block() {
    let found = check("listen to chat-[:Channels]->-[i:Messages]-> fire Vote {\n  return i.Id\n}\nfunction other(m: <chat-[:Message]->>) { return Vote(m) }\nlisten to chat-[:Channels]->-[m:Messages WHERE m.Topic == \"x\"]-> fire other\n");
    let called: Vec<&String> = found.iter().filter(|d| d.starts_with("MOV_LISTEN_HANDLER_CALLED")).collect();
    assert_eq!(called.len(), 1, "{found:?}");
    assert!(called[0].contains("'Vote' is declared by a listen's block") && called[0].contains("declare it with `function Vote(…) { … }`"), "{called:?}");
    let found = codes("listen to chat-[:Channels]->-[i:Messages]-> fire Vote {\n  return i.Id\n}\nlisten to chat-[:Channels]->-[:Messages]->-[:Interactions]-> fire Vote\n");
    assert!(found.contains(&"MOV_LISTEN_HANDLER_CALLED".to_string()), "{found:?}");
}

#[test]
fn the_named_form_still_fires_a_function() {
    assert_eq!(codes("function vote(i: <chat-[:Interaction]->>) { return i.Value }\nlisten to chat-[:Channels]->-[:Messages]->-[:Interactions]-> fire vote\n"), NONE);
}

/// `chat` with a message's `Author`, which may be absent, and its `Count`;
/// and a host's pure function `isMember(claim: <text>)`, imported as `team`.
fn with_host_function() -> CatalogSnapshot {
    let catalog = CATALOG
        .replace(r#""Topic":"text","Text":"text"}"#, r#""Topic":"text","Text":"text","Author":{"kind":"maybeAbsent","of":"text"},"Count":"number"}"#)
        .replace(
            r#""plugins":{}"#,
            r#""plugins":{"@acme/team/isMember":{"package":"@acme/team","name":"isMember","args":["claim"],"requiredArgs":["claim"],"argTypes":{"claim":"text"},"priced":false,"pure":true,"effects":{},"output":{"kind":"value","type":"boolean"}}}"#,
        );
    CatalogSnapshot::load(&catalog).unwrap()
}

fn host_function_codes(source: &str) -> Vec<String> {
    let source = format!("import {{ `@acme/team` as team }} from plugins\n{PRELUDE}{source}");
    movement_checker::check_source(&source, &with_host_function(), options())
        .unwrap_or_else(|e| panic!("{source}: {e:?}"))
        .into_iter()
        .filter(|d| d.is_error())
        .map(|d| d.code)
        .collect()
}

/// The block's parameter is typed by the path, filter and all. The host
/// function in the filter is the listen's walk's to judge, so the block's
/// type must not type the filter again and leave its call unjudged.
#[test]
fn a_block_s_listen_may_hand_a_tested_field_to_a_host_function() {
    let listen = "listen to chat-[:Channels]->-[m:Messages WHERE m.Author != null AND team.isMember(m.Author)]-> fire Took {\n  return m.Id\n}\n";
    assert_eq!(host_function_codes(listen), NONE);
}

/// The call in the filter is held to the function's signature, as the same
/// call in a body is, and said once.
#[test]
fn a_host_function_in_a_block_s_listen_filter_is_judged_as_a_function_call() {
    let in_body = host_function_codes("function g(n: <number>): <boolean> {\n  return team.isMember(n)\n}\n");
    assert_eq!(in_body.len(), 1, "{in_body:?}");
    let listen = "listen to chat-[:Channels]->-[m:Messages WHERE team.isMember(m.Count)]-> fire Took {\n  return m.Id\n}\n";
    assert_eq!(host_function_codes(listen), in_body);
}

/// A parameter's type written as a walk may hold the same call in its
/// WHERE: it is judged once, where the type is written.
#[test]
fn a_host_function_in_a_written_type_s_where_is_judged_as_a_function_call() {
    let in_body = host_function_codes("function g(n: <number>): <boolean> {\n  return team.isMember(n)\n}\n");
    let typed = "function took(m: <chat-[:Channels]->-[m:Messages WHERE team.isMember(m.Count)]->>) {\n  return m.Id\n}\n";
    assert_eq!(host_function_codes(typed), in_body);
}

/// The graph draws the listen firing its block, as it draws one firing a
/// declared function: the block is that function, by its name.
#[test]
fn the_story_draws_the_listen_firing_its_block() {
    let source = format!("{PRELUDE}listen as \"Votes in\" to chat-[:Channels]->-[:Messages]->-[i:Interactions]-> fire Tally {{\n  return i.Value\n}}\n");
    let story = movement_checker::story::story_analysis_json(&source, CATALOG, options());
    let listens: Vec<&serde_json::Value> = story["nodes"].as_array().unwrap().iter().filter(|n| n["kind"] == "listen").collect();
    assert_eq!(listens.len(), 1, "{story}");
    assert_eq!((&listens[0]["fires"], &listens[0]["firesMovement"]), (&serde_json::json!("Tally"), &serde_json::json!(true)), "{story}");
}
