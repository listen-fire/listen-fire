//! An expression has one type, whether it is held in a name or written
//! inline (0.17). The checker types an operator from its operands' types,
//! then holds that one type to the destination: a typed variable, an
//! argument, a return, a write's field and a member read all give the same
//! answer for `x = E; … x …` as for `… E …`.

#[path = "support/sides.rs"]
mod sides;
use sides::check_source;
use movement_checker::CheckOptions;
use movement_parser::catalog::types::CatalogSnapshot;

/// `Company`: a name and a `Stage`. `Deal`: a name.
const CRM: &str = r#"{"adapters":{"crm":{"canFire":false,"constructionArgs":[],"schemas":{"":{"supportsInPlaceUpdate":true,"positions":{"Company":{"properties":{"Name":"text","Stage":{"kind":"enum","options":["Seed","Series A"]}},"edges":{}},"Deal":{"properties":{"Name":"text"},"edges":{}}},"collections":{"Companies":{"target":"Company"},"Deals":{"target":"Deal"}},"writableRoots":{"Company":{"fields":{"Name":"text","Stage":{"kind":"enum","options":["Seed","Series A"]}},"requiredFields":[],"resultShape":{"externalId":"text"}}}}}}},"credentials":{},"plugins":{}}"#;

const T: &str = "c-[:Companies]->";

const HEAD: &str = "import { crm } from adapters\nc = connect crm\n\
function frec(r: <c-[:Companies]->>) {\n  return 1\n}\n\
function fnul(r: <c-[:Companies]-> | null>) {\n  return 1\n}\n\
function ftext(s: <text>) {\n  return 1\n}\n\
function fnum(n: <number>) {\n  return 1\n}\n\
function hr(): <c-[:Companies]-> | null> {\n  return only(c-[:Companies]->)\n}\n\
function inferMaybe() {\n  return only(c-[:Companies]->)\n}\n\
function infO(r: <c-[:Companies]->>) {\n  o = only(c-[:Companies]->)\n  return o ?? r\n}\n";

const PARAMS: &str = "flag: <boolean>, co: <c-[:Companies]->>, a: <c-[:Companies]->>, b: <c-[:Companies]-> | null>, d: <c-[:Deals]->>, t: <text>, n: <number>, ts: <text[]>, ns: <number[]>";

/// Names the shapes below read: `o` a record that may be absent, `m` one a
/// condition bound, `ot` and `on` values that may be absent.
const SETUP: &str = "  o = only(c-[:Companies]->)\n  m = flag ? only(c-[:Companies]->) : null\n  ot = only(ts)\n  on = only(ns)\n";

/// Records that are never absent, however they are written.
const PRESENT: [&str; 13] = [
    "co",
    "o ?? co",
    "only(c-[:Companies]->) ?? co",
    "(o ?? a) ?? co",
    "o ?? a ?? co",
    "m ?? co",
    "o ?? fail(\"x\")",
    "only(c-[:Companies]->) ?? fail(\"x\")",
    "flag ? co : a",
    "infO(co)",
    "hr() ?? co",
    "b ?? co",
    "b ?? fail(\"missing\")",
];

/// Records that may be absent, however they are written.
const ABSENT: [&str; 8] = [
    "only(c-[:Companies]->)",
    "flag ? o : co",
    "flag ? co : null",
    "flag ? only(c-[:Companies]->) : co",
    "m",
    "inferMaybe()",
    "hr()",
    "b",
];

fn found(body: &str) -> Vec<(String, String)> {
    let source = format!("{HEAD}{body}");
    let catalog = CatalogSnapshot::load(CRM).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    match check_source(&source, &catalog, options) {
        Ok(found) => found.into_iter().filter(|d| d.code != "MOV_LISTEN_MISSING").map(|d| (d.code, d.message)).collect(),
        Err(refused) => panic!("{source}\ndid not parse: {refused:?}"),
    }
}

/// `use_` (a statement reading `{}` where the value goes) checked with the
/// value written inline, and held in a name first: both answers.
fn both(value: &str, returns: Option<&str>, use_: &str) -> [Vec<(String, String)>; 2] {
    let ret = returns.map(|r| format!(": <{r}>")).unwrap_or_default();
    let body = |pre: &str, at: &str| found(&format!("function g({PARAMS}){ret} {{\n{SETUP}{pre}  {}\n}}\n", use_.replace("{}", at)));
    [body("", value), body(&format!("  x = {value}\n"), "x")]
}

fn codes(found: &[(String, String)]) -> Vec<&str> {
    found.iter().map(|(code, _)| code.as_str()).collect()
}

/// Every form of `value` at `use_` is clean.
fn clean(value: &str, returns: Option<&str>, use_: &str) {
    for (form, found) in ["inline", "named"].iter().zip(both(value, returns, use_)) {
        assert_eq!(found, [], "{form}: {} with {value}", use_);
    }
}

/// Every form of `value` at `use_` is refused once, under `code`, for its
/// absence, naming both remedies where `remedies`.
fn absent(value: &str, returns: Option<&str>, use_: &str, code: &str, remedies: bool) {
    for (form, found) in ["inline", "named"].iter().zip(both(value, returns, use_)) {
        assert_eq!(codes(&found), [code], "{form}: {} with {value}: {found:#?}", use_);
        assert!(found[0].1.contains("absent"), "{form}: {} with {value}: {found:#?}", use_);
        if remedies {
            assert!(found[0].1.contains("??") && found[0].1.contains("| null>"), "{form}: {} with {value}: {found:#?}", use_);
        }
    }
}

// ---- The record plane ----

#[test]
fn a_record_never_absent_fits_a_typed_variable_in_every_form() {
    for value in PRESENT {
        clean(value, None, &format!("w: <{T}> = {{}}"));
    }
}

#[test]
fn a_record_that_may_be_absent_is_refused_by_a_typed_variable_in_every_form() {
    for value in ABSENT {
        absent(value, None, &format!("w: <{T}> = {{}}"), "MOV_BINDING_TYPE", true);
    }
}

#[test]
fn a_record_never_absent_fits_a_return_in_every_form() {
    for value in PRESENT {
        clean(value, Some(T), "return {}");
    }
}

#[test]
fn a_record_that_may_be_absent_is_refused_by_a_return_in_every_form() {
    for value in ABSENT {
        absent(value, Some(T), "return {}", "MOV_RETURN_TYPE", true);
    }
}

#[test]
fn a_record_never_absent_fits_an_argument_in_every_form() {
    for value in PRESENT {
        clean(value, None, "frec({})");
    }
}

#[test]
fn a_record_that_may_be_absent_is_refused_by_an_argument_in_every_form() {
    for value in ABSENT {
        absent(value, None, "frec({})", "MOV_CALL_ARG_TYPE", true);
    }
}

/// `<… | null>` takes a record whether or not it may be absent, in every
/// destination and form.
#[test]
fn every_record_fits_a_destination_that_may_be_absent() {
    for value in PRESENT.iter().chain(ABSENT.iter()) {
        clean(value, None, &format!("w: <{T} | null> = {{}}"));
        clean(value, Some(&format!("{T} | null")), "return {}");
        clean(value, None, "fnul({})");
    }
}

/// A member read: `.Name` needs the record, `?.Name` takes either. Read off
/// a name (an operator's member read cannot be written inline), and off a
/// call written inline.
#[test]
fn a_member_read_follows_the_one_type() {
    for value in PRESENT {
        let named = found(&format!("function g({PARAMS}) {{\n{SETUP}  x = {value}\n  v = x.Name\n}}\n"));
        assert_eq!(named, [], "x = {value}; x.Name");
    }
    for value in ABSENT {
        let named = found(&format!("function g({PARAMS}) {{\n{SETUP}  x = {value}\n  v = x.Name\n}}\n"));
        assert_eq!(codes(&named), ["MOV_ABSENT_REQUIRED"], "x = {value}; x.Name: {named:#?}");
        let optional = found(&format!("function g({PARAMS}) {{\n{SETUP}  x = {value}\n  v = x?.Name\n}}\n"));
        assert_eq!(optional, [], "x = {value}; x?.Name");
    }
    clean("infO(co)", None, "v = {}.Name");
    for call in ["inferMaybe()", "hr()"] {
        let inline = found(&format!("function g({PARAMS}) {{\n  v = {call}.Name\n}}\n"));
        assert_eq!(codes(&inline), ["MOV_ABSENT_REQUIRED"], "{call}.Name: {inline:#?}");
    }
}

/// The wrong record, filled or not, is named as the wrong record, not as
/// absent.
#[test]
fn the_wrong_record_is_named_not_its_absence() {
    let named = |found: &[(String, String)]| found.len() == 1 && found[0].1.contains("Deal") && !found[0].1.contains("may be absent");
    for value in ["o ?? d", "only(c-[:Companies]->) ?? d", "d"] {
        for (dest, returns) in [(format!("w: <{T}> = {{}}"), None), ("return {}".to_string(), Some(T)), ("frec({})".to_string(), None)] {
            for (form, found) in ["inline", "named"].iter().zip(both(value, returns, &dest)) {
                assert!(named(&found), "{form}: {dest} with {value}: {found:#?}");
            }
        }
    }
}

// ---- The field plane ----

/// Values that never are absent, and values that may be, on the field plane.
const TEXT_PRESENT: [&str; 5] = ["t", "ot ?? t", "only(ts) ?? t", "ot ?? fail(\"x\")", "flag ? t : \"x\""];
const TEXT_ABSENT: [&str; 4] = ["only(ts)", "ot", "flag ? \"x\" : null", "flag ? ot : t"];

#[test]
fn a_value_follows_the_one_type_in_every_destination() {
    for value in TEXT_PRESENT {
        clean(value, None, "w: <text> = {}");
        clean(value, Some("text"), "return {}");
        clean(value, None, "ftext({})");
        clean(value, None, &format!("write {T} {{ Name: {{}} }}"));
        clean(value, None, &format!("write {T} {{ Stage: \"Seed\", Name ?: {{}} }}"));
    }
    for value in TEXT_ABSENT {
        absent(value, None, "w: <text> = {}", "MOV_BINDING_TYPE", true);
        absent(value, Some("text"), "return {}", "MOV_RETURN_TYPE", true);
        absent(value, None, "ftext({})", "MOV_CALL_ARG_TYPE", true);
        absent(value, None, &format!("write {T} {{ Name: {{}} }}"), "MOV_ABSENT_REQUIRED", false);
        clean(value, None, &format!("write {T} {{ Stage: \"Seed\", Name ?: {{}} }}"));
    }
}

/// `c ? 3 : null` is a number that may be absent, as `c ? r : null` is a
/// record that may be.
#[test]
fn a_choice_with_a_null_arm_may_be_absent() {
    for value in ["flag ? 3 : null", "flag ? n : null", "on"] {
        absent(value, None, "w: <number> = {}", "MOV_BINDING_TYPE", true);
        absent(value, Some("number"), "return {}", "MOV_RETURN_TYPE", true);
        absent(value, None, "fnum({})", "MOV_CALL_ARG_TYPE", true);
        clean(value, None, "w: <number | null> = {}");
    }
    for value in ["(flag ? 3 : null) ?? 0", "on ?? n", "on ?? fail(\"x\")"] {
        clean(value, None, "w: <number> = {}");
        clean(value, None, "fnum({})");
    }
}

// ---- A closure type that may be absent in its parts ----

/// `<(c: <text | null>) => <text | null>>` is a closure whose parameter may
/// be absent and whose answer may be: it takes `null`, and what it answers
/// must be filled before it stands where a text must.
#[test]
fn a_closure_type_behaves_as_its_parts_say() {
    let held = "  k: <(s: <text | null>) => <text | null>> = (s: <text | null>): <text | null> => s\n";
    assert_eq!(found(&format!("function g({PARAMS}) {{\n{held}  w = k(null) ?? t\n  ftext(w)\n}}\n")), []);
    assert_eq!(found(&format!("function g({PARAMS}) {{\n{held}  w: <text | null> = k(t)\n}}\n")), []);
    let unfilled = found(&format!("function g({PARAMS}) {{\n{held}  w: <text> = k(t)\n}}\n"));
    assert_eq!(codes(&unfilled), ["MOV_BINDING_TYPE"], "{unfilled:#?}");
    assert!(unfilled[0].1.contains("may be absent"), "{unfilled:#?}");
    let other = found(&format!("function g({PARAMS}) {{\n  k: <(s: <text | null>) => <text | null>> = (s: <number>): <number> => s\n}}\n"));
    assert_eq!(codes(&other), ["MOV_BINDING_TYPE"], "{other:#?}");
}

/// The two lines the 0.17 guide shows for a record that may be absent,
/// handed to a parameter: filled, or into a parameter that may be absent.
#[test]
fn the_guide_s_argument_lines_check_clean() {
    let source = "import { crm as crm_module } from adapters\ncrm = connect crm_module\n\
function g(c: <crm-[:Companies]->>) {\n  return 1\n}\n\
function h(c: <crm-[:Companies]-> | null>) {\n  return 1\n}\n\
function m() {\n  g(only(crm-[:Companies]->) ?? fail(\"no company\"))\n  h(only(crm-[:Companies]->))\n}\n";
    let catalog = CatalogSnapshot::load(CRM).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    let found: Vec<String> = check_source(source, &catalog, options).unwrap().into_iter().filter(|d| d.code != "MOV_LISTEN_MISSING").map(|d| d.code).collect();
    assert_eq!(found, Vec::<String>::new());
    let unfilled: Vec<String> = check_source(&source.replace(" ?? fail(\"no company\")", ""), &catalog, options).unwrap().into_iter().filter(|d| d.code != "MOV_LISTEN_MISSING").map(|d| d.code).collect();
    assert_eq!(unfilled, ["MOV_CALL_ARG_TYPE"]);
}
