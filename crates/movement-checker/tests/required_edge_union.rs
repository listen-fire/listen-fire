//! A type's required edge names the type its parent must be. A parent may be
//! any member of that type when it is a union, a union of unions through its
//! members' members, as a type test is.

use movement_checker::{CheckOptions, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

fn options() -> CheckOptions<'static> {
    CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones }
}

/// A `Task` requires its `Tasks` edge from a `party`, which lists `members`:
/// a `Project` is held by the union `everyone`, which `party` lists.
fn crm(members: &str) -> CatalogSnapshot {
    CatalogSnapshot::load(&format!(
        r#"{{"adapters":{{"crm":{{"canFire":true,"constructionArgs":[],"schemas":{{"":{{
          "positions":{{"tblP":{{"properties":{{"Name":"text"}},"edges":{{"Tasks":{{"target":"tblT","writable":true}}}},"displayName":"Project"}},
                       "tblT":{{"properties":{{"Name":"text"}},"edges":{{}},"displayName":"Task"}}}},
          "unions":{{"party":{members},"everyone":["tblP"]}},
          "collections":{{"projects":{{"target":"tblP"}}}},
          "writableRoots":{{"tblP":{{"fields":{{"Name":"text"}},"resultShape":{{}}}},"tblT":{{"fields":{{"Name":"text"}},"resultShape":{{}},"requiredEdges":[{{"edge":"Tasks","from":"party"}}]}}}}}}}}}}}},"credentials":{{}},"plugins":{{}}}}"#
    ))
    .unwrap()
}

const SOURCE: &str = "import { crm } from adapters\nc = connect crm\nfunction m(p: <c-[:projects]->>) {\n  write p-[:Tasks]-> { Name: \"a\" }\n}\n";

fn missing_edge(members: &str) -> bool {
    check_source(SOURCE, &crm(members), options()).unwrap().iter().any(|d| d.code == "MOV_WRITE_MISSING_REQUIRED_EDGE")
}

#[test]
fn a_parent_that_is_a_member_of_the_union_the_edge_requires_establishes_it() {
    assert!(!missing_edge(r#"["tblP"]"#));
}

#[test]
fn a_parent_that_is_a_member_of_a_union_of_unions_establishes_it() {
    assert!(!missing_edge(r#"["everyone"]"#));
}

#[test]
fn a_parent_of_a_type_outside_the_union_does_not_establish_it() {
    assert!(missing_edge(r#"["tblT"]"#));
}
