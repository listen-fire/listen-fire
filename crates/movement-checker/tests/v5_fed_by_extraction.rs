//! A plugin fed only by an extraction (`linkedin_enrichment`: no inputs of
//! its own, it reads the record a `through […]` stage enriched) is a function
//! in the current language: the record it runs on is its one positional
//! argument, and its call hands back what it declared. The TypeScript twin is
//! lf-platform's packages/legacy-lang/checker/__test__/v5_fed_by_extraction.unit.test.ts.

use movement_checker::{CheckOptions, Diagnostic, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

const CATALOG: &str = r#"{"adapters":{},"credentials":{},"plugins":{
  "linkedin_enrichment":{"args":[],"priced":false,"argTypes":{},"effects":{"reads":["the web"],"ai":true},"fedByExtraction":true,"output":{"kind":"record","fields":{"linkedin_url":{"kind":"maybeAbsent","of":"text"},"linkedin_profile":{"kind":"maybeAbsent","of":"text"}}}},
  "hidden_row":{"args":["text"],"requiredArgs":["text"],"priced":false,"argTypes":{"text":"text"}},
  "no_output":{"args":["text"],"requiredArgs":["text"],"priced":false,"argTypes":{"text":"text"},"effects":{"reads":["the web"]}}
}}"#;

fn catalog() -> CatalogSnapshot {
    CatalogSnapshot::load(CATALOG).unwrap()
}

fn check(source: &str) -> Vec<Diagnostic> {
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(source, &catalog(), options).unwrap()
}

fn errors(source: &str) -> Vec<Diagnostic> {
    check(source).into_iter().filter(|d| d.is_error()).collect()
}

fn codes(source: &str) -> Vec<String> {
    errors(source).into_iter().map(|d| d.code).collect()
}

fn current_form(body: &str) -> String {
    format!("import {{ linkedinEnrichment }} from plugins\n\nfunction go(n: <text>, c: <text>) {{\n{body}\n}}\n")
}

#[test]
fn the_record_a_stage_fed_is_the_one_positional_parameter_from_5() {
    let catalog = catalog();
    let spec = catalog.plugin("linkedin_enrichment").unwrap();
    let signature = spec.signature();
    let params: Vec<&str> = signature.params.iter().map(|param| param.name.as_str()).collect();
    assert_eq!(params, ["record"]);
}

#[test]
fn version_5_calls_it_with_the_record_and_types_what_it_hands_back() {
    let program = current_form("  p = { name: n, company: { name: c } }\n  found = linkedinEnrichment(p)\n  url = coalesce(found.linkedin_url, \"\")");
    assert_eq!(errors(&program), Vec::<Diagnostic>::new());
}

#[test]
fn version_5_refuses_a_call_without_the_record_naming_the_call_to_write() {
    let missing = errors(&current_form("  found = linkedinEnrichment()"));
    assert_eq!(missing.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), vec!["MOV_CALL_ARITY", "MOV_CALL_ARG_MISSING"]);
    assert!(missing[1].message.contains("linkedinEnrichment(record)"), "{}", missing[1].message);
}

#[test]
fn version_5_takes_nothing_past_the_record_but_a_settings_record() {
    assert_eq!(codes(&current_form("  p = { name: n }\n  found = linkedinEnrichment(p, n)")), vec!["MOV_CALL_ARITY".to_string()]);
}

#[test]
fn version_5_reads_no_field_it_did_not_declare() {
    assert_ne!(codes(&current_form("  p = { name: n }\n  found = linkedinEnrichment(p)\n  x = found.nope")), Vec::<String>::new());
}

#[test]
fn the_extraction_keywords_hand_rewrite_points_at_the_call() {
    let program = "import { linkedinEnrichment } from plugins\n\nfunction go(u: <text>) {\n  found = extract from [u] {\n    name: \"the name\"\n  } through [linkedinEnrichment] {\n    detail: \"more\"\n  }\n}\n";
    let retired: Vec<String> = check(program).into_iter().filter(|d| d.code == "MOV_EXTRACT_KEYWORD_RETIRED").map(|d| d.message).collect();
    assert_eq!(retired.len(), 1);
    assert!(
        retired[0].contains("map over the records calling each plugin ('linkedinEnrichment(record)'), extractOne over the content"),
        "{}",
        retired[0]
    );
}

/// Two plugins that never said what they do or hand back: with no stage,
/// they are ordinary calls, run as statements for their effects (they declare
/// no output, so their value is refused).
#[test]
fn a_plugin_that_has_not_declared_its_row_or_output_is_an_ordinary_call_from_5() {
    let current_form = "import { hiddenRow, noOutput } from plugins\n\nfunction go(n: <text>) {\n  hiddenRow(n)\n  noOutput(n)\n}\n";
    assert_eq!(codes(current_form), Vec::<String>::new());
    let bound = "import { hiddenRow, noOutput } from plugins\n\nfunction go(n: <text>) {\n  a = hiddenRow(n)\n  b = noOutput(n)\n}\n";
    assert_eq!(codes(bound), vec!["MOV_PLUGIN_OUTPUT_UNDECLARED", "MOV_PLUGIN_OUTPUT_UNDECLARED"]);
}
