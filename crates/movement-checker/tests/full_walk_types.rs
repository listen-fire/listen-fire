//! A record type may be written as the walk that reaches it from its
//! connection: `<pipeline-[b:Bases WHERE b.Name == "Ops"]->-[:Deals]->>` is
//! the type `d` holds in `pipeline-[b:Bases WHERE b.Name == "Ops"]->-[d:Deals]->
//! { … }`. The checker types both with one walk, so a written type and a
//! body's walk can never disagree: where the body's walk is refused, the type
//! is refused with the same error.
//!
//! Two bases of one connection, each with a table `Deals` (`tblA`, `tblB`),
//! are the example: the name `Deals` stands for neither, and the walk through
//! the base names one.

use movement_checker::slots::expression_of_text;
use movement_checker::{CheckOptions, Diagnostic, check_source};
use movement_parser::catalog::helpers::refinement_key;
use movement_parser::catalog::types::CatalogSnapshot;
use movement_parser::lowering::expression::{Expression, TraversalStep};
use serde_json::json;

const PRELUDE: &str = "import { pipeline as pipeline_module } from adapters\npipeline = connect pipeline_module\n\n";

const OPS: &str = "pipeline-[b:Bases WHERE b.Name == \"Ops\"]->-[:Deals]->";
const TRACKER: &str = "pipeline-[b:Bases WHERE b.Name == \"Pipeline Tracker\"]->-[:Deals]->";

/// The key a host files a `Bases` hop's selection under.
fn key_of(hop: &str) -> String {
    let Ok(Expression::Traverse { steps, .. }) = expression_of_text(&format!("__movement_path_root__{hop}.`__probe__`")) else { panic!("{hop}") };
    let [TraversalStep::Edge(edge)] = steps.as_slice() else { panic!("{hop}") };
    refinement_key("Base", &serde_json::to_value(edge.expression_filter.as_deref().unwrap()).unwrap())
}

/// Both bases' `Deals`, each base selected by its name as the tool files it,
/// and a name no base has recorded as selecting none.
fn two_bases() -> CatalogSnapshot {
    CatalogSnapshot::load(&two_bases_catalog().to_string()).unwrap()
}

fn two_bases_catalog() -> serde_json::Value {
    let schema = json!({
        "positions": {
            "Base": { "properties": { "Name": "text" }, "edges": {} },
            "Base \"Pipeline Tracker\"": { "properties": { "Name": "text" }, "edges": { "Deals": { "target": "tblA" } } },
            "Base \"Ops\"": { "properties": { "Name": "text" }, "edges": { "Deals": { "target": "tblB" } } },
            "tblA": { "properties": { "Stage": "text" }, "edges": {}, "displayName": "Deals" },
            "tblB": { "properties": { "Amount": "text" }, "edges": {}, "displayName": "Deals" }
        },
        "collections": { "Bases": { "target": "Base" } },
        "refinements": {
            key_of("-[b:Bases WHERE b.Name == \"Ops\"]->"): "Base \"Ops\"",
            key_of("-[b:Bases WHERE b.Name == \"Pipeline Tracker\"]->"): "Base \"Pipeline Tracker\""
        },
        "unselected": { key_of("-[b:Bases WHERE b.Name == \"Opz\"]->"): ["Pipeline Tracker", "Ops"] },
        "writableRoots": {}
    });
    json!({ "adapters": { "pipeline": { "canFire": false, "constructionArgs": [], "schemas": { "": schema } } }, "credentials": {}, "plugins": {} })
}

fn checked_against(catalog: &CatalogSnapshot, prelude: &str, body: &str) -> Vec<Diagnostic> {
    let source = format!("{prelude}{body}");
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(&source, catalog, options).unwrap_or_else(|e| panic!("{source}: {e:?}")).into_iter().filter(|d| d.severity.is_none()).collect()
}

fn checked(body: &str) -> Vec<Diagnostic> {
    checked_against(&two_bases(), PRELUDE, body)
}

fn codes(found: &[Diagnostic]) -> Vec<&str> {
    found.iter().map(|d| d.code.as_str()).collect()
}

const CLEAN: [&str; 0] = [];

#[test]
fn a_type_written_by_its_walk_is_the_type_the_walk_lands_on() {
    let reads_its_own = checked(&format!("function score(d: <{OPS}>) {{\n  return d.Amount\n}}\n"));
    assert_eq!(codes(&reads_its_own), CLEAN, "{reads_its_own:#?}");
    let reads_another = checked(&format!("function score(d: <{OPS}>) {{\n  return d.Stage\n}}\n"));
    assert_eq!(codes(&reads_another), ["MOV_UNKNOWN_PROPERTY"], "{reads_another:#?}");
    assert!(reads_another[0].message.starts_with("Deals has no field 'Stage'"), "{}", reads_another[0].message);
}

#[test]
fn a_parameter_typed_by_a_walk_takes_what_the_same_walk_in_a_body_lands_on() {
    let score = format!("function score(d: <{OPS}>) {{\n  return d.Amount\n}}\n");
    let from_ops = checked(&format!("{score}function go() {{\n  pipeline-[b:Bases WHERE b.Name == \"Ops\"]->-[d:Deals]-> {{ x = score(d) }}\n}}\n"));
    assert_eq!(codes(&from_ops), CLEAN, "{from_ops:#?}");
    let from_tracker = checked(&format!("{score}function go() {{\n  pipeline-[b:Bases WHERE b.Name == \"Pipeline Tracker\"]->-[d:Deals]-> {{ x = score(d) }}\n}}\n"));
    assert_eq!(codes(&from_tracker), ["MOV_CALL_ARG_TYPE"], "{from_tracker:#?}");
    // The other base's type, written by its own walk, takes the other row.
    let score_tracker = format!("function score(d: <{TRACKER}>) {{\n  return d.Stage\n}}\n");
    let tracked = checked(&format!("{score_tracker}function go() {{\n  pipeline-[b:Bases WHERE b.Name == \"Pipeline Tracker\"]->-[d:Deals]-> {{ x = score(d) }}\n}}\n"));
    assert_eq!(codes(&tracked), CLEAN, "{tracked:#?}");
}

/// The hop's WHERE read through its alias and by the bare field name is one
/// selection (the key does not depend on the spelling), so one type.
#[test]
fn a_walk_s_where_through_its_alias_and_bare_name_one_type() {
    let bare = "pipeline-[:Bases WHERE Name == \"Ops\"]->-[:Deals]->";
    let reads = checked(&format!("function score(d: <{bare}>) {{\n  return d.Amount\n}}\n"));
    assert_eq!(codes(&reads), CLEAN, "{reads:#?}");
    let between = checked(&format!("function score(d: <{OPS}>) {{\n  return d.Amount\n}}\nfunction pass(d: <{bare}>) {{\n  return score(d)\n}}\nfunction back(d: <{OPS}>) {{\n  p: <{bare}> = d\n  return p.Amount\n}}\n"));
    assert_eq!(codes(&between), CLEAN, "{between:#?}");
}

/// The body's walk and the type, each through a WHERE that selects no base:
/// one refusal, word for word.
#[test]
fn a_walk_whose_where_selects_no_base_is_refused_as_the_body_walk_is() {
    let walk = "pipeline-[b:Bases WHERE b.Name == \"Opz\"]->-[:Deals]->";
    let typed = checked(&format!("function score(d: <{walk}>) {{\n  return 1\n}}\n"));
    assert_eq!(codes(&typed), ["MOV_UNKNOWN_POSITION"], "{typed:#?}");
    let body = checked("function go() {\n  pipeline-[b:Bases WHERE b.Name == \"Opz\"]->-[d:Deals]-> { x = 1 }\n}\n");
    assert_eq!(codes(&body), ["MOV_UNKNOWN_POSITION"], "{body:#?}");
    assert_eq!(typed[0].message, body[0].message);
    assert!(typed[0].message.starts_with("'pipeline' has no Base whose Name is \"Opz\""), "{}", typed[0].message);
}

/// No WHERE: the walk stays on the base type, which holds no `Deals`; not a
/// union of every base's `Deals`.
#[test]
fn a_walk_through_an_unselected_base_is_refused_as_the_body_walk_is() {
    let typed = checked("function score(d: <pipeline-[:Bases]->-[:Deals]->>) {\n  return 1\n}\n");
    assert_eq!(codes(&typed), ["MOV_TRAVERSE_UNKNOWN_EDGE"], "{typed:#?}");
    let body = checked("function go() {\n  pipeline-[:Bases]->-[d:Deals]-> { x = 1 }\n}\n");
    assert_eq!(codes(&body), ["MOV_TRAVERSE_UNKNOWN_EDGE"], "{body:#?}");
    assert_eq!(typed[0].message, body[0].message);
    assert!(typed[0].message.starts_with("Base has no edge 'Deals'"), "{}", typed[0].message);
}

/// A Person's `Notes` land on a Memo, a Company's on a Remark.
const SUBJECTS: &str = r#"{"adapters":{"crm":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
    "Person":{"properties":{"Name":"text"},"edges":{"Notes":{"target":"Memo"}}},
    "Company":{"properties":{"Name":"text"},"edges":{"Notes":{"target":"Remark"}}},
    "Memo":{"properties":{"Text":"text","Mood":"text"},"edges":{}},
    "Remark":{"properties":{"Text":"text","Tone":"text"},"edges":{}}},
    "unions":{"Subject":["Person","Company"]},
    "collections":{"Subjects":{"target":"Subject"}},
    "writableRoots":{}}}}},
    "credentials":{},"plugins":{}}"#;

/// The walk over a union edge lands on a Memo or a Remark, as the same walk
/// in a body does (TypeScript's `Memo | Remark`).
#[test]
fn a_walk_over_a_union_edge_is_the_union_of_its_landings() {
    let catalog = CatalogSnapshot::load(SUBJECTS).unwrap();
    let prelude = "import { crm as crm_module } from adapters\ncrm = connect crm_module\n\n";
    let shared = checked_against(&catalog, prelude, "function read(n: <crm-[:Subjects]->-[:Notes]->>) {\n  return n.Text\n}\n");
    assert_eq!(codes(&shared), CLEAN, "{shared:#?}");
    let a_memo_s = checked_against(&catalog, prelude, "function read(n: <crm-[:Subjects]->-[:Notes]->>) {\n  return n.Mood\n}\n");
    assert_eq!(codes(&a_memo_s), ["MOV_UNION_MEMBER_ONLY"], "{a_memo_s:#?}");
}

/// The refusal for a read that is neither a hop's field nor a literal, and
/// for a call whose answer could change, in the words an author gets.
fn read_neither(name: &str) -> String {
    format!("a type's WHERE reads only its hops' fields and literals: '{name}' is neither. Compare anything else outside the type (beside a test: `d is <T> && d.Field == value`)")
}

fn call_unjudgeable(name: &str, why: &str) -> String {
    format!("a type's WHERE reads only its hops' fields and literals: '{name}' {why}. Compare a call's answer outside the type (beside a test: `d is <T> && d.Field == {name}(…)`)")
}

/// A top level name in a type's WHERE is refused, and the refusal names it.
#[test]
fn a_type_s_where_reads_only_its_hops_and_literals() {
    let found = checked("base = \"Ops\"\nfunction score(d: <pipeline-[b:Bases WHERE b.Name == base]->-[:Deals]->>) {\n  return 1\n}\n");
    assert_eq!(codes(&found), ["MOV_TYPE_WHERE_NOT_LITERAL"], "{found:#?}");
    assert!(found[0].message.contains("'base'"), "{}", found[0].message);
}

/// Each place a type is written takes the walk, and each reads the field
/// only the `Ops` base's `Deals` has; reading the other base's is refused,
/// so each is typed, not left open.
#[test]
fn every_place_a_type_is_written_takes_the_walk() {
    let places = [
        ("a return", format!("function pick(d: <{OPS}>): <{OPS}> {{\n  return d\n}}\nfunction read(d: <{OPS}>) {{\n  return pick(d).FIELD\n}}\n")),
        ("a typed variable", format!("function read(d: <{OPS}>) {{\n  e: <{OPS}> = d\n  return e.FIELD\n}}\n")),
        ("a type alias", format!("type OpsDeal = <{OPS}>\nfunction read(d: <OpsDeal>) {{\n  return d.FIELD\n}}\n")),
        ("a list of records", format!("function read(ds: <{OPS}[]>) {{\n  return map(ds, (d) => d.FIELD)\n}}\n")),
        ("a union member and an IS test", format!("function read(d: <{OPS} | {TRACKER}>) {{\n  if (d is <{OPS}>) {{\n    return d.FIELD\n  }}\n  return \"\"\n}}\n")),
    ];
    for (place, source) in &places {
        let reads = checked(&source.replace("FIELD", "Amount"));
        assert_eq!(codes(&reads), CLEAN, "{place}: {reads:#?}");
        let refused = checked(&source.replace("FIELD", "Stage"));
        assert_eq!(codes(&refused), ["MOV_UNKNOWN_PROPERTY"], "{place}: {refused:#?}");
        assert!(refused[0].message.starts_with("Deals has no field 'Stage'"), "{place}: {}", refused[0].message);
    }
    // Outside the test, the union holds both bases' `Deals`.
    let untested = checked(&format!("function read(d: <{OPS} | {TRACKER}>) {{\n  return d.Amount\n}}\n"));
    assert!(!untested.is_empty(), "{untested:#?}");
}

/// Whether `found` starts inside `written` or at the `<` before it, on the
/// first line of `body` that holds it.
fn starts_inside(found: &Diagnostic, body: &str, written: &str) -> bool {
    let (index, line) = body.lines().enumerate().find(|(_, line)| line.contains(written)).unwrap_or_else(|| panic!("{written}"));
    let start = line.find(written).unwrap();
    found.span.start.line == PRELUDE.lines().count() + index + 1 && (start.saturating_sub(1)..start + written.len()).contains(&found.span.start.col.saturating_sub(1))
}

/// A return type is a written type: a walk there that lands nowhere is
/// refused where it is written, once however often the function is called,
/// as the same walk written as a parameter's type is.
#[test]
fn a_return_type_s_walk_that_lands_nowhere_is_refused_where_it_is_written() {
    let unselected = "<pipeline-[:Bases]->-[:Deals]->>";
    let function = format!("function pick(d: <{OPS}>): {unselected} {{\n  return d\n}}\nfunction read(d: <{OPS}>) {{\n  x = pick(d).Nope\n  return pick(d).Nope\n}}\n");
    let closure = format!("function read(d: <{OPS}>) {{\n  pick = (e: <{OPS}>): {unselected} => e\n  x = pick(d).Nope\n  return pick(d).Nope\n}}\n");
    for body in [function, closure] {
        let found = checked(&body);
        assert_eq!(codes(&found), ["MOV_TRAVERSE_UNKNOWN_EDGE"], "{body}: {found:#?}");
        assert!(found[0].message.starts_with("Base has no edge 'Deals'"), "{}", found[0].message);
        assert!(starts_inside(&found[0], &body, unselected), "{body}: {found:#?}");
    }
}

/// A call's result has the type its function's return type lands on, so a
/// read off it is checked against that landing's fields.
#[test]
fn a_read_off_a_call_s_result_is_checked_against_where_its_return_type_lands() {
    let function = format!("function pick(d: <{OPS}>): <{OPS}> {{\n  return d\n}}\nfunction read(d: <{OPS}>) {{\n  return pick(d).FIELD\n}}\n");
    let closure = format!("function read(d: <{OPS}>) {{\n  pick = (e: <{OPS}>): <{OPS}> => e\n  return pick(d).FIELD\n}}\n");
    for body in [function, closure] {
        let reads = checked(&body.replace("FIELD", "Amount"));
        assert_eq!(codes(&reads), CLEAN, "{body}: {reads:#?}");
        let refused = checked(&body.replace("FIELD", "Stage"));
        assert_eq!(codes(&refused), ["MOV_UNKNOWN_PROPERTY"], "{body}: {refused:#?}");
        assert!(refused[0].message.starts_with("Deals has no field 'Stage'"), "{}", refused[0].message);
    }
}

/// A return type's WHERE that reads a top level name is refused, as a
/// parameter's is.
#[test]
fn a_return_type_s_where_reads_only_its_hops_and_literals() {
    let foreign = "<pipeline-[b:Bases WHERE b.Name == base]->-[:Deals]->>";
    let function = format!("base = \"Ops\"\nfunction pick(d: <{OPS}>): {foreign} {{\n  return d\n}}\n");
    let closure = format!("base = \"Ops\"\nfunction read(d: <{OPS}>) {{\n  pick = (e: <{OPS}>): {foreign} => e\n  return pick(d)\n}}\n");
    for body in [function, closure] {
        let found = checked(&body);
        assert_eq!(codes(&found), ["MOV_TYPE_WHERE_NOT_LITERAL"], "{body}: {found:#?}");
        assert!(found[0].message.contains("'base'"), "{}", found[0].message);
    }
}

/// A type test's WHERE that reads a value is refused as a parameter's is,
/// in the words a parameter's gets, and the comparison beside the type,
/// which the same test spells, checks clean.
#[test]
fn a_type_test_s_where_that_reads_a_value_is_refused_with_the_remedy_beside_the_type() {
    let one_hop = "pipeline-[x:Bases WHERE x.Name == owner]->";
    let two_hops = "pipeline-[b:Bases WHERE b.Name == \"Ops\"]->-[x:Deals WHERE x.Amount == owner]->";
    for walk in [one_hop, two_hops] {
        let body = format!("function mine(d: <{OPS}>, owner: <text>) {{\n  if (d is <{walk}>) {{\n    return 1\n  }}\n  return 0\n}}\n");
        let found = checked(&body);
        assert_eq!(codes(&found), ["MOV_TYPE_WHERE_NOT_LITERAL"], "{body}: {found:#?}");
        let message = &found[0].message;
        assert_eq!(*message, read_neither("owner"), "{body}");
        assert!(!message.contains("fixed when the program is checked"), "{message}");
    }
    let beside = format!("function mine(d: <{OPS}>, owner: <text>) {{\n  if (d is <{OPS}> && d.Amount == owner) {{\n    return 1\n  }}\n  return 0\n}}\n");
    let found = checked(&beside);
    assert_eq!(codes(&found), CLEAN, "{found:#?}");
}

/// What a type's WHERE may read besides a plain name is refused in the same
/// words, each naming the construct as the program spells it; and another
/// hop's field, which the words allow, checks clean.
#[test]
fn a_type_s_where_that_reads_a_construct_is_refused_in_the_same_words() {
    let walks = [
        ("a meta read", "pipeline-[b:Bases WHERE b.Name == @owner]->-[:Deals]->", read_neither("@owner")),
        ("exists over a walk, named by its walk", "pipeline-[b:Bases WHERE exists(b-[:Deals]->)]->-[:Deals]->", read_neither("b-[:Deals]->")),
        ("a call that reads the clock", "pipeline-[b:Bases WHERE b.Name == Date.today(\"UTC\")]->-[:Deals]->", call_unjudgeable("Date.today", "reads the clock")),
    ];
    for (what, walk, expected) in walks {
        let body = format!("function score(d: <{walk}>) {{\n  return 1\n}}\n");
        let found = checked(&body);
        assert_eq!(codes(&found), ["MOV_TYPE_WHERE_NOT_LITERAL"], "{what}: {body}: {found:#?}");
        assert_eq!(found[0].message, expected, "{what}");
    }
    let earlier_hop = "pipeline-[b:Bases WHERE b.Name == \"Ops\"]->-[x:Deals WHERE x.Amount == b.Name]->";
    let found = checked(&format!("function score(d: <{earlier_hop}>) {{\n  return 1\n}}\n"));
    assert_eq!(codes(&found), CLEAN, "{found:#?}");
}

/// A collection the module only writes to.
const OUTBOX: &str = r#"{"adapters":{"crm":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
    "Note":{"properties":{"Text":"text"},"edges":{"Files":{"target":"File"}}},
    "File":{"properties":{"Name":"text"},"edges":{}}},
    "collections":{"Outbox":{"target":"Note","readable":false}},
    "writableRoots":{}}}}},
    "credentials":{},"plugins":{}}"#;

/// A type reads no records, so a walk through a collection no program may
/// read is a type, where the same walk in a body is refused: a type is held
/// only to what the walk lands on, never to what a body may read.
#[test]
fn a_type_s_walk_through_a_collection_no_program_reads_is_a_type() {
    let catalog = CatalogSnapshot::load(OUTBOX).unwrap();
    let prelude = "import { crm as crm_module } from adapters\ncrm = connect crm_module\n\n";
    let typed = checked_against(&catalog, prelude, "function name(f: <crm-[:Outbox]->-[:Files]->>) {\n  return f.Name\n}\n");
    assert_eq!(codes(&typed), CLEAN, "{typed:#?}");
    let other = checked_against(&catalog, prelude, "function name(f: <crm-[:Outbox]->-[:Files]->>) {\n  return f.Text\n}\n");
    assert_eq!(codes(&other), ["MOV_UNKNOWN_PROPERTY"], "{other:#?}");
    let body = checked_against(&catalog, prelude, "function go() {\n  crm-[:Outbox]->-[f:Files]-> { x = f.Name }\n}\n");
    assert!(!body.is_empty(), "the body's walk reads the collection: {body:#?}");
}

/// A walk that lands nowhere, written where `body` writes `UNSELECTED`, is
/// refused by the walk's own error, once, where it is written; never passed
/// as untyped.
fn refused_where_written(body: &str) {
    refused_inside(body, "UNSELECTED");
}

/// As `refused_where_written`, the refusal starting inside `at`.
fn refused_inside(body: &str, at: &str) {
    let unselected = "pipeline-[:Bases]->-[:Deals]->";
    let (body, at) = (body.replace("UNSELECTED", unselected), at.replace("UNSELECTED", unselected));
    let found = checked(&body);
    assert_eq!(codes(&found), ["MOV_TRAVERSE_UNKNOWN_EDGE"], "{body}: {found:#?}");
    assert!(found[0].message.starts_with("Base has no edge 'Deals'"), "{}", found[0].message);
    assert!(starts_inside(&found[0], &body, &at), "{body}: {found:#?}");
}

#[test]
fn a_parameter_s_walk_that_lands_nowhere_is_refused_where_it_is_written() {
    refused_where_written("function read(d: <UNSELECTED>) {\n  return d.Nope\n}\n");
}

#[test]
fn a_typed_variable_s_walk_that_lands_nowhere_is_refused_where_it_is_written() {
    refused_where_written(&format!("function read(d: <{OPS}>) {{\n  e: <UNSELECTED> = d\n  return e.Amount\n}}\n"));
}

#[test]
fn a_type_alias_s_walk_that_lands_nowhere_is_refused_where_it_is_written() {
    refused_where_written("type Unselected = <UNSELECTED>\nfunction read(d: <Unselected>) {\n  return d.Nope\n}\n");
}

#[test]
fn a_union_member_s_walk_that_lands_nowhere_is_refused_where_it_is_written() {
    refused_where_written(&format!("function read(d: <{OPS} | UNSELECTED>) {{\n  return d.Amount\n}}\n"));
}

#[test]
fn a_list_of_records_walk_that_lands_nowhere_is_refused_where_it_is_written() {
    refused_where_written("function read(ds: <UNSELECTED[]>) {\n  return map(ds, (d) => d.Nope)\n}\n");
}

#[test]
fn an_is_test_s_walk_that_lands_nowhere_is_refused_where_it_is_written() {
    // An `IS` test's diagnostics stand on the whole test, as a one hop test's do.
    refused_inside(&format!("function read(d: <{OPS}>) {{\n  if (d is <UNSELECTED>) {{\n    return d.Amount\n  }}\n  return \"\"\n}}\n"), "d is <UNSELECTED>");
}

#[test]
fn a_closure_type_s_walk_that_lands_nowhere_is_refused_where_it_is_written() {
    refused_where_written("function apply(f: <(d: <UNSELECTED>) => <text>>) {\n  return 1\n}\n");
}

#[test]
fn a_closure_type_s_return_walk_that_lands_nowhere_is_refused_where_it_is_written() {
    refused_where_written("function apply(f: <(t: <text>) => <UNSELECTED>>) {\n  return 1\n}\n");
}

/// A return type written as a record of values, one naming no type, gets
/// what a parameter of that type gets, word for word.
#[test]
fn a_return_type_s_value_type_naming_no_type_is_refused_as_a_parameter_s_is() {
    let parameter = checked("function take(d: <{ a: Nope }>) {\n  return 1\n}\n");
    assert_eq!(codes(&parameter), ["MOV_UNKNOWN_TYPE_NAME"], "{parameter:#?}");
    let found = checked("function make(): <{ a: Nope }> {\n  return { a: 1 }\n}\n");
    assert_eq!(codes(&found), codes(&parameter), "{found:#?}");
    assert_eq!(found[0].message, parameter[0].message);
}

/// A return type of one hop naming a type the connection does not have gets
/// what a parameter of that type gets, word for word.
#[test]
fn a_one_hop_return_type_naming_no_type_is_refused_as_a_parameter_s_is() {
    let parameter = checked("function take(d: <pipeline-[:Nope]->>) {\n  return 1\n}\n");
    assert_eq!(codes(&parameter), ["MOV_UNKNOWN_POSITION"], "{parameter:#?}");
    let function = format!("function pick(d: <{OPS}>): <pipeline-[:Nope]->> {{\n  return d\n}}\n");
    let closure = format!("function read(d: <{OPS}>) {{\n  pick = (e: <{OPS}>): <pipeline-[:Nope]->> => e\n  return pick(d)\n}}\n");
    for body in [function, closure] {
        let found = checked(&body);
        assert_eq!(codes(&found), codes(&parameter), "{body}: {found:#?}");
        assert_eq!(found[0].message, parameter[0].message);
    }
}

/// A return type naming the adapter, not the connection made from it, is
/// refused as a parameter's type is, and a read off the call's result is not
/// a second error: the one refusal says what to write.
#[test]
fn a_return_type_naming_an_adapter_is_refused_as_a_parameter_s_is() {
    let adapter = "<pipeline_module-[:Bases]->>";
    let parameter = checked(&format!("function take(d: {adapter}) {{\n  return 1\n}}\n"));
    assert_eq!(codes(&parameter), ["MOV_ADAPTER_NOT_CONSTRUCTED"], "{parameter:#?}");
    let function = format!("function pick(t: <text>): {adapter} {{\n  return t\n}}\nfunction read() {{\n  return pick(\"a\").Nope\n}}\n");
    let closure = format!("function read() {{\n  pick = (t: <text>): {adapter} => t\n  return pick(\"a\").Nope\n}}\n");
    for body in [function, closure] {
        let found = checked(&body);
        assert_eq!(codes(&found), codes(&parameter), "{body}: {found:#?}");
        assert_eq!(found[0].message, parameter[0].message);
        assert!(starts_inside(&found[0], &body, &adapter[1..adapter.len() - 1]), "{body}: {found:#?}");
    }
}

/// The parser's refusal of `body`, which must not check at all.
fn refused_to_parse(body: &str) -> String {
    let source = format!("{PRELUDE}{body}");
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(&source, &two_bases(), options).map(|found| panic!("{source}: {found:#?}")).unwrap_err().message
}

/// The parser's refusal of a borrowed type written as a walk where the
/// program's text alone types it (`written` is `address.field`), without the
/// place it names.
fn walk_in_a_text_place(written: &str) -> String {
    let (address, field) = written.rsplit_once('.').unwrap();
    let root = &address[..address.find('-').unwrap()];
    format!(
        "A borrowed type names a FIELD through one plain hop here (<{root}-[:…]->.{field}>) — a field of the record a walk lands on ('<{written}>') is written as a typed variable's or a named type's type (`type T = <{written}>`)"
    )
}

/// A parser refusal without the line and column it ends with.
fn unplaced(refusal: &str) -> &str {
    refusal.rsplit_once(" at line ").map_or(refusal, |(said, _)| said)
}

/// The node an extraction names may borrow a field's type through one hop;
/// a walk of more hops is refused by the parser, and one that names no type
/// by the checker.
#[test]
fn an_extracted_node_s_field_type_through_a_walk_that_lands_nowhere_is_refused() {
    let extracting = |borrowed: &str| format!("node Found {{\n  Got: <{borrowed}>\n}}\nfunction main(d: <{OPS}>) {{\n  return extractOne([d.Amount], Found)?.Got\n}}\n");
    let two_hops = refused_to_parse(&extracting("pipeline-[:Bases]->-[:Deals]->.Stage"));
    assert_eq!(unplaced(&two_hops), walk_in_a_text_place("pipeline-[:Bases]->-[:Deals]->.Stage"));
    let one_hop = checked(&extracting("pipeline-[:Nope]->.Stage"));
    assert_eq!(codes(&one_hop), ["MOV_BORROW_UNKNOWN_ROOT"], "{one_hop:#?}");
    assert!(one_hop[0].message.starts_with("'pipeline' has no 'Nope' to borrow from"), "{}", one_hop[0].message);
}

#[test]
fn a_closure_s_typed_variable_s_walk_that_lands_nowhere_is_refused_where_it_is_written() {
    refused_where_written(&format!("function read(d: <{OPS}>) {{\n  pick = (x: <{OPS}>) => {{\n    e: <UNSELECTED> = x\n    return e\n  }}\n  return pick(d)\n}}\n"));
}

/// A listen's landing is a declared node's name: no walk is written there.
#[test]
fn a_listen_s_landing_written_as_a_walk_is_refused_by_the_parser() {
    let refusal = refused_to_parse("function f(d: <text>) {\n  return 1\n}\nlisten to pipeline-[:Bases]-><pipeline-[:Bases]->-[:Deals]->> fire f\n");
    assert!(refusal.starts_with("A type address ('<pipeline-[:…]->>') doesn't fit here"), "{refusal}");
}

/// A write's explicit type is a name: no walk is written there.
#[test]
fn a_write_s_explicit_type_written_as_a_walk_is_refused_by_the_parser() {
    let refusal = refused_to_parse("function go() {\n  write pipeline-[:Bases]-><pipeline-[:Bases]->-[:Deals]->> { Name: \"x\" }\n}\n");
    assert!(refusal.starts_with("A type address ('<pipeline-[:…]->>') doesn't fit here"), "{refusal}");
}

/// The checker types a written walk only with the selections its catalog
/// holds. Given none for this WHERE, the type stays on the base type, which
/// has no `Deals`. The tool files the selection a written type's WHERE
/// makes, so through `listen-fire check` the type is the `Ops` base's
/// `Deals` and this program's `return` of text is refused as no record
/// (`crates/lf/tests/full_walk_types.rs`).
#[test]
fn a_return_type_s_where_is_refused_by_a_checker_given_no_selection_for_it() {
    let mut catalog = two_bases_catalog();
    catalog["adapters"]["pipeline"]["schemas"][""]["refinements"] = json!({});
    let unfiled = CatalogSnapshot::load(&catalog.to_string()).unwrap();
    let body = "function lookup(x: <text>) {\n  return x\n}\nfunction ops(x: <text>): <pipeline-[b:Bases WHERE b.Name == \"Ops\"]->-[:Deals]->> {\n  return lookup(x)\n}\n";
    let found = checked_against(&unfiled, PRELUDE, body);
    assert_eq!(codes(&found), ["MOV_TRAVERSE_UNKNOWN_EDGE"], "{found:#?}");
    assert!(found[0].message.starts_with("Base has no edge 'Deals'"), "{}", found[0].message);
}

/// One code per diagnostic, sorted, so two lists compare as multisets: a
/// refusal reported twice is not the refusal reported once.
fn sorted_codes(found: &[Diagnostic]) -> Vec<String> {
    let mut codes: Vec<String> = found.iter().map(|d| d.code.clone()).collect();
    codes.sort();
    codes
}

/// The codes `body` is refused with, sorted, and their messages, sorted; a
/// program the parser refuses is the one code `parse`.
fn refusals(body: &str) -> (Vec<String>, Vec<String>) {
    refusals_against(&two_bases(), PRELUDE, body)
}

fn refusals_against(catalog: &CatalogSnapshot, prelude: &str, body: &str) -> (Vec<String>, Vec<String>) {
    let source = format!("{prelude}{body}");
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    match check_source(&source, catalog, options) {
        Ok(found) => {
            let found: Vec<Diagnostic> = found.into_iter().filter(|d| d.severity.is_none()).collect();
            let mut messages: Vec<String> = found.iter().map(|d| d.message.clone()).collect();
            messages.sort();
            (sorted_codes(&found), messages)
        }
        Err(refusal) => (vec!["parse".to_string()], vec![refusal.message]),
    }
}

/// A field's type borrowed through its record (`<pipeline-[:Deals]->.Stage>`)
/// is written only where a value's type is: a typed variable, a named type
/// and a node's field (a parameter's and a return's are refused by the
/// parser). Each place gives a typed variable's refusals, word for word.
/// A walk of the record is read by a typed variable and a named type; a
/// node's field borrows through one plain hop, and the parser says so.
#[test]
fn every_place_a_borrowed_type_is_written_gets_a_typed_variable_s_refusals() {
    let rows: [(&str, String, &[&str]); 12] = [
        ("the adapter's name", "pipeline_module-[:Bases]->.Name".to_string(), &["MOV_BORROW_UNKNOWN_GRAPH"]),
        ("a connection nothing names", "nobody-[:Deals]->.Stage".to_string(), &["MOV_BORROW_UNKNOWN_GRAPH"]),
        ("a type the connection does not have", "pipeline-[:Nope]->.Stage".to_string(), &["MOV_BORROW_UNKNOWN_ROOT"]),
        ("a collection's name, as a record type takes it, and a field its record lacks", "pipeline-[:Bases]->.Nope".to_string(), &["MOV_BORROW_UNKNOWN_FIELD"]),
        ("a collection's name, as a record type takes it, and a field its record has", "pipeline-[:Bases]->.Name".to_string(), &[]),
        ("a walk of one hop with a WHERE, and a field its record has", "pipeline-[b:Bases WHERE b.Name == \"Ops\"]->.Name".to_string(), &[]),
        ("a walk of one hop with a WHERE, and a field its record lacks", "pipeline-[b:Bases WHERE b.Name == \"Ops\"]->.Nope".to_string(), &["MOV_BORROW_UNKNOWN_FIELD"]),
        ("a walk's field the table has", format!("{OPS}.Amount"), &[]),
        ("a walk's field the table lacks", format!("{OPS}.Stage"), &["MOV_BORROW_UNKNOWN_FIELD"]),
        ("a walk that lands nowhere", "pipeline-[:Bases]->-[:Deals]->.Amount".to_string(), &["MOV_TRAVERSE_UNKNOWN_EDGE"]),
        ("a walk off a connection nothing names", "nobody-[:Bases]->-[:Deals]->.Amount".to_string(), &["MOV_BORROW_UNKNOWN_GRAPH"]),
        ("a walk off the adapter's name", "pipeline_module-[:Bases]->-[:Deals]->.Amount".to_string(), &["MOV_BORROW_UNKNOWN_GRAPH"]),
    ];
    let one_hop_field = "a node's field is typed by the program's text, which borrows a field through one plain hop (a walk of the record is written on a typed variable or a named type)";
    let mut wrong = Vec::new();
    for (row, written, expected) in &rows {
        let places = [
            ("a typed variable", format!("function read(t: <text>) {{\n  d: <{written}> = t\n  return 1\n}}\n")),
            ("a named type", format!("type V = <{written}>\n")),
            ("a node's field", format!("node N {{\n  Got: <{written}>\n}}\n")),
        ];
        let mut variable_messages = None;
        for (place, body) in &places {
            let (codes, messages) = refusals(body);
            let variable_messages = variable_messages.get_or_insert_with(|| messages.clone());
            if *place == "a node's field" && row.starts_with("a walk") {
                if codes != ["parse"] || unplaced(&messages[0]) != walk_in_a_text_place(written) {
                    wrong.push(format!("{row}, as {place} ({one_hop_field}): {codes:?} {messages:?}"));
                }
                continue;
            }
            if codes != expected.to_vec() || *variable_messages != messages {
                wrong.push(format!("{row}, as {place}: {codes:?} {messages:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A field's type borrowed off the record a walk lands on: the walk is the
/// record type's own, and the field is that table's.
#[test]
fn a_field_s_type_borrowed_off_a_walk_is_the_field_of_the_table_it_lands_on() {
    let typed = |borrowed: String, value: &str| checked(&format!("s: <{borrowed}> = {value}\n"));
    let clean = typed(format!("{OPS}.Amount"), "\"1\"");
    assert_eq!(codes(&clean), CLEAN, "{clean:#?}");
    // The field's type is held to, so a type that reads nothing is not.
    let number = typed(format!("{OPS}.Amount"), "1");
    assert_eq!(codes(&number), ["MOV_BINDING_TYPE"], "{number:#?}");
    let other = typed(format!("{OPS}.Stage"), "\"1\"");
    assert_eq!(codes(&other), ["MOV_BORROW_UNKNOWN_FIELD"], "{other:#?}");
    assert_eq!(other[0].message, format!("'{OPS}' has no field 'Stage' — it has: Amount"));
    let tracked = typed(format!("{TRACKER}.Stage"), "\"1\"");
    assert_eq!(codes(&tracked), CLEAN, "{tracked:#?}");
}

/// A record type's one hop may name a root collection: the type is the
/// record the collection holds, as a body's walk of the collection lands on.
#[test]
fn a_record_type_s_hop_named_by_a_collection_is_the_record_it_holds() {
    let found = checked("function name(p: <pipeline-[:Bases]->>) {\n  n: <text> = p.Name\n  return n\n}\n");
    assert_eq!(codes(&found), CLEAN, "{found:#?}");
    let lacking = checked("function name(p: <pipeline-[:Bases]->>) {\n  return p.Nope\n}\n");
    assert_eq!(codes(&lacking), ["MOV_UNKNOWN_PROPERTY"], "{lacking:#?}");
}

/// A borrowed type's record is the record type its address names, however
/// the address is spelled: a WHERE picks records, it does not change what
/// they are.
#[test]
fn a_borrowed_type_s_record_is_the_record_type_its_address_names_however_it_is_spelled() {
    let typed = |borrowed: &str| refusals(&format!("s: <{borrowed}> = \"x\"\n"));
    for field in ["Name", "Nope"] {
        let plain = typed(&format!("pipeline-[:Bases]->.{field}"));
        let bound = typed(&format!("pipeline-[b:Bases]->.{field}"));
        let picked = typed(&format!("pipeline-[b:Bases WHERE b.Name == \"Ops\"]->.{field}"));
        assert_eq!(plain.0, bound.0, "{field}: {plain:?} {bound:?}");
        assert_eq!(plain.0, picked.0, "{field}: {plain:?} {picked:?}");
    }
    assert_eq!(typed("pipeline-[:Bases]->.Name").0, CLEAN);
    let (codes, messages) = typed("pipeline-[b:Bases WHERE b.Name == \"Ops\"]->.Nope");
    assert_eq!(codes, ["MOV_BORROW_UNKNOWN_FIELD"]);
    assert_eq!(messages, ["'pipeline-[b:Bases WHERE b.Name == \"Ops\"]->' has no field 'Nope' — it has: Name"]);
}

/// One connection's `Deals`: read, `Stage` is a choice; written, `Stage` is
/// text and `Note` is a field the read type lacks. `Ops` is a type only
/// written to. A base's `Deals` edge reaches the same table.
fn written_deals() -> CatalogSnapshot {
    let root = |fields: serde_json::Value| json!({ "fields": fields, "requiredFields": [], "resultShape": { "externalId": "text" } });
    let schema = json!({
        "positions": {
            "Base": { "properties": { "Name": "text" }, "edges": {} },
            "Base \"Ops\"": { "properties": { "Name": "text" }, "edges": { "Deals": { "target": "tblB" } } },
            "tblB": { "properties": { "Amount": "text", "Stage": { "kind": "enum", "options": ["Won", "Lost"] } }, "edges": {}, "displayName": "Deals" }
        },
        "collections": { "Bases": { "target": "Base" } },
        "refinements": { key_of("-[b:Bases WHERE b.Name == \"Ops\"]->"): "Base \"Ops\"" },
        "writableRoots": {
            "tblB": root(json!({ "Stage": "text", "Note": "text" })),
            "Ops": root(json!({ "Note": "text" }))
        }
    });
    let catalog = json!({ "adapters": { "pipeline": { "canFire": false, "constructionArgs": [], "schemas": { "": schema } } }, "credentials": {}, "plugins": {} });
    CatalogSnapshot::load(&catalog.to_string()).unwrap()
}

/// A borrowed type reads its field off its record by one rule, however the
/// address is spelled and however many hops it walks: the read type's
/// fields and the write shape's together, the write shape's winning where
/// both have the field, as 0.18.1 read one hop's.
#[test]
fn a_borrowed_field_is_the_write_shape_s_where_it_has_one_however_the_address_is_spelled() {
    let addresses = ["pipeline-[:Deals]->", "pipeline-[d:Deals]->", "pipeline-[d:Deals WHERE d.Amount == \"1\"]->", "pipeline-[b:Bases WHERE b.Name == \"Ops\"]->-[:Deals]->"];
    let mut wrong = Vec::new();
    for address in addresses {
        for (field, value, expected) in [("Stage", "\"Other\"", CLEAN.as_slice()), ("Note", "\"x\"", CLEAN.as_slice()), ("Amount", "1", ["MOV_BINDING_TYPE"].as_slice())] {
            let found = checked_against(&written_deals(), PRELUDE, &format!("s: <{address}.{field}> = {value}\n"));
            if codes(&found) != expected {
                wrong.push(format!("{address}.{field}: {found:#?}"));
            }
        }
        let lacking = checked_against(&written_deals(), PRELUDE, &format!("s: <{address}.Nope> = \"x\"\n"));
        let listed = format!("'{address}' has no field 'Nope' — it has: Amount, Stage, Note");
        if codes(&lacking) != ["MOV_BORROW_UNKNOWN_FIELD"] || lacking[0].message != listed {
            wrong.push(format!("{address}.Nope: {lacking:#?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A borrowed type's WHERE is a type's WHERE: a call in it is refused once,
/// in a type's words, whether the walk has one hop or two.
#[test]
fn a_borrowed_type_s_where_that_calls_is_refused_once_in_a_type_s_words() {
    for walk in ["pipeline-[b:Bases WHERE b.Name == Date.today(\"UTC\")]->", "pipeline-[b:Bases WHERE b.Name == Date.today(\"UTC\")]->-[:Deals]->"] {
        let found = checked(&format!("type A = <{walk}.Name>\nfunction f(x: <A>) {{\n  y: <A> = x\n  return y\n}}\n"));
        assert_eq!(codes(&found), ["MOV_TYPE_WHERE_NOT_LITERAL"], "{walk}: {found:#?}");
        assert_eq!(found[0].message, call_unjudgeable("Date.today", "reads the clock"), "{walk}");
    }
}

/// `MEMBERS` lists a type the program's text names, so its type argument
/// borrows through one plain hop, and the parser says so of a walk.
#[test]
fn members_of_a_borrowed_walk_is_refused_by_the_parser() {
    let written = "pipeline-[b:Bases WHERE b.Name == \"Ops\"]->.Name";
    let refusal = refused_to_parse(&format!("function f() {{\n  x = MEMBERS(<{written}>)\n  return x\n}}\n"));
    assert_eq!(unplaced(&refusal), walk_in_a_text_place(written));
}

/// A type only written to has no record a walk lands on: a borrowed type
/// still names it, by its one plain hop, whether the hop binds a name or not.
#[test]
fn a_type_only_written_to_lends_its_fields_through_one_hop_bound_or_not() {
    for address in ["pipeline-[:Ops]->", "pipeline-[o:Ops]->"] {
        let found = checked_against(&written_deals(), PRELUDE, &format!("s: <{address}.Note> = \"x\"\n"));
        assert_eq!(codes(&found), CLEAN, "{address}: {found:#?}");
        let lacking = checked_against(&written_deals(), PRELUDE, &format!("s: <{address}.Nope> = \"x\"\n"));
        assert_eq!(codes(&lacking), ["MOV_BORROW_UNKNOWN_FIELD"], "{address}: {lacking:#?}");
        assert_eq!(lacking[0].message, format!("'{address}' has no field 'Nope' — it has: Note"));
    }
}

/// A declared node is a record type, so a field's type is borrowed off it
/// with no hop (`<Ops.Name>`), and its nested node is an edge of it, so a
/// field of the nested node is borrowed through that edge, a binder and a
/// WHERE changing nothing, and the record type the same address names is
/// the nested node's.
#[test]
fn a_field_s_type_is_borrowed_off_a_declared_node_and_its_nested_node_through_an_edge() {
    let declared = "node Ops {\n  Name: <text>\n  node Deals {\n    Amount: <number>\n  }\n}\n";
    for body in [
        "s: <Ops.Name> = \"x\"\n",
        "s: <Ops-[:Deals]->.Amount> = 1\n",
        "s: <Ops-[d:Deals WHERE d.Amount == 1]->.Amount> = 1\n",
        "node F {\n  Got: <Ops-[:Deals]->.Amount>\n  Name: <Ops.Name>\n}\n",
        "function f(d: <Ops-[:Deals]->>) {\n  return d.Amount + 1\n}\n",
        "type T = <Ops>\ns: <T.Name> = \"x\"\n",
    ] {
        let (codes, messages) = refusals(&format!("{declared}{body}"));
        assert_eq!(codes, Vec::<String>::new(), "{body}: {messages:?}");
    }
    for (body, code, says) in [
        ("s: <Ops-[:Deals]->.Amount> = \"1\"\n", "MOV_BINDING_TYPE", "number"),
        ("s: <Ops.Nope> = \"x\"\n", "MOV_BORROW_UNKNOWN_FIELD", "'Ops' has no field 'Nope' — it has: Name"),
        ("s: <Ops.Deals> = \"x\"\n", "MOV_BORROW_UNKNOWN_FIELD", "'<Ops-[:Deals]->>' for its record type, '<Ops-[:Deals]->.Amount>' for a field's type"),
        ("node F {\n  Got: <Ops-[:Nope]->.Amount>\n}\n", "MOV_BORROW_UNKNOWN_ROOT", "'Ops' has no nested node 'Nope' — it has: Deals"),
    ] {
        let (codes, messages) = refusals(&format!("{declared}{body}"));
        assert_eq!(codes, [code], "{body}: {messages:?}");
        assert!(messages[0].contains(says), "{body}: {messages:?}");
    }
}

const CRM_PRELUDE: &str = "import { crm as crm_module } from adapters\ncrm = connect crm_module\n\n";

fn crm(schema: serde_json::Value) -> CatalogSnapshot {
    let catalog = json!({ "adapters": { "crm": { "canFire": false, "constructionArgs": [], "schemas": { "": schema } } }, "credentials": {}, "plugins": {} });
    CatalogSnapshot::load(&catalog.to_string()).unwrap()
}

/// A `Party` is a Person or a Company, each with a `Tier`; a Deal's `Owner` is
/// a Party and the collection `Owners` holds Parties.
fn parties() -> CatalogSnapshot {
    let tier = json!({ "kind": "enum", "options": ["A", "B"] });
    crm(json!({
        "positions": {
            "Person": { "properties": { "Name": "text", "Tier": tier }, "edges": {} },
            "Company": { "properties": { "Name": "text", "Tier": tier }, "edges": {} },
            "Deal": { "properties": { "Title": "text" }, "edges": { "Owner": { "target": "Party" } } }
        },
        "unions": { "Party": ["Person", "Company"] },
        "collections": { "Owners": { "target": "Party" }, "Deals": { "target": "Deal" }, "Companies": { "target": "Company" } },
        "writableRoots": {}
    }))
}

/// A borrowed type reads a field of ONE record type. An address that lands on
/// several (a union, a collection that holds one, a walk whose last edge
/// lands on one) is refused in the words of a hop that names no record,
/// whatever its spelling and wherever it is written, once; one type is lent.
#[test]
fn a_borrowed_type_names_one_record_type_so_an_address_naming_several_is_refused_however_it_is_spelled() {
    let several = |address: &str| {
        format!("'{address}' names several types (Person, Company) — a borrowed type reads a field of one record type: borrow from one of them, naming it")
    };
    let refused = |body: &str| refusals_against(&parties(), CRM_PRELUDE, body);
    let spellings = [
        "crm-[:Party]->",
        "crm-[p:Party]->",
        "crm-[p:Party WHERE p.Name == \"x\"]->",
        "crm-[:Owners]->",
        "crm-[o:Owners]->",
        "crm-[:Deals]->-[:Owner]->",
    ];
    let mut wrong = Vec::new();
    for address in spellings {
        let said = (vec!["MOV_BORROW_UNKNOWN_ROOT".to_string()], vec![several(address)]);
        for (place, body) in [
            ("a typed variable", format!("s: <{address}.Tier> = \"A\"\n")),
            ("a named type", format!("type V = <{address}.Tier>\nfunction f(x: <V>) {{\n  return x\n}}\n")),
        ] {
            let found = refused(&body);
            if found != said {
                wrong.push(format!("{address}, as {place}: {found:?}"));
            }
        }
    }
    // A node's field and an extraction's borrow through one plain hop, which a binder and a WHERE do not change.
    for address in ["crm-[:Party]->", "crm-[:Owners]->"] {
        let node = format!("node Found {{\n  Got: <{address}.Tier>\n}}\n");
        let extracting = format!("{node}function main(t: <text>) {{\n  return extractOne([t], Found)?.Got\n}}\n");
        let argument = format!("function list() {{\n  x = members(<{address}.Tier>)\n  return x\n}}\n");
        for (place, body) in [("a node's field", node), ("an extraction's field", extracting), ("a type argument", argument)] {
            let found = refused(&body);
            if found != (vec!["MOV_BORROW_UNKNOWN_ROOT".to_string()], vec![several(address)]) {
                wrong.push(format!("{address}, as {place}: {found:?}"));
            }
        }
    }
    let bound = refused("node Found {\n  Got: <crm-[p:Party]->.Tier>\n}\n");
    if bound.0 != ["MOV_BORROW_UNKNOWN_ROOT"] {
        wrong.push(format!("a bound hop, as a node's field: {bound:?}"));
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    for address in ["crm-[:Company]->", "crm-[c:Company]->", "crm-[:Companies]->"] {
        let found = refused(&format!("s: <{address}.Tier> = \"A\"\nnode Found {{\n  Got: <crm-[:Companies]->.Tier>\n}}\n"));
        assert_eq!(found.0, Vec::<String>::new(), "{address}: {found:?}");
    }
}

/// A type only written to and a read type (or a collection) that show one
/// name: the name is the read one as a record type has it, and a borrowed
/// type, written with the same text, names the same record.
#[test]
fn a_borrowed_type_names_the_record_the_same_text_names_as_a_record_type() {
    let root = |name: &str| json!({ "fields": { "Body": "text" }, "requiredFields": [], "resultShape": { "externalId": "text" }, "displayName": name });
    let catalog = crm(json!({
        "positions": {
            "tblN": { "properties": { "Stage": { "kind": "enum", "options": ["Won", "Lost"] } }, "edges": {}, "displayName": "Deals" },
            "Memo": { "properties": { "Text": "text" }, "edges": {} }
        },
        "collections": { "Notes": { "target": "Memo" } },
        "writableRoots": { "wDeals": root("Deals"), "wNotes": root("Notes") }
    }));
    let checked_here = |body: &str| refusals_against(&catalog, CRM_PRELUDE, body);
    // A read type and a type only written to both show `Deals`; a collection `Notes` and a type only written to both show `Notes`.
    for (name, has, lacks) in [("Deals", "Stage", "Body"), ("Notes", "Text", "Body")] {
        let value = if has == "Stage" { "\"Won\"" } else { "\"x\"" };
        let record_has = checked_here(&format!("function f(p: <crm-[:{name}]->>) {{\n  return p.{has}\n}}\n"));
        assert_eq!(record_has.0, Vec::<String>::new(), "{name}: {record_has:?}");
        let record_lacks = checked_here(&format!("function f(p: <crm-[:{name}]->>) {{\n  return p.{lacks}\n}}\n"));
        assert_eq!(record_lacks.0, ["MOV_UNKNOWN_PROPERTY"], "{name}: {record_lacks:?}");
        let borrow_has = checked_here(&format!("s: <crm-[:{name}]->.{has}> = {value}\n"));
        assert_eq!(borrow_has.0, Vec::<String>::new(), "{name}: {borrow_has:?}");
        let borrow_lacks = checked_here(&format!("s: <crm-[:{name}]->.{lacks}> = \"x\"\n"));
        assert_eq!(borrow_lacks, (vec!["MOV_BORROW_UNKNOWN_FIELD".to_string()], vec![format!("'crm-[:{name}]->' has no field '{lacks}' — it has: {has}")]), "{name}");
    }
}

/// A declared node's own name, hopped off itself, is no record type
/// (`<Ops-[:Ops]->>` is refused), so no field's type is borrowed through it
/// either: the borrowed form follows the record form, and each names the
/// spelling with no hop. 0.18.1 refused the record type and accepted the
/// borrow (`<Ops-[:Ops]->.Name>`), which is the one narrow break here. A
/// nested node of the same name leaves both refused, naming both readings.
#[test]
fn a_declared_node_s_own_name_as_a_hop_is_no_record_type_and_no_borrow() {
    let declared = "node Ops {\n  Name: <text>\n}\n";
    let record = refusals(&format!("{declared}function f(p: <Ops-[:Ops]->>) {{\n  return 1\n}}\n"));
    assert_eq!(record, (vec!["MOV_SHAPE_HOP_RETIRED".to_string()], vec!["'Ops' is a declared node — it IS the record it describes, so there is nothing to hop to: write '<Ops>'".to_string()]));
    for (place, body) in [
        ("a typed variable", format!("{declared}s: <Ops-[:Ops]->.Name> = \"x\"\n")),
        ("a node's field", format!("{declared}node N {{\n  Got: <Ops-[:Ops]->.Name>\n}}\n")),
    ] {
        let borrow = refusals(&body);
        assert_eq!(borrow, (vec!["MOV_SHAPE_HOP_RETIRED".to_string()], vec!["'Ops' is a declared node — it IS the record it describes, so there is nothing to hop to: write '<Ops.Name>'".to_string()]), "{place}");
    }
    // The remedy the refusal names checks clean.
    let own = refusals(&format!("{declared}s: <Ops.Name> = \"x\"\nnode N {{\n  Got: <Ops.Name>\n}}\n"));
    assert_eq!(own.0, Vec::<String>::new(), "{own:?}");
    let twice = "node Ops {\n  Name: <text>\n  node Ops {\n    Name: <text>\n  }\n}\n";
    for body in ["s: <Ops-[:Ops]->.Name> = \"x\"\n", "function f(p: <Ops-[:Ops]->>) {\n  return 1\n}\n"] {
        let (codes, messages) = refusals(&format!("{twice}{body}"));
        assert_eq!(codes, ["MOV_SHAPE_HOP_RETIRED"], "{body}: {messages:?}");
        assert!(messages[0].starts_with("'Ops-[:Ops]->' reads two ways: 'Ops' itself, which 0.18.1 read it as, or its nested node 'Ops' — rename the nested node"), "{body}: {messages:?}");
    }
}

/// The type a borrowed field has at check is the type the run reads it as:
/// these rows are the engine's (`a_borrowed_field_is_read_off_the_type_its_hop_names_as_the_check_reads_it`),
/// each a hop's name, a field and what the field is, text or a choice of the
/// options listed. A read field is its read type, a write shape's field wins
/// over a read field of the same name, and a root collection's name is the
/// record it holds.
#[test]
fn a_borrowed_field_has_the_type_the_run_reads_it_as() {
    let root = |fields: serde_json::Value| json!({ "fields": fields, "requiredFields": [], "resultShape": { "externalId": "text" } });
    let catalog = crm(json!({
        "positions": {
            "Base": { "properties": { "Name": "text" }, "edges": {} },
            "tblB": {
                "properties": { "Stage": { "kind": "enum", "options": ["Won", "Lost"] }, "Tier": { "kind": "enum", "options": ["A", "B"] } },
                "edges": {},
                "displayName": "Deals"
            }
        },
        "collections": { "Bases": { "target": "Base" } },
        "writableRoots": { "tblB": root(json!({ "Stage": "text", "Note": "text" })), "Ops": root(json!({ "Note": "text" })) }
    }));
    let rows: [(&str, &str, Option<[&str; 2]>); 5] = [("Bases", "Name", None), ("Deals", "Stage", None), ("Deals", "Tier", Some(["A", "B"])), ("Deals", "Note", None), ("Ops", "Note", None)];
    let mut wrong = Vec::new();
    for (hop, field, options) in rows {
        let held = |value: &str| refusals_against(&catalog, CRM_PRELUDE, &format!("s: <crm-[:{hop}]->.{field}> = {value}\n")).0;
        // What a value the type takes, then one it refuses, are each held to.
        let (taken, refused) = match options {
            None => (held("\"x\""), held("1")),
            Some([first, _]) => (held(&format!("\"{first}\"")), held("\"C\"")),
        };
        let refusal = if options.is_none() { "MOV_BINDING_TYPE" } else { "MOV_ENUM_UNKNOWN_VALUE" };
        if !taken.is_empty() || refused != [refusal] {
            wrong.push(format!("{hop}.{field}: {taken:?} then {refused:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// An `IS` test of an alias whose type is a borrowed field says one thing,
/// whatever record the borrow is off: a field's type is no record to test,
/// said in the test's words, once. An alias whose borrow is itself refused
/// says only that refusal, once, at the alias.
#[test]
fn an_is_test_of_an_alias_of_a_borrowed_field_says_one_refusal_whatever_the_record() {
    let tested = |borrowed: &str| {
        checked_against(&written_deals(), PRELUDE, &format!("type A = <{borrowed}>\nfunction f(x: <pipeline-[:Deals]->>) {{\n  if (x is <A>) {{\n    return 1\n  }}\n  return 2\n}}\n"))
    };
    let is_no_record = "'A' names text, and IS tests what record a value is: a connection's ('<crm>'), one of its record types ('<crm-[:Company]->>') or a declared node ('<Deal>') — compare a value instead ('x == \"Seed\"')";
    for (row, borrowed) in [("a read type", "pipeline-[:Deals]->.Stage"), ("a type only written to", "pipeline-[:Ops]->.Note")] {
        let found = tested(borrowed);
        assert_eq!(codes(&found), ["MOV_UNKNOWN_TYPE_NAME"], "{row}: {found:#?}");
        assert_eq!(found[0].message, is_no_record, "{row}");
    }
    let refused = tested("pipeline-[:Nope]->.Stage");
    assert_eq!(codes(&refused), ["MOV_BORROW_UNKNOWN_ROOT"], "{refused:#?}");
    // The record types clean and the borrow's field step refuses: still one refusal, at the alias.
    let no_field = tested("pipeline-[:Deals]->.Nope");
    assert_eq!(codes(&no_field), ["MOV_BORROW_UNKNOWN_FIELD"], "{no_field:#?}");
    let several = checked_against(&parties(), CRM_PRELUDE, "type A = <crm-[:Party]->.Tier>\nfunction f(x: <crm-[:Company]->>) {\n  if (x is <A>) {\n    return 1\n  }\n  return 2\n}\n");
    assert_eq!(codes(&several), ["MOV_BORROW_UNKNOWN_ROOT"], "{several:#?}");
}

/// A field a borrow's record lacks is named with its address: as written in
/// a typed variable, and by its hops without the name a hop binds in a
/// node's field, where the name binds nothing.
#[test]
fn a_field_a_borrowed_record_lacks_is_refused_naming_its_address() {
    let refused = |body: &str| refusals_against(&parties(), CRM_PRELUDE, body);
    let unknown = |message: &str| (vec!["MOV_BORROW_UNKNOWN_FIELD".to_string()], vec![message.to_string()]);
    assert_eq!(refused("s: <crm-[d:Deals]->.Nope> = \"x\"\n"), unknown("'crm-[d:Deals]->' has no field 'Nope' — it has: Title"));
    assert_eq!(refused("node N {\n  X: <crm-[d:Deals]->.Nope>\n}\n"), unknown("'crm-[:Deals]->' has no field 'Nope' — it has: Title"));
}

/// A WHERE reads a record, and a type only written to has no field a program
/// can read: every field its WHERE reads is refused as a field a record lacks
/// is, once, whether or not a write has it. The plain hop and a hop that only
/// binds a name stay clean.
#[test]
fn a_where_on_a_type_only_written_to_reads_no_field() {
    let borrowing = |hop: &str| checked_against(&written_deals(), PRELUDE, &format!("s: <pipeline-[{hop}]->.Note> = \"x\"\n"));
    let read_type = borrowing("d:Deals WHERE d.Nope == \"x\"");
    assert_eq!(codes(&read_type), ["MOV_UNKNOWN_PROPERTY"], "{read_type:#?}");
    for field in ["Nope", "Note"] {
        let found = borrowing(&format!("o:Ops WHERE o.{field} == \"x\""));
        assert_eq!(codes(&found), ["MOV_UNKNOWN_PROPERTY"], "{field}: {found:#?}");
        assert!(found[0].message.contains(&format!("'{field}'")), "{field}: {found:#?}");
    }
    // A bare name reads no field of such a record either: it names nothing in scope, once.
    let bare = borrowing(":Ops WHERE Note == \"x\"");
    assert_eq!(codes(&bare), ["MOV_NAME_UNRESOLVED"], "{bare:#?}");
    for clean in [":Ops", "o:Ops"] {
        let found = borrowing(clean);
        assert_eq!(codes(&found), CLEAN, "{clean}: {found:#?}");
    }
}

/// No walk lands on a type only written to, so no two hop address ends on one.
#[test]
fn no_two_hop_address_ends_on_a_type_only_written_to() {
    let found = checked_against(&written_deals(), PRELUDE, "s: <pipeline-[b:Bases WHERE b.Name == \"Ops\"]->-[:Ops]->.Note> = \"x\"\n");
    assert_eq!(codes(&found), ["MOV_TRAVERSE_UNKNOWN_EDGE"], "{found:#?}");
}

/// The walk of a borrowed type is walked once, where the type is written,
/// however often the type is read: a walk that lands nowhere says the walk's
/// own refusal once and nothing about the field, and a field the table
/// lacks is said once.
#[test]
fn a_borrowed_type_s_walk_says_its_refusal_once() {
    let reading_twice = |borrowed: &str| checked(&format!("type A = <{borrowed}>\nfunction f(x: <A>) {{\n  return x\n}}\nfunction g(x: <A>) {{\n  y: <A> = x\n  return y\n}}\n"));
    let nowhere = reading_twice("pipeline-[:Bases]->-[:Deals]->.Amount");
    assert_eq!(codes(&nowhere), ["MOV_TRAVERSE_UNKNOWN_EDGE"], "{nowhere:#?}");
    let body = checked("function go() {\n  pipeline-[:Bases]->-[d:Deals]-> { x = 1 }\n}\n");
    assert_eq!(nowhere[0].message, body[0].message);
    let lacking = reading_twice(&format!("{OPS}.Stage"));
    assert_eq!(codes(&lacking), ["MOV_BORROW_UNKNOWN_FIELD"], "{lacking:#?}");
    let one_hop = reading_twice("pipeline-[:Bases]->.Nope");
    assert_eq!(codes(&one_hop), ["MOV_BORROW_UNKNOWN_FIELD"], "{one_hop:#?}");
    let unselected = reading_twice("pipeline-[b:Bases WHERE b.Name == \"Opz\"]->-[:Deals]->.Amount");
    assert_eq!(codes(&unselected), ["MOV_UNKNOWN_POSITION"], "{unselected:#?}");
}

/// A typed variable whose borrowed type is refused says why, and nothing
/// more: a value that fits no borrowed type is not then held to one.
#[test]
fn a_typed_variable_whose_borrow_is_refused_says_only_the_refusal() {
    let rows: [(&str, &[&str]); 4] = [
        ("pipeline_module-[:Bases]->.Name", &["MOV_BORROW_UNKNOWN_GRAPH"]),
        ("nobody-[:Deals]->.Stage", &["MOV_BORROW_UNKNOWN_GRAPH"]),
        ("pipeline-[:Nope]->.Stage", &["MOV_BORROW_UNKNOWN_ROOT"]),
        ("pipeline-[:Bases]->.Nope", &["MOV_BORROW_UNKNOWN_FIELD"]),
    ];
    let mut wrong = Vec::new();
    for (written, expected) in rows {
        let (codes, messages) = refusals(&format!("function read() {{\n  d: <{written}> = 5\n  return d\n}}\n"));
        if codes != expected.to_vec() {
            wrong.push(format!("{written}: {codes:?} {messages:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A function type's parameters are each a written type: one that cannot
/// be typed does not stop the next from being checked.
#[test]
fn a_function_type_checks_every_parameter_after_one_it_cannot_type() {
    let (codes, messages) = refusals("type L = <text[]>\nfunction apply(f: <(a: <nobody-[:Deals]->>, b: <L | null>) => <text>>) {\n  return 1\n}\n");
    assert_eq!(codes, ["MOV_LIST_NEVER_ABSENT", "MOV_NAME_UNRESOLVED"], "{messages:?}");
}

/// A `#` hop in a type test is refused as a parameter's is, codes and words.
#[test]
fn a_type_test_s_meta_hop_is_refused_as_a_parameter_s_is() {
    let parameter = refusals("function take(d: <pipeline-[:#members]->>) {\n  return 1\n}\n");
    assert_eq!(parameter.0, ["MOV_META_HOP_RETIRED"], "{parameter:?}");
    let tested = refusals(&format!("function read(d: <{OPS}>) {{\n  if (d is <pipeline-[:#members]->>) {{\n    return 1\n  }}\n  return 2\n}}\n"));
    assert_eq!(tested, parameter);
}

/// An alias is its type written in place, refused once where it is
/// declared: a type test through it says no more than a parameter does.
#[test]
fn a_type_test_through_an_alias_of_the_adapter_is_refused_once_at_the_alias() {
    let alias = "type V = <pipeline_module-[:Bases]->>\n";
    let parameter = refusals(&format!("{alias}function take(d: <V>) {{\n  return 1\n}}\n"));
    assert_eq!(parameter.0, ["MOV_ADAPTER_NOT_CONSTRUCTED"], "{parameter:?}");
    let tested = refusals(&format!("{alias}function read(d: <{OPS}>) {{\n  if (d is <V>) {{\n    return 1\n  }}\n  return 2\n}}\n"));
    assert_eq!(tested, parameter);
}

/// One bad written type, at every place a type is written: the diagnostics
/// are the parameter's whichever place holds it, counts included. The
/// expected codes are stated too, so a step lost from the one sequence fails
/// every place at once rather than leaving them equal and wrong.
#[test]
fn every_place_a_type_is_written_gets_a_parameter_s_refusals() {
    let rows: [(&str, &str, &[&str]); 9] = [
        ("a walk that lands nowhere", "pipeline-[:Bases]->-[:Deals]->", &["MOV_TRAVERSE_UNKNOWN_EDGE"]),
        ("a one hop WHERE reading a field the record lacks", "pipeline-[b:Bases WHERE b.Nope == \"x\"]->", &["MOV_UNKNOWN_PROPERTY"]),
        ("a one hop type rooted at a record, by an edge it lacks", "bases-[:Nope]->", &["MOV_TRAVERSE_UNKNOWN_EDGE"]),
        ("a connection nothing names", "nobody-[:Deals]->", &["MOV_NAME_UNRESOLVED"]),
        ("a one hop type the connection does not have", "pipeline-[:Nope]->", &["MOV_UNKNOWN_POSITION"]),
        ("the adapter's name", "pipeline_module-[:Bases]->", &["MOV_ADAPTER_NOT_CONSTRUCTED"]),
        ("a WHERE that reads a top level name", "pipeline-[b:Bases WHERE b.Name == base]->-[:Deals]->", &["MOV_TYPE_WHERE_NOT_LITERAL"]),
        ("a record of values naming no type", "{ a: Nope }", &["MOV_UNKNOWN_TYPE_NAME"]),
        ("a union with one bad member", "pipeline-[b:Bases WHERE b.Name == \"Ops\"]->-[:Deals]-> | pipeline-[:Bases]->-[:Deals]->", &["MOV_TRAVERSE_UNKNOWN_EDGE"]),
    ];
    // Where a place may not hold a row's type at all, it says so in its own
    // words; these cells are each place's stated difference.
    let not_tested = "an IS test tests one record type, so a union or a record of values is no test (written as an IS test of each member, or of a field)";
    let not_an_edge = "a node literal's edge lands on records of one address or one declared node, so a union or a record of values is no edge's type (written as an entry of each, or as a value entry)";
    let one_key_type = "a record type's key holds one type, and the parser reads a `|` after it as a `| null` (a union of records is written as a list's element)";
    let differs: [(&str, &str, &[&str], &str); 5] = [
        ("a record type's key", "a union with one bad member", &["parse"], one_key_type),
        ("an IS test", "a record of values naming no type", &["MOV_EXPR_PARSE"], not_tested),
        ("an IS test", "a union with one bad member", &["MOV_EXPR_PARSE"], not_tested),
        ("a node literal's edge", "a record of values naming no type", &["parse"], not_an_edge),
        ("a node literal's edge", "a union with one bad member", &["parse"], not_an_edge),
    ];
    let mut wrong = Vec::new();
    for (row, written, expected) in rows {
        // `bases` holds records, for a type rooted at one rather than at the connection.
        let prefix = "base = \"Ops\"\nbases = pipeline-[:Bases]->";
        let places = [
            ("a parameter", format!("{prefix}\nfunction take(d: <{written}>) {{\n  return 1\n}}\n")),
            ("a return", format!("{prefix}\nfunction make(t: <text>): <{written}> {{\n  return t\n}}\n")),
            ("a closure's return", format!("{prefix}\nfunction read() {{\n  make = (t: <text>): <{written}> => t\n  return make(\"a\")\n}}\n")),
            ("a closure's parameter", format!("{prefix}\nfunction read() {{\n  take = (d: <{written}>) => 1\n  return take\n}}\n")),
            ("a typed variable", format!("{prefix}\nfunction read(t: <text>) {{\n  d: <{written}> = t\n  return 1\n}}\n")),
            ("a list of records", format!("{prefix}\nfunction take(ds: <({written})[]>) {{\n  return 1\n}}\n")),
            ("a function type's parameter", format!("{prefix}\nfunction apply(f: <(d: <{written}>) => <text>>) {{\n  return 1\n}}\n")),
            ("a function type's return", format!("{prefix}\nfunction apply(f: <(t: <text>) => <{written}>>) {{\n  return 1\n}}\n")),
            ("a named type", format!("{prefix}\ntype V = <{written}>\n")),
            ("an IS test", format!("{prefix}\nfunction read(d: <{OPS}>) {{\n  if (d is <{written}>) {{\n    return 1\n  }}\n  return 2\n}}\n")),
            ("a record type's key", format!("{prefix}\nfunction take(r: <{{ d: {written} }}>) {{\n  return 1\n}}\n")),
            ("a node literal's edge", format!("{prefix}\nfunction read() {{\n  n = node {{ Deals: <{written}> }}\n  return n\n}}\n")),
        ];
        let mut parameter_messages = None;
        for (place, body) in &places {
            let (codes, messages) = refusals(body);
            let parameter_messages = parameter_messages.get_or_insert_with(|| messages.clone());
            let same = match differs.iter().find(|(at, of, _, _)| at == place && *of == row) {
                Some((_, _, stated, _)) => codes == stated.to_vec(),
                None => codes == expected.to_vec() && *parameter_messages == messages,
            };
            if !same {
                wrong.push(format!("{row}, as {place}: {codes:?} {messages:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
