//! An empty list literal compared with a value is refused as every list
//! compared with a value is, and says so once.

use movement_checker::{CheckOptions, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

fn said(body: &str) -> Vec<(String, String)> {
    let source = format!("function m(n: <number>) {{\n{body}\n  return 1\n}}\n");
    let catalog = CatalogSnapshot::load(r#"{"adapters":{},"credentials":{},"plugins":{}}"#).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(&source, &catalog, options).unwrap().into_iter().filter(|d| d.severity.is_none()).map(|d| (d.code, d.message)).collect()
}

#[test]
fn an_empty_list_compared_with_a_number_is_refused() {
    assert_eq!(
        said("  s = [] == 1"),
        [(
            "MOV_COMPARE_TYPE_MISMATCH".to_string(),
            "Can't compare a never[] to a number: a list is not one value: read one of its members, with `only(…)` where it holds one (the run fails where it holds more) or `first(…)` once it is in order".to_string()
        )]
    );
}
