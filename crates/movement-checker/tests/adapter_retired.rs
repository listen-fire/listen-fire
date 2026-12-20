//! An adapter name no installed module has, which an installed module's
//! `replaces` names, is reported as that module's: MOV_ADAPTER_RETIRED on the
//! import and on the `connect`, and the same sentence on a credential of the
//! old module. The text is built from the names and the package alone.

use movement_checker::{CheckOptions, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

const BOOKCASE: &str = r#""bookcase":{"canFire":true,"package":"@acme/bookcase","replaces":["shelf_old"],"constructionArgs":[{"name":"credentials","kind":"credential","required":true}],"schemas":{}}"#;
const CUPBOARD: &str = r#""cupboard":{"canFire":true,"package":"@other/cupboard","replaces":["shelf_old","drawer"],"constructionArgs":[{"name":"credentials","kind":"credential","required":true}],"schemas":{}}"#;
const ATTIO: &str = r#""attio":{"canFire":true,"constructionArgs":[{"name":"credentials","kind":"credential","required":true}],"schemas":{}}"#;
const CREDENTIALS: &str = r#""credentials":{"old_key":{"adapters":["shelf_old"]},"new_key":{"adapters":["bookcase"]}}"#;

const ONE: &str = "`shelf_old` is now part of `bookcase`: change the import and the connect to `bookcase`, and add the credential again with `listen-fire credential add --module @acme/bookcase`";

fn catalog(adapters: &[&str]) -> CatalogSnapshot {
    CatalogSnapshot::load(&format!(r#"{{"adapters":{{{}}},{CREDENTIALS},"plugins":{{}}}}"#, adapters.join(","))).unwrap()
}

fn found(source: &str, catalog: &CatalogSnapshot) -> Vec<(String, String)> {
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(source, catalog, options).unwrap().into_iter().map(|d| (d.code, d.message)).collect()
}

fn retired(found: &[(String, String)]) -> Vec<&str> {
    found.iter().filter(|(code, _)| code == "MOV_ADAPTER_RETIRED").map(|(_, message)| message.as_str()).collect()
}

#[test]
fn an_import_of_a_replaced_name_names_the_module_that_replaced_it() {
    let found = found("import { shelf_old } from adapters\n", &catalog(&[BOOKCASE, ATTIO]));
    assert_eq!(retired(&found), vec![ONE], "{found:?}");
    assert!(!found.iter().any(|(code, _)| code == "MOV_IMPORT_UNKNOWN"), "{found:?}");
}

#[test]
fn a_connect_of_a_replaced_name_names_the_module_that_replaced_it() {
    let found = found("import { old_key } from credentials\ns = connect shelf_old using old_key\n", &catalog(&[BOOKCASE, ATTIO]));
    assert_eq!(retired(&found), vec![ONE], "{found:?}");
    assert!(!found.iter().any(|(code, _)| code == "MOV_NAME_UNRESOLVED"), "{found:?}");
}

#[test]
fn a_name_nothing_replaced_keeps_the_ordinary_texts() {
    let catalog = catalog(&[BOOKCASE, ATTIO]);
    let imported = found("import { drawer } from adapters\n", &catalog);
    assert_eq!(imported, vec![("MOV_IMPORT_UNKNOWN".to_string(), "Unknown adapter 'drawer' in 'adapters'".to_string())]);
    let connected = found("import { new_key } from credentials\ns = connect drawer using new_key\n", &catalog);
    assert!(retired(&connected).is_empty(), "{connected:?}");
    assert!(connected.iter().any(|(code, message)| code == "MOV_NAME_UNRESOLVED" && message.starts_with("'drawer' is no adapter here")), "{connected:?}");
}

#[test]
fn two_modules_that_replaced_one_name_are_both_named_in_the_catalogs_order() {
    let found = found("import { shelf_old } from adapters\n", &catalog(&[CUPBOARD, ATTIO, BOOKCASE]));
    assert_eq!(
        retired(&found),
        vec![
            "`shelf_old` is now part of `cupboard` and `bookcase`: change the import and the connect to the one you mean, and add its credential again with `listen-fire credential add --module @other/cupboard` or `listen-fire credential add --module @acme/bookcase`"
        ],
        "{found:?}"
    );
}

#[test]
fn a_name_an_installed_module_still_has_is_never_retired() {
    let shelf_old = r#""shelf_old":{"canFire":true,"constructionArgs":[{"name":"credentials","kind":"credential","required":true}],"schemas":{}}"#;
    let found = found("import { shelf_old } from adapters\nimport { old_key } from credentials\ns = connect shelf_old using old_key\n", &catalog(&[BOOKCASE, shelf_old]));
    assert!(retired(&found).is_empty(), "{found:?}");
    assert!(!found.iter().any(|(code, _)| code == "MOV_IMPORT_UNKNOWN" || code == "MOV_CRED_WRONG_ADAPTER"), "{found:?}");
}

#[test]
fn a_credential_of_the_replaced_module_says_the_same_sentence() {
    let found = found("import { bookcase } from adapters\nimport { old_key } from credentials\ns = connect bookcase using old_key\n", &catalog(&[BOOKCASE, ATTIO]));
    let wrong: Vec<&str> = found.iter().filter(|(code, _)| code == "MOV_CRED_WRONG_ADAPTER").map(|(_, message)| message.as_str()).collect();
    assert_eq!(wrong, vec![format!("'old_key' is a shelf_old credential — 'bookcase' needs a bookcase credential. {ONE}")], "{found:?}");
}

#[test]
fn a_credential_of_a_module_nothing_replaced_keeps_its_text() {
    let found = found("import { bookcase } from adapters\nimport { attio_key } from credentials\ns = connect bookcase using attio_key\n", &CatalogSnapshot::load(&format!(r#"{{"adapters":{{{BOOKCASE},{ATTIO}}},"credentials":{{"attio_key":{{"adapters":["attio"]}}}},"plugins":{{}}}}"#)).unwrap());
    let wrong: Vec<&str> = found.iter().filter(|(code, _)| code == "MOV_CRED_WRONG_ADAPTER").map(|(_, message)| message.as_str()).collect();
    assert_eq!(wrong, vec!["'attio_key' is a attio credential — 'bookcase' needs a bookcase credential"], "{found:?}");
}
