//! A name two types show is refused (`MOV_TYPE_NAME_AMBIGUOUS`), and the
//! refusal prints, for each type the name could mean, the walk that names
//! it: from the root collection to the member that holds it, selected by
//! the label the host filed on the member, and on along the edge to it.
//! Each printed walk checks when pasted back. Where the host filed no label
//! the refusal names each type by its edges and fields, as before.
//!
//! Bases of one connection, each with a table `Deals`, are the example.
//! Each base is filed under its own id (`appA`), each table too (`tblA`):
//! the message holds neither.

use movement_checker::slots::expression_of_text;
use movement_checker::{CheckOptions, Diagnostic, check_source};
use movement_parser::catalog::helpers::refinement_key;
use movement_parser::catalog::types::CatalogSnapshot;
use movement_parser::catalog::written_type::string_literal;
use movement_parser::lowering::expression::{Expression, TraversalStep};
use serde_json::{Map, json};

const PRELUDE: &str = "import { pipeline as pipeline_module } from adapters\npipeline = connect pipeline_module\n\n";

const SHORT: &str = "<pipeline-[:Deals]->>";

/// The key a host files a `Bases` hop's selection under.
fn key_of(hop: &str) -> String {
    let Ok(Expression::Traverse { steps, .. }) = expression_of_text(&format!("__movement_path_root__{hop}.`__probe__`")) else { panic!("{hop}") };
    let [TraversalStep::Edge(edge)] = steps.as_slice() else { panic!("{hop}") };
    refinement_key("Base", &serde_json::to_value(edge.expression_filter.as_deref().unwrap()).unwrap())
}

/// Each base by its id and its name, each holding a `Deals` of its own, as
/// the tool files them: the base under its id, showing its name, with its
/// label as a member of `Base`, read from the field `labelled_by`, when it
/// is filed; a WHERE on each name that one base alone has selects it.
fn bases(each: &[(&str, &str)], labelled_by: Option<&str>) -> CatalogSnapshot {
    let mut positions = Map::new();
    positions.insert("Base".into(), json!({ "properties": { "Name": "text" }, "edges": {} }));
    let mut refinements = Map::new();
    for (id, name) in each {
        let mut base = json!({ "properties": { "Name": "text" }, "edges": { "Deals": { "target": format!("tbl{id}") } }, "displayName": format!("Base {}", string_literal(name)) });
        if let Some(field) = labelled_by {
            base["member"] = json!({ "of": "Base", "field": field, "value": name });
        }
        positions.insert(format!("Base \"{id}\""), base);
        positions.insert(format!("tbl{id}"), json!({ "properties": { "Stage": "text" }, "edges": {}, "displayName": "Deals" }));
        if each.iter().filter(|(_, other)| other == name).count() == 1 {
            refinements.insert(key_of(&format!("-[b:Bases WHERE b.Name == {}]->", string_literal(name))), json!(format!("Base \"{id}\"")));
        }
    }
    let schema = json!({ "positions": positions, "collections": { "Bases": { "target": "Base" } }, "refinements": refinements, "writableRoots": {} });
    let snapshot = json!({ "adapters": { "pipeline": { "canFire": false, "constructionArgs": [], "schemas": { "": schema } } }, "credentials": {}, "plugins": {} });
    CatalogSnapshot::load(&snapshot.to_string()).unwrap()
}

fn checked(catalog: &CatalogSnapshot, written: &str) -> Vec<Diagnostic> {
    let source = format!("{PRELUDE}function score(d: {written}) {{\n  return d.Stage\n}}\n");
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(&source, catalog, options).unwrap_or_else(|e| panic!("{source}: {e:?}")).into_iter().filter(|d| d.severity.is_none()).collect()
}

/// The one refusal of the short form.
fn refusal(catalog: &CatalogSnapshot) -> String {
    let found = checked(catalog, SHORT);
    let codes: Vec<&str> = found.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["MOV_TYPE_NAME_AMBIGUOUS"], "{found:#?}");
    found[0].message.clone()
}

/// Each walk the refusal prints, between its backticks.
fn printed_walks(message: &str) -> Vec<String> {
    message.split('`').skip(1).step_by(2).map(str::to_string).collect()
}

fn every_walk_checks(catalog: &CatalogSnapshot, message: &str, expected: usize) {
    let walks = printed_walks(message);
    assert_eq!(walks.len(), expected, "{message}");
    for walk in walks {
        let found = checked(catalog, &walk);
        assert!(found.is_empty(), "{walk}: {found:#?}");
    }
}

fn holds_no_key(message: &str) {
    for key in ["tbl", "app"] {
        assert!(!message.contains(key), "{key}: {message}");
    }
}

#[test]
fn the_refusal_names_each_type_by_a_walk_that_checks() {
    let catalog = bases(&[("A", "Pipeline Tracker"), ("B", "Ops")], Some("Name"));
    let message = refusal(&catalog);
    assert_eq!(
        message,
        "'Deals' is the name of 2 types 'pipeline' holds, one in 'Pipeline Tracker' and one in 'Ops'. Name the one you mean by its walk: `<pipeline-[b:Bases WHERE b.Name == \"Pipeline Tracker\"]->-[:Deals]->>` or `<pipeline-[b:Bases WHERE b.Name == \"Ops\"]->-[:Deals]->>`"
    );
    every_walk_checks(&catalog, &message, 2);
    holds_no_key(&message);
}

/// A WHERE on the name selects both bases called `Ops`, so no walk by names
/// tells them apart; only an id could, and the refusal never prints one.
#[test]
fn two_bases_of_one_name_are_named_by_connecting_at_one() {
    let message = refusal(&bases(&[("A", "Ops"), ("B", "Ops")], Some("Name")));
    assert_eq!(message, "'Deals' is the name of 2 types 'pipeline' holds, one in 'Ops' and one in 'Ops'. Two of them are both called 'Ops': connect at the base you mean");
    holds_no_key(&message);
    let beside_another = refusal(&bases(&[("A", "Ops"), ("B", "Pipeline Tracker"), ("C", "Ops")], Some("Name")));
    assert_eq!(
        beside_another,
        "'Deals' is the name of 3 types 'pipeline' holds, one in 'Ops', one in 'Pipeline Tracker' and one in 'Ops'. Name the one you mean by its walk: `<pipeline-[b:Bases WHERE b.Name == \"Pipeline Tracker\"]->-[:Deals]->>`. Two of them are both called 'Ops': connect at the base you mean"
    );
    holds_no_key(&beside_another);
}

/// A catalog whose members carry no label (an older tool, or a host that
/// files members itself) gets the refusal it got before, never a guess.
#[test]
fn a_catalog_with_no_member_labels_gives_the_refusal_by_edges_and_fields() {
    let before = "'Deals' is the name of 2 types 'pipeline' holds: the one reached by the edge 'Deals' of 'Base \"Pipeline Tracker\"' (fields: Stage), and the one reached by the edge 'Deals' of 'Base \"Ops\"' (fields: Stage). The name alone cannot say which: walk to the one you mean and use the record the walk lands on, or connect where only one of them is held";
    assert_eq!(refusal(&bases(&[("A", "Pipeline Tracker"), ("B", "Ops")], None)), before);
    // A label read from a field the type lacks would print a walk that does
    // not check, so it too gives the refusal by edges and fields.
    assert_eq!(refusal(&bases(&[("A", "Pipeline Tracker"), ("B", "Ops")], Some("Title"))), before);
}

/// A label is printed as the language spells the text, so a walk to a base
/// whose name holds a double quote, a backslash or a line break checks.
#[test]
fn a_label_with_a_quote_a_backslash_or_a_line_break_is_printed_so_it_checks() {
    let catalog = bases(&[("A", "Ops \"EU\""), ("B", "Ops\\US"), ("C", "Ops\nAsia")], Some("Name"));
    let message = refusal(&catalog);
    assert!(message.contains("`<pipeline-[b:Bases WHERE b.Name == \"Ops \\\"EU\\\"\"]->-[:Deals]->>`"), "{message}");
    assert!(message.contains("`<pipeline-[b:Bases WHERE b.Name == \"Ops\\\\US\"]->-[:Deals]->>`"), "{message}");
    assert!(message.contains("`<pipeline-[b:Bases WHERE b.Name == \"Ops\\nAsia\"]->-[:Deals]->>`"), "{message}");
    every_walk_checks(&catalog, &message, 3);
}

/// Twenty bases with a `Deals` print five walks, and say the rest are
/// walked to the same way.
#[test]
fn more_types_than_the_refusal_lists_are_counted_not_printed() {
    // Numbered with two digits, as the catalog's keys are read in order.
    let names: Vec<(String, String)> = (1..=20).map(|n| (format!("{n:02}"), format!("Base {n:02}"))).collect();
    let each: Vec<(&str, &str)> = names.iter().map(|(id, name)| (id.as_str(), name.as_str())).collect();
    let catalog = bases(&each, Some("Name"));
    let message = refusal(&catalog);
    let walk = |n: u32| format!("`<pipeline-[b:Bases WHERE b.Name == \"Base {n:02}\"]->-[:Deals]->>`");
    assert_eq!(
        message,
        format!(
            "'Deals' is the name of 20 types 'pipeline' holds, one in 'Base 01', one in 'Base 02', one in 'Base 03', one in 'Base 04', one in 'Base 05' and 15 more. Name the one you mean by its walk: {}, {}, {}, {} or {} (the other 15 are walked to the same way)",
            walk(1),
            walk(2),
            walk(3),
            walk(4),
            walk(5)
        )
    );
    every_walk_checks(&catalog, &message, 5);
}
