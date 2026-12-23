//! `<number | null>` (0.17): a declared type that says the value may be
//! absent, as TypeScript's `x: number | null`. Each requirement is proven in
//! every place a declared type is written (a function's parameter and
//! return, a closure's parameter and return, a typed variable) and on both
//! planes (a plain value type and a record type).

#[path = "support/sides.rs"]
mod sides;
use sides::check_source;
use movement_checker::CheckOptions;
use movement_parser::catalog::types::CatalogSnapshot;

/// `Company`: `Stage` ("Seed" | "Series A") and a name. `Deal`: a name.
const CRM: &str = r#"{"adapters":{"crm":{"canFire":false,"constructionArgs":[],"schemas":{"":{"supportsInPlaceUpdate":true,"positions":{"Company":{"properties":{"Name":"text","Stage":{"kind":"enum","options":["Seed","Series A"]}},"edges":{}},"Deal":{"properties":{"Name":"text"},"edges":{}}},"collections":{"Companies":{"target":"Company"},"Deals":{"target":"Deal"}},"writableRoots":{"Company":{"fields":{"Name":"text","Stage":{"kind":"enum","options":["Seed","Series A"]}},"requiredFields":[],"resultShape":{"externalId":"text"}}}}}}},"credentials":{},"plugins":{}}"#;

const HEAD: &str = "import { crm } from adapters\nc = connect crm\ntype S = <\"Seed\" | \"Series A\">\n\
function fn_(x: <number | null>) {\n  return 1\n}\n\
function fs(s: <S | null>) {\n  return 1\n}\n\
function fr(r: <c-[:Companies]-> | null>) {\n  return 1\n}\n\
function fnum(x: <number>) {\n  return 1\n}\n\
function frec(r: <c-[:Companies]->>) {\n  return 1\n}\n\
function hn(flag: <boolean>): <number | null> {\n  return flag ? 1 : null\n}\n\
function hr(): <c-[:Companies]-> | null> {\n  return only(c-[:Companies]->)\n}\n";

const PARAMS: &str = "flag: <boolean>, t: <text>, n: <number>, xs: <number[]>, co: <c-[:Companies]->>, d: <c-[:Deals]->>";

fn found(body: &str) -> Vec<(String, String)> {
    let source = format!("{HEAD}{body}");
    let catalog = CatalogSnapshot::load(CRM).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    match check_source(&source, &catalog, options) {
        Ok(found) => found.into_iter().filter(|d| d.code != "MOV_LISTEN_MISSING").map(|d| (d.code, d.message)).collect(),
        Err(refused) => panic!("{source}\ndid not parse: {refused:?}"),
    }
}

fn inside(lines: &str) -> Vec<(String, String)> {
    found(&format!("function m({PARAMS}) {{\n{lines}\n}}\n"))
}

fn codes(lines: &str) -> Vec<String> {
    inside(lines).into_iter().map(|(code, _)| code).collect()
}

/// `value` returned from a function declaring `<declared>`.
fn returned(declared: &str, value: &str) -> Vec<(String, String)> {
    found(&format!("function g({PARAMS}): <{declared}> {{\n  return {value}\n}}\n"))
}

fn returned_codes(declared: &str, value: &str) -> Vec<String> {
    returned(declared, value).into_iter().map(|(code, _)| code).collect()
}

/// `value` answered by a closure declaring `<declared>`, passed to `map`.
fn closure_returned(declared: &str, value: &str) -> Vec<String> {
    codes(&format!("  ys = map(xs, (x): <{declared}> => {value})"))
}

const CLEAN: [&str; 0] = [];

fn one(found: &[(String, String)], code: &str) -> String {
    assert_eq!(found.iter().map(|(c, _)| c.as_str()).collect::<Vec<_>>(), [code], "{found:#?}");
    found[0].1.clone()
}

// ---- Inside the body, a parameter that may be absent ----

#[test]
fn a_function_s_parameter_that_may_be_absent_is_absent_inside() {
    let used = found("function h(x: <number | null>) {\n  return x + 1\n}\n");
    assert_eq!(used.len(), 1, "{used:#?}");
    assert_eq!(found("function h(x: <number | null>) {\n  return x ?? 0\n}\n"), []);
    assert_eq!(found("function h(x: <number | null>) {\n  if (x != null) {\n    return x + 1\n  }\n  return 0\n}\n"), []);
    one(&found("function h(r: <c-[:Companies]-> | null>) {\n  return r.Name\n}\n"), "MOV_ABSENT_REQUIRED");
    assert_eq!(found("function h(r: <c-[:Companies]-> | null>) {\n  return r?.Name\n}\n"), []);
    assert_eq!(found("function h(r: <c-[:Companies]-> | null>) {\n  if (r != null) {\n    return r.Name\n  }\n  return \"none\"\n}\n"), []);
    let choice = found("function h(s: <S | null>) {\n  write c-[:Companies]-> { Stage: s }\n}\n");
    assert_eq!(choice.len(), 1, "{choice:#?}");
    assert_eq!(found("function h(s: <S | null>) {\n  write c-[:Companies]-> { Name: \"x\", Stage ?: s }\n}\n"), []);
}

#[test]
fn a_closure_s_parameter_that_may_be_absent_is_absent_inside() {
    assert_eq!(codes("  ys = map(xs, (x: <number | null>) => x + 1)").len(), 1);
    assert_eq!(codes("  ys = map(xs, (x: <number | null>) => x ?? 0)"), CLEAN);
    assert_eq!(codes("  ys = map(c-[:Companies]->, (r: <c-[:Companies]-> | null>) => r.Name)"), ["MOV_ABSENT_REQUIRED"]);
    assert_eq!(codes("  ys = map(c-[:Companies]->, (r: <c-[:Companies]-> | null>) => r?.Name)"), CLEAN);
}

// ---- A call whose declared return may be absent ----

#[test]
fn a_call_whose_return_may_be_absent_is_absent_at_the_call() {
    assert_eq!(codes("  y = hn(flag) + 1").len(), 1);
    assert_eq!(codes("  y = hn(flag) ?? 0"), CLEAN);
    assert_eq!(codes("  y = hr().Name"), ["MOV_ABSENT_REQUIRED"]);
    assert_eq!(codes("  y = hr()?.Name"), CLEAN);
    assert_eq!(codes("  r = hr()\n  if (r != null) {\n    y = r.Name\n  }"), CLEAN);
    assert_eq!(codes("  k = (x: <number>): <number | null> => x > 1 ? x : null\n  y = k(2) + 1").len(), 1);
    assert_eq!(codes("  k = (x: <number>): <number | null> => x > 1 ? x : null\n  y = k(2) ?? 0"), CLEAN);
}

// ---- A typed variable that may be absent ----

#[test]
fn a_typed_variable_that_may_be_absent_holds_an_absent_value() {
    assert_eq!(codes("  s: <S | null> = flag ? \"Seed\" : null\n  write c-[:Companies]-> { Name: \"x\", Stage ?: s }"), CLEAN);
    assert_eq!(codes("  s: <S | null> = flag ? \"Seed\" : null\n  write c-[:Companies]-> { Stage: s }").len(), 1);
    assert_eq!(codes("  x: <number | null> = null\n  y = x + 1").len(), 1);
    assert_eq!(codes("  x: <number | null> = null\n  y = x ?? 0"), CLEAN);
    assert_eq!(codes("  w: <c-[:Companies]-> | null> = only(c-[:Companies]->)\n  y = w.Name"), ["MOV_ABSENT_REQUIRED"]);
    assert_eq!(codes("  w: <c-[:Companies]-> | null> = only(c-[:Companies]->)\n  y = w?.Name"), CLEAN);
}

// ---- What fits a type that may be absent ----

#[test]
fn a_value_type_that_may_be_absent_takes_null_absent_and_present_values() {
    for value in ["null", "hn(flag)", "n", "flag ? 1 : null", "hn(flag) ?? null"] {
        assert_eq!(codes(&format!("  x: <number | null> = {value}")), CLEAN, "{value}");
        assert_eq!(codes(&format!("  fn_({value})")), CLEAN, "{value}");
        assert_eq!(returned_codes("number | null", value), CLEAN, "{value}");
        assert_eq!(closure_returned("number | null", value), CLEAN, "{value}");
    }
}

#[test]
fn a_choice_that_may_be_absent_still_judges_its_choices() {
    for value in ["null", "\"Seed\"", "flag ? \"Seed\" : null"] {
        assert_eq!(codes(&format!("  s: <S | null> = {value}")), CLEAN, "{value}");
        assert_eq!(codes(&format!("  fs({value})")), CLEAN, "{value}");
        assert_eq!(returned_codes("S | null", value), CLEAN, "{value}");
        assert_eq!(closure_returned("S | null", value), CLEAN, "{value}");
    }
    for (value, code) in [("flag ? \"Bogus\" : null", "MOV_ENUM_UNKNOWN_VALUE"), ("t", "MOV_ENUM_PLAIN_TEXT")] {
        assert_eq!(codes(&format!("  s: <S | null> = {value}")), [code], "{value}");
        assert_eq!(codes(&format!("  fs({value})")), [code], "{value}");
        assert_eq!(returned_codes("S | null", value), [code], "{value}");
        assert_eq!(closure_returned("S | null", value), [code], "{value}");
    }
}

#[test]
fn a_record_type_that_may_be_absent_takes_null_absent_and_present_records() {
    for value in ["null", "only(c-[:Companies]->)", "co", "hr()", "flag ? co : null"] {
        assert_eq!(codes(&format!("  w: <c-[:Companies]-> | null> = {value}")), CLEAN, "{value}");
        assert_eq!(codes(&format!("  fr({value})")), CLEAN, "{value}");
        assert_eq!(returned_codes("c-[:Companies]-> | null", value), CLEAN, "{value}");
        assert_eq!(closure_returned("c-[:Companies]-> | null", value), CLEAN, "{value}");
    }
}

/// The record before a write holds one record or none, and a typed variable
/// may now say so.
#[test]
fn the_record_before_a_write_in_a_typed_variable() {
    let written = "  company = write c-[:Companies]-> { Name: \"x\" }\n";
    assert_eq!(codes(&format!("{written}  was: <c-[:Companies]-> | null> = company-[:@old]->")), CLEAN);
    assert_eq!(codes(&format!("{written}  was: <c-[:Companies]-> | null> = company-[:@old]->\n  y = was.Name")), ["MOV_ABSENT_REQUIRED"]);
    assert_eq!(codes(&format!("{written}  was: <c-[:Companies]-> | null> = company-[:@old]->\n  y = was?.Name")), CLEAN);
}

/// `o ?? a` over a name that may be absent is refused under a record type
/// that cannot be absent (`a_record_that_may_be_absent_says_so`); under one
/// that may be, it fits.
#[test]
fn a_join_over_a_name_fits_a_record_type_that_may_be_absent() {
    let o = "  o = only(c-[:Companies]->)\n";
    assert_eq!(inside(&format!("{o}  w: <c-[:Companies]-> | null> = o ?? co")), []);
    assert_eq!(inside(&format!("{o}  fr(o ?? co)")), []);
    assert_eq!(inside(&format!("{o}  ys = map(xs, (x): <c-[:Companies]-> | null> => o ?? co)")), []);
    assert_eq!(found(&format!("function g({PARAMS}): <c-[:Companies]-> | null> {{\n{o}  return o ?? co\n}}\n")), []);
    assert_eq!(found(&format!("function g({PARAMS}): <c-[:Companies]-> | null> {{\n{o}  return flag ? o : co\n}}\n")), []);
    assert_eq!(inside(&format!("{o}  w: <c-[:Companies]-> | null> = flag ? o : co")), []);
}

/// A present value of the type still fits where a present one is wanted
/// after a check.
#[test]
fn a_checked_value_fits_a_type_that_cannot_be_absent() {
    assert_eq!(codes("  x: <number | null> = hn(flag)\n  if (x != null) {\n    fnum(x)\n  }"), CLEAN);
    assert_eq!(codes("  w: <c-[:Companies]-> | null> = hr()\n  if (w != null) {\n    frec(w)\n  }"), CLEAN);
    assert_eq!(codes("  x: <number | null> = hn(flag)\n  fnum(x)"), ["MOV_CALL_ARG_TYPE"]);
    assert_eq!(codes("  w: <c-[:Companies]-> | null> = hr()\n  frec(w)"), ["MOV_CALL_ARG_TYPE"]);
}

// ---- A written null under a type that cannot be absent ----

#[test]
fn a_written_null_is_refused_under_every_type_that_cannot_be_absent() {
    assert_eq!(codes("  fnum(null)"), ["MOV_CALL_ARG_TYPE"]);
    assert_eq!(codes("  frec(null)"), ["MOV_CALL_ARG_TYPE"]);
    assert_eq!(codes("  x: <number> = null"), ["MOV_BINDING_TYPE"]);
    assert_eq!(codes("  w: <c-[:Companies]->> = null"), ["MOV_BINDING_TYPE"]);
    assert_eq!(codes("  s: <c-[:Company]->.Stage> = null"), ["MOV_BINDING_TYPE"]);
    assert_eq!(returned_codes("number", "null"), ["MOV_RETURN_TYPE"]);
    assert_eq!(returned_codes("c-[:Companies]->", "null"), ["MOV_RETURN_TYPE"]);
    assert_eq!(closure_returned("number", "null"), ["MOV_RETURN_TYPE"]);
    assert_eq!(closure_returned("c-[:Companies]->", "null"), ["MOV_RETURN_TYPE"]);
    // `<json>` takes it, and a write's fields keep their own rules.
    assert_eq!(codes("  j: <json> = null"), CLEAN);
    assert_eq!(codes("  write c-[:Companies]-> { Stage ?: null }"), CLEAN);
}

// ---- Messages name both remedies ----

#[test]
fn a_refusal_for_absence_names_both_remedies_with_the_author_s_type() {
    let variable = one(&inside("  x: <number> = hn(flag)"), "MOV_BINDING_TYPE");
    assert!(variable.contains("?? …") && variable.contains("<number | null>"), "{variable}");
    let null_variable = one(&inside("  w: <c-[:Companies]->> = null"), "MOV_BINDING_TYPE");
    assert!(null_variable.contains("<c-[:Companies]-> | null>"), "{null_variable}");
    let argument = one(&inside("  fnum(hn(flag))"), "MOV_CALL_ARG_TYPE");
    assert!(argument.contains("?? …") && argument.contains("<number | null>"), "{argument}");
    let record_argument = one(&inside("  w: <c-[:Companies]-> | null> = hr()\n  frec(w)"), "MOV_CALL_ARG_TYPE");
    assert!(record_argument.contains("?? …") && record_argument.contains("<c-[:Companies]-> | null>"), "{record_argument}");
    let returned_value = one(&returned("number", "hn(flag)"), "MOV_RETURN_TYPE");
    assert!(returned_value.contains("?? …") && returned_value.contains("<number | null>"), "{returned_value}");
    let returned_null = one(&returned("S", "null"), "MOV_RETURN_TYPE");
    assert!(returned_null.contains("<S | null>"), "{returned_null}");
    let returned_record = one(&returned("c-[:Companies]->", "hr()"), "MOV_RETURN_TYPE");
    assert!(returned_record.contains("?? …") && returned_record.contains("<c-[:Companies]-> | null>"), "{returned_record}");
    let choice = one(&inside("  s: <S> = flag ? \"Seed\" : null"), "MOV_BINDING_TYPE");
    assert!(choice.contains("<S | null>"), "{choice}");
}

/// A list, or a record written out in full, cannot take `| null`: its
/// refusal offers only the fallback.
#[test]
fn a_type_that_cannot_take_or_absent_is_not_offered_it() {
    let list = inside("  w: <number[]> = null");
    assert_eq!(list.len(), 1, "{list:#?}");
    assert!(!list[0].1.contains("| null>"), "{list:#?}");
    let record = inside("  r: <{ a: number }> = null");
    assert_eq!(record.len(), 1, "{record:#?}");
    assert!(!record[0].1.contains("| null>"), "{record:#?}");
}

/// Another record kind does not fit a record type that may be absent, in
/// any place.
#[test]
fn another_record_does_not_fit_a_record_type_that_may_be_absent() {
    assert_eq!(codes("  fr(d)"), ["MOV_CALL_ARG_TYPE"]);
    assert_eq!(codes("  w: <c-[:Companies]-> | null> = d"), ["MOV_BINDING_TYPE"]);
    assert_eq!(returned_codes("c-[:Companies]-> | null", "d"), ["MOV_RETURN_TYPE"]);
    assert_eq!(closure_returned("c-[:Companies]-> | null", "d"), ["MOV_RETURN_TYPE"]);
}

/// A record that may be absent does not fit a record type that cannot be,
/// in any place, and the refusal names both remedies.
#[test]
fn a_record_that_may_be_absent_does_not_fit_a_record_type_that_cannot_be() {
    for value in ["hr()", "only(c-[:Companies]->)"] {
        let variable = one(&inside(&format!("  w: <c-[:Companies]->> = {value}")), "MOV_BINDING_TYPE");
        assert!(variable.contains("may be absent") && variable.contains("<c-[:Companies]-> | null>"), "{variable}");
        let returned_value = one(&returned("c-[:Companies]->", value), "MOV_RETURN_TYPE");
        assert!(returned_value.contains("may be absent") && returned_value.contains("<c-[:Companies]-> | null>"), "{returned_value}");
        assert_eq!(closure_returned("c-[:Companies]->", value), ["MOV_RETURN_TYPE"], "{value}");
    }
    let named = one(&inside("  w: <c-[:Companies]-> | null> = hr()\n  frec(w)"), "MOV_CALL_ARG_TYPE");
    assert!(named.contains("may be absent") && named.contains("<c-[:Companies]-> | null>"), "{named}");
}

/// A call's record that may be absent, handed straight to a record
/// parameter that cannot be, is refused there as it is through a name, both
/// remedies named; filled, or into a parameter that may be absent, it fits.
#[test]
fn a_call_s_record_that_may_be_absent_handed_straight_on_is_refused() {
    for arg in ["hr()", "only(c-[:Companies]->)"] {
        let found = inside(&format!("  frec({arg})"));
        let message = one(&found, "MOV_CALL_ARG_TYPE");
        assert!(message.contains("may be absent") && message.contains("<c-[:Companies]-> | null>"), "{arg}: {message}");
        assert_eq!(codes(&format!("  frec({arg} ?? co)")), CLEAN, "{arg} ?? co");
        assert_eq!(codes(&format!("  fr({arg})")), CLEAN, "fr({arg})");
    }
}

/// The forms the 0.17 guide and the changelog show, as written there.
#[test]
fn the_guide_s_examples_check_clean() {
    let source = "import { crm as crm_module } from adapters\ncrm = connect crm_module\n\
function findScore(name: <text>): <number | null> {\n  if (name == \"Acme\") { return 42 }\n  return null\n}\n\
function m() {\n  score = findScore(\"Initech\") ?? 0\n  company = write crm-[:Companies]-> { Name: \"x\" }\n  was: <crm-[:Companies]-> | null> = company-[:@old]->\n}\n";
    let catalog = CatalogSnapshot::load(CRM).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    let found: Vec<(String, String)> = check_source(source, &catalog, options).unwrap().into_iter().filter(|d| d.code != "MOV_LISTEN_MISSING").map(|d| (d.code, d.message)).collect();
    assert_eq!(found, []);
    let refused = check_source(&source.replace("<crm-[:Companies]-> | null> = company-[:@old]->", "<crm-[:Companies]->> = null"), &catalog, options).unwrap();
    assert_eq!(refused.iter().filter(|d| d.code != "MOV_LISTEN_MISSING").map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_BINDING_TYPE"]);
}

// ---- A key that may be left out takes null and a value that may be absent ----

fn with_records(body: &str) -> Vec<(String, String)> {
    found(&format!(
        "function ro(x: <{{ a?: number }}>) {{\n  return 1\n}}\nfunction rr(x: <{{ a: number }}>) {{\n  return 1\n}}\n\
         function m({PARAMS}) {{\n  v: <number | null> = hn(flag)\n{body}\n}}\n"
    ))
}

fn with_records_returned(declared: &str, value: &str) -> Vec<(String, String)> {
    found(&format!(
        "function g({PARAMS}, v: <number | null>): <{declared}> {{\n  return {value}\n}}\n"
    ))
}

#[test]
fn a_key_that_may_be_left_out_takes_null_and_a_value_that_may_be_absent() {
    for value in ["{ a: null }", "{ a: v }", "{ a: 1 }", "{}"] {
        assert_eq!(with_records(&format!("  ro({value})")), [], "argument {value}");
        assert_eq!(with_records(&format!("  w: <{{ a?: number }}> = {value}")), [], "variable {value}");
        assert_eq!(with_records_returned("{ a?: number }", value), [], "return {value}");
    }
}

#[test]
fn a_required_key_still_refuses_null_and_a_value_that_may_be_absent_with_the_remedy() {
    for value in ["{ a: null }", "{ a: v }"] {
        for found in [with_records(&format!("  rr({value})")), with_records(&format!("  w: <{{ a: number }}> = {value}")), with_records_returned("{ a: number }", value)] {
            assert_eq!(found.len(), 1, "{value}: {found:#?}");
            assert!(found[0].1.contains("a?: …"), "{value}: {found:#?}");
        }
    }
}

#[test]
fn a_borrowed_field_type_that_may_be_absent_takes_null_a_choice_and_refuses_plain_text() {
    assert_eq!(codes("  s: <c-[:Company]->.Stage | null> = null"), CLEAN);
    assert_eq!(codes("  s: <c-[:Company]->.Stage | null> = \"Seed\""), CLEAN);
    assert_eq!(codes("  s: <c-[:Company]->.Stage | null> = flag ? \"Seed\" : null"), CLEAN);
    let text = one(&inside("  s: <c-[:Company]->.Stage | null> = t"), "MOV_ENUM_PLAIN_TEXT");
    assert!(text.contains("'t' is text"), "{text}");
}

/// `| null` ends an inline record type and a union of declared nodes, in
/// place and through a `type` alias: the value may be absent, so a read
/// without a null test is refused and a read after one is typed.
#[test]
fn null_follows_an_inline_record_type_and_a_union_of_records() {
    let nodes = "node Hold {\n  A: <text>\n  C: <text>\n}\nnode Trans {\n  B: <text>\n  C: <text>\n}\ntype Inline = <{ A: text } | null>\ntype Either = <Hold | Trans | null>\n";
    for (declared, field) in [("{ A: text } | null", "A"), ("Inline", "A"), ("Hold | Trans | null", "C"), ("Either", "C")] {
        let untested = found(&format!("{nodes}function readsIt(held: <{declared}>) {{\n  got = held.{field}\n  return got\n}}\n"));
        let untested: Vec<&str> = untested.iter().map(|(code, _)| code.as_str()).collect();
        assert_eq!(untested, ["MOV_ABSENT_REQUIRED"], "{declared}");
        let tested = found(&format!("{nodes}function readsIt(held: <{declared}>) {{\n  if (held != null) {{\n    got: <text> = held.{field}\n    return got\n  }}\n  return \"none\"\n}}\n"));
        assert_eq!(tested, Vec::<(String, String)>::new(), "{declared}");
    }
}
