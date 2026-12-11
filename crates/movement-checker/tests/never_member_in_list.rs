//! A member typed never is what an empty list holds: it is not a second
//! kind of thing beside a record, as TypeScript's `[...never[], x]` is `x[]`.

use movement_checker::{CheckOptions, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

const CATALOG: &str = r#"{"adapters":{"crm":{"constructionArgs":[],"canFire":true,"schemas":{"":{"positions":{"City":{"properties":{"Name":"text"},"edges":{}}},"collections":{"Cities":{"target":"City"}},"writableRoots":{}}}},"manual":{"constructionArgs":[],"canFire":true,"schemas":{"":{"positions":{"Invocation":{"properties":{"Text":"text"},"edges":{}}},"collections":{"Invocations":{"target":"Invocation","readable":false,"listenable":true,"delivery":"connection"}},"writableRoots":{}}}}},"credentials":{},"plugins":{}}"#;

fn said(body: &str) -> Vec<(String, String)> {
    let source = format!("c = connect #crm\nfunction go(i: <manual-[:Invocations]->>) {{\n{body}\n}}\nlisten to manual-[:Invocations]-> fire go\n");
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(&source, &CatalogSnapshot::load(CATALOG).unwrap(), options).unwrap().into_iter().filter(|d| d.severity.is_none()).map(|d| (d.code, d.message)).collect()
}

const CITIES: &str = "  cs = c-[r:Cities ORDER BY r.Name]-> { return r }\n";

#[test]
fn a_reduce_that_collects_records_from_an_empty_list_checks_clean_and_reads_their_fields() {
    let found = said(&format!("{CITIES}  xs = reduce(cs, (k, r) => count(k) < 3 ? [...k, r] : k, [])\n  return map(xs, (r) => r.Name)"));
    assert_eq!(found, Vec::<(String, String)>::new());
}

#[test]
fn the_collected_list_is_a_list_of_the_record_so_a_field_it_lacks_is_refused() {
    let found = said(&format!("{CITIES}  xs = reduce(cs, (k, r) => count(k) < 3 ? [...k, r] : k, [])\n  return map(xs, (r) => r.Nope)"));
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].1.contains("Nope"), "{found:?}");
}

#[test]
fn a_real_mix_of_a_record_and_text_is_still_refused() {
    let found = said(&format!("{CITIES}  r = first(cs)\n  both = [r, \"text\"]\n  return map(both, (x) => x)"));
    assert!(found.iter().any(|(code, _)| code == "MOV_LIST_MIXED"), "{found:?}");
}

#[test]
fn an_empty_list_alone_is_unchanged() {
    assert_eq!(said("  xs = []\n  return count(xs)"), Vec::<(String, String)>::new());
}
