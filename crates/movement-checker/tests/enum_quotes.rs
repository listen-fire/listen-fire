//! A text enum whose values hold double quotes, written in a program's type:
//! a literal that is the value fits it, and a message names a value as a
//! string literal that reads back to it.

#[path = "support/sides.rs"]
mod sides;
use sides::check_source;
use movement_checker::CheckOptions;
use movement_parser::catalog::types::CatalogSnapshot;

const NO_SYSTEMS: &str = r#"{"adapters":{},"credentials":{},"plugins":{}}"#;

const HEAD: &str = "type Nails = <\"6\\\" nails\" | \"say \\\"hi\\\"\" | \"back\\\\slash\">\n";

fn found(body: &str) -> Vec<(String, String)> {
    let source = format!("{HEAD}{body}");
    let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(&source, &catalog, options).unwrap().into_iter().map(|d| (d.code, d.message)).collect()
}

#[test]
fn a_literal_that_is_a_quoted_value_fits_the_enum() {
    assert_eq!(found("function m() {\n  n: <Nails> = \"6\\\" nails\"\n  s: <Nails> = \"say \\\"hi\\\"\"\n  b: <Nails> = \"back\\\\slash\"\n}\n"), []);
}

#[test]
fn a_literal_that_is_no_value_is_refused_with_both_sides_spelled_as_literals() {
    let found = found("function m() {\n  n: <Nails> = \"6\\\" bolts\"\n}\n");
    let [(code, message)] = found.as_slice() else { panic!("{found:#?}") };
    assert_eq!(code, "MOV_ENUM_UNKNOWN_VALUE");
    assert!(message.starts_with("\"6\\\" bolts\" isn't a value of "), "{message}");
    assert!(message.contains("\"6\\\" nails\""), "{message}");
}

#[test]
fn a_return_type_of_choices_is_spelled_with_the_printer_that_escapes_an_interpolation() {
    let found = found("function a(): <\"cost \\${x}\" | \"B\"> {\n  x = 1\n}\n");
    let [(code, message)] = found.as_slice() else { panic!("{found:#?}") };
    assert_eq!(code, "MOV_RETURN_TYPE");
    assert!(message.starts_with("'a' declares it returns <\"cost \\${x}\" | \"B\">"), "{message}");
}

const EXTRACT_WITH_TIER: &str = "function m(body: <text>) {\n  found = extract TIER from [body] {\n    node company: \"each company named\" {\n      name: <text> \"its name\"\n    }\n  }\n}\n";

fn tier_messages(tier_literal: &str) -> Vec<(String, String)> {
    found(&EXTRACT_WITH_TIER.replace("TIER", tier_literal)).into_iter().filter(|(code, _)| code != "MOV_RETURN_TYPE").collect()
}

#[test]
fn an_unknown_tier_is_named_as_a_literal_that_reads_back_to_it() {
    let found = tier_messages("\"a\\\"b\\\\c\"");
    let message = found.iter().find(|(code, _)| code == "MOV_ENUM_UNKNOWN_VALUE").map(|(_, message)| message).unwrap_or_else(|| panic!("{found:#?}"));
    assert!(message.starts_with("\"a\\\"b\\\\c\" isn't a tier"), "{message}");
}
