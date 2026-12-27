//! An edge declared not linkable is refused (MOV_LINK_UNSUPPORTED_EDGE), and
//! the message names what the catalog does allow: another edge of the same
//! record that lands on the same kind of record and is linkable or writable,
//! or says that there is none. It never names an edge the catalog refuses.

use movement_checker::{CheckOptions, Diagnostic, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

/// An `Engine` joins engines along `Sealed` (neither), `Spare` (written and
/// linked), `Locked` (written only), and `Frozen` (declared not writable). A
/// `Bay` has only `Sealed` to other bays.
const CATALOG: &str = r#"{"adapters":{"crm":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
    "Engine":{"properties":{"Name":"text"},"edges":{
      "Sealed":{"target":"Engine","linkable":false},
      "Spare":{"target":"Engine","writable":true},
      "Locked":{"target":"Engine","writable":true,"linkable":false},
      "Frozen":{"target":"Engine","writable":false}}},
    "Bay":{"properties":{"Name":"text"},"edges":{"Sealed":{"target":"Bay","linkable":false}}}},
  "collections":{"Engines":{"target":"Engine"},"Bays":{"target":"Bay"}},
  "writableRoots":{
    "Engine":{"fields":{"Name":"text"},"requiredFields":[],"resultShape":{"Name":"text"}},
    "Bay":{"fields":{"Name":"text"},"requiredFields":[],"resultShape":{"Name":"text"}}}}}}},
  "credentials":{},"plugins":{}}"#;

fn unsupported(body: &str) -> String {
    let source = format!(
        "import {{ crm as m }} from adapters\ncrm = connect m\nfunction f() {{\n  a = write crm-[:Engines]-> {{ Name: \"a\" }}\n  b = write crm-[:Engines]-> {{ Name: \"b\" }}\n  x = write crm-[:Bays]-> {{ Name: \"x\" }}\n  y = write crm-[:Bays]-> {{ Name: \"y\" }}\n{body}\n}}\n"
    );
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    let found: Vec<Diagnostic> = check_source(&source, &CatalogSnapshot::load(CATALOG).unwrap(), options).unwrap();
    let mut said = found.iter().filter(|d| d.code == "MOV_LINK_UNSUPPORTED_EDGE");
    let one = said.next().unwrap_or_else(|| panic!("{body}: {found:#?}"));
    assert!(said.next().is_none(), "{body}: {found:#?}");
    one.message.clone()
}

#[test]
fn the_article_before_a_handle_follows_the_name() {
    let message = unsupported("  link a -[:Sealed]-> b");
    assert!(message.contains("on an Engine handle neither linkable nor writable"), "{message}");
    let message = unsupported("  link x -[:Sealed]-> y");
    assert!(message.contains("on a Bay handle neither linkable nor writable"), "{message}");
}

#[test]
fn another_edge_to_the_same_kind_of_record_is_named_as_what_to_use() {
    let message = unsupported("  link a -[:Sealed]-> b");
    assert!(message.contains("Use '-[:Spare]->' instead: it lands on the same kind of record and takes 'link'."), "{message}");
    assert!(message.contains("To create a record along '-[:Locked]->', write a-[:Locked]-> { … }."), "{message}");
    assert!(!message.contains("Frozen"), "{message}");
    assert!(unsupported("  unlink a -[:Sealed]-> b").contains("takes 'unlink'."));
}

#[test]
fn where_the_catalog_offers_no_other_edge_the_message_says_so() {
    let message = unsupported("  link x -[:Sealed]-> y");
    assert!(
        message.ends_with("The catalog has no other edge to the same kind of record that a program can link or write along."),
        "{message}"
    );
}
