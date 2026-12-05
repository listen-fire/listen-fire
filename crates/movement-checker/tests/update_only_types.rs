//! A type its system updates in place but never creates: its write shape is
//! in `updateShapes`, not `writableRoots`, so `write t { … }` is held to its
//! fields while a create of it is still refused.

use movement_checker::{CheckOptions, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

/// A system `page`: one `Theme`, read and listened to from the root, never
/// created; its `Accent` and `Opacity` may be changed in place.
const PAGE: &str = r#"{"adapters":{"page":{"canFire":false,"constructionArgs":[],"schemas":{"":{
  "positions":{"Theme":{"properties":{"Name":"text","Opacity":"number","Banner":"text","Accent":{"kind":"enum","options":["lime","red","blue","teal","amber","violet"]}},"edges":{}}},
  "collections":{"Theme":{"target":"Theme","listenable":true}},
  "writableRoots":{},
  "updateShapes":{"Theme":{"fields":{"Opacity":"number","Banner":"text","Accent":{"kind":"enum","options":["lime","red","blue","teal","amber","violet"]}},"resultShape":{"externalId":"text","Name":"text","Opacity":"number","Banner":"text","Accent":{"kind":"enum","options":["lime","red","blue","teal","amber","violet"]}}}},
  "supportsInPlaceUpdate":true}}},
  "events":{"canFire":false,"constructionArgs":[],"schemas":{"":{
  "positions":{"Scrolls":{"properties":{"Position":"number"},"edges":{}}},
  "collections":{"Scrolls":{"target":"Scrolls","listenable":true}},
  "writableRoots":{}}}}},"credentials":{},"plugins":{}}"#;

fn codes(body: &str) -> Vec<String> {
    let source = format!("import {{ page }} from adapters\np = connect page\nfunction m() {{\n{body}\n}}\n");
    let catalog = CatalogSnapshot::load(PAGE).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(&source, &catalog, options).unwrap().into_iter().map(|d| format!("{} {}", d.code, d.message)).collect()
}

fn update(fields: &str) -> Vec<String> {
    codes(&format!("  p-[t:Theme]-> {{ write t {{ {fields} }} }}"))
}

#[test]
fn an_update_names_only_the_types_options() {
    let found = update("Accent: \"pink\"");
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(found[0].starts_with("MOV_ENUM_UNKNOWN_VALUE"), "{found:#?}");
}

#[test]
fn an_update_refuses_a_number_literal_the_enum_does_not_list() {
    let found = update("Accent: 5");
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(found[0].starts_with("MOV_ENUM_UNKNOWN_VALUE"), "{found:#?}");
}

#[test]
fn a_number_literal_matching_a_numeric_looking_option_checks_clean() {
    let source = r#"{"adapters":{"page":{"canFire":false,"constructionArgs":[],"schemas":{"":{
  "positions":{"Theme":{"properties":{"Rating":{"kind":"enum","options":["1","2","3"]}},"edges":{}}},
  "collections":{"Theme":{"target":"Theme","listenable":true}},
  "writableRoots":{"Theme":{"fields":{"Rating":{"kind":"enum","options":["1","2","3"]}},"resultShape":{"externalId":"text","Rating":{"kind":"enum","options":["1","2","3"]}}}},
  "supportsInPlaceUpdate":true}}}},"credentials":{},"plugins":{}}"#;
    let run = |body: &str| -> Vec<String> {
        let src = format!("import {{ page }} from adapters\np = connect page\nfunction m() {{\n{body}\n}}\n");
        let catalog = CatalogSnapshot::load(source).unwrap();
        let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
        check_source(&src, &catalog, options).unwrap().into_iter().map(|d| format!("{} {}", d.code, d.message)).collect()
    };
    assert_eq!(run("  write p-[:Theme]-> { Rating: 3 }"), Vec::<String>::new());
    let found = run("  write p-[:Theme]-> { Rating: 5 }");
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(found[0].starts_with("MOV_ENUM_UNKNOWN_VALUE"), "{found:#?}");
}

#[test]
fn an_update_names_only_the_types_writable_fields() {
    let found = update("Colour: \"x\"");
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(found[0].starts_with("MOV_WRITE_UNKNOWN_FIELD"), "{found:#?}");
    assert!(found[0].contains("it has: Opacity, Banner, Accent"), "{found:#?}");
}

#[test]
fn an_update_writes_a_value_of_the_fields_type() {
    let found = update("Opacity: \"x\"");
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(found[0].starts_with("MOV_WRITE_FIELD_TYPE"), "{found:#?}");
}

#[test]
fn a_correct_update_checks_clean() {
    assert_eq!(update("Accent: \"teal\", Opacity: 0.5"), Vec::<String>::new());
}

#[test]
fn the_type_still_cannot_be_created() {
    let found = codes("  write p-[:Theme]-> { Accent: \"teal\" }");
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(found[0].starts_with("MOV_WRITE_READ_ONLY_EDGE"), "{found:#?}");
}

/// The handle is bound by `only(...)`, narrowed by a null guard, and written
/// in branches, so its record type must survive all three to reach the shape.
fn scrolled(accent_else: &str) -> Vec<String> {
    let source = format!(
        "import {{ page, events }} from adapters\np = connect page\ne = connect events\nfunction scrolled(s: <e-[:Scrolls]->>) {{\n  theme = only(p-[t:Theme]->)\n  if (theme == null) {{ fail(\"Missing theme\") }}\n  if (s.Position > 30) {{\n    write theme {{ Accent: \"red\" }}\n  }} else {{\n    write theme {{ Accent: \"{accent_else}\" }}\n  }}\n  write theme {{ Banner: \"You are ${{s.Position}}% down the page\" }}\n}}\nlisten to e-[:Scrolls]-> fire scrolled\n"
    );
    let catalog = CatalogSnapshot::load(PAGE).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(&source, &catalog, options).unwrap_or_else(|e| panic!("{source}: {e:?}")).into_iter().map(|d| format!("{} {}", d.code, d.message)).collect()
}

#[test]
fn a_write_through_an_only_handle_after_a_null_guard_names_the_types_options() {
    let found = scrolled("green");
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(found[0].contains("\"green\""), "{found:#?}");
    assert!(found[0].starts_with("MOV_ENUM_UNKNOWN_VALUE"), "{found:#?}");
}

#[test]
fn a_correct_write_through_an_only_handle_after_a_null_guard_checks_clean() {
    assert_eq!(scrolled("red"), Vec::<String>::new());
}
