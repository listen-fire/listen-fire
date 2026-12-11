//! 0.17.1: a write may end with `else (why) { … }`. The parser reads the
//! clause in every position a write sits; until the checker reads it, each
//! one is refused by name, once, at the clause.

#[path = "support/places.rs"]
mod places;
use movement_parser::catalog::types::CatalogSnapshot;
use places::*;

const CRM: &str = r#"{"adapters":{"crm":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{"Company":{"properties":{"Name":"text"},"edges":{}}},"collections":{"Companies":{"target":"Company"}},"writableRoots":{"Company":{"fields":{"Name":"text"},"requiredFields":[],"resultShape":{"externalId":"text"}}}}}}},"credentials":{},"plugins":{}}"#;

fn errors_of(body: &str) -> Vec<Diagnostic> {
    let source = format!("import {{ crm }} from adapters\nc = connect crm\nfunction m(t: <text>) {{\n{body}\n  return 1\n}}\n");
    check_source(&source, &CatalogSnapshot::load(CRM).unwrap(), options())
        .unwrap_or_else(|e| panic!("{source}: {e:?}"))
        .into_iter()
        .filter(|d| d.severity.is_none())
        .collect()
}

#[test]
fn the_clause_is_refused_as_not_yet_until_the_checker_reads_it() {
    for (position, body) in [
        ("a statement", "  write c-[:Companies]-> { Name: t } else (why) { fail(why.Message) }"),
        ("a bound write", "  d = write c-[:Companies]-> { Name: t } else (why) { fail(why.Message) }"),
    ] {
        let found = errors_of(body);
        let said: Vec<(&str, &str)> = found.iter().map(|d| (d.code.as_str(), d.message.as_str())).collect();
        assert_eq!(said, [("MOV_V5_NOT_YET", "handling a refused write is not available yet")], "{position}: {found:#?}");
    }
}
