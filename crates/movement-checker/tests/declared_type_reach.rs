//! Where a declared type meets a value (a write's field, a typed variable,
//! a typed parameter's argument, a `return`), what it reaches into: a record
//! literal's members, each against the member's declared type; a written
//! `null`, an absent value; a field written set-if-empty (`?:`), judged as a
//! required one is, its absence aside.

#[path = "support/sides.rs"]
mod sides;
use sides::check_source;
use movement_checker::CheckOptions;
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
    // A record type takes it no more than a value type does.
    assert_eq!(codes("  w: <c-[:Companies]->> = null"), ["MOV_BINDING_TYPE"]);
    assert_eq!(found("function frec(r: <c-[:Companies]->>) {\n  return 1\n}\nfunction m() {\n  frec(null)\n}\n").into_iter().map(|(code, _)| code).collect::<Vec<_>>(), ["MOV_CALL_ARG_TYPE"]);
    assert_eq!(returned("c-[:Companies]->", "null"), ["MOV_RETURN_TYPE"]);
}

/// Item 3: a declared return type may say that it may be absent (0.17), so
/// the refusal of a value that may be absent names both remedies: the
/// fallback, and the type in the author's spelling with '| null'.
#[test]
fn a_return_that_may_be_absent_names_both_remedies() {
    let found = returned_all("S", "flag ? \"Seed\" : null");
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(found[0].1.contains("?? …") && found[0].1.contains("<S | null>"), "{found:#?}");
    assert_eq!(returned("S | null", "null"), CLEAN);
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

/// Item 5: a record that may be absent, declared one that cannot, says so;
/// filled (`o ?? co`), it is the record.
#[test]
fn a_record_that_may_be_absent_says_so() {
    let found = inside("  o = only(c-[:Companies]->)\n  w: <c-[:Companies]->> = o");
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(found[0].1.contains("may be absent"), "{found:#?}");
    assert_eq!(codes("  o = only(c-[:Companies]->)\n  w: <c-[:Companies]->> = o ?? co"), CLEAN);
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

/// Item 7: a borrowed type names the record, and a hop named by a root
/// collection names the record it holds, as the record type
/// `<c-[:Companies]->>` does; a name that is neither is refused and says so.
#[test]
fn a_borrowed_type_names_the_record() {
    assert_eq!(codes("  s: <c-[:Companies]->.Stage> = \"Seed\""), Vec::<String>::new());
    let found = inside("  s: <c-[:Firms]->.Stage> = \"Seed\"");
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(found[0].1.contains("names the record"), "{found:#?}");
}

/// A `return` of a record that may be absent, under a declared record, says
/// so as a typed variable does, and `<json>` still takes a written `null`.
#[test]
fn a_returned_record_that_may_be_absent_says_so() {
    let found = found(&format!("function g({PARAMS}): <c-[:Companies]->> {{\n  o = only(c-[:Companies]->)\n  return o\n}}\n"));
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(found[0].1.contains("but this value may be absent"), "{found:#?}");
    assert_eq!(returned("json", "null"), CLEAN);
    assert_eq!(codes("  j: <json> = null"), CLEAN);
}

/// Round 3: functions whose answers are plain text, an option with a choice
/// `S` lacks, a number, and a record with an option of fewer choices.
const CALLS: &str = "type W = <\"Seed\" | \"Exit\">\ntype One = <\"Seed\">\nfunction pickT(t: <text>): <text> {\n  return t\n}\nfunction pickW(t: <text>): <W> {\n  return \"Exit\"\n}\nfunction frn(r: <{ n: number }>) {\n  return 1\n}\n";

fn with_calls(lines: &str) -> Vec<(String, String)> {
    found(&format!("{CALLS}function m({PARAMS}, p: <{{ k: One }}>) {{\n{lines}\n}}\n"))
}

fn returned_with_calls(declared: &str, value: &str) -> Vec<(String, String)> {
    found(&format!("{CALLS}function g({PARAMS}): <{declared}> {{\n  return {value}\n}}\n"))
}

fn codes_of(found: &[(String, String)]) -> Vec<&str> {
    found.iter().map(|(code, _)| code.as_str()).collect()
}

/// Item 1, round 3: a member that is a call is judged by what the call
/// answers, in every place, as the same call is outside a record.
#[test]
fn a_call_in_a_member_is_judged_by_its_answer() {
    for (place, found) in [
        ("outside, variable", with_calls("  s: <S> = pickT(t)")),
        ("variable", with_calls("  r: <{ stage: S }> = { stage: pickT(t) }")),
        ("argument", with_calls("  fr({ stage: pickT(t) })")),
        ("return", returned_with_calls("{ stage: S }", "{ stage: pickT(t) }")),
    ] {
        assert_eq!(codes_of(&found), ["MOV_ENUM_PLAIN_TEXT"], "{place}: {found:#?}");
    }
    for (place, found) in [
        ("outside, variable", with_calls("  s: <S> = pickW(t)")),
        ("variable", with_calls("  r: <{ stage: S }> = { stage: pickW(t) }")),
        ("argument", with_calls("  fr({ stage: pickW(t) })")),
        ("return", returned_with_calls("{ stage: S }", "{ stage: pickW(t) }")),
    ] {
        assert_eq!(codes_of(&found), ["MOV_ENUM_UNKNOWN_VALUE"], "{place}: {found:#?}");
        assert!(found[0].1.contains("\"Exit\""), "{place}: {found:#?}");
        assert!(!found[0].1.contains("(` =="), "no hoisted name is spelled: {found:#?}");
    }
}

/// Item 1, round 3: a name holding plain text in a member is plain text; a
/// member read off a record whose option has fewer choices fits.
#[test]
fn a_name_or_a_read_in_a_member_is_judged_by_its_type() {
    assert_eq!(codes_of(&with_calls("  n = Text.concat(t, \"\")\n  r: <{ stage: S }> = { stage: n }")), ["MOV_ENUM_PLAIN_TEXT"]);
    assert_eq!(codes_of(&with_calls("  n = Text.concat(t, \"\")\n  fr({ stage: n })")), ["MOV_ENUM_PLAIN_TEXT"]);
    assert_eq!(codes_of(&with_calls("  r: <{ stage: S }> = { stage: p.k }")), CLEAN);
    assert_eq!(codes_of(&with_calls("  fr({ stage: p.k })")), CLEAN);
    assert_eq!(codes_of(&returned_with_calls("{ stage: S }", "{ stage: co.Stage }")), CLEAN);
}

/// Item 1, round 3: a member of the wrong plain type is refused under the
/// place's code, written or the answer of a call.
#[test]
fn a_member_of_the_wrong_plain_type_is_refused() {
    assert_eq!(codes_of(&with_calls("  frn({ n: t })")), ["MOV_CALL_ARG_TYPE"]);
    assert_eq!(codes_of(&with_calls("  frn({ n: \"x\" })")), ["MOV_CALL_ARG_TYPE"]);
    assert_eq!(codes_of(&with_calls("  frn({ n: pickT(t) })")), ["MOV_CALL_ARG_TYPE"]);
    assert_eq!(codes_of(&with_calls("  r: <{ n: number }> = { n: pickT(t) }")), ["MOV_BINDING_TYPE"]);
    assert_eq!(codes_of(&returned_with_calls("{ n: number }", "{ n: pickT(t) }")), ["MOV_RETURN_TYPE"]);
}

const JOIN: &str = "flag: <boolean>, a: <c-[:Companies]->>, b: <c-[:Companies]->>, d: <c-[:Deals]->>";

fn joined(lines: &str) -> Vec<(String, String)> {
    found(&format!("function m({JOIN}) {{\n{lines}\n}}\n"))
}

fn joined_return(value: &str) -> Vec<(String, String)> {
    found(&format!("function g({JOIN}): <c-[:Companies]->> {{\n  return {value}\n}}\n"))
}

/// Item 3, round 3: a join of two records that are never absent is held as
/// the record it is (a record value, where a name holds the record itself),
/// and fits the same declared record, in a typed variable and a return.
#[test]
fn a_join_of_records_never_absent_fits_the_record() {
    for value in ["a ?? b", "flag ? a : b", "only(c-[:Companies]->) ?? a"] {
        assert_eq!(codes_of(&joined(&format!("  w: <c-[:Companies]->> = {value}"))), CLEAN, "{value}");
        assert_eq!(codes_of(&joined(&format!("  v = {value}\n  w: <c-[:Companies]->> = v"))), CLEAN, "held by a name: {value}");
        assert_eq!(codes_of(&joined_return(value)), CLEAN, "return {value}");
    }
    let held = "  o = only(c-[:Companies]->)\n";
    assert_eq!(codes_of(&joined(&format!("{held}  w: <c-[:Companies]->> = o ?? a"))), CLEAN, "o ?? a");
    assert_eq!(codes_of(&joined(&format!("{held}  v = o ?? a\n  w: <c-[:Companies]->> = v"))), CLEAN, "held by a name: o ?? a");
    assert_eq!(codes_of(&found(&format!("function g({JOIN}): <c-[:Companies]->> {{\n{held}  return o ?? a\n}}\n"))), CLEAN, "return o ?? a");
}

/// Item 3, round 3: a join that may be absent says so; a join of another
/// record names it.
#[test]
fn a_join_of_records_that_may_be_absent_or_differ_says_which() {
    for found in [
        joined("  w: <c-[:Companies]->> = flag ? a : only(c-[:Companies]->)"),
        joined("  o = only(c-[:Companies]->)\n  w: <c-[:Companies]->> = flag ? a : o"),
        joined_return("flag ? a : only(c-[:Companies]->)"),
    ] {
        assert_eq!(found.len(), 1, "{found:#?}");
        assert!(found[0].1.contains("but this may be absent") || found[0].1.contains("but this value may be absent"), "{found:#?}");
    }
    for found in [joined("  w: <c-[:Companies]->> = flag ? d : d"), joined_return("flag ? d : d")] {
        assert_eq!(found.len(), 1, "{found:#?}");
        assert!(found[0].1.contains("Deal") && !found[0].1.contains("but this is Company") && !found[0].1.contains("returns Company"), "{found:#?}");
    }
}
