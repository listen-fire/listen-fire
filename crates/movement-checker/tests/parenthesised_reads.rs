//! A field read off a parenthesised value, `(value).F`, is typed as `t =
//! value` then `t.F` is, for every kind of value: a system's record, a
//! write's result, a coalesce of records, a list of records, a map, a
//! declared node's record, a value that may be absent read with `?.`, and a
//! plugin call's answer. Each pair is compared through the words a declared
//! type that does not fit draws, which spell the read's type.

#[path = "support/sides.rs"]
mod sides;
use sides::check_source;
use movement_checker::CheckOptions;
use movement_parser::catalog::types::CatalogSnapshot;
use serde_json::json;

fn catalog() -> CatalogSnapshot {
    let user = json!({ "Id": "text", "Name": "text" });
    let catalog = json!({
        "adapters": { "crm": { "canFire": false, "constructionArgs": [], "schemas": { "": {
            "positions": { "Deal": { "properties": { "Name": "text", "Stage": "text", "Size": { "kind": "maybeAbsent", "of": "number" } }, "edges": {} } },
            "collections": { "Deals": { "target": "Deal" } },
            "supportsInPlaceUpdate": true,
            "writableRoots": { "Deal": { "fields": { "Name": "text", "Stage": "text" }, "requiredFields": [], "resultShape": { "Name": "text" } } }
        } } } },
        "credentials": {},
        "plugins": {
            "@lf-platform/team/ownerOf": {
                "args": ["e"], "priced": false, "requiredArgs": ["e"], "argTypes": { "e": "text" }, "effects": {},
                "output": { "kind": "record", "fields": user }, "package": "@lf-platform/team", "name": "ownerOf"
            }
        }
    });
    CatalogSnapshot::load(&catalog.to_string()).unwrap()
}

const PRELUDE: &str = "import { crm as m } from adapters\nimport { `@lf-platform/team` as team } from plugins\ncrm = connect m\nnode Note {\n  Body: <text>\n}\n";

/// The errors `body` draws inside a function given `params`.
fn errors(params: &str, body: &str) -> Vec<String> {
    let source = format!("{PRELUDE}function go({params}) {{\n{body}\n}}\n");
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(&source, &catalog(), options)
        .unwrap_or_else(|e| panic!("{source}: {e:?}"))
        .into_iter()
        .filter(|d| d.severity.is_none())
        .map(|d| format!("{} {}", d.code, d.message))
        .collect()
}

/// `n: <boolean> = <read>` through a name `t` holding `value`, and through
/// parentheses: the same words, which name the read's type, and no others.
fn same_type(params: &str, setup: &str, value: &str, read: &str) {
    let named = errors(params, &format!("{setup}  t = {value}\n  n: <boolean> = t{read}"));
    let parenthesised = errors(params, &format!("{setup}  n: <boolean> = ({value}){read}"));
    assert_eq!(named.len(), 1, "{named:?}");
    assert!(named[0].starts_with("MOV_BINDING_TYPE 'n' is declared boolean, but this "), "{named:?}");
    assert_eq!(parenthesised, named, "({value}){read}");
}

#[test]
fn a_systems_record() {
    same_type("", "  deal = only(crm-[:Deals]->)\n  if (deal == null) { return null }\n", "deal", ".Name");
    same_type("", "  deal = only(crm-[:Deals]->)\n  if (deal == null) { return null }\n", "deal", ".Size");
}

#[test]
fn a_writes_result() {
    same_type("", "  w = write crm-[:Deals]-> { Name: \"a\" }\n", "w", ".Name");
}

#[test]
fn a_coalesce_of_records() {
    same_type("", "  deal = only(crm-[:Deals]->)\n  if (deal == null) { return null }\n  o = only(crm-[:Deals]->)\n", "o ?? deal", ".Stage");
}

#[test]
fn a_list_of_records() {
    same_type("", "  xs = crm-[:Deals]->\n", "xs", ".Name");
    same_type("", "  deal = only(crm-[:Deals]->)\n  if (deal == null) { return null }\n", "[deal, deal]", ".Name");
}

#[test]
fn a_map() {
    same_type("", "", "{ k: \"a\", n: 1 }", ".k");
    same_type("", "  deal = only(crm-[:Deals]->)\n  if (deal == null) { return null }\n  mp = { k: deal }\n", "mp", ".k.Stage");
}

#[test]
fn a_declared_nodes_record() {
    same_type("note: <Note>", "", "note", ".Body");
}

#[test]
fn a_value_that_may_be_absent_read_with_a_question_mark() {
    same_type("", "  o = only(crm-[:Deals]->)\n", "o", "?.Name");
    same_type("note: <Note | null>", "", "note", "?.Body");
}

#[test]
fn a_plugin_calls_answer() {
    same_type("", "", "team.ownerOf(\"a\")", ".Name");
}
