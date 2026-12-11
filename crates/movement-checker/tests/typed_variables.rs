//! A variable's declared type (0.17), `s: <Thesis> = …`, written as a
//! parameter's is: the value is held to it as an argument is to its
//! parameter, and the name has it. Where a declared type meets a written
//! text (a write's field, a typed variable, an argument, a `return` against a
//! declared return type), the text takes the choice it is, through a `? :`, a
//! `??`, parentheses and a list literal, as TypeScript's contextual typing
//! keeps a literal's own type. A name holding text with no declared type
//! stays text: a choice is written inline, or the variable is typed.

use movement_checker::{CheckOptions, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

/// A system `crm`: `Company` records with a single choice (`Stage`), a
/// multiple choice (`Tags`), a date and text and number fields.
const CRM: &str = r#"{"adapters":{"crm":{"canFire":false,"constructionArgs":[],"schemas":{"":{"supportsInPlaceUpdate":true,"positions":{"Company":{"properties":{"Name":"text","Stage":{"kind":"enum","options":["Seed","Series A"]},"Tags":{"kind":"list","of":{"kind":"enum","options":["Hot","Warm"]}},"Founded":"date","Size":"number"},"edges":{}}},"collections":{"Companies":{"target":"Company"}},"writableRoots":{"Company":{"fields":{"Name":"text","Stage":{"kind":"enum","options":["Seed","Series A"]},"Tags":{"kind":"list","of":{"kind":"enum","options":["Hot","Warm"]}},"Founded":"date","Size":"number"},"requiredFields":[],"resultShape":{"externalId":"text"}}}}}}},"credentials":{},"plugins":{}}"#;

const HEAD: &str = "import { crm } from adapters\nc = connect crm\ntype S = <\"Seed\" | \"Series A\">\ntype Thesis = <\"Hot\" | \"Warm\">\n";

fn found(body: &str) -> Vec<(String, String)> {
    let source = format!("{HEAD}{body}");
    let catalog = CatalogSnapshot::load(CRM).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(&source, &catalog, options).unwrap().into_iter().filter(|d| d.code != "MOV_LISTEN_MISSING").map(|d| (d.code, d.message)).collect()
}

/// `lines` inside a function with a flag, plain text, a number and a list.
fn inside(lines: &str) -> Vec<(String, String)> {
    found(&format!("function m(flag: <boolean>, t: <text>, n: <number>, xs: <number[]>) {{\n{lines}\n}}\n"))
}

fn codes(lines: &str) -> Vec<String> {
    inside(lines).into_iter().map(|(code, _)| code).collect()
}

const CLEAN: [&str; 0] = [];

#[test]
fn a_typed_variable_holds_written_choices_and_is_written() {
    assert_eq!(codes("  s: <S> = flag ? \"Seed\" : \"Series A\"\n  write c-[:Companies]-> { Stage: s }"), CLEAN);
    assert_eq!(codes("  s: <S> = (\"Seed\")\n  write c-[:Companies]-> { Stage: s }"), CLEAN);
    assert_eq!(codes("  s: <S> = (flag ? \"Seed\" : \"Series A\")\n  write c-[:Companies]-> { Stage: s }"), CLEAN);
}

#[test]
fn a_typed_list_of_choices_is_written_into_a_list_of_options() {
    assert_eq!(codes("  choices: <Thesis[]> = [\"Hot\", \"Warm\"]\n  write c-[:Companies]-> { Tags: choices }"), CLEAN);
    assert_eq!(codes("  choices: <Thesis[]> = [\"Hot\", flag ? \"Warm\" : \"Hot\"]\n  write c-[:Companies]-> { Tags +: choices }"), CLEAN);
}

#[test]
fn a_field_s_type_is_borrowed_by_path() {
    assert_eq!(codes("  s: <c-[:Companies]->.Stage> = flag ? \"Seed\" : \"Series A\"\n  write c-[:Companies]-> { Stage: s }"), CLEAN);
    assert_eq!(codes("  s: <c-[:Company]->.Stage> = \"Seed\"\n  write c-[:Companies]-> { Stage: s }"), CLEAN);
    assert_eq!(codes("  s: <c-[:Companies]->.Nope> = \"Seed\""), ["MOV_BORROW_UNKNOWN_FIELD"]);
}

#[test]
fn a_function_declaring_an_option_returns_written_choices() {
    let declared = found("function pick(flag: <boolean>): <S> {\n  return flag ? \"Seed\" : \"Series A\"\n}\nfunction m(flag: <boolean>) {\n  write c-[:Companies]-> { Stage: pick(flag) }\n}\n");
    assert!(declared.is_empty(), "{declared:#?}");
    let refused = found("function pick(t: <text>): <S> {\n  return t\n}\n");
    assert_eq!(refused.iter().map(|(code, _)| code.as_str()).collect::<Vec<_>>(), ["MOV_ENUM_PLAIN_TEXT"], "{refused:#?}");
    let bogus = found("function pick(): <S> {\n  return \"Bogus\"\n}\n");
    assert_eq!(bogus.iter().map(|(code, _)| code.as_str()).collect::<Vec<_>>(), ["MOV_ENUM_UNKNOWN_VALUE"], "{bogus:#?}");
    assert!(bogus[0].1.contains("Bogus"), "{bogus:#?}");
}

#[test]
fn a_closure_declaring_an_option_maps_into_a_list_of_options() {
    assert_eq!(codes("  write c-[:Companies]-> { Tags: map(xs, (x): <Thesis> => x > 1 ? \"Hot\" : \"Warm\") }"), CLEAN);
    assert_eq!(codes("  tags = map(xs, (x): <Thesis> => x > 1 ? \"Hot\" : \"Warm\")\n  write c-[:Companies]-> { Tags: tags }"), CLEAN);
    assert_eq!(codes("  write c-[:Companies]-> { Tags: map(xs, (x): <Thesis> => x > 1 ? \"Hot\" : \"Cold\") }"), ["MOV_ENUM_UNKNOWN_VALUE"]);
    assert_eq!(codes("  write c-[:Companies]-> { Stage: map(xs, (x): <Thesis> => \"Hot\") }"), ["MOV_WRITE_FIELD_TYPE"]);
    let undeclared = codes("  write c-[:Companies]-> { Tags: map(xs, (x) => x > 1 ? \"Hot\" : \"Warm\") }");
    assert_eq!(undeclared, ["MOV_ENUM_PLAIN_TEXT"]);
}

#[test]
fn an_argument_of_written_choices_fits_an_option_parameter() {
    let call = |args: &str| found(&format!("function f(s: <S>) {{\n  return 1\n}}\nfunction m(flag: <boolean>, t: <text>) {{\n  f({args})\n}}\n"));
    assert!(call("flag ? \"Seed\" : \"Series A\"").is_empty());
    assert!(call("\"Seed\"").is_empty());
    let plain = call("t");
    assert_eq!(plain.iter().map(|(code, _)| code.as_str()).collect::<Vec<_>>(), ["MOV_ENUM_PLAIN_TEXT"], "{plain:#?}");
    assert!(plain[0].1.contains("'t'"), "{plain:#?}");
    let bogus = call("\"Bogus\"");
    assert_eq!(bogus.iter().map(|(code, _)| code.as_str()).collect::<Vec<_>>(), ["MOV_ENUM_UNKNOWN_VALUE"]);
}

#[test]
fn a_written_value_that_is_no_choice_is_refused_naming_it() {
    let found = inside("  s: <S> = \"Bogus\"");
    assert_eq!(found.iter().map(|(code, _)| code.as_str()).collect::<Vec<_>>(), ["MOV_ENUM_UNKNOWN_VALUE"], "{found:#?}");
    assert!(found[0].1.contains("\"Bogus\""), "{found:#?}");
}

#[test]
fn plain_text_given_to_a_typed_variable_is_refused() {
    let found = inside("  s: <S> = t");
    assert_eq!(found.iter().map(|(code, _)| code.as_str()).collect::<Vec<_>>(), ["MOV_ENUM_PLAIN_TEXT"], "{found:#?}");
    assert_eq!(
        found[0].1,
        "'s' is declared \"Seed\" | \"Series A\", and 't' is text, which may be any text. Write the choice inline (one of \"Seed\", \"Series A\", or a conditional between them), or type 't' where it is set: `t: <S> = …`"
    );
}

/// No inference through names: a name with no declared type holding
/// written choices is text, and the message names both remedies with the
/// author's own names and the field's own type, borrowed by path.
#[test]
fn an_unannotated_name_holding_choices_stays_refused() {
    let found = inside("  s = flag ? \"Seed\" : \"Series A\"\n  write c-[:Companies]-> { Stage: s }");
    assert_eq!(found.iter().map(|(code, _)| code.as_str()).collect::<Vec<_>>(), ["MOV_ENUM_PLAIN_TEXT"], "{found:#?}");
    assert_eq!(
        found[0].1,
        "'Stage' on Company is \"Seed\" | \"Series A\", and 's' is text, which may be any text. Write the choice inline (one of \"Seed\", \"Series A\", or a conditional between them), or type 's' where it is set: `s: <c-[:Company]->.Stage> = …`"
    );
    let named_list = codes("  choices = [\"Hot\", \"Warm\"]\n  write c-[:Companies]-> { Tags: choices }");
    assert_eq!(named_list, ["MOV_ENUM_PLAIN_TEXT"]);
}

/// The remedies the messages name check clean.
#[test]
fn the_remedy_checks_clean() {
    assert_eq!(codes("  s: <c-[:Companies]->.Stage> = flag ? \"Seed\" : \"Series A\"\n  write c-[:Companies]-> { Stage: s }"), CLEAN);
}

#[test]
fn a_typed_variable_is_held_to_its_type_and_has_it() {
    let number = inside("  s: <text> = n");
    assert_eq!(number.iter().map(|(code, _)| code.as_str()).collect::<Vec<_>>(), ["MOV_BINDING_TYPE"], "{number:#?}");
    assert_eq!(number[0].1, "'s' is declared text, but this is number");
    assert_eq!(codes("  s: <number> = n\n  write c-[:Companies]-> { Size: s }"), CLEAN);
    // The name has the declared type: text, here, into an option.
    assert_eq!(codes("  s: <text> = \"Seed\"\n  write c-[:Companies]-> { Stage: s }"), ["MOV_ENUM_PLAIN_TEXT"]);
    assert_eq!(codes("  s: <Nope> = n"), ["MOV_NAME_UNRESOLVED"]);
}

#[test]
fn a_typed_variable_at_file_scope() {
    let found = found("s: <S> = \"Seed\"\nfunction m() {\n  write c-[:Companies]-> { Stage: s }\n}\n");
    assert!(found.is_empty(), "{found:#?}");
}

/// The record before a write (`company-[:@old]->`) holds one record or none.
const WRITTEN: &str = "  company = write c-[:Companies]-> { Name: \"x\" }\n";

/// A declared type never says "or none": `| null` is refused on a variable's
/// type, as on a parameter's. So the record before a write is named without
/// a type, or tested first and then typed.
#[test]
fn a_typed_variable_holding_the_record_before_a_write() {
    assert_eq!(codes(&format!("{WRITTEN}  was: <c-[:Companies]->> = company-[:@old]->")), ["MOV_BINDING_TYPE"]);
    let source = format!("{HEAD}function m() {{\n{WRITTEN}  was: <c-[:Companies]-> | null> = company-[:@old]->\n}}\n");
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    assert!(check_source(&source, &CatalogSnapshot::load(CRM).unwrap(), options).is_err(), "'| null' is no variable's type");
    assert_eq!(codes(&format!("{WRITTEN}  was = company-[:@old]->\n  write c-[:Companies]-> {{ Stage: was?.Stage ?? \"Seed\" }}")), CLEAN);
    assert_eq!(codes(&format!("{WRITTEN}  was = company-[:@old]->\n  if (was == null) {{ fail(\"created\") }}\n  w: <c-[:Companies]->> = was")), CLEAN);
}

/// The old record's stage is an option of the field's own choices, and the
/// default a written choice: the fallback fits the field.
#[test]
fn the_old_record_s_option_with_a_written_default_fits_the_field() {
    assert_eq!(codes(&format!("{WRITTEN}  write c-[:Companies]-> {{ Stage: company-[:@old]->?.Stage ?? \"Seed\" }}")), CLEAN);
    assert_eq!(codes(&format!("{WRITTEN}  write c-[:Companies]-> {{ Stage: company-[:@old]->?.Stage ?? \"Bogus\" }}")), ["MOV_ENUM_UNKNOWN_VALUE"]);
}

/// Into a typed variable the same fallback is refused: the written choice
/// after `??` loses its choice where the left may be absent. This is a gap,
/// not a rule (it holds off any record that may be absent, `o = only(…)`,
/// not only the record before a write); when it is fixed the first
/// assertion is clean. Meanwhile an author tests the record first.
#[test]
fn the_old_record_s_option_with_a_written_default_in_a_typed_variable() {
    assert_eq!(codes(&format!("{WRITTEN}  s: <c-[:Companies]->.Stage> = company-[:@old]->?.Stage ?? \"Seed\"")), ["MOV_BRAND_REQUIRED"]);
    assert_eq!(codes("  o = only(c-[:Companies]->)\n  s: <c-[:Companies]->.Stage> = o?.Stage ?? \"Seed\""), ["MOV_BRAND_REQUIRED"]);
    assert_eq!(
        codes(&format!("{WRITTEN}  was = company-[:@old]->\n  s: <c-[:Companies]->.Stage> = was == null ? \"Seed\" : was.Stage\n  write c-[:Companies]-> {{ Stage: s }}")),
        CLEAN
    );
    assert_eq!(codes(&format!("{WRITTEN}  s: <c-[:Companies]->.Stage> = company-[:@old]->?.Stage")), ["MOV_BINDING_TYPE"]);
}
