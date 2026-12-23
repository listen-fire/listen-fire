//! A plugin's argument that takes one of a record and a plain value is held
//! to each: a record with a key it does not name, or of a type it does not
//! hold, is refused, and so is a value of neither kind.

use movement_checker::{CheckOptions, check_source};
use movement_parser::catalog::types::CatalogSnapshot;
use serde_json::json;

fn errors(call: &str) -> Vec<String> {
    let shaped = json!({ "kind": "dict", "of": "json", "shape": { "qty": "number" } });
    let catalog = json!({
        "adapters": {}, "credentials": {},
        "plugins": { "@acme/rules/pick": { "args": ["r"], "priced": false, "requiredArgs": ["r"], "argTypes": { "r": { "kind": "union", "of": [shaped, "text"] } }, "effects": {}, "output": { "kind": "value", "type": "number" }, "package": "@acme/rules", "name": "pick", "pure": true } }
    });
    let catalog = CatalogSnapshot::load(&catalog.to_string()).unwrap();
    let source = format!("import {{ `@acme/rules` as r }} from plugins\nfunction g(n: <number>): <number> {{\n  return {call}\n}}\n");
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(&source, &catalog, options).unwrap().into_iter().filter(|d| d.is_error()).map(|d| format!("{} {}", d.code, d.message)).collect()
}

#[test]
fn a_record_and_a_text_are_each_taken() {
    assert_eq!(errors("r.pick({ qty: 1 })"), Vec::<String>::new());
    assert_eq!(errors("r.pick(\"x\")"), Vec::<String>::new());
}

#[test]
fn a_record_of_the_wrong_shape_or_a_value_of_neither_kind_is_refused() {
    assert_eq!(errors("r.pick({ qty: \"a\" })").len(), 1);
    assert_eq!(errors("r.pick(true)").len(), 1);
}
