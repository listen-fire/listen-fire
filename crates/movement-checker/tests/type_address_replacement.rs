//! A parameter type's address that names no position names the address to
//! write instead, where the catalog says which one it is, and offers it as a
//! rewrite that is never safe: `listen-fire upgrade` lists it, and applies it
//! only with `--all`.
//!
//! - A hop naming a position the connection no longer has, on a connection
//!   with only one (a 0.12 system event kind), names that one.
//!
//! A longer walk (`<chat-[:Channels]->-[:Messages]->-[:Files]->>`, as 0.12
//! allowed) needs no rewrite since 0.18.2: it is the record it lands on, as
//! the same walk in a body is. From 0.13 to 0.18.1 it was refused and
//! rewritten to that record's one hop.

use movement_checker::{CheckOptions, Diagnostic, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

const CATALOG: &str = r#"{"adapters":{
  "chat":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
    "Channel":{"properties":{"Name":"text"},"edges":{"Messages":{"target":"Message"}}},
    "Message":{"properties":{"Text":"text"},"edges":{"Files":{"target":"File"}}},
    "File":{"properties":{"Name":"text","URL":"text"},"edges":{}}},
    "collections":{"Channels":{"target":"Channel"}},"writableRoots":{}}}},
  "sys":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
    "Event":{"properties":{"Kind":"text","Reason":"text"},"edges":{}}},
    "collections":{"Events":{"target":"Event"}},"writableRoots":{}}}}
},"credentials":{},"plugins":{}}"#;

const PRELUDE: &str = "import { chat as chat_module, sys as sys_module } from adapters\nchat = connect chat_module\nsys = connect sys_module\n";

fn unknown_positions(body: &str) -> Vec<Diagnostic> {
    let source = format!("{PRELUDE}{body}");
    let catalog = CatalogSnapshot::load(CATALOG).unwrap();
    let options = CheckOptions { upgrading_from: Some("0.12.13"), limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(&source, &catalog, options).unwrap_or_else(|e| panic!("{source}: {e:?}")).into_iter().filter(|d| d.code == "MOV_UNKNOWN_POSITION").collect()
}

fn offered(d: &Diagnostic) -> (Option<&str>, Option<bool>) {
    let fix = d.fix.as_ref().expect("a replacement is offered");
    (fix["edits"][0]["text"].as_str(), fix.get("safe").and_then(|s| s.as_bool()))
}

/// The source with the diagnostic's one edit applied (spans are 1-based line and column).
fn rewritten(body: &str, d: &Diagnostic) -> String {
    let source = format!("{PRELUDE}{body}");
    let edit = &d.fix.as_ref().expect("a replacement is offered")["edits"][0];
    let offset = |at: &serde_json::Value| {
        let (line, col) = (at["line"].as_u64().unwrap() as usize, at["col"].as_u64().unwrap() as usize);
        source.split_inclusive('\n').take(line - 1).map(str::len).sum::<usize>() + col - 1
    };
    let (start, end) = (offset(&edit["span"]["start"]), offset(&edit["span"]["end"]));
    format!("{}{}{}", &source[..start], edit["text"].as_str().unwrap(), &source[end..])
}

/// Every refusal of the source, by code and message.
fn refused(body: &str) -> Vec<(String, String)> {
    let source = format!("{PRELUDE}{body}");
    let catalog = CatalogSnapshot::load(CATALOG).unwrap();
    let options = CheckOptions { upgrading_from: Some("0.12.13"), limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(&source, &catalog, options).unwrap_or_else(|e| panic!("{source}: {e:?}")).into_iter().filter(|d| d.severity.is_none()).map(|d| (d.code, d.message)).collect()
}

/// Since 0.18.2 the walk is the record it lands on, as in a body, so there
/// is nothing to rewrite.
#[test]
fn a_longer_walk_is_the_record_it_lands_on() {
    assert_eq!(refused("function digest(f: <chat-[:Channels]->-[:Messages]->-[:Files]->>) {\n  return f.Name\n}\n"), []);
    let another = refused("function digest(f: <chat-[:Channels]->-[:Messages]->-[:Files]->>) {\n  return f.Text\n}\n");
    assert_eq!(another.iter().map(|(code, _)| code.as_str()).collect::<Vec<_>>(), ["MOV_UNKNOWN_PROPERTY"], "{another:?}");
    assert!(another[0].1.starts_with("File has no field 'Text'"), "{another:?}");
}

/// A union member written as a walk is the record it lands on too: the
/// union is a File or a Message.
#[test]
fn a_union_member_written_as_a_walk_is_the_record_it_lands_on() {
    let found = refused("function digest(f: <chat-[:Channels]->-[:Messages]->-[:Files]-> | chat-[:Message]->>) {\n  return f.Name\n}\n");
    assert!(!found.iter().any(|(code, _)| code == "MOV_UNKNOWN_POSITION"), "{found:?}");
    assert_eq!(found.len(), 1, "a File has a Name and a Message has none: {found:?}");
    assert!(found[0].1.contains("File") && found[0].1.contains("Message"), "{found:?}");
}

#[test]
fn a_later_union_member_the_connection_no_longer_has_names_the_one_it_has() {
    let body = "function issue(e: <chat-[:Message]-> | sys-[:`Validation Issue`]->>) {\n  return e.Reason\n}\n";
    let found = unknown_positions(body);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(rewritten(body, &found[0]), format!("{PRELUDE}function issue(e: <chat-[:Message]-> | sys-[:Event]->>) {{\n  return e.Reason\n}}\n"));
}

/// A walk the catalog does not have is refused as the same walk in a body
/// is: by the edge it does not know.
#[test]
fn a_walk_the_catalog_does_not_have_is_refused_by_the_edge_it_does_not_know() {
    let found = refused("function digest(f: <chat-[:Channels]->-[:Mesages]->>) {\n  return f.Name\n}\n");
    let body = refused("function digest() {\n  chat-[:Channels]->-[f:Mesages]-> { x = f.Name }\n}\n");
    assert_eq!(found.iter().map(|(code, _)| code.as_str()).collect::<Vec<_>>(), ["MOV_TRAVERSE_UNKNOWN_EDGE"], "{found:?}");
    assert_eq!(found[0].1, body.iter().find(|(code, _)| code == "MOV_TRAVERSE_UNKNOWN_EDGE").expect("the body's walk is refused").1);
}

#[test]
fn a_position_the_connection_no_longer_has_names_the_one_it_has() {
    let found = unknown_positions("function issue(e: <sys-[:`Validation Issue`]->>) {\n  return e.Reason\n}\n");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].message, "'sys' has no position type 'Validation Issue' — it has: Event; write `<sys-[:Event]->>`");
    assert_eq!(offered(&found[0]), (Some("<sys-[:Event]->>"), None));
}

#[test]
fn a_position_missing_among_several_names_them_and_nothing_to_write() {
    let found = unknown_positions("function f(m: <chat-[:Mesage]->>) {\n  return m.Text\n}\n");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].message, "'chat' has no position type 'Mesage' — it has: Channel, Message, File");
    assert!(found[0].fix.is_none());
}

/// A narrow break of 0.18.2: a return type of more than one hop was untyped
/// up to 0.18.1, so this function checked clean though it returns a Channel
/// where it declares a Message, and a caller's read of a Channel's field
/// went unchecked. It is typed now, so both are refused.
#[test]
fn a_return_type_of_more_than_one_hop_holds_the_return_to_its_landing() {
    let last = "function last(c: <chat-[:Channel]->>): <chat-[:Channels]->-[:Messages]->> {\n  return c\n}\n";
    let found = refused(last);
    let codes: Vec<&str> = found.iter().map(|(code, _)| code.as_str()).collect();
    assert_eq!(codes, ["MOV_RETURN_TYPE"], "{found:#?}");
    let read = refused(&format!("{last}function name(c: <chat-[:Channel]->>) {{\n  return last(c).Name\n}}\n"));
    assert!(read.iter().any(|(code, message)| code == "MOV_UNKNOWN_PROPERTY" && message.starts_with("Message has no field 'Name'")), "{read:#?}");
}
