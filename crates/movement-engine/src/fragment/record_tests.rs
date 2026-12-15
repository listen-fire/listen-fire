//! Records handed to a piece: the descriptor a fire writes for one, read
//! through its module, judged against the name's type.

use std::rc::Rc;

use movement_parser::ast::Loc;
use serde_json::Value as Json;

use super::fixture::{self, Billing};
use super::values::{Connections, argument_descriptor};
use super::*;
use crate::bindings::Binding;
use crate::embed::test_time::block_on;
use crate::js::Js;

const NOW: &str = "2026-12-15T12:00:00.000Z";

fn piece(kind: PieceKind, text: &str) -> Piece<'_> {
    Piece { kind, text, origin: Loc { line: 1, col: 1 }, expected: None }
}

fn names(named: &[(&str, &str)]) -> FragmentScope {
    FragmentScope { names: named.iter().map(|(name, ty)| ScopeName::new(*name, *ty)).collect(), ..fixture::scope() }
}

fn num(n: f64) -> FragmentValue {
    FragmentValue::Data(Data::Number(n))
}

fn record(id: &str) -> FragmentRecord {
    FragmentRecord { connection: "billing".into(), record_type: "Invoice".into(), id: id.into(), fields: Vec::new() }
}

fn invoice(id: &str, total: f64) -> FragmentValue {
    FragmentValue::Record(FragmentRecord { fields: vec![("Total".into(), Data::Number(total))], ..record(id) })
}

fn connections() -> Connections {
    Connections::of(&fixture::scope())
}

/// The invoice as a run holds one it read from the billing connection.
fn landed_invoice(id: &str, total: f64) -> Binding {
    let connections = connections();
    let Ok(graph) = connections.instance("billing") else { panic!("the billing connection reads") };
    let read = Rc::new(crate::traverse::Read {
        instance: crate::host::Instance { id: "b".into(), methods: Rc::new(Vec::new()) },
        adapter_type: graph.adapter_slug.clone(),
        graph: Rc::new(graph.clone()),
        start_surface_type: None,
        incoming: false,
        edge_properties: false,
        streams: false,
        raw: false,
    });
    let data = crate::env::object_of(vec![("Total", Js::Number(total))]);
    let position = crate::bindings::Position::stable(&graph.adapter_slug, Some("Invoice".into()), id.into(), data).to_js();
    Binding::Landed(Rc::new(crate::bindings::Landed::new(position, None, read)))
}

fn fired(binding: &Binding) -> Json {
    crate::run::with_bare_run("", |run| crate::env::encode_plain(&crate::park::serialize_standing_alone(run, binding).expect("the binding writes")))
}

fn run_named(text: &str, scope: &FragmentScope, values: Vec<(&str, FragmentValue)>, kind: PieceKind) -> (FragmentRun, Billing) {
    let input = FragmentRunInput { piece: piece(kind, text), scope, values: values.into_iter().map(|(name, value)| (name.to_string(), value)).collect(), now: NOW.into(), limits: FragmentLimits::default() };
    let mut billing = Billing::default();
    let outcome = block_on(run_fragment(&mut Hosts::new().adapters(&mut billing), &input));
    (outcome, billing)
}

/// `text` with `invoice` a billing invoice, given `value`.
fn run_record(text: &str, value: FragmentValue) -> (FragmentRun, Billing) {
    run_named(text, &names(&[("invoice", "<billing-[:Invoice]->>")]), vec![("invoice", value)], PieceKind::Expression)
}

fn value_of(outcome: FragmentRun) -> Data {
    match outcome {
        FragmentRun::Finished(FragmentResult { value: FragmentReturn::Value(value), .. }) => value,
        other => panic!("no value: {other:?}"),
    }
}

fn counts_documents(documents: &[&str]) -> Data {
    let scope = names(&[("invoice", "<billing-[:Invoice]->>")]);
    let input = FragmentRunInput {
        piece: piece(PieceKind::Expression, "count(invoice-[:Documents]->) > 0"),
        scope: &scope,
        values: vec![("invoice".into(), invoice("inv_1", 1.0))],
        now: NOW.into(),
        limits: FragmentLimits::default(),
    };
    let mut billing = Billing::default();
    billing.documents.insert("inv_1".into(), documents.iter().map(|name| name.to_string()).collect());
    value_of(block_on(run_fragment(&mut Hosts::new().adapters(&mut billing), &input)))
}

fn spelled(text: &str, scope: &FragmentScope) -> Option<String> {
    let checked = check_fragment(&piece(PieceKind::Expression, text), scope).unwrap();
    assert!(checked.diagnostics.is_empty(), "{text}: {:?}", checked.diagnostics);
    checked.result_type
}

fn records_scope() -> FragmentScope {
    names(&[("i", "<billing-[:Invoice]->>"), ("d", "<billing-[:Document]->>"), ("m", "<billing-[:Invoice]-> | null>"), ("b", "<boolean>")])
}

/// `spelled` given back as a name's type, the stricter of the two ways back:
/// an expected list type is not judged by name.
fn reads_back_as_a_name(spelled: &str) {
    let scope = names(&[("z", spelled)]);
    let checked = check_fragment(&piece(PieceKind::Expression, "z"), &scope).unwrap();
    assert!(checked.diagnostics.is_empty(), "{spelled}: {:?}", checked.diagnostics);
    assert_eq!(checked.result_type.as_deref(), Some(spelled));
}

#[test]
fn a_record_is_written_as_the_descriptor_a_fire_writes() {
    let built = argument_descriptor(&invoice("inv_1", 120.0), &connections()).unwrap();
    assert_eq!(built, fired(&landed_invoice("inv_1", 120.0)));
}

#[test]
fn a_list_holding_a_record_is_written_as_a_fire_writes_it() {
    let built = argument_descriptor(&FragmentValue::List(vec![invoice("inv_1", 1.0), num(2.0)]), &connections()).unwrap();
    let held = Js::array(vec![crate::record::held(landed_invoice("inv_1", 1.0)), Js::Number(2.0)]);
    let value = Binding::Value(crate::env::ValueBinding { value: held, trail: None, many: false });
    assert_eq!(built, fired(&value));
}

#[test]
fn a_list_holding_no_record_is_written_as_a_plain_list() {
    let built = argument_descriptor(&FragmentValue::List(vec![num(1.0), num(2.0)]), &connections()).unwrap();
    assert_eq!(built, argument_descriptor(&FragmentValue::Data(Data::List(vec![Data::Number(1.0), Data::Number(2.0)])), &connections()).unwrap());
}

#[test]
fn a_record_reads_its_fields_through_its_module() {
    let (outcome, billing) = run_record("invoice.Total > 100", invoice("inv_1", 120.0));
    assert!(matches!(outcome, FragmentRun::Finished(FragmentResult { value: FragmentReturn::Value(Data::Bool(true)), .. })), "{outcome:?}");
    assert!(billing.calls.iter().any(|c| c == "getFieldValue"), "{:?}", billing.calls);
}

#[test]
fn a_field_the_caller_did_not_supply_is_what_the_module_answers() {
    assert_eq!(value_of(run_record("invoice.Status", invoice("inv_1", 1.0)).0), Data::Null);
}

#[test]
fn the_design_example_counts_an_invoices_documents() {
    assert_eq!(counts_documents(&["a.pdf", "b.pdf"]), Data::Bool(true));
    assert_eq!(counts_documents(&[]), Data::Bool(false));
}

#[test]
fn a_record_of_another_type_misfits() {
    let document = FragmentValue::Record(FragmentRecord { record_type: "Document".into(), ..record("d1") });
    let (outcome, billing) = run_record("1", document);
    assert!(matches!(outcome, FragmentRun::Refused(FragmentRefusal::ValueMisfit(_))), "{outcome:?}");
    assert!(billing.calls.is_empty());
}

#[test]
fn a_record_of_a_connection_not_in_scope_is_refused() {
    let elsewhere = FragmentValue::Record(FragmentRecord { connection: "crm".into(), ..record("x") });
    let outcome = run_record("1", elsewhere).0;
    assert!(matches!(&outcome, FragmentRun::Refused(FragmentRefusal::UnsupportedValue { name, .. }) if name == "invoice"), "{outcome:?}");
}

#[test]
fn a_record_whose_fields_hold_a_file_is_refused() {
    let filed = FragmentValue::Record(FragmentRecord { fields: vec![("Total".into(), Data::File(crate::embed::FileRef { id: 1, descriptor: None }))], ..record("x") });
    assert!(matches!(run_record("1", filed).0, FragmentRun::Refused(FragmentRefusal::UnsupportedValue { .. })));
}

#[test]
fn a_write_through_a_record_is_reported() {
    let scope = names(&[("invoice", "<billing-[:Invoice]->>")]);
    let (outcome, _) = run_named("write invoice { Status: \"sent\" }", &scope, vec![("invoice", invoice("inv_1", 1.0))], PieceKind::Block);
    let FragmentRun::Finished(result) = outcome else { panic!("{outcome:?}") };
    assert_eq!(result.writes.len(), 1, "{:?}", result.writes);
}

#[test]
fn a_union_of_records_is_spelled_as_their_walks_and_reads_back() {
    let union = spelled("b ? i : d", &records_scope()).unwrap();
    assert_eq!(union, "<billing-[:Invoice]-> | billing-[:Document]->>");
    reads_back_as_a_name(&union);
    let maybe = spelled("b ? m : d", &records_scope()).unwrap();
    assert_eq!(maybe, "<billing-[:Invoice]-> | billing-[:Document]-> | null>");
    reads_back_as_a_name(&maybe);
}

// A list of lists of records, a tuple, and a record beside a value have no
// form the type grammar reads back, so they say nothing rather than a wrong type.
#[test]
fn a_record_beside_a_value_or_in_a_list_of_lists_still_has_no_spelled_type() {
    let scope = names(&[("i", "<billing-[:Invoice]->>"), ("d", "<billing-[:Document]->>"), ("b", "<boolean>")]);
    for text in ["[[i]]", "b ? i : 1"] {
        assert_eq!(spelled(text, &scope), None, "{text}");
    }
}

#[test]
fn a_list_of_records_has_a_spelled_type_that_reads_back() {
    for (text, spelled_as) in [
        ("[i]", "<billing-[:Invoice]->[]>"),
        ("[i, i]", "<billing-[:Invoice]->[]>"),
        ("i-[:Documents]->", "<billing-[:Document]->[]>"),
        ("{ a: [i] }", "<{ a: billing-[:Invoice]->[] }>"),
        ("[i, null]", "<(billing-[:Invoice]-> | null)[]>"),
        ("[i, d]", "<(billing-[:Invoice]-> | billing-[:Document]->)[]>"),
    ] {
        assert_eq!(spelled(text, &records_scope()).as_deref(), Some(spelled_as), "{text}");
        reads_back_as_a_name(spelled_as);
        let expected = Piece { expected: Some(spelled_as.into()), ..piece(PieceKind::Expression, text) };
        let again = check_fragment(&expected, &records_scope()).unwrap();
        assert!(again.diagnostics.is_empty(), "{spelled_as}: {:?}", again.diagnostics);
    }
}

#[test]
fn a_list_of_records_is_supplied_as_a_value() {
    let scope = names(&[("invoices", "<billing-[:Invoice]->[]>")]);
    let (outcome, _) = run_named("Number.sum(invoices.Total)", &scope, vec![("invoices", FragmentValue::List(vec![invoice("a", 1.0), invoice("b", 2.0)]))], PieceKind::Expression);
    assert_eq!(value_of(outcome), Data::Number(3.0));
}

// What a record's key holds, read back as a name's type, then run.
#[test]
fn a_key_holding_a_record_has_a_pinned_spelling() {
    let found = spelled("{ a: i }", &records_scope());
    assert_eq!(found.as_deref(), Some("<{ a: billing-[:Invoice]-> }>"));
    reads_back_as_a_name(found.as_deref().unwrap());
}

// A list of records is judged as a fire's argument is, member by member.
#[test]
fn a_list_of_records_fits_a_list_of_its_type() {
    let scope = names(&[("invoices", "<billing-[:Invoice]->[]>")]);
    let (outcome, billing) = run_named("count(invoices.Total)", &scope, vec![("invoices", FragmentValue::List(vec![invoice("a", 1.0), invoice("b", 2.0)]))], PieceKind::Expression);
    assert_eq!(value_of(outcome), Data::Number(2.0));
    assert_eq!(billing.calls.iter().filter(|c| *c == "getFieldValue").count(), 2, "{:?}", billing.calls);
}

#[test]
fn a_list_of_records_is_refused_where_the_name_s_type_takes_none() {
    for written in ["<json[]>", "<billing-[:Invoice]->>", "<billing-[:Document]->[]>"] {
        let scope = names(&[("invoices", written)]);
        let (outcome, billing) = run_named("1", &scope, vec![("invoices", FragmentValue::List(vec![invoice("a", 1.0), invoice("b", 2.0)]))], PieceKind::Expression);
        assert!(matches!(outcome, FragmentRun::Refused(FragmentRefusal::ValueMisfit(_))), "{written}: {outcome:?}");
        assert!(billing.calls.is_empty());
    }
}
