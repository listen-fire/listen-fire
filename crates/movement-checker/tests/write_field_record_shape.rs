//! No adapter can declare a write's field as a record with named keys, or a
//! list of them: the catalog refuses the declaration when it is loaded, so a
//! record written into a field never meets a declared set of keys and a write
//! has no excess key to refuse. A record lands only in a `json` field, which
//! names no key. If a catalog ever admits such a field, the write path must
//! call the routine a call's argument reaches (`written_excess`) and this test
//! must be replaced by tests of that.

use movement_parser::catalog::types::CatalogSnapshot;

fn catalog_with_field(field: &str) -> String {
    format!(
        r#"{{"adapters":{{"crm":{{"canFire":false,"constructionArgs":[],"schemas":{{"":{{"positions":{{"Company":{{"properties":{{"Name":"text"}},"edges":{{}}}}}},"collections":{{"Companies":{{"target":"Company"}}}},"writableRoots":{{"Company":{{"fields":{{"Name":"text","Rule":{field}}},"requiredFields":[],"resultShape":{{"externalId":"text"}}}}}}}}}}}}}},"credentials":{{}},"plugins":{{}}}}"#
    )
}

#[test]
fn a_writable_field_declared_as_a_record_with_named_keys_is_refused_at_load() {
    let told = CatalogSnapshot::load(&catalog_with_field(r#"{"kind":"dict","of":"json","shape":{"qty":"number"}}"#)).unwrap_err();
    assert!(told.contains("Company.Rule is not a type an adapter surface declares"), "{told}");
}

#[test]
fn a_writable_field_declared_as_a_list_of_such_records_is_refused_at_load() {
    let told = CatalogSnapshot::load(&catalog_with_field(r#"{"kind":"list","of":{"kind":"dict","of":"json","shape":{"qty":"number"}}}"#)).unwrap_err();
    assert!(told.contains("Company.Rule is not a type an adapter surface declares"), "{told}");
}

#[test]
fn a_writable_json_field_is_declared_and_names_no_key() {
    CatalogSnapshot::load(&catalog_with_field(r#""json""#)).unwrap();
}
