//! 0.18.2: a written type is resolved once, by the check, and the run takes
//! the result. A node's field is typed for an extraction as the check typed
//! it, whatever form its type is written in: one row per form, each checked
//! by the real checker and then built into the extraction's shape by the
//! run, against one connection `pipeline` whose `Deals` has a `Stage` that is
//! a choice of "Won" or "Lost" and no write shape, a `Bases` collection whose
//! records lead to it, and `Ops`, a type only written to.

use movement_checker::CheckOptions;
use movement_parser::ast::ExprSlot;
use movement_parser::catalog::types::{CatalogSnapshot, Composite, FieldType, Scalar};
use serde_json::{Value as Json, json};

use std::collections::HashMap;

use crate::extract::spec::{self, FieldSpec, Firing, ShapeLink, WordsScope};
use crate::listen_landing::{DeclaredPayload, FileScope, PayloadScope};

fn schema() -> Json {
    json!({
        "positions": {
            "Base": { "properties": { "Name": "text" }, "edges": { "Deals": { "target": "tblB" } } },
            "tblB": { "properties": { "Name": "text", "Stage": { "kind": "enum", "options": ["Won", "Lost"] } }, "edges": {}, "displayName": "Deals" }
        },
        "collections": { "Bases": { "target": "Base" }, "Deals": { "target": "tblB" } },
        "writableRoots": { "Ops": { "fields": { "Note": "text" }, "requiredFields": [], "resultShape": { "externalId": "text" } } }
    })
}

/// The declarations every row's node reads.
pub(crate) const PRELUDE: &str = "import { crm } from adapters\n\npipeline = connect crm\n\n\
    type Kind = <\"A\" | \"B\">\n\
    type T = <text>\n\
    type S = <pipeline-[:Deals]->.Stage>\n\
    type A = <pipeline-[b:Bases WHERE b.Name == \"Ops\"]->-[:Deals]->.Stage>\n\
    type SS = <S>\n\
    type K2 = <Kind>\n\
    type N = <pipeline-[:Deals]->.Stage | null>\n\
    node Note {\n  Text: <text>\n}\n\n";

/// What the check says of a form: the field's type and whether it may be
/// absent, or a refusal (the program does not run).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Said {
    Typed(FieldType, bool),
    Refused,
}

fn text() -> FieldType {
    FieldType::Scalar(Scalar::Text)
}

fn choice(options: &[&str]) -> FieldType {
    FieldType::Composite(Composite::Enum { options: options.iter().map(|o| o.to_string()).collect(), open: None })
}

/// Each form a node's field type can take at the head of the branch, as
/// written between `<` and `>`, with what the check says of it.
pub(crate) fn forms() -> Vec<(&'static str, Said)> {
    let stage = || choice(&["Won", "Lost"]);
    vec![
        ("text", Said::Typed(text(), false)),
        ("\"Won\" | \"Lost\"", Said::Refused),
        ("Kind", Said::Typed(choice(&["A", "B"]), false)),
        ("Note", Said::Refused),
        ("pipeline-[:Deals]->.Stage", Said::Typed(stage(), false)),
        ("pipeline-[:Bases]->.Name", Said::Typed(text(), false)),
        ("pipeline-[:Ops]->.Note", Said::Typed(text(), false)),
        ("pipeline-[b:Bases WHERE b.Name == \"Ops\"]->-[:Deals]->.Stage", Said::Refused),
        ("T", Said::Typed(text(), false)),
        ("S", Said::Typed(stage(), false)),
        ("A", Said::Typed(stage(), false)),
        ("SS", Said::Typed(stage(), false)),
        ("K2", Said::Typed(choice(&["A", "B"]), false)),
        ("text[]", Said::Refused),
        ("S[]", Said::Refused),
        ("text | null", Said::Typed(text(), true)),
        ("Kind | null", Said::Typed(choice(&["A", "B"]), true)),
        ("pipeline-[:Deals]->.Stage | null", Said::Typed(stage(), true)),
        ("S | null", Said::Typed(stage(), true)),
        ("N", Said::Typed(stage(), true)),
    ]
}

pub(crate) fn catalog() -> CatalogSnapshot {
    serde_json::from_value(json!({ "adapters": { "crm": { "constructionArgs": [], "schemas": { "": schema() } } }, "credentials": {}, "plugins": {} })).unwrap()
}

/// The program checked by the real checker, joined to its answer; None
/// when the parser or the check refuses it.
pub(crate) fn checked(source: &str) -> Option<crate::program::Checked> {
    let file = crate::program::parse(source).ok()?;
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &crate::env_services::EnvZones };
    let answer = movement_checker::answer::check_answer(&file.program, &catalog(), options);
    if answer.diagnostics.iter().any(movement_checker::Diagnostic::is_error) {
        return None;
    }
    assert!(answer.unplaced.is_empty(), "{:?}", answer.unplaced);
    Some(crate::program::join_check(file, &answer.to_json()).unwrap())
}

struct Words;

impl Firing for Words {
    type Error = ();

    async fn describe(&self, _slot: &ExprSlot, _scope: &WordsScope) -> Result<String, ()> {
        Ok(String::new())
    }
}

/// The one field of `node Found { Stage: <written> }`, as the run builds it
/// into the extraction's shape, and the type the check handed for it.
fn extracted(written: &str) -> Option<(Result<FieldSpec, String>, Option<Option<FieldType>>)> {
    let checked = checked(&format!("{PRELUDE}node Found {{\n  Stage: <{written}>\n}}\n"))?;
    let shape = checked.declarations.root.shapes.get("Found").unwrap();
    let handed = checked.resolved_type(&crate::program::DeclaringFile::Root, shape.declaration.root.fields[0].span);
    let built = crate::executor::ready(spec::build_declaration_spec("Found", &ShapeLink::declared(shape), &checked, &Words));
    Some((built.map(|spec| spec.stages[0].fields[0].clone()).map_err(|e| format!("{e:?}")), handed))
}

/// What the check handed, as `Said` reads it.
fn said_by(handed: Option<FieldType>) -> Option<Said> {
    Some(match handed? {
        FieldType::Composite(Composite::MaybeAbsent { of }) => Said::Typed(*of, true),
        other => Said::Typed(other, false),
    })
}

/// Whether a JSON value fits what the check says of a field.
fn fits_said(typed: &FieldType, absent: bool, value: Option<&Json>) -> bool {
    match (typed, value) {
        (_, None) => absent,
        (FieldType::Scalar(Scalar::Text), Some(value)) => value.is_string(),
        (FieldType::Composite(Composite::Enum { options, .. }), Some(Json::String(value))) => options.contains(value),
        (FieldType::Composite(Composite::Enum { .. }), Some(_)) => false,
        (other, _) => panic!("the table says no type {other:?}"),
    }
}

/// A listen's landing and a fire's payload node, read with the check's
/// types handed, take a field as the check typed it, whatever its form:
/// each landing below fits the node exactly when the check's type takes it.
#[test]
fn a_landing_reads_a_field_as_the_check_typed_it_whatever_its_form() {
    let landings = [json!({}), json!({ "Stage": "Won" }), json!({ "Stage": "Pending" }), json!({ "Stage": "A" }), json!({ "Stage": 5 })];
    let mut differ = Vec::new();
    for (written, said) in forms() {
        let Said::Typed(typed, absent) = said else { continue };
        let checked = checked(&format!("{PRELUDE}node Found {{\n  Stage: <{written}>\n}}\n")).unwrap_or_else(|| panic!("<{written}> does not check"));
        let scope = FileScope::of(&checked.root.program);
        let declared = DeclaredPayload::of("Found", &PayloadScope { scope: &scope, scopes: &HashMap::new(), types: Some(&checked) });
        let declared = match declared {
            Ok(Some(declared)) => declared,
            other => {
                differ.push(format!("<{written}>: the landing is not read: {other:?}"));
                continue;
            }
        };
        for landing in &landings {
            let fits = declared.misfits(landing).is_empty();
            if fits != fits_said(&typed, absent, landing.get("Stage")) {
                differ.push(format!("<{written}> given {landing}: the check says it {}, the landing: {:?}", if fits { "does not fit" } else { "fits" }, declared.misfits(landing)));
            }
        }
    }
    assert!(differ.is_empty(), "{differ:#?}");
}

#[test]
fn a_node_s_field_is_typed_for_an_extraction_as_the_check_typed_it_whatever_its_form() {
    let mut differ = Vec::new();
    for (written, said) in forms() {
        let extracted = extracted(written);
        if let Some((_, handed)) = &extracted
            && handed.clone().and_then(said_by).as_ref() != Some(&said)
        {
            differ.push(format!("<{written}>: the table says {said:?}, the check handed {handed:?}"));
        }
        let ran = match extracted.map(|(field, _)| field) {
            None => Said::Refused,
            Some(Ok(field)) => match field.type_ {
                Some(type_) => Said::Typed(type_, field.nullable),
                None => {
                    differ.push(format!("<{written}>: the check says {said:?}, the run extracts it untyped"));
                    continue;
                }
            },
            Some(Err(stopped)) => {
                differ.push(format!("<{written}>: the check says {said:?}, the run stops: {stopped}"));
                continue;
            }
        };
        if ran != said {
            differ.push(format!("<{written}>: the check says {said:?}, the run {ran:?}"));
        }
    }
    assert!(differ.is_empty(), "{differ:#?}");
}
