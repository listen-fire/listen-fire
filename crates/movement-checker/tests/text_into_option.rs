//! Plain text is no option and no date (0.17). A value of plain text written
//! where an option with fixed choices is taken, or where a date is taken, is
//! refused, as TypeScript refuses a `string` where `"Seed" | "Series A"` is
//! asked for. A written text that is one of the choices, an option whose
//! choices are all among the field's, and a written date stay accepted. A
//! comparison is no assignment, and stays accepted.

use movement_checker::{CheckOptions, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

/// A system `crm`: `Company` records with a single choice (`Stage`), a
/// multiple choice (`Tags`), a choice whose list may be incomplete (`Source`),
/// a date (`Founded`) and plain text and number fields, all writable. `Deal`
/// has a `Stage` with fewer choices, and one with a choice `Company` lacks.
const CRM: &str = r#"{"adapters":{"crm":{"canFire":false,"constructionArgs":[],"schemas":{"":{"supportsInPlaceUpdate":true,"positions":{"Company":{"properties":{"Name":"text","Stage":{"kind":"enum","options":["Seed","Series A"]},"Tags":{"kind":"list","of":{"kind":"enum","options":["Hot","Warm"]}},"Source":{"kind":"enum","options":["Web"],"open":{}},"Founded":"date","Size":"number","Meta":"json","Round":{"kind":"enum","options":["Pre","Seed","A","B","C","D","E"]}},"edges":{}},"Deal":{"properties":{"Stage":{"kind":"enum","options":["Seed"]},"Phase":{"kind":"enum","options":["Seed","Exit"]}},"edges":{}}},"collections":{"Companies":{"target":"Company"},"Deals":{"target":"Deal"}},"writableRoots":{"Company":{"fields":{"Name":"text","Stage":{"kind":"enum","options":["Seed","Series A"]},"Tags":{"kind":"list","of":{"kind":"enum","options":["Hot","Warm"]}},"Source":{"kind":"enum","options":["Web"],"open":{}},"Founded":"date","Size":"number","Note":"text","Round":{"kind":"enum","options":["Pre","Seed","A","B","C","D","E"]}},"requiredFields":[],"resultShape":{"externalId":"text"}}}}}}},"credentials":{},"plugins":{}}"#;

const HEAD: &str = "import { crm } from adapters\nc = connect crm\n";

fn found(body: &str) -> Vec<(String, String)> {
    let source = format!("{HEAD}{body}");
    let catalog = CatalogSnapshot::load(CRM).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(&source, &catalog, options).unwrap().into_iter().filter(|d| d.code != "MOV_LISTEN_MISSING").map(|d| (d.code, d.message)).collect()
}

fn write(params: &str, fields: &str) -> Vec<(String, String)> {
    found(&format!("function m(co: <c-[:Companies]->>, d: <c-[:Deals]->>, t: <text>, n: <number>, j: <json>{params}) {{\n  write c-[:Companies]-> {{ {fields} }}\n}}\n"))
}

fn codes(fields: &str) -> Vec<String> {
    write("", fields).into_iter().map(|(code, _)| code).collect()
}

const CLEAN: [&str; 0] = [];

#[test]
fn plain_text_into_an_option_is_refused() {
    let found = write("", "Stage: t");
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].0, "MOV_ENUM_PLAIN_TEXT");
    assert_eq!(
        found[0].1,
        "'Stage' on Company is \"Seed\" | \"Series A\", and 't' is text, which may be any text. Write the choice inline (one of \"Seed\", \"Series A\", or a conditional between them), or declare the parameter as the option: `t: <\"Seed\" | \"Series A\">`"
    );
}

#[test]
fn computed_text_into_an_option_is_refused() {
    assert_eq!(codes("Stage: \"${t}\""), ["MOV_ENUM_PLAIN_TEXT"]);
    assert_eq!(codes("Stage: co.Name"), ["MOV_ENUM_PLAIN_TEXT"]);
    // No name to type: the choice is written inline.
    assert!(write("", "Stage: co.Name")[0].1.ends_with("and this is text, which may be any text. Write the choice inline (one of \"Seed\", \"Series A\", or a conditional between them)"));
}

#[test]
fn a_written_choice_is_accepted() {
    assert_eq!(codes("Stage: \"Seed\""), CLEAN);
    assert_eq!(codes("Stage: t == \"Seed\" ? \"Seed\" : \"Series A\""), CLEAN);
}

#[test]
fn an_option_whose_choices_are_among_the_field_s_is_accepted() {
    assert_eq!(codes("Stage: co.Stage"), CLEAN);
    assert_eq!(codes("Stage: d.Stage"), CLEAN);
    assert_eq!(codes("Stage: d.Stage ?? \"Seed\""), CLEAN);
    assert_eq!(codes("Stage: t == \"Seed\" ? co.Stage : \"Seed\""), CLEAN);
}

/// An option holding a choice the field lacks is refused, naming the choice,
/// as TypeScript refuses `"Seed" | "Exit"` where `"Seed" | "Series A"` is
/// asked for.
#[test]
fn an_option_with_a_choice_the_field_lacks_is_refused() {
    let found = write("", "Stage: d.Phase");
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].0, "MOV_ENUM_UNKNOWN_VALUE");
    assert_eq!(found[0].1, "'Stage' on Company is \"Seed\" | \"Series A\", and this may be \"Exit\", which is no choice of it. Write the choice inline, or compare the value and write a choice (`d.Phase == \"Seed\" ? \"Seed\" : …`)");
    assert_eq!(codes("Tags: [d.Phase]"), ["MOV_ENUM_UNKNOWN_VALUE"]);
    assert_eq!(codes("Stage: d.Stage"), CLEAN);
    // A field whose list may hold more takes any option.
    assert_eq!(codes("Source: d.Phase"), CLEAN);
}

/// A number is no choice: TypeScript refuses a `number` where
/// `"Seed" | "Series A"` is asked for.
#[test]
fn a_number_into_an_option_is_refused() {
    let found = write("", "Stage: n");
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].0, "MOV_WRITE_FIELD_TYPE");
    assert_eq!(found[0].1, "'Stage' on Company is \"Seed\" | \"Series A\", but this expression produces number");
    assert_eq!(codes("Tags: [n]"), ["MOV_WRITE_FIELD_TYPE"]);
    assert_eq!(codes("Tags +: [n]"), ["MOV_WRITE_FIELD_TYPE"]);
    // An option that may hold more choices takes text, and a number is no
    // text (the owner's ruling of 2026-12-26), as a text field refuses one.
    assert_eq!(codes("Source: n"), ["MOV_WRITE_FIELD_TYPE"]);
    assert_eq!(codes("Name: n"), ["MOV_WRITE_FIELD_TYPE"]);
}

#[test]
fn a_written_text_that_is_no_choice_is_said_once() {
    assert_eq!(codes("Stage: \"Bogus\""), ["MOV_ENUM_UNKNOWN_VALUE"]);
    assert_eq!(codes("Stage: t == \"Seed\" ? \"Seed\" : \"Bogus\""), ["MOV_ENUM_UNKNOWN_VALUE"]);
    assert_eq!(codes("Tags: [\"Hot\", \"Cold\"]"), ["MOV_ENUM_UNKNOWN_VALUE"]);
}

#[test]
fn plain_text_into_a_list_of_options_is_refused_by_its_members() {
    assert_eq!(codes("Tags: [\"Hot\", \"Warm\"]"), CLEAN);
    assert_eq!(codes("Tags: [\"Hot\", t]"), ["MOV_ENUM_PLAIN_TEXT"]);
    assert_eq!(codes("Tags +: [t]"), ["MOV_ENUM_PLAIN_TEXT"]);
    assert_eq!(codes("Tags: co.Tags"), CLEAN);
}

/// An option the module may hold more choices for takes text.
#[test]
fn plain_text_into_an_open_option_is_accepted() {
    assert_eq!(codes("Source: t"), CLEAN);
}

/// As the same value is into a number or a text field: the checker cannot
/// type it, and says nothing.
#[test]
fn a_value_of_unknown_type_is_as_into_a_number_or_a_text() {
    for field in ["Stage", "Founded", "Size", "Name"] {
        assert_eq!(codes(&format!("{field}: j.x")), CLEAN, "{field}");
    }
}

#[test]
fn plain_text_into_a_date_is_refused_with_the_conversion() {
    let found = write("", "Founded: t");
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].0, "MOV_DATE_PLAIN_TEXT");
    assert_eq!(
        found[0].1,
        "'Founded' on Company is a date, and this is text. Read text that holds a date with `Date.parse(t)`, which answers absent where it holds none: fill it (`Date.parse(t) ?? …`) or write the field with '?:'. A date and time becomes a date with `DateTime.toDate(…)`"
    );
    assert_eq!(codes("Founded: \"${t}\""), ["MOV_DATE_PLAIN_TEXT"]);
}

#[test]
fn a_written_date_and_the_conversion_are_accepted() {
    assert_eq!(codes("Founded: \"2026-01-01\""), CLEAN);
    assert_eq!(codes("Founded: Date.parse(t) ?? @current_date"), CLEAN);
    assert_eq!(codes("Name: \"A\", Founded ?: Date.parse(t)"), CLEAN);
}

/// The remedy each message names checks clean.
#[test]
fn the_remedies_check_clean() {
    let extracted = found("type Choice = <\"Seed\" | \"Series A\">\nnode Staged: \"a company's stage\" {\n  stage: <Choice> \"its stage\"\n}\nfunction m(t: <text>) {\n  s = extractOne([t], Staged)?.stage\n  write c-[:Companies]-> { Name: t, Stage ?: s }\n}\n");
    assert!(extracted.is_empty(), "{extracted:#?}");
}

/// A comparison is no assignment: text is compared with an option as before.
#[test]
fn a_comparison_with_text_is_accepted() {
    let found = found("function m(co: <c-[:Companies]->>, t: <text>) {\n  if (co.Stage == t) { return 1 }\n  if (List.includes([t], co.Stage)) { return 2 }\n  return 3\n}\n");
    assert!(found.is_empty(), "{found:#?}");
}

/// A function's argument, a `fire`'s argument and a returned value were held
/// to an option or a date by the type the function declares before 0.17;
/// plain text there is now said under the option's or the date's own code.
#[test]
fn arguments_and_returns_are_refused_under_their_own_codes() {
    let declared = "type S = <\"Seed\" | \"Series A\">\nfunction f(s: <S>, d: <date>) {\n  return 1\n}\n";
    let call = found(&format!("{declared}function m(t: <text>) {{\n  f(t, @current_date)\n  f(\"Seed\", t)\n  fire f(t, @current_date)\n}}\n"));
    let codes: Vec<&str> = call.iter().map(|(code, _)| code.as_str()).collect();
    assert_eq!(codes, ["MOV_ENUM_PLAIN_TEXT", "MOV_DATE_PLAIN_TEXT", "MOV_ENUM_PLAIN_TEXT"], "{call:#?}");
    let returned = found("type S = <\"Seed\" | \"Series A\">\nfunction f(t: <text>): <S> {\n  return t\n}\n");
    assert_eq!(returned.iter().map(|(code, _)| code.as_str()).collect::<Vec<_>>(), ["MOV_ENUM_PLAIN_TEXT"]);
}

/// A conditional, a fallback or a list holding a written text that is no
/// choice is refused naming the text, as the text alone is, once.
#[test]
fn a_written_text_that_is_no_choice_is_named_wherever_it_is_written() {
    let found = write("", "Stage: t == \"Seed\" ? \"Seed\" : \"Bogus\"");
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].0, "MOV_ENUM_UNKNOWN_VALUE");
    assert!(found[0].1.contains("\"Bogus\""), "{found:#?}");
    assert_eq!(codes("Stage: co.Stage ?? \"Bogus\""), ["MOV_ENUM_UNKNOWN_VALUE"]);
    assert_eq!(codes("Tags: [t == \"Hot\" ? \"Hot\" : \"Cold\"]"), ["MOV_ENUM_UNKNOWN_VALUE"]);
    assert_eq!(codes("Tags +?: [\"Cold\"]"), ["MOV_ENUM_UNKNOWN_VALUE"]);
    assert_eq!(codes("Tags +?: [t]"), ["MOV_ENUM_PLAIN_TEXT"]);
}

/// The same where a declared type takes it: a typed variable, an argument
/// and a declared return.
#[test]
fn a_written_text_that_is_no_choice_is_named_where_a_type_is_declared() {
    let declared = "type S = <\"Seed\" | \"Series A\">\nfunction f(s: <S>) {\n  return 1\n}\n";
    let found = found(&format!("{declared}function m(flag: <boolean>) {{\n  s: <S> = flag ? \"Seed\" : \"Bogus\"\n  f(flag ? \"Seed\" : \"Bogus\")\n}}\nfunction g(flag: <boolean>): <S> {{\n  return flag ? \"Bogus\" : \"Seed\"\n}}\n"));
    assert_eq!(found.iter().map(|(code, _)| code.as_str()).collect::<Vec<_>>(), ["MOV_ENUM_UNKNOWN_VALUE"; 3], "{found:#?}");
    assert!(found.iter().all(|(_, message)| message.contains("\"Bogus\"")), "{found:#?}");
}

/// The match half of a write holds its fields to the same rule.
#[test]
fn the_match_half_refuses_plain_text_into_an_option() {
    let found = found("function m(t: <text>) {\n  co = match c-[:Companies]-> { unique by (Name), Name: t, Stage: t }\n}\n");
    assert_eq!(found.iter().map(|(code, _)| code.as_str()).collect::<Vec<_>>(), ["MOV_ENUM_PLAIN_TEXT"], "{found:#?}");
}

/// Every choice is listed, up to five, where the option has more than two.
#[test]
fn the_message_lists_the_choices() {
    let found = write("", "Round: t");
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(
        found[0].1.contains("Write the choice inline (one of \"Pre\", \"Seed\", \"A\", \"B\", \"C\", …, or a conditional between them), or declare the parameter as the option: `t: <\"Pre\" | \"Seed\" | \"A\" | \"B\" | \"C\" | \"D\" | \"E\">`"),
        "{found:#?}"
    );
}
