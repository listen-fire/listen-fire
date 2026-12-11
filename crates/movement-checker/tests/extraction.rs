//! The extraction family against a small registry with one plugin. The
//! expected diagnostics were read off the TypeScript checker run on the same
//! programs and catalog.

use movement_checker::{CheckOptions, Diagnostic, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

const CATALOG: &str = r#"{"adapters":{"registry":{"canFire":true,"constructionArgs":[{"name":"credentials","kind":"credential","required":true}],"schemas":{"public_registry":{"positions":{"entity":{"properties":{"Name":"text","City":"text","Stage":{"kind":"enum","options":["Seed","Growth"]}},"edges":{"Holdings":{"target":"holding"}}},"holding":{"properties":{"Amount":"number"},"edges":{}}},"collections":{"entities":{"target":"entity"}},"writableRoots":{"entities":{"fields":{"Name":"text","Founded":"date","Stage":{"kind":"enum","options":["Seed","Growth"]}},"resultShape":{"Name":"text"}}}}}}},"credentials":{"public_registry":{"adapters":["registry"]}},"plugins":{"lookup":{"args":["q"],"priced":false,"requiredArgs":["q"]}},"models":["claude-opus-5"]}"#;

fn check(source: &str) -> Vec<Diagnostic> {
    let catalog = CatalogSnapshot::load(CATALOG).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(source, &catalog, options)
        .unwrap()
        .into_iter()
        .filter(|d| d.code != "MOV_LISTEN_MISSING")
        .collect()
}

fn at(d: &Diagnostic) -> (&str, (usize, usize), (usize, usize)) {
    (d.code.as_str(), (d.span.start.line, d.span.start.col), (d.span.end.line, d.span.end.col))
}

const STAGES: &str = r#"import { registry } from adapters
import { public_registry as pr } from credentials
import { lookup } from plugins
reg = connect registry using pr
node Company: "each company" {
  name: <text> "its name"
  size: <number> "its headcount"
}
function main(e: <reg-[:entity]->>) {
  found = extract from [e.`Name`] {
    name: "the name"
  } through [lookup(detail, { extra: 1 })] {
    detail: <nubmer> "more"
  }
  companies = extract([e.`Name`], Company, { teir: 'careful', model: 'claude-opus-6' })
  big = only(companies)?.size > 3
  lookup("x")
}
"#;

#[test]
fn stages_calls_and_annotations_say_what_the_typescript_says() {
    let found = check(STAGES);
    let places: Vec<_> = found.iter().map(at).collect();
    assert_eq!(
        places,
        vec![
            // Under 5 the keyword itself is retired, its tree still checked.
            ("MOV_EXTRACT_KEYWORD_RETIRED", (10, 11), (14, 4)),
            ("MOV_THROUGH_FORWARD_REF", (12, 21), (12, 27)),
            ("MOV_THROUGH_BAD_ARG", (12, 38), (12, 39)),
            ("MOV_UNKNOWN_TYPE_NAME", (13, 5), (13, 28)),
            ("MOV_EXTRACT_CONFIG", (15, 44), (15, 87)),
            ("MOV_EXTRACT_CONFIG", (15, 44), (15, 87)),
            ("MOV_ABSENT_REQUIRED", (16, 9), (16, 34)),
            // `lookup("x")`: from 5 there is no stage to send a plugin that
            // declares no row to, so it is an ordinary call (its effects
            // partial) and not MOV_PLUGIN_ROW_UNDECLARED (22c3e889).
        ]
    );
    assert_eq!(found[3].message, "'nubmer' is not a type — annotate with a primitive (text, number, boolean, date, datetime, file, json), a type you declare (`type nubmer = <\"A\" | \"B\">`), or another field's type by path (<crm-[:companies]->.`funding_stage`>) — did you mean 'number'?");
    assert_eq!(found[5].message, "'extract': 'claude-opus-6' is not a model this deployment reaches — did you mean 'claude-opus-5'? — it reaches 'claude-opus-5'");
}

/// A field written from an extraction is said where it lands, and its type is
/// borrowed, as a program addresses that field: by a linked write and by an
/// update of a record in hand alike.
#[test]
fn the_field_a_type_is_borrowed_from_is_said_as_a_program_addresses_it() {
    const WRITABLE: &str = r#"{"adapters":{"registry":{"canFire":true,"constructionArgs":[],"schemas":{"":{"supportsInPlaceUpdate":true,"positions":{"entity":{"properties":{"Name":"text","Founded":"date","Stage":{"kind":"enum","options":["Seed","Growth"]}},"edges":{}}},"collections":{"entities":{"target":"entity"}},"writableRoots":{"entities":{"fields":{"Name":"text","Founded":"date","Stage":{"kind":"enum","options":["Seed","Growth"]}},"resultShape":{"Name":"text"}},"entity":{"fields":{"Founded":"date","Stage":{"kind":"enum","options":["Seed","Growth"]}},"resultShape":{}}}}}}},"credentials":{},"plugins":{},"models":["claude-opus-5"]}"#;
    let source = r#"import { registry } from adapters
reg = connect registry
function main(e: <reg-[:entities]->>) {
  found = extract from [e.`Stage`] {
    stage: "its stage"
    founded: "when it was founded"
  }
  write reg-[:entities]-> { Stage: found.stage, Founded: found.founded }
  write e { Stage: found.stage, Founded: found.founded }
}
"#;
    let catalog = CatalogSnapshot::load(WRITABLE).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    let said: Vec<(String, String)> = check_source(source, &catalog, options)
        .unwrap()
        .into_iter()
        .filter(|d| d.code.starts_with("MOV_EXTRACT_") && d.code != "MOV_EXTRACT_KEYWORD_RETIRED")
        .map(|d| (d.code, d.message))
        .collect();
    let codes: Vec<&str> = said.iter().map(|(code, _)| code.as_str()).collect();
    // From 0.17 text is no option, so the stage is refused as the date is.
    assert_eq!(codes, ["MOV_EXTRACT_NEEDS_ANNOTATION", "MOV_EXTRACT_NEEDS_ANNOTATION", "MOV_EXTRACT_NEEDS_ANNOTATION", "MOV_EXTRACT_NEEDS_ANNOTATION"]);
    let stages: Vec<&String> = said.iter().map(|(_, message)| message).filter(|message| message.contains("'stage'")).collect();
    assert_eq!(stages.len(), 2, "{said:#?}");
    for message in stages {
        assert!(message.contains("written into a \"Seed\" | \"Growth\" field (reg-[:entity]->.Stage). Annotate it so the model answers one of its options: `stage: <reg-[:entity]->.Stage> \"…\"`, borrowing the field's own type"), "{message}");
    }
    for (_, message) in said.iter().filter(|(_, message)| message.contains("'founded'")) {
        assert!(message.contains("written into a date field (reg-[:entity]->.Founded)") && message.contains("`founded: <reg-[:entity]->.Founded> \"…\"`"), "{message}");
    }
}

const WRITABLE_LISTS: &str = r#"{"adapters":{"registry":{"canFire":true,"constructionArgs":[],"schemas":{"":{"supportsInPlaceUpdate":true,"positions":{"entity":{"properties":{"Name":"text","Tags":{"kind":"list","of":"text"},"Stage":{"kind":"enum","options":["Seed","Growth"]},"Stages":{"kind":"list","of":{"kind":"enum","options":["Seed","Growth"]}}},"edges":{}}},"collections":{"entities":{"target":"entity"}},"writableRoots":{"entities":{"fields":{"Name":"text","Tags":{"kind":"list","of":"text"},"Stage":{"kind":"enum","options":["Seed","Growth"]},"Stages":{"kind":"list","of":{"kind":"enum","options":["Seed","Growth"]}}},"resultShape":{"Name":"text"}},"entity":{"fields":{"Tags":{"kind":"list","of":"text"},"Name":"text","Stage":{"kind":"enum","options":["Seed","Growth"]},"Stages":{"kind":"list","of":{"kind":"enum","options":["Seed","Growth"]}}},"resultShape":{}}}}}}},"credentials":{},"plugins":{},"models":["claude-opus-5"]}"#;

fn extracted(annotation: &str, field: &str) -> Vec<(String, String)> {
    let source = format!("import {{ registry }} from adapters\nreg = connect registry\nfunction main(e: <reg-[:entities]->>) {{\n  found = extract from [e.`Name`] {{\n    got: {annotation} \"the value\"\n  }}\n  write e {{ {field} ?: found.got }}\n}}\n");
    let catalog = CatalogSnapshot::load(WRITABLE_LISTS).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(&source, &catalog, options).unwrap().into_iter().filter(|d| d.code.starts_with("MOV_EXTRACT_") && d.code != "MOV_EXTRACT_KEYWORD_RETIRED" || d.code == "MOV_WRITE_FIELD_TYPE" || d.code == "MOV_ENUM_PLAIN_TEXT").map(|d| (d.code, d.message)).collect()
}

/// An extracted field annotated as a list, written into a field that holds
/// one value: the write says so, once (a list is not one value). The
/// annotation's own conflict with an option set is not said as well, as it
/// was before the list rule (the gate that lets it speak,
/// `field_type_compatible`, is false for a list into one value): both were
/// about the same value, and the conflict's remedy (borrow the target's
/// options) was no remedy for a list. A list into a list field is as it
/// was. From 0.17 one value annotated as text into an option set is refused
/// at the annotation, once, with the field's own type to borrow
/// (MOV_EXTRACT_TYPE_CONFLICT); the write says nothing more of it.
#[test]
fn an_extracted_list_written_into_one_value_is_refused_once_by_the_write() {
    let codes = |annotation, field| extracted(annotation, field).into_iter().map(|(code, _)| code).collect::<Vec<_>>();
    assert_eq!(codes("<reg-[:entity]->.Tags>", "Stage"), ["MOV_WRITE_FIELD_TYPE"]);
    assert_eq!(codes("<reg-[:entity]->.Stages>", "Stage"), ["MOV_WRITE_FIELD_TYPE"]);
    assert_eq!(codes("<reg-[:entity]->.Tags>", "Name"), ["MOV_WRITE_FIELD_TYPE"]);
    assert_eq!(codes("<reg-[:entity]->.Tags>", "Tags"), Vec::<String>::new());
    assert_eq!(codes("<reg-[:entity]->.Stages>", "Stages"), Vec::<String>::new());
    assert_eq!(codes("<reg-[:entity]->.Stages>", "Tags"), Vec::<String>::new());
    assert_eq!(codes("<text>", "Stage"), ["MOV_EXTRACT_TYPE_CONFLICT"]);
    assert_eq!(codes("<text>", "Stages"), ["MOV_EXTRACT_TYPE_CONFLICT"]);
    let conflict = extracted("<text>", "Stage");
    assert!(conflict[0].1.contains("borrow the target's options (`got: <reg-[:entity]->.Stage> \"…\"`)"), "{conflict:#?}");
    assert_eq!(codes("<reg-[:entity]->.Stage>", "Stages"), Vec::<String>::new());
}
