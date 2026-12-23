//! A list whose members may be absent, where a list of present members is
//! declared. A write's field is a destination the owner has parked (0.17.1):
//! it keeps the verdict it gave before a declared `<T[]>` began refusing
//! such a list, and takes `[1, null, 3]` where a list of numbers is asked
//! for. A plugin's argument is not parked (ruled 23 December): it is refused
//! as a function's argument is.

#[path = "support/sides.rs"]
mod sides;
use sides::check_source;
use movement_checker::CheckOptions;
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
    let in_record = json!({
        "name": "totalOf", "args": ["input"], "requiredArgs": ["input"], "priced": false, "effects": {},
        "argTypes": { "input": { "kind": "dict", "of": "json", "shape": { "xs": scores } } }, "output": { "kind": "value", "type": "number" }
    });
    let catalog = json!({
        "adapters": { "crm": { "canFire": false, "constructionArgs": [], "schemas": { "": schema } } },
        "credentials": {},
        "plugins": { "total": plugin, "total_of": in_record }
    });
    CatalogSnapshot::load(&catalog.to_string()).unwrap()
}

fn diagnostics(body: &str) -> Vec<String> {
    let source = format!("import {{ crm }} from adapters\nimport {{ total, totalOf }} from plugins\nc = connect crm\nfunction sum(xs: <number[]>): <number> {{\n  return 1\n}}\nfunction sumOf(input: <{{ xs: number[] }}>): <number> {{\n  return 1\n}}\nfunction m() {{\n  ln = [1, null, 3]\n{body}\n  return 1\n}}\n");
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
fn a_plugin_s_argument_refuses_a_list_whose_members_may_be_absent_as_a_function_s_does() {
    for value in ["[1, null, 3]", "ln"] {
        let plugin = diagnostics(&format!("  t = total({value})"));
        let function = diagnostics(&format!("  t = sum({value})"));
        assert_eq!(function, vec!["None MOV_CALL_ARG_TYPE 'sum' expects number[] for 'xs' (argument 1), but a member of this argument may be absent — declare <(number | null)[]>, or keep the members that are present: 'filter(xs, (x) => x != null)'".to_string()], "{value}");
        assert_eq!(plugin, function.iter().map(|d| d.replace("'sum'", "'total'")).collect::<Vec<_>>(), "{value}");
    }
    assert_eq!(diagnostics("  t = total([1, 2, 3])"), Vec::<String>::new());
}

#[test]
fn a_plugin_s_record_input_refuses_such_a_list_as_a_member_as_a_function_s_does() {
    for value in ["[1, null, 3]", "ln"] {
        let plugin = diagnostics(&format!("  t = totalOf({{ xs: {value} }})"));
        let function = diagnostics(&format!("  t = sumOf({{ xs: {value} }})"));
        assert_eq!(function.len(), 1, "{value}: {function:?}");
        assert!(function[0].starts_with("None MOV_CALL_ARG_TYPE 'sumOf' expects { xs: number[] } for 'input' (argument 1), and its key 'xs' takes number[]"), "{value}: {}", function[0]);
        assert_eq!(plugin, function.iter().map(|d| d.replace("'sumOf'", "'totalOf'")).collect::<Vec<_>>(), "{value}");
    }
    assert_eq!(diagnostics("  t = totalOf({ xs: [1, 2, 3] })"), Vec::<String>::new());
}
