//! An input declared as an open record (a record whose keys are data, the
//! `{ kind: 'dict', of: 'json' }` a module built with the 0.18.0 kit
//! declares for a record input) takes a record of plain values, and records
//! and lists of them, written in the call or bound to a name: in a plain
//! call, as a member of the settings record and inside a listen's filter. A
//! function parameter declared `<json>` takes the same. A file, or a record
//! of a connection, handed where plain data is taken stays refused.

#[path = "support/sides.rs"]
mod sides;

use movement_checker::{CheckOptions, check_source};
use movement_parser::catalog::types::CatalogSnapshot;
use serde_json::json;

fn catalog() -> CatalogSnapshot {
    let open = json!({ "kind": "dict", "of": "json" });
    let schema = json!({
        "positions": { "Message": { "properties": { "Name": "text", "Amount": "number" }, "edges": {} } },
        "collections": { "Messages": { "target": "Message", "listenable": true, "delivery": "connection" } },
        "writableRoots": {}
    });
    let plugin = |name: &str, args: &[&str], required: &[&str]| {
        let arg_types: serde_json::Map<String, serde_json::Value> = args.iter().map(|arg| (arg.to_string(), if *arg == "n" { json!("number") } else { open.clone() })).collect();
        json!({ "args": args, "priced": false, "requiredArgs": required, "argTypes": arg_types, "effects": {}, "output": { "kind": "value", "type": "boolean" }, "package": "@acme/rules", "name": name, "pure": true })
    };
    let catalog = json!({
        "adapters": { "chat": { "canFire": true, "constructionArgs": [], "schemas": { "": schema } } },
        "credentials": {},
        "plugins": {
            "@acme/rules/open": plugin("open", &["input"], &["input"]),
            "@acme/rules/tagged": plugin("tagged", &["n", "meta"], &["n"])
        }
    });
    CatalogSnapshot::load(&catalog.to_string()).unwrap()
}

fn errors(source: &str) -> Vec<String> {
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(source, &catalog(), options)
        .unwrap_or_else(|e| panic!("{source}: {e:?}"))
        .into_iter()
        .filter(|d| d.is_error())
        .inspect(|d| sides::sides_differ(&d.code, &d.message))
        .map(|d| format!("{} {}", d.code, d.message))
        .collect()
}

const PRELUDE: &str = "import { `@acme/rules` as r } from plugins\nimport { chat } from adapters\nc = connect chat\nfunction f(m: <c-[:Message]->>) {\n  return m.Name\n}\nfunction j(input: <json>): <boolean> {\n  return true\n}\n";

/// What `body` (in a function of a number `n`, a message `m` and a file
/// `doc`) is told.
fn in_function(body: &str) -> Vec<String> {
    errors(&format!("{PRELUDE}function g(n: <number>, m: <c-[:Message]->>, doc: <file>): <boolean> {{\n{body}\n}}\n"))
}

const RECORDS: [&str; 4] = ["{ a: 1, b: n }", "{ a: [1, 2], b: { c: \"x\" } }", "{ a: null, b: [{ c: n }] }", "{}"];

#[test]
fn a_record_of_values_fits_an_open_record_in_a_plain_call() {
    for record in RECORDS {
        for callee in ["r.open", "j"] {
            assert_eq!(in_function(&format!("  return {callee}({record})")), Vec::<String>::new(), "{callee}({record})");
            assert_eq!(in_function(&format!("  x = {record}\n  return {callee}(x)")), Vec::<String>::new(), "{callee} of {record} by name");
        }
    }
}

#[test]
fn a_record_of_values_fits_an_open_record_in_the_settings_record() {
    for record in RECORDS {
        assert_eq!(in_function(&format!("  return r.tagged(n, {{ meta: {record} }})")), Vec::<String>::new(), "{record}");
        assert_eq!(in_function(&format!("  x = {record}\n  return r.tagged(n, {{ meta: x }})")), Vec::<String>::new(), "{record} by name");
    }
}

#[test]
fn a_record_of_values_fits_an_open_record_in_a_listen_s_filter() {
    let told = errors(&format!("{PRELUDE}listen to c-[m:Messages WHERE r.open({{ a: m.Amount, b: m.Name }})]-> fire f\n"));
    assert_eq!(told, Vec::<String>::new());
}

#[test]
fn a_file_or_a_connection_s_record_is_no_plain_data() {
    for callee in ["r.open", "j"] {
        for record in ["{ a: doc }", "{ a: m }", "{ a: [m] }"] {
            let told = in_function(&format!("  return {callee}({record})"));
            assert_eq!(told.len(), 1, "{callee}({record}): {told:?}");
            assert!(told[0].starts_with("MOV_CALL_ARG"), "{callee}({record}): {told:?}");
        }
    }
}
