//! Where a declared type meets a value (a write's field, a typed variable,
//! a typed parameter's argument, a `return`), what it reaches into: a record
//! literal's members, each against the member's declared type; a written
//! `null`, an absent value; a field written set-if-empty (`?:`), judged as a
//! required one is, its absence aside.

use movement_checker::{CheckOptions, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

/// `Company`: `Stage` ("Seed" | "Series A") and a name. `Deal`: `Phase`,
/// with a choice `Company.Stage` lacks.
const CRM: &str = r#"{"adapters":{"crm":{"canFire":false,"constructionArgs":[],"schemas":{"":{"supportsInPlaceUpdate":true,"positions":{"Company":{"properties":{"Name":"text","Stage":{"kind":"enum","options":["Seed","Series A"]}},"edges":{}},"Deal":{"properties":{"Phase":{"kind":"enum","options":["Seed","Exit"]}},"edges":{}}},"collections":{"Companies":{"target":"Company"},"Deals":{"target":"Deal"}},"writableRoots":{"Company":{"fields":{"Name":"text","Stage":{"kind":"enum","options":["Seed","Series A"]}},"requiredFields":[],"resultShape":{"externalId":"text"}}}}}}},"credentials":{},"plugins":{}}"#;

const HEAD: &str = "import { crm } from adapters\nc = connect crm\ntype S = <\"Seed\" | \"Series A\">\nfunction f(s: <S>) {\n  return 1\n}\nfunction fr(r: <{ stage: S }>) {\n  return 1\n}\nfunction frs(rs: <{ stage: S }[]>) {\n  return 1\n}\n";

const PARAMS: &str = "flag: <boolean>, t: <text>, co: <c-[:Companies]->>, d: <c-[:Deals]->>";

fn found(body: &str) -> Vec<(String, String)> {
    let source = format!("{HEAD}{body}");
    let catalog = CatalogSnapshot::load(CRM).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(&source, &catalog, options).unwrap().into_iter().filter(|d| d.code != "MOV_LISTEN_MISSING").map(|d| (d.code, d.message)).collect()
}

fn inside(lines: &str) -> Vec<(String, String)> {
    found(&format!("function m({PARAMS}) {{\n{lines}\n}}\n"))
}

fn codes(lines: &str) -> Vec<String> {
    inside(lines).into_iter().map(|(code, _)| code).collect()
}

fn returned_all(declared: &str, value: &str) -> Vec<(String, String)> {
    found(&format!("function g({PARAMS}): <{declared}> {{\n  return {value}\n}}\n"))
}

fn returned(declared: &str, value: &str) -> Vec<String> {
    returned_all(declared, value).into_iter().map(|(code, _)| code).collect()
}

const CLEAN: [&str; 0] = [];

/// Item 1: a written choice in a record literal's member fits the member's
/// declared type, in the variable, the return and the argument alike.
#[test]
fn a_written_choice_in_a_record_literal_fits() {
    assert_eq!(codes("  r: <{ stage: S }> = { stage: \"Seed\" }"), CLEAN);
    assert_eq!(codes("  r: <{ k: S[] }> = { k: [\"Seed\"] }"), CLEAN);
    assert_eq!(codes("  r: <{ stage: S }> = { stage: flag ? \"Seed\" : \"Series A\" }"), CLEAN);
    assert_eq!(codes("  r: <{ stage: S }[]> = [{ stage: \"Seed\" }]"), CLEAN);
    assert_eq!(returned("{ stage: S }", "{ stage: \"Seed\" }"), CLEAN);
    assert_eq!(returned("{ stage: S }[]", "[{ stage: \"Seed\" }]"), CLEAN);
    assert_eq!(codes("  fr({ stage: \"Seed\" })"), CLEAN);
    assert_eq!(codes("  fr({ stage: flag ? \"Seed\" : \"Series A\" })"), CLEAN);
    assert_eq!(codes("  frs([{ stage: \"Seed\" }])"), CLEAN);
    assert_eq!(codes("  r: <{ stage: S }> = { stage: d.Phase == \"Seed\" ? \"Seed\" : \"Series A\" }\n  f(r.stage)"), CLEAN);
}

/// Item 1: a written text in a member that is no choice is named, in every
/// place, as it is outside a record.
#[test]
fn a_written_text_in_a_member_that_is_no_choice_is_named() {
    for (place, found) in [
        ("variable", inside("  r: <{ stage: S }> = { stage: \"Bogus\" }")),
        ("conditional", inside("  r: <{ stage: S }> = { stage: flag ? \"Seed\" : \"Bogus\" }")),
        ("list", inside("  r: <{ stage: S }[]> = [{ stage: \"Bogus\" }]")),
        ("return", returned_all("{ stage: S }", "{ stage: \"Bogus\" }")),
        ("argument", inside("  fr({ stage: \"Bogus\" })")),
        ("argument, conditional", inside("  fr({ stage: flag ? \"Seed\" : \"Bogus\" })")),
    ] {
        assert_eq!(found.iter().map(|(code, _)| code.as_str()).collect::<Vec<_>>(), ["MOV_ENUM_UNKNOWN_VALUE"], "{place}: {found:#?}");
        assert!(found[0].1.contains("Bogus"), "{place}: {found:#?}");
    }
}

/// Item 1: plain text held in a name, in a member, is plain text, and a
/// wider option names its missing choice.
#[test]
fn plain_text_in_a_member_is_plain_text() {
    assert_eq!(codes("  r: <{ stage: S }> = { stage: t }"), ["MOV_ENUM_PLAIN_TEXT"]);
    assert_eq!(returned("{ stage: S }", "{ stage: t }"), ["MOV_ENUM_PLAIN_TEXT"]);
    assert_eq!(codes("  fr({ stage: t })"), ["MOV_ENUM_PLAIN_TEXT"]);
    let wider = inside("  fr({ stage: d.Phase })");
    assert_eq!(wider.iter().map(|(code, _)| code.as_str()).collect::<Vec<_>>(), ["MOV_ENUM_UNKNOWN_VALUE"], "{wider:#?}");
    assert!(wider[0].1.contains("\"Exit\""), "{wider:#?}");
    assert_eq!(codes("  r: <{ stage: S }> = { stage: d.Phase }"), ["MOV_ENUM_UNKNOWN_VALUE"]);
}

/// Item 1: a member the declared type lacks, or a declared member the
/// literal lacks, keeps its own refusal.
#[test]
fn a_missing_or_extra_member_keeps_its_refusal() {
    assert_eq!(codes("  r: <{ stage: S, n: number }> = { stage: \"Seed\" }"), ["MOV_BINDING_TYPE"]);
    assert_eq!(returned("{ stage: S, n: number }", "{ stage: \"Seed\" }"), ["MOV_RETURN_TYPE"]);
    assert_eq!(codes("  fr({ stage: \"Seed\", extra: 1 })"), ["MOV_CALL_ARG_TYPE"]);
    assert_eq!(codes("  r: <{ stage: S, n: number }> = { stage: \"Seed\", n: t }"), ["MOV_BINDING_TYPE"]);
}

/// Item 2: a written `null` is an absent value, which a type that cannot be
/// absent does not take.
#[test]
fn a_written_null_is_absent() {
    assert_eq!(codes("  s: <S> = null"), ["MOV_BINDING_TYPE"]);
    assert_eq!(codes("  f(null)"), ["MOV_CALL_ARG_TYPE"]);
    assert_eq!(returned("S", "null"), ["MOV_RETURN_TYPE"]);
    assert_eq!(codes("  s: <text> = null"), ["MOV_BINDING_TYPE"]);
    assert_eq!(codes("  r: <{ stage: S }> = { stage: null }"), ["MOV_BINDING_TYPE"]);
}

/// Item 3: a declared return type cannot say that it may be absent, so
/// the refusal of a value that may be absent offers only the fallback.
#[test]
fn a_return_that_may_be_absent_names_only_the_fallback() {
    let found = returned_all("S", "flag ? \"Seed\" : null");
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(!found[0].1.contains("declare the return type"), "{found:#?}");
    let source = format!("{HEAD}function g(): <S | null> {{\n  return null\n}}\n");
    assert!(check_source(&source, &CatalogSnapshot::load(CRM).unwrap(), CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones }).is_err());
}

/// Item 4: a field written set-if-empty meets its value as a required one
/// does, its absence aside.
#[test]
fn a_field_written_set_if_empty_is_judged_as_a_required_one() {
    let plain = inside("  o = only(c-[:Companies]->)\n  write c-[:Companies]-> { Name: \"x\", Stage ?: o?.Name }");
    assert_eq!(plain.iter().map(|(code, _)| code.as_str()).collect::<Vec<_>>(), ["MOV_ENUM_PLAIN_TEXT"], "{plain:#?}");
    let wider = inside("  od = only(c-[:Deals]->)\n  write c-[:Companies]-> { Name: \"x\", Stage ?: od?.Phase }");
    assert_eq!(wider.iter().map(|(code, _)| code.as_str()).collect::<Vec<_>>(), ["MOV_ENUM_UNKNOWN_VALUE"], "{wider:#?}");
    assert!(wider[0].1.contains("\"Exit\""), "{wider:#?}");
    assert_eq!(codes("  o = only(c-[:Companies]->)\n  write c-[:Companies]-> { Name: \"x\", Stage ?: o?.Stage }"), CLEAN);
}

/// Item 5: a record that may be absent, declared one that cannot, says so.
#[test]
fn a_record_that_may_be_absent_says_so() {
    let found = inside("  o = only(c-[:Companies]->)\n  w: <c-[:Companies]->> = o ?? co");
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(found[0].1.contains("may be absent"), "{found:#?}");
}

/// Item 6: the hint to compare is given only for a value one compares.
#[test]
fn the_hint_to_compare_is_given_only_where_it_is_true() {
    for value in ["d.Phase ?? \"Seed\"", "flag ? d.Phase : \"Seed\""] {
        let found = inside(&format!("  write c-[:Companies]-> {{ Stage: {value} }}"));
        assert_eq!(found.len(), 1, "{found:#?}");
        assert!(!found[0].1.contains("compare"), "{value}: {found:#?}");
    }
    let found = inside("  write c-[:Companies]-> { Stage: d.Phase }");
    assert!(found[0].1.contains("`d.Phase == \"Seed\" ? \"Seed\" : …`"), "{found:#?}");
}

/// Item 7: a borrowed type names the record, and the refusal of the edge's
/// name says so.
#[test]
fn a_borrowed_type_names_the_record() {
    let found = inside("  s: <c-[:Companies]->.Stage> = \"Seed\"");
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(found[0].1.contains("names the record"), "{found:#?}");
}

/// A `return` of a record that may be absent, under a declared record, says
/// so as a typed variable does, and `<json>` still takes a written `null`.
#[test]
fn a_returned_record_that_may_be_absent_says_so() {
    let found = found(&format!("function g({PARAMS}): <c-[:Companies]->> {{\n  o = only(c-[:Companies]->)\n  return o ?? co\n}}\n"));
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(found[0].1.contains("a record, but this may be absent"), "{found:#?}");
    assert_eq!(returned("json", "null"), CLEAN);
    assert_eq!(codes("  j: <json> = null"), CLEAN);
}
