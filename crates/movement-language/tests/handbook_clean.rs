//! The handbook's programs are read by the same service that answers the
//! parity test, but that test records hover, completion and code actions
//! only, and those are answered even where a program does not parse. This one
//! asks the service for its diagnostics: no program may fail to parse.

use std::path::Path;

use movement_language::{DiagSeverity, Service};
use movement_parser::catalog::types::CatalogSnapshot;
use serde_json::{Value, json};

fn corpus() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/handbook")
}

/// Each program's error codes, as the service reports them.
fn errors() -> Vec<(String, Vec<String>)> {
    let catalog: Value = serde_json::from_str(&std::fs::read_to_string(corpus().join("catalog.json")).unwrap()).unwrap();
    let programs: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(corpus().join("programs.json")).unwrap()).unwrap();
    let mut found = Vec::new();
    for program in &programs {
        let mut catalog = catalog.clone();
        if let Some(files) = program.get("files").and_then(Value::as_object) {
            catalog["files"] = files.iter().map(|(path, text)| (path.clone(), json!({ "source": text }))).collect();
        }
        let service = Service::new(CatalogSnapshot::load(&catalog.to_string()).unwrap());
        let codes: Vec<String> = service
            .diagnostics(program["source"].as_str().unwrap())
            .into_iter()
            .filter(|d| d.severity == DiagSeverity::Error)
            .map(|d| d.code)
            .collect();
        if !codes.is_empty() {
            found.push((program["construct"].as_str().unwrap().to_string(), codes));
        }
    }
    found
}

#[test]
fn no_handbook_program_fails_to_parse() {
    let unread: Vec<_> = errors().into_iter().filter(|(_, codes)| codes.iter().any(|c| c == "MOV_PARSE")).collect();
    assert_eq!(unread, vec![], "a handbook program the parser refuses");
}

/// Every handbook program checks clean but the one taught as refused, named
/// here, so a rule that newly refuses one is seen by name.
#[test]
fn only_the_program_taught_as_refused_draws_an_error() {
    assert_eq!(errors(), vec![("integration functions outside a write field (invalid everywhere)".to_string(), vec!["MOV_FUNCTION_UNKNOWN".to_string()])]);
}
