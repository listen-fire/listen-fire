//! Two destinations the owner has parked (0.17.1): a write's field and a
//! module function's argument keep the verdict they gave a list whose
//! members may be absent before a declared `<T[]>` began refusing one. Both
//! take `[1, null, 3]` where a list of numbers is asked for.

use movement_checker::{CheckOptions, check_source};
use movement_parser::catalog::types::CatalogSnapshot;
use serde_json::json;

fn catalog() -> CatalogSnapshot {
    let scores = json!({ "kind": "list", "of": "number" });
    let schema = json!({
        "positions": { "Company": { "properties": { "Name": "text", "Scores": scores }, "edges": {} } },
        "collections": { "Companies": { "target": "Company" } },
        "writableRoots": { "Company": { "fields": { "Name": "text", "Scores": scores }, "requiredFields": [], "resultShape": { "externalId": "text" } } }
    });
    let plugin = json!({
        "name": "total", "args": ["xs"], "requiredArgs": ["xs"], "priced": false, "effects": {},
        "argTypes": { "xs": scores }, "output": { "kind": "value", "type": "number" }
    });
    let catalog = json!({
        "adapters": { "crm": { "canFire": false, "constructionArgs": [], "schemas": { "": schema } } },
        "credentials": {},
        "plugins": { "total": plugin }
    });
    CatalogSnapshot::load(&catalog.to_string()).unwrap()
}

fn diagnostics(body: &str) -> Vec<String> {
    let source = format!("import {{ crm }} from adapters\nimport {{ total }} from plugins\nc = connect crm\nfunction m() {{\n  ln = [1, null, 3]\n{body}\n  return 1\n}}\n");
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(&source, &catalog(), options)
        .unwrap_or_else(|e| panic!("{source}: {e:?}"))
        .into_iter()
        .map(|d| format!("{:?} {} {}", d.severity, d.code, d.message))
        .collect()
}

#[test]
fn a_write_s_field_takes_a_list_whose_members_may_be_absent() {
    for value in ["[1, null, 3]", "ln"] {
        assert_eq!(diagnostics(&format!("  write c-[:Companies]-> {{ Name: \"A\", Scores: {value} }}")), Vec::<String>::new(), "{value}");
    }
    assert_eq!(diagnostics("  write c-[:Companies]-> { Name: \"A\", Scores: [\"a\", null] }").len(), 1);
}

#[test]
fn a_module_function_s_argument_takes_a_list_whose_members_may_be_absent() {
    for value in ["[1, null, 3]", "ln"] {
        assert_eq!(diagnostics(&format!("  t = total({value})")), Vec::<String>::new(), "{value}");
    }
}
