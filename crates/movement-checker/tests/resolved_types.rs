//! 0.18.2: the check hands the run the type it resolved each written type to
//! that the run reads, so the run never resolves one by itself: each node's
//! field, declared or written in place, each type argument
//! (`members(<T>)`) and each parameter typed as a value, as the
//! `resolvedType` stamp on the node the type is
//! written in. The run reads the stamp by the written type's span
//! (movement-engine program.rs).

use movement_checker::CheckOptions;
use movement_checker::answer::check_answer;
use movement_parser::catalog::types::CatalogSnapshot;
use movement_parser::util::form::form_of_text;
use serde_json::{Value as Json, json};

fn catalog() -> CatalogSnapshot {
    serde_json::from_value(json!({ "adapters": { "crm": { "constructionArgs": [], "schemas": { "": {
        "positions": { "tblB": { "properties": { "Name": "text", "Stage": { "kind": "enum", "options": ["Won", "Lost"] } }, "edges": {}, "displayName": "Deals" } },
        "collections": { "Deals": { "target": "tblB" } }
    } } } }, "credentials": {}, "plugins": {} }))
    .unwrap()
}

const SOURCE: &str = "import { crm } from adapters\n\npipeline = connect crm\n\n\
    type S = <pipeline-[:Deals]->.Stage>\n\
    node Found {\n  Stage: <S>\n  Name: <text | null>\n}\n\n\
    function main(t: <text>) {\n\
    \x20 xs = members(<S>)\n\
    \x20 ys = members(<pipeline-[:Deals]->.Stage>)\n\
    \x20 found = extractOne([t], node Inline {\n    Stage: <S>\n  })\n\
    \x20 return extractOne([t], Found)?.Stage\n\
    }\n";

/// Each `resolvedType` stamp: the type written at the node it is on (a
/// field's, or a type argument's), and the type the check resolved it to.
fn resolved(source: &str) -> Vec<(String, Json)> {
    let program = movement_parser::stmt::parse_program(&form_of_text(source), false).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    let answer = check_answer(&program, &catalog(), options);
    let errors: Vec<&str> = answer.diagnostics.iter().filter(|d| d.is_error()).map(|d| d.message.as_str()).collect();
    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(answer.unplaced, Vec::<String>::new());
    let tree = serde_json::to_value(&program).unwrap();
    let mut found = Vec::new();
    for stamp in answer.stamps.iter().filter(|s| s.get("resolvedType").is_some()) {
        let path = stamp["path"].as_str().unwrap();
        let node = tree.pointer(path).unwrap_or_else(|| panic!("{path}"));
        // A parameter's type is a tree of its own: its name is the one written.
        let written = node["type"].as_str().or_else(|| node["type"]["graph"].as_str()).unwrap_or_else(|| panic!("{path} is no written type: {node}")).to_string();
        found.push((written, stamp["resolvedType"].clone()));
    }
    found.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.to_string().cmp(&b.1.to_string())));
    found
}

#[test]
fn each_node_field_and_type_argument_carries_the_type_the_check_resolved_it_to() {
    let stage = json!({ "kind": "enum", "options": ["Won", "Lost"] });
    let mut expected = vec![
        ("S".to_string(), stage.clone()),
        ("S".to_string(), stage.clone()),
        ("S".to_string(), stage.clone()),
        ("text".to_string(), json!({ "kind": "maybeAbsent", "of": "text" })),
        // `main`'s parameter, a value: the run binds its argument as one.
        ("text".to_string(), json!("text")),
    ];
    let found = resolved(SOURCE);
    // The borrowed type argument is written as the parser keeps it.
    let borrowed: Vec<&(String, Json)> = found.iter().filter(|(written, _)| written.contains("Deals")).collect();
    assert_eq!(borrowed.len(), 1, "{found:#?}");
    assert_eq!(borrowed[0].1, stage);
    expected.push(borrowed[0].clone());
    expected.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.to_string().cmp(&b.1.to_string())));
    assert_eq!(found, expected);
}

/// A root file and a library that each declare a node at the same lines and
/// columns: each node's field carries its stamp (the run takes a field's type
/// from it), the library's under its file.
#[test]
fn nodes_two_files_declare_at_the_same_position_both_carry_their_field_stamps() {
    let lib = "type Kind = <\"a\" | \"b\">\ntype Other = <text>\nexport node Notes { Kind: <Kind> }\n";
    let root = "type Kind = <\"a\" | \"b\">\nimport { Notes } from \"lib\"\nexport node Found { Kind: <Kind> }\n";
    let catalog: CatalogSnapshot = serde_json::from_value(json!({ "adapters": {}, "credentials": {}, "plugins": {}, "files": { "lib": { "source": lib } } })).unwrap();
    let program = movement_parser::stmt::parse_program(&form_of_text(root), false).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    let answer = check_answer(&program, &catalog, options);
    let errors: Vec<&str> = answer.diagnostics.iter().filter(|d| d.is_error()).map(|d| d.message.as_str()).collect();
    assert!(errors.is_empty(), "{errors:#?}");
    let choice = json!({ "kind": "enum", "options": ["a", "b"] });
    let mut files: Vec<Option<String>> = answer.stamps.iter().filter(|s| s.get("resolvedType") == Some(&choice)).map(|s| s.get("file").and_then(|f| f.as_str()).map(str::to_string)).collect();
    files.sort();
    assert_eq!(files, [None, Some("lib".to_string())], "{:#?}", answer.stamps);
}

/// Many stamps of one program, placed together: each lands on its own
/// function's parameter, in the order the check stamped them.
#[test]
fn every_parameter_of_many_functions_carries_its_own_stamp() {
    let source: String = (0..30).map(|i| format!("function f{i}(a{i}: <text>, b{i}: <number>) {{\n  return a{i}\n}}\n")).collect();
    let program = movement_parser::stmt::parse_program(&form_of_text(&source), false).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    let answer = check_answer(&program, &catalog(), options);
    assert_eq!(answer.unplaced, Vec::<String>::new());
    let placed: Vec<(String, Json)> = answer.stamps.iter().map(|s| (s["path"].as_str().unwrap().to_string(), s["resolvedType"].clone())).collect();
    let expected: Vec<(String, Json)> =
        (0..30).flat_map(|i| [(format!("/statements/{i}/params/0"), json!("text")), (format!("/statements/{i}/params/1"), json!("number"))]).collect();
    assert_eq!(placed, expected);
}
