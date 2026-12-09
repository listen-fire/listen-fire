//! A source the parser refuses is refused at its line and column, on every
//! surface the checker answers: `check_source`'s `ParseRefusal`, and the
//! `{error}` of the check and the check answer as JSON (what crosses the
//! wasm). A catalog that does not load has no place in the source, and says
//! none.

use movement_checker::{CheckOptions, check_answer_json, check_json, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

const EMPTY: &str = r#"{"adapters":{},"credentials":{},"plugins":{}}"#;
const BROKEN: &str = "function f() {\n  x = \n}\n";

fn options() -> CheckOptions<'static> {
    CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones }
}

#[test]
fn a_parse_refusal_carries_its_line_and_column() {
    let refusal = check_source(BROKEN, &CatalogSnapshot::load(EMPTY).unwrap(), options()).unwrap_err();
    assert_eq!((refusal.loc.line, refusal.loc.col), (2, 7));
    assert_eq!(refusal.message, "Expected a value after '=' at line 2, column 7");
}

#[test]
fn the_check_and_its_answer_as_json_carry_the_refusal_s_position() {
    for answered in [check_json(BROKEN, EMPTY, options()), check_answer_json(BROKEN, EMPTY, options(), Default::default())] {
        assert_eq!(answered, serde_json::json!({ "error": { "message": "Expected a value after '=' at line 2, column 7", "loc": { "line": 2, "col": 7 } } }));
    }
}

#[test]
fn a_catalog_that_does_not_load_is_refused_at_no_position() {
    let answered = check_json("function f() {}\n", "{", options());
    assert!(answered["error"]["message"].is_string(), "{answered}");
    assert!(answered["error"].get("loc").is_none(), "{answered}");
}
