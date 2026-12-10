//! The check answer lists each function's walks from a connection
//! (`walks`), each hop as a listen's plan writes one: its edge, the record
//! types it leaves and lands on, its alias and its WHERE whole. A walk is the
//! checker's own, so one written inside `exists(…)`, inside another call or
//! inside a hop's WHERE is listed as one in a statement is, and text in a
//! string that reads like a walk never is.
//!
//! The world: a `dungeon` whose `Things` hold `Items`, `Bells` that ring (an
//! `Item` arrives), and `notes` it writes.

use movement_checker::CheckOptions;
use movement_checker::walk_list::FunctionWalk;
use movement_parser::catalog::types::CatalogSnapshot;
use serde_json::{Value as Json, json};

const CATALOG: &str = r#"{"adapters":{"world":{"canFire":false,"constructionArgs":[],"schemas":{"":{
  "positions":{
    "Thing":{"properties":{"Name":"text","Tags":{"kind":"list","of":"text"}},"edges":{"Holds":{"target":"Item"}}},
    "Item":{"properties":{"Name":"text"},"edges":{}},
    "Note":{"properties":{"Title":"text"},"edges":{}}},
  "collections":{"Things":{"target":"Thing"},"notes":{"target":"Note"},"Bells":{"target":"Item","readable":false,"listenable":true,"delivery":"connection"}},
  "writableRoots":{"Note":{"fields":{"Title":"text"},"resultShape":{"externalId":"text"}}}}}}},
  "credentials":{},"plugins":{}}"#;

/// Three lines, so a function after it starts on line 4.
const PRELUDE: &str = "import { world } from adapters\ndungeon = connect world\n\n";

fn options() -> CheckOptions<'static> {
    CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones }
}

/// `source`'s listed walks, as JSON, after asserting it checks clean.
fn walks_of(source: &str) -> Vec<Json> {
    let source = format!("{PRELUDE}{source}");
    let catalog = CatalogSnapshot::load(CATALOG).unwrap();
    let program = movement_parser::stmt::parse_program(&source, false).unwrap_or_else(|e| panic!("{source}: {}", e.message));
    let answer = movement_checker::answer::check_answer(&program, &catalog, options());
    let errors: Vec<String> = answer.diagnostics.iter().filter(|d| d.severity.is_none()).map(|d| format!("{} {}", d.code, d.message)).collect();
    assert_eq!(errors, Vec::<String>::new(), "{source}");
    let json = answer.to_json();
    assert_eq!(json.get("walks").is_some(), !answer.walks.is_empty());
    answer.walks.iter().map(|walk: &FunctionWalk| serde_json::to_value(walk).unwrap()).collect()
}

/// A hop's WHERE `field == value` (the field of the record the hop lands on)
/// as a plan writes it.
fn equals(field: &str, value: &str) -> Json {
    json!({ "type": "compare", "op": "eq", "left": { "type": "edge_property", "propertyTypeId": field, "fieldOnly": true }, "right": { "type": "static", "value": value } })
}

#[test]
fn a_walk_in_a_function_body_is_listed_with_each_hop_s_edge_types_and_filter() {
    let walks = walks_of("function look() {\n  held = dungeon-[t:Things WHERE t.Name == \"chest\"]->-[i:Holds WHERE i.Name == \"key\"]->\n  return held\n}\n");
    assert_eq!(walks.len(), 1, "{walks:#?}");
    assert_eq!(walks[0]["movement"], "look");
    assert_eq!(walks[0]["connection"], "dungeon");
    assert_eq!(walks[0]["adapter"], "world");
    assert_eq!(walks[0].get("awaited"), None);
    assert_eq!(walks[0]["span"]["start"]["line"], 5);
    let hops = walks[0]["hops"].as_array().unwrap();
    assert_eq!(hops.len(), 2);
    assert_eq!((&hops[0]["edge"], &hops[0]["from"], &hops[0]["to"], &hops[0]["alias"]), (&json!("Things"), &json!(""), &json!("Thing"), &json!("t")));
    assert_eq!((&hops[1]["edge"], &hops[1]["from"], &hops[1]["to"], &hops[1]["alias"]), (&json!("Holds"), &json!("Thing"), &json!("Item"), &json!("i")));
    assert_eq!(hops[0]["filter"], equals("Name", "chest"), "{:#}", hops[0]);
    assert_eq!(hops[1]["filter"], equals("Name", "key"), "{:#}", hops[1]);
    assert_eq!(hops[0].get("direction"), None);
}

#[test]
fn a_walk_inside_exists_is_listed() {
    let walks = walks_of("function seen() {\n  if (exists(dungeon-[t:Things WHERE t.Name == \"bear\"]->)) {\n    return 1\n  }\n  return 0\n}\n");
    assert_eq!(walks.len(), 1, "{walks:#?}");
    assert_eq!(walks[0]["movement"], "seen");
    assert_eq!(walks[0]["hops"], json!([{ "edge": "Things", "from": "", "to": "Thing", "alias": "t", "filter": equals("Name", "bear") }]));
}

#[test]
fn a_walk_inside_another_call_is_listed_whatever_its_filter_calls() {
    let walks = walks_of(concat!(
        "function bear() {\n  b = only(dungeon-[b:Things WHERE List.includes(b.Tags, \"she-bear\")]->)\n  return b?.Name\n}\n",
        "function lower() {\n  return count(dungeon-[b:Things WHERE Text.lower(b.Name) == \"bear\"]->)\n}\n",
    ));
    assert_eq!(walks.len(), 2, "{walks:#?}");
    let (tagged, lowered) = (&walks[0]["hops"][0], &walks[1]["hops"][0]);
    assert_eq!((&walks[0]["movement"], &tagged["edge"], &tagged["to"]), (&json!("bear"), &json!("Things"), &json!("Thing")));
    assert_eq!((&tagged["filter"]["op"], &tagged["filter"]["right"]["value"]), (&json!("contains"), &json!("she-bear")), "{tagged:#}");
    assert_eq!((&walks[1]["movement"], &lowered["filter"]["left"]["type"]), (&json!("lower"), &json!("function")), "a filter that calls a function, which the engine does not send: {lowered:#}");
}

#[test]
fn text_that_reads_like_a_walk_is_no_walk() {
    let walks = walks_of("function say() {\n  s = \"dungeon-[t:Things WHERE t.Name == 'x']->\"\n  write dungeon-[:notes]-> { Title: s }\n}\n");
    assert_eq!(walks, Vec::<Json>::new(), "neither the text nor the write is a walk");
}

#[test]
fn each_function_lists_its_own_walks_outermost_first_and_a_listen_lists_none() {
    let walks = walks_of(concat!(
        "function a() {\n  n = count(dungeon-[:Things]->)\n  dungeon-[t:Things WHERE exists(dungeon-[u:Things WHERE u.Name == \"x\"]->)]-> {\n    write dungeon-[:notes]-> { Title: t.Name }\n  }\n  return n\n}\n",
        "function b() {\n  r = await dungeon-[:Bells]->\n  return dungeon-[:Things]->-[h:Holds]->\n}\n",
        "function rung(bell: <dungeon-[:Bells]->>) {\n  return bell.Name\n}\n",
        "listen to dungeon-[:Bells]-> fire rung\n",
    ));
    let listed: Vec<String> = walks
        .iter()
        .map(|w| {
            let hops: Vec<String> = w["hops"].as_array().unwrap().iter().map(|h| format!("{}:{}", h["alias"].as_str().unwrap_or(""), h["edge"].as_str().unwrap())).collect();
            format!("{} {}{}", w["movement"].as_str().unwrap(), hops.join(" "), if w["awaited"] == json!(true) { " (awaited)" } else { "" })
        })
        .collect();
    assert_eq!(listed, ["a :Things", "a t:Things", "a u:Things", "b :Bells (awaited)", "b :Things h:Holds"], "{walks:#?}");
    // A WHERE that walks an edge is one the engine checks itself, never sends.
    assert_eq!((&walks[1]["hops"][0]["filter"]["type"], &walks[1]["hops"][0]["filter"]["aliasRoot"]), (&json!("traverse"), &json!("dungeon")), "{:#}", walks[1]);
}
