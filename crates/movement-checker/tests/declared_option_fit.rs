//! One fit for an option (0.17), wherever a declared type meets a value: a
//! write's field, a typed variable, a typed parameter's argument and a
//! `return` against a declared return type. A value fits an option when
//! every value it can hold is among the option's choices, in any order, as
//! TypeScript's union of literals takes a narrower union. A written number
//! fits only where its text is a choice; any other number, a boolean, a date,
//! a date and time, and an option that may hold more choices than it lists
//! do not. A value that is a call is judged by what it answers.

#[path = "support/sides.rs"]
mod sides;
use sides::check_source;
use movement_checker::CheckOptions;
use movement_parser::catalog::types::CatalogSnapshot;

/// `Company`: `Stage` ("Seed" | "Series A"), `Tags` (a list of "Hot" |
/// "Warm"), `Source` (lists "Web", may hold more), `Rating` ("1" | "2" |
/// "3"), a date and a number. `Deal`: `Stage` with fewer choices, and
/// `Phase` with a choice `Company.Stage` lacks.
const CRM: &str = r#"{"adapters":{"crm":{"canFire":false,"constructionArgs":[],"schemas":{"":{"supportsInPlaceUpdate":true,"positions":{"Company":{"properties":{"Name":"text","Stage":{"kind":"enum","options":["Seed","Series A"]},"Tags":{"kind":"list","of":{"kind":"enum","options":["Hot","Warm"]}},"Source":{"kind":"enum","options":["Web"],"open":{}},"Rating":{"kind":"enum","options":["1","2","3"]},"Founded":"date","Size":"number"},"edges":{}},"Deal":{"properties":{"Stage":{"kind":"enum","options":["Seed"]},"Phase":{"kind":"enum","options":["Seed","Exit"]}},"edges":{}}},"collections":{"Companies":{"target":"Company"},"Deals":{"target":"Deal"}},"writableRoots":{"Company":{"fields":{"Name":"text","Stage":{"kind":"enum","options":["Seed","Series A"]},"Tags":{"kind":"list","of":{"kind":"enum","options":["Hot","Warm"]}},"Source":{"kind":"enum","options":["Web"],"open":{}},"Rating":{"kind":"enum","options":["1","2","3"]},"Founded":"date","Size":"number"},"requiredFields":[],"resultShape":{"externalId":"text"}}}}}}},"credentials":{},"plugins":{}}"#;

const HEAD: &str = "import { crm } from adapters\nc = connect crm\ntype S = <\"Seed\" | \"Series A\">\ntype Thesis = <\"Hot\" | \"Warm\">\nfunction f(s: <S>) {\n  return 1\n}\nfunction pick(t: <text>): <text> {\n  return t\n}\n";

fn found(body: &str) -> Vec<(String, String)> {
    let source = format!("{HEAD}{body}");
    let catalog = CatalogSnapshot::load(CRM).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(&source, &catalog, options).unwrap().into_iter().filter(|d| d.code != "MOV_LISTEN_MISSING").map(|d| (d.code, d.message)).collect()
}

const PARAMS: &str = "flag: <boolean>, t: <text>, n: <number>, xs: <number[]>, co: <c-[:Companies]->>, d: <c-[:Deals]->>";

/// `lines` inside a function with the review's parameters.
fn inside(lines: &str) -> Vec<(String, String)> {
    found(&format!("function m({PARAMS}) {{\n{lines}\n}}\n"))
}

fn codes(lines: &str) -> Vec<String> {
    inside(lines).into_iter().map(|(code, _)| code).collect()
}

/// `value` returned from a function declaring `<declared>`.
fn returned(declared: &str, value: &str) -> Vec<String> {
    found(&format!("function g({PARAMS}): <{declared}> {{\n  return {value}\n}}\n")).into_iter().map(|(code, _)| code).collect()
}

const CLEAN: [&str; 0] = [];

/// C1: a written number that is no choice is named in every place, alone
/// and inside a conditional, a fallback and a list.
#[test]
fn a_written_number_that_is_no_choice_is_named_everywhere() {
    let variable = inside("  s: <S> = 3");
    assert_eq!(variable.iter().map(|(code, _)| code.as_str()).collect::<Vec<_>>(), ["MOV_ENUM_UNKNOWN_VALUE"], "{variable:#?}");
    assert!(variable[0].1.contains('3'), "{variable:#?}");
    assert_eq!(codes("  f(3)"), ["MOV_ENUM_UNKNOWN_VALUE"]);
    assert_eq!(returned("S", "3"), ["MOV_ENUM_UNKNOWN_VALUE"]);
    assert_eq!(codes("  write c-[:Companies]-> { Stage: flag ? \"Seed\" : 3 }"), ["MOV_ENUM_UNKNOWN_VALUE"]);
    assert_eq!(codes("  write c-[:Companies]-> { Stage: co.Stage ?? 7 }"), ["MOV_ENUM_UNKNOWN_VALUE"]);
    assert_eq!(codes("  write c-[:Companies]-> { Tags: [\"Hot\", 4] }"), ["MOV_ENUM_UNKNOWN_VALUE"]);
    assert_eq!(codes("  s: <S> = flag ? \"Seed\" : 3"), ["MOV_ENUM_UNKNOWN_VALUE"]);
    assert_eq!(codes("  f(co.Stage ?? 7)"), ["MOV_ENUM_UNKNOWN_VALUE"]);
    assert_eq!(returned("Thesis[]", "[\"Hot\", 4]"), ["MOV_ENUM_UNKNOWN_VALUE"]);
}

/// A written number whose text is a choice fits.
#[test]
fn a_written_number_whose_text_is_a_choice_fits() {
    assert_eq!(codes("  write c-[:Companies]-> { Rating: 3 }"), CLEAN);
    assert_eq!(codes("  write c-[:Companies]-> { Rating: flag ? 1 : 2 }"), CLEAN);
    assert_eq!(codes("  r: <c-[:Company]->.Rating> = 3\n  write c-[:Companies]-> { Rating: r }"), CLEAN);
}

/// I1: an option with fewer choices, the same choices in another order, and
/// a choice the declared type lacks, judged alike in all four places.
#[test]
fn an_option_is_judged_by_its_choices_in_every_place() {
    assert_eq!(codes("  s: <c-[:Company]->.Stage> = d.Stage"), CLEAN);
    assert_eq!(codes("  s: <S> = d.Stage"), CLEAN);
    assert_eq!(found(&format!("type S2 = <\"Series A\" | \"Seed\">\nfunction m({PARAMS}) {{\n  s: <S2> = co.Stage\n}}\n")), []);
    assert_eq!(found(&format!("type Wide = <\"Seed\" | \"Series A\" | \"Exit\">\nfunction m({PARAMS}) {{\n  a: <S> = \"Seed\"\n  b: <Wide> = a\n}}\n")), []);
    assert_eq!(codes("  s: <S> = flag ? \"Seed\" : d.Stage"), CLEAN);
    assert_eq!(codes("  f(d.Stage)"), CLEAN);
    assert_eq!(returned("S", "d.Stage"), CLEAN);
    assert_eq!(returned("S", "flag ? \"Seed\" : d.Stage"), CLEAN);
    let wider = inside("  e: <S> = d.Phase");
    assert_eq!(wider.iter().map(|(code, _)| code.as_str()).collect::<Vec<_>>(), ["MOV_ENUM_UNKNOWN_VALUE"], "{wider:#?}");
    assert!(wider[0].1.contains("\"Exit\""), "{wider:#?}");
    assert_eq!(codes("  f(d.Phase)"), ["MOV_ENUM_UNKNOWN_VALUE"]);
    assert_eq!(returned("S", "d.Phase"), ["MOV_ENUM_UNKNOWN_VALUE"]);
    assert_eq!(codes("  write c-[:Companies]-> { Stage: d.Phase }"), ["MOV_ENUM_UNKNOWN_VALUE"]);
}

/// The first gap the merge found: a fallback behind `?.` reaches its written
/// choice in a typed variable as in the field.
#[test]
fn a_fallback_behind_an_optional_read_fits_a_typed_variable() {
    assert_eq!(codes("  o = only(c-[:Companies]->)\n  s: <c-[:Company]->.Stage> = o?.Stage ?? \"Seed\""), CLEAN);
    assert_eq!(codes("  o = only(c-[:Companies]->)\n  f(o?.Stage ?? \"Seed\")"), CLEAN);
    assert_eq!(returned("S", "only(c-[:Companies]->)?.Stage ?? \"Seed\""), CLEAN);
    assert_eq!(codes("  o = only(c-[:Companies]->)\n  s: <S> = o?.Stage ?? \"Bogus\""), ["MOV_ENUM_UNKNOWN_VALUE"]);
}

/// The second gap the merge found: `o ?? co`, a record that may be absent
/// with one that never is, is the record, never absent, held in a name or
/// written inline (`v = o ?? co` is `Company`), as TypeScript types `??`.
#[test]
fn a_fallback_to_a_record_never_absent_is_the_record() {
    assert_eq!(codes("  o = only(c-[:Companies]->)\n  w: <c-[:Companies]->> = o ?? co"), CLEAN);
    assert_eq!(codes("  o = only(c-[:Companies]->)\n  v = o ?? co\n  w: <c-[:Companies]->> = v"), CLEAN);
}

/// I2: a value that is a call is judged by what it answers, under the
/// option's own code, in each place.
#[test]
fn a_call_is_judged_by_what_it_answers() {
    assert_eq!(codes("  s: <S> = pick(t)"), ["MOV_ENUM_PLAIN_TEXT"]);
    assert_eq!(returned("S", "pick(t)"), ["MOV_ENUM_PLAIN_TEXT"]);
    assert_eq!(codes("  f(pick(t))"), ["MOV_ENUM_PLAIN_TEXT"]);
    assert_eq!(codes("  ys = map(xs, (x): <S> => pick(t))"), ["MOV_ENUM_PLAIN_TEXT"]);
}

/// I3: the remedy for a parameter is one its author can write.
#[test]
fn the_remedy_for_a_parameter_is_writable() {
    let field = inside("  write c-[:Companies]-> { Stage: t }");
    assert_eq!(field.len(), 1, "{field:#?}");
    assert!(!field[0].1.contains("where it is set"), "{field:#?}");
    assert!(field[0].1.contains("`t: <S>`"), "{field:#?}");
    let argument = inside("  f(t)");
    assert_eq!(argument.len(), 1, "{argument:#?}");
    assert!(!argument[0].1.contains("type Choice"), "{argument:#?}");
    assert!(argument[0].1.contains("`t: <S>`"), "{argument:#?}");
    let computed = inside("  f(\"${t}\")");
    assert!(computed[0].1.ends_with("or pass a value typed as the option"), "{computed:#?}");
    let bound = inside("  u = pick(t)\n  f(u)");
    assert_eq!(bound.len(), 1, "{bound:#?}");
    assert!(bound[0].1.contains("`u: <S> = …`"), "{bound:#?}");
}

/// I4: a variable's type may say it may be absent (0.17): the refusal names
/// the fallback and the type in the author's spelling with '| null'; a list
/// type, which cannot say so, is offered only the fallback.
#[test]
fn a_value_that_may_be_absent_names_both_remedies() {
    let found = inside("  s: <S> = flag ? \"Seed\" : null");
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(found[0].1.contains("?? …") && found[0].1.contains("<S | null>"), "{found:#?}");
    let list = inside("  s: <S[]> = null");
    assert_eq!(list.len(), 1, "{list:#?}");
    assert!(!list[0].1.contains("| null>"), "{list:#?}");
}

/// I6: a nested list reaches its written texts.
#[test]
fn a_nested_list_names_its_written_text() {
    assert_eq!(codes("  s: <S[][]> = [[\"Bogus\"]]"), ["MOV_ENUM_UNKNOWN_VALUE"]);
    assert_eq!(codes("  s: <S[][]> = [[\"Seed\"]]"), CLEAN);
}

/// I7: a written text takes no declared date in an argument, a return or a
/// typed variable; a write's date field takes it as before.
#[test]
fn a_written_text_takes_no_declared_date() {
    let declared = "function h(day: <date>) {\n  return 1\n}\n";
    let call = found(&format!("{declared}function m() {{\n  h(\"next tuesday\")\n}}\n"));
    assert_eq!(call.len(), 1, "{call:#?}");
    let variable = inside("  v: <date> = \"hello\"");
    assert_eq!(variable.iter().map(|(code, _)| code.as_str()).collect::<Vec<_>>(), ["MOV_DATE_PLAIN_TEXT"]);
    // Only a write's field may be left unset with '?:'.
    assert!(!variable[0].1.contains("?:"), "{variable:#?}");
    assert_eq!(returned("date", "\"2026-01-01\"").len(), 1);
    assert_eq!(codes("  write c-[:Companies]-> { Founded: \"2026-01-01\" }"), CLEAN);
    assert_eq!(codes("  v: <date> = Date.parse(\"2026-01-01\") ?? @current_date"), CLEAN);
}

/// I8: an option that may hold more choices than it lists is no option
/// with fixed choices.
#[test]
fn an_option_that_may_hold_more_is_plain_text_into_fixed_choices() {
    assert_eq!(codes("  write c-[:Companies]-> { Stage: co.Source }"), ["MOV_ENUM_PLAIN_TEXT"]);
    assert_eq!(codes("  s: <S> = co.Source"), ["MOV_ENUM_PLAIN_TEXT"]);
}

/// I9: a boolean, a date and a number are no choice.
#[test]
fn a_boolean_or_a_date_is_no_choice() {
    assert_eq!(codes("  write c-[:Companies]-> { Stage: flag }"), ["MOV_WRITE_FIELD_TYPE"]);
    assert_eq!(codes("  write c-[:Companies]-> { Stage: true }"), ["MOV_WRITE_FIELD_TYPE"]);
    assert_eq!(codes("  write c-[:Companies]-> { Stage: co.Founded }"), ["MOV_WRITE_FIELD_TYPE"]);
    assert_eq!(codes("  write c-[:Companies]-> { Stage: n }"), ["MOV_WRITE_FIELD_TYPE"]);
    assert_eq!(codes("  s: <S> = flag"), ["MOV_BINDING_TYPE"]);
}

/// M5: a conditional of a written text that is no choice and plain text
/// is said once.
#[test]
fn a_mixed_conditional_is_said_once() {
    assert_eq!(codes("  write c-[:Companies]-> { Stage: flag ? \"Bogus\" : t }").len(), 1);
}

/// The written choice is judged after the shared meeting with a declared
/// option because an option set a module keeps open (`Source` lists "Web"
/// and may hold more) reaches it: the meeting lets text through to an open
/// set, and only this check says a written choice is not among the known
/// ones, as a warning. A typed variable borrowing the field's type is the
/// one place it reaches: a parameter or a return cannot borrow a field's
/// type, and a named type of choices is closed.
#[test]
fn a_written_choice_an_open_set_does_not_list_is_warned_of() {
    assert_eq!(codes("  v: <c-[:Company]->.Source> = \"Zzz\""), ["MOV_VALUE_UNLISTED"]);
    assert_eq!(codes("  v: <c-[:Company]->.Source> = \"Web\""), CLEAN);
}

/// A conditional narrows its arms by its condition, whether or not the place
/// it feeds declares a type: `o == null ? "Seed" : o` has `o` present in its
/// second arm for a typed variable and a typed parameter, as for an
/// undeclared name.
#[test]
fn a_null_test_is_remembered_by_a_conditional_under_a_declared_option() {
    let both = |lines: &str| found(&format!("function takes(x: <S>) {{\n  return x\n}}\nfunction chooses(o: <S | null>) {{\n{lines}\n}}\n")).into_iter().map(|(code, _)| code).collect::<Vec<_>>();
    assert_eq!(both("  s: <S> = o == null ? \"Seed\" : o\n  return s"), CLEAN);
    assert_eq!(both("  s: <S> = o != null ? o : \"Seed\"\n  return s"), CLEAN);
    assert_eq!(both("  return takes(o == null ? \"Seed\" : o)"), CLEAN);
    assert_eq!(both("  s = o == null ? \"Seed\" : o\n  return s"), CLEAN);
    // The arm the test does not prove is still refused.
    assert_eq!(both("  s: <S> = o != null ? \"Seed\" : o\n  return s"), ["MOV_BINDING_TYPE"]);
    assert_eq!(both("  return takes(o != null ? \"Seed\" : o)"), ["MOV_CALL_ARG_TYPE"]);
}

/// A value that may be absent, where one that is present is asked, names the
/// function when it is a call's answer: a declared function, a built-in, a
/// call inside a bigger expression. A name holding the answer is still "this".
#[test]
fn a_refusal_of_an_absent_answer_names_the_function() {
    let program = |body: &str| -> Vec<(String, String)> {
        found(&format!(
            "function early(t: <text>): <text | null> {{\n  return null\n}}\nfunction earlyNumber(t: <text>): <number | null> {{\n  return null\n}}\nfunction earlyRecord(t: <text>): <{{ Name: text }} | null> {{\n  return null\n}}\nfunction takes(x: <text>) {{\n  return x\n}}\n{body}\n"
        ))
    };
    let remedy = "fill it first ('x ?? …') or declare the type as one that may be absent: <text | null>";
    assert_eq!(program("function a(t: <text>) {\n  s: <text> = early(t)\n  return s\n}"), [("MOV_BINDING_TYPE".to_string(), format!("'s' is declared text, but 'early' may answer nothing — {remedy}"))]);
    assert_eq!(
        program("function a(t: <text>) {\n  return takes(early(t))\n}"),
        [("MOV_CALL_ARG_TYPE".to_string(), format!("'takes' expects text for 'x' (argument 1), but 'early' may answer nothing — {remedy}"))]
    );
    assert_eq!(
        program("function a(t: <text>): <text> {\n  return early(t)\n}"),
        [("MOV_RETURN_TYPE".to_string(), format!("'a' declares it returns <text>, but 'early' may answer nothing — {remedy}"))]
    );
    assert_eq!(program("function a(t: <text>) {\n  s: <text> = Number.parse(t)\n  return s\n}")[0].1, format!("'s' is declared text, but 'Number.parse' may answer nothing — {remedy}"));
    // A name that holds the answer is no call.
    assert_eq!(program("function a(t: <text>) {\n  n = early(t)\n  s: <text> = n\n  return s\n}")[0].1, format!("'s' is declared text, but this may be absent — {remedy}"));
    // The sentences that read through an answer, or compute from it, name it too.
    let through = program("function a(t: <text>) {\n  return earlyRecord(t).Name\n}");
    assert!(through[0].1.starts_with("'earlyRecord' may answer nothing, and '.Name' reads through it."), "{through:?}");
    let number = program("function a(t: <text>) {\n  return earlyNumber(t) + 1\n}");
    assert!(number[0].1.starts_with("'earlyNumber' may answer nothing (number | null), and '+' needs a number on both sides"), "{number:?}");
}
