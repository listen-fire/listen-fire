//! `import { hear } from "lib/hear"` then `listen to … fire hear`: the
//! listen fires the library's function, checked as one the file declares,
//! and its parameter's waits are stamped in the library, where a run of it
//! enters.
//!
//! `chat`: Channels → Messages (announced, each arrival carrying its
//! Channel); a Message's Replies and a Channel's Pins are announced.

use movement_checker::{CheckOptions, Diagnostic, check_source};
use movement_parser::catalog::types::CatalogSnapshot;
use serde_json::{Value as Json, json};

const ADAPTERS: &str = r#"{"chat":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
    "Channel":{"properties":{"Name":"text"},
      "edges":{"Messages":{"target":"Message","listenable":true,"identity":"Id","delivery":"connection","carries":["Channels"]},
        "Pins":{"target":"Pin","readable":false,"listenable":true,"delivery":"connection"}}},
    "Message":{"properties":{"Id":"text","Text":"text"},
      "edges":{"Replies":{"target":"Reply","readable":false,"listenable":true,"delivery":"connection"}}},
    "Reply":{"properties":{"Text":"text"},"edges":{}},
    "Pin":{"properties":{"Note":"text"},"edges":{}},
    "Person":{"properties":{"Name":"text"},"edges":{}}},
    "collections":{"Channels":{"target":"Channel"},"People":{"target":"Person"}},
    "writableRoots":{}}}}}"#;

/// A library that connects `chat` itself and exports `hear`, which waits
/// for a reply to the message it is handed; `pinned` waits off a Channel.
const HEAR: &str = "import { chat } from adapters\nc = connect chat\nexport function hear(m: <c-[:Message]->>) {\n  r = await m-[:Replies]->\n  return r.Text\n}\nexport function pinned(ch: <c-[:Channel]->>) {\n  p = await ch-[:Pins]->\n  return p.Note\n}\nexport function two(m: <c-[:Message]->>, n: <text>) {\n  return n\n}\nexport function person(p: <c-[:Person]->>) {\n  return p.Name\n}\nexport node Memo {\n  Text: <text>\n}\n";

const ROOT: &str = "import { chat } from adapters\nc = connect chat\n";

fn catalog() -> CatalogSnapshot {
    let files = json!({ "lib/hear": { "source": HEAR } });
    CatalogSnapshot::load(&format!(r#"{{"adapters":{ADAPTERS},"credentials":{{}},"plugins":{{}},"files":{files}}}"#)).unwrap()
}

fn options() -> CheckOptions<'static> {
    CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones }
}

fn check(source: &str) -> Vec<Diagnostic> {
    let source = format!("{ROOT}{source}");
    check_source(&source, &catalog(), options()).unwrap().into_iter().filter(|d| d.severity.is_none()).collect()
}

fn refused(source: &str) -> Vec<(String, String)> {
    check(source).into_iter().map(|d| (d.code, d.message)).collect()
}

/// The answer's plans' fired names, and its stamps on the library's `hear`.
fn answer_of(source: &str) -> (Vec<String>, Vec<Json>) {
    let source = format!("{ROOT}{source}");
    let program = movement_parser::stmt::parse_program(&source, false).unwrap();
    let answer = movement_checker::answer::check_answer(&program, &catalog(), options());
    assert_eq!(answer.diagnostics.iter().filter(|d| d.severity.is_none()).count(), 0, "{:#?}", answer.diagnostics);
    assert_eq!(answer.unplaced, Vec::<String>::new());
    let on_hear = answer.stamps.into_iter().filter(|s| s["file"] == "lib/hear" && s["path"] == "/statements/2/params/0").collect();
    (answer.listens.into_iter().map(|p| p.movement).collect(), on_hear)
}

#[test]
fn an_imported_function_is_fired_and_its_parameter_stamped_in_its_library() {
    let (fired, on_hear) = answer_of("import { hear, pinned } from \"lib/hear\"\nlisten to c-[:Channels]->-[:Messages]-> fire hear\n");
    assert_eq!(fired, ["hear"]);
    assert_eq!(on_hear, [json!({ "file": "lib/hear", "path": "/statements/2/params/0", "opensWaits": ["Replies"] }), json!({ "file": "lib/hear", "path": "/statements/2/params/0", "carriedAwaits": { "Channel": ["Pins"] } })]);
}

#[test]
fn an_aliased_import_is_fired_by_its_local_name() {
    let (fired, on_hear) = answer_of("import { hear as h, pinned } from \"lib/hear\"\nlisten to c-[:Channels]->-[:Messages]-> fire h\n");
    assert_eq!(fired, ["h"]);
    assert_eq!(on_hear.len(), 2, "{on_hear:#?}");
}

#[test]
fn an_imported_function_is_held_to_the_listen_as_a_declared_one_is() {
    assert_eq!(
        refused("import { two } from \"lib/hear\"\nlisten to c-[:Channels]->-[:Messages]-> fire two\n"),
        [("MOV_LISTEN_PARAM_MISMATCH".to_string(), "'two' takes 2 parameters — a function a listen fires takes exactly one, what lands on '-[:Messages]->'".to_string())]
    );
    let wrong = refused("import { person } from \"lib/hear\"\nlisten to c-[:Channels]->-[:Messages]-> fire person\n");
    assert_eq!(wrong.iter().map(|(code, _)| code.as_str()).collect::<Vec<_>>(), ["MOV_LISTEN_PARAM_MISMATCH"], "{wrong:#?}");
    assert!(wrong[0].1.starts_with("'person' takes 'p: <c-[:Person]->>', but this listen fires with what lands on '-[:Messages]->'"), "{}", wrong[0].1);
}

#[test]
fn an_imported_node_is_not_a_function_to_fire() {
    assert_eq!(
        refused("import { Memo } from \"lib/hear\"\nlisten to c-[:Channels]->-[:Messages]-> fire Memo\n"),
        [("MOV_CALL_NOT_MOVEMENT".to_string(), "'Memo' is a declared node, not a function — 'fire' names a function this file declares or imports".to_string())]
    );
}

#[test]
fn an_import_that_does_not_resolve_is_refused_at_the_import_alone() {
    let found = refused("import { gone } from \"lib/hear\"\nlisten to c-[:Channels]->-[:Messages]-> fire gone\n");
    assert_eq!(found.iter().map(|(code, _)| code.as_str()).collect::<Vec<_>>(), ["MOV_IMPORT_NOT_EXPORTED"], "{found:#?}");
}
