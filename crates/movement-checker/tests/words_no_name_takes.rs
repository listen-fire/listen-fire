//! The list every refusal of a word as a name ends with ("Words that can't
//! be names: …") is true: each word it lists is refused as a parameter's
//! name, and `run`, which a manual listen's function takes its invocation
//! by, is not listed and is accepted.

use movement_checker::{CheckOptions, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

const CATALOG: &str = r#"{"adapters":{},"credentials":{},"plugins":{}}"#;

/// The errors `function g(<name>: <text>)` draws, or the parse refusal.
fn errors(name: &str) -> Vec<String> {
    let source = format!("function g({name}: <text>) {{\n  return 1\n}}\n");
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    match check_source(&source, &CatalogSnapshot::load(CATALOG).unwrap(), options) {
        Ok(found) => found.into_iter().filter(|d| d.severity.is_none()).map(|d| d.code.to_string()).collect(),
        Err(refused) => vec![format!("{refused:?}")],
    }
}

#[test]
fn every_word_listed_is_refused_as_a_name_and_run_is_accepted() {
    let listed = movement_parser::stmt::words_no_name_takes();
    let words: Vec<&str> = listed.trim_start_matches("Words that can't be names: ").split(", ").collect();
    assert!(words.len() > 20 && words.contains(&"fire") && !words.contains(&"run"), "{listed}");
    let accepted: Vec<&str> = words.iter().copied().filter(|w| errors(w).is_empty()).collect();
    assert_eq!(accepted, Vec::<&str>::new(), "{listed}");
    assert_eq!(errors("run"), Vec::<String>::new());
}
