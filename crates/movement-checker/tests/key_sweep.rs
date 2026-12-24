//! The key sweep (src/key_sweep.rs) on programs no other test of the crate
//! brings to the message they reach: each is checked against its catalog
//! and against the catalog with every key rewritten to differ from the name
//! it shows. The crate's other tests are swept with the `key-sweep` feature.

use movement_checker::key_sweep::{MARKER, rewrite, sweep};
use movement_checker::{CheckOptions, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

fn options() -> CheckOptions<'static> {
    CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones }
}

/// Two tables keyed apart from the names they show, one union of them.
fn crm() -> CatalogSnapshot {
    CatalogSnapshot::load(
        r#"{"adapters":{"crm":{"canFire":true,"constructionArgs":[],"schemas":{"":{
          "positions":{"tblA":{"properties":{"Name":"text"},"edges":{},"displayName":"Deals"},
                       "tblB":{"properties":{"Email":"text"},"edges":{},"displayName":"Contacts"}},
          "unions":{"Thing":["tblA","tblB"]},
          "collections":{"things":{"target":"Thing"}},
          "writableRoots":{"Note":{"fields":{"Body":"text"},"resultShape":{}}}}}}},"credentials":{},"plugins":{}}"#,
    )
    .unwrap()
}

fn swept_clean(source: &str, catalog: &CatalogSnapshot) {
    let found = sweep(source, catalog, options());
    assert!(found.reached, "nothing to rewrite");
    assert!(found.failures.is_empty(), "{}", found.failures.join("\n"));
}

#[test]
fn the_rewrite_marks_every_position_s_key_and_keeps_a_union_s_and_a_type_only_written_to() {
    let rewritten = rewrite(&crm()).unwrap();
    let schema = &rewritten.rewritten.adapters["crm"].schemas[""];
    assert_eq!(schema.positions.keys().collect::<Vec<_>>(), [&format!("{MARKER}tblA"), &format!("{MARKER}tblB")]);
    assert_eq!(schema.positions[&format!("{MARKER}tblA")].display_name.as_deref(), Some("Deals"));
    assert_eq!(schema.unions.as_ref().unwrap()["Thing"], [format!("{MARKER}tblA"), format!("{MARKER}tblB")]);
    assert_eq!(schema.collections["things"].target, "Thing");
    assert_eq!(rewritten.kept, ["crm//unions:Thing", "crm//writableRoots:Note"]);
}

/// A write that leaves out an edge its type requires names the parent's
/// type by the name it shows.
#[test]
fn a_required_edge_left_out_names_its_parent_s_type_by_the_name_it_shows() {
    let catalog = CatalogSnapshot::load(
        r#"{"adapters":{"crm":{"canFire":true,"constructionArgs":[],"schemas":{"":{
          "positions":{"tblP":{"properties":{"Name":"text"},"edges":{"Tasks":{"target":"tblT"}},"displayName":"Projects"},
                       "tblT":{"properties":{"Name":"text"},"edges":{},"displayName":"Tasks"}},
          "collections":{"tasks":{"target":"tblT"},"projects":{"target":"tblP"}},
          "writableRoots":{"tblT":{"fields":{"Name":"text"},"resultShape":{},"requiredEdges":[{"edge":"Tasks","from":"tblP"}]}}}}}},"credentials":{},"plugins":{}}"#,
    )
    .unwrap();
    let source = "import { crm } from adapters\nc = connect crm\nfunction m() {\n  write c-[:tasks]-> { Name: \"a\" }\n}\n";
    let found = check_source(source, &catalog, options()).unwrap();
    let missing = found.iter().find(|d| d.code == "MOV_WRITE_MISSING_REQUIRED_EDGE").unwrap_or_else(|| panic!("{found:#?}"));
    assert!(missing.message.contains("(a Projects parent)"), "{}", missing.message);
    assert!(!missing.message.contains("tblP"), "{}", missing.message);
    swept_clean(source, &catalog);
}

/// A record that fits no member of a union it is handed to is told so by
/// the names the members show.
#[test]
fn a_record_that_fits_no_member_of_a_union_names_each_member_by_the_name_it_shows() {
    let source = "import { crm } from adapters\nc = connect crm\nfunction k(v: <c-[:things]->>): <number> {\n  return 1\n}\nfunction g(n: <number>): <number> {\n  x = node { z: 1 }\n  return k(x)\n}\n";
    let found = check_source(source, &crm(), options()).unwrap();
    let misfit = found.iter().find(|d| d.message.contains("fits none of")).unwrap_or_else(|| panic!("{found:#?}"));
    assert!(misfit.message.contains("Deals (") && misfit.message.contains("Contacts ("), "{}", misfit.message);
    assert!(!misfit.message.contains("tblA"), "{}", misfit.message);
    swept_clean(source, &crm());
}
