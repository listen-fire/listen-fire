use std::future::Future;
use std::task::{Context, Poll, Waker};

use listen_fire::engine::embed::{Data, FireAnswer, FireRequest, HostFuture, Hosts, Runs, ready};
use listen_fire::engine::embed::{Catalog, LANGUAGE_VERSION};
use listen_fire::fragment::{
    FragmentLimits, FragmentRecord, FragmentRun, FragmentRunInput, FragmentScope, FragmentValue, Piece, PieceKind, ScopeConnection, ScopeName, check_fragment, parse_expression_at, run_fragment,
};
use listen_fire::parser::ast::Loc;
use rust_fragments_example::billing::{self, Billing};
use rust_fragments_example::{Machine, Session, check_machine, read_machine};

/// Every host here answers from memory, so one poll finishes a run; a host
/// that answered over the network would hand the run to its own executor.
fn block_on<F: Future>(future: F) -> F::Output {
    let future = std::pin::pin!(future);
    match future.poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("a host answered later than now"),
    }
}

const HEADER: &str = "subject invoice: <billing-[:Invoice]->>\nconnect billing = connect `@acme/billing` using acme_billing\n";
const NOTIFY: &str = "function notify(i: <billing-[:Invoice]->>) {\n  write i { Status: \"sent\" }\n}\n";

fn machine(body: &str) -> Machine {
    read_machine(&format!("{HEADER}{body}")).expect("the machine reads")
}

fn with_condition(condition: &str) -> Machine {
    machine(&format!("when draft: {condition} -> ready\n"))
}

fn invoice(id: &str) -> FragmentRecord {
    FragmentRecord { connection: "billing".into(), record_type: "Invoice".into(), id: id.into(), fields: vec![("Total".into(), Data::Number(120.0))] }
}

fn step(machine: &Machine, documents: &[&str]) -> Option<String> {
    let mut module = Billing::default();
    module.documents.insert("inv_1".into(), documents.iter().map(|name| name.to_string()).collect());
    let mut session = Session::new(machine, &billing::catalog(), Hosts::new().adapters(&mut module));
    block_on(session.step("draft", &invoice("inv_1"))).expect("the step runs")
}

#[test]
fn a_syntax_error_lands_on_the_outer_line_and_column() {
    let condition = "count(invoice-[:Documents]-> > 0";
    let errors = read_machine(&format!("{HEADER}when draft: {condition} -> ready\n")).unwrap_err();
    let alone = parse_expression_at(condition, Loc { line: 1, col: 1 }).unwrap_err();
    assert_eq!((errors[0].line, errors[0].column, errors[0].code.as_str()), (3, alone.loc.col + "when draft: ".len(), alone.code()));
}

#[test]
fn a_condition_is_checked_against_boolean_and_the_error_lands_in_it() {
    let errors = check_machine(&with_condition("invoice.Total + 1"), &billing::catalog());
    assert_eq!(errors[0].code, "MOV_RETURN_TYPE");
    assert_eq!(errors[0].line, 3);
}

#[test]
fn a_condition_may_read_but_not_write() {
    let reads = with_condition("exists(billing-[:Invoices]->)");
    assert!(check_machine(&reads, &billing::catalog()).is_empty());
    // `mark` writes `invoice` and returns true: it checks as a boolean, but it is not a condition.
    let companion = "function mark(i: <billing-[:Invoice]->>) {\n  write i { Status: \"sent\" }\n  return true\n}\n";
    let writes = machine(&format!("when draft: mark(invoice) -> ready\nfunctions:\n{companion}"));
    assert_eq!(check_machine(&writes, &billing::catalog())[0].code, "EXAMPLE_CONDITION_WRITES");
}

#[test]
fn an_error_in_the_functions_section_lands_on_its_line_in_the_file() {
    let broken = machine("when draft: ok(invoice) -> ready\nfunctions:\nfunction ok(i: <billing-[:Invoice]->>) {\n  return i.Missing\n}\n");
    let errors = check_machine(&broken, &billing::catalog());
    assert_eq!(errors[0].line, 6, "{errors:?}");
}

#[test]
fn an_error_in_a_connection_lands_on_its_line_and_column_in_the_file() {
    let broken = read_machine("subject invoice: <billing-[:Invoice]->>\nconnect billing = connect `@acme/nope` using acme_billing\nwhen draft: true -> ready\n").unwrap();
    let errors = check_machine(&broken, &billing::catalog());
    assert!(errors.iter().any(|e| e.line == 2 && e.column >= "connect billing = ".len() + 1), "{errors:?}");
}

#[test]
fn a_condition_over_a_plain_subject_steps_without_an_executor() {
    let machine = read_machine("subject n: <number>\nwhen draft: n > 0 -> ready\n").unwrap();
    assert_eq!(machine.step_now(&billing::catalog(), "draft", FragmentValue::Data(Data::Number(3.0))), Ok(Some("ready".into())));
}

#[test]
fn a_condition_that_reads_needs_a_session() {
    let machine = with_condition("count(invoice-[:Documents]->) > 0");
    let refused = machine.step_now(&billing::catalog(), "draft", FragmentValue::Record(invoice("inv_1"))).unwrap_err();
    assert_eq!(refused.code, "FRAGMENT_NEEDS_HOSTS");
}

#[test]
fn the_invoice_with_documents_moves_to_ready() {
    let machine = with_condition("count(invoice-[:Documents]->) > 0");
    assert_eq!(step(&machine, &["a.pdf"]), Some("ready".into()));
    assert_eq!(step(&machine, &[]), None);
}

#[test]
fn a_condition_reads_a_field_the_invoice_travelled_with() {
    assert_eq!(step(&with_condition("invoice.Total > 100"), &[]), Some("ready".into()));
}

#[test]
fn an_effect_writes_through_the_record_and_the_write_comes_back() {
    let machine = machine("effect ready: write invoice { Status: \"sent\" }\n");
    let mut module = Billing::default();
    let mut session = Session::new(&machine, &billing::catalog(), Hosts::new().adapters(&mut module));
    let writes = block_on(session.enter("ready", &invoice("inv_1"))).unwrap();
    assert_eq!(writes.len(), 1, "{writes:?}");
}

#[test]
fn a_piece_that_waits_is_refused() {
    let machine = machine("effect ready: await sleep(1h)\n");
    let errors = check_machine(&machine, &billing::catalog());
    assert_eq!(errors[0].code, "EXAMPLE_EFFECT_WAITS");
    let mut module = Billing::default();
    let mut session = Session::new(&machine, &billing::catalog(), Hosts::new().adapters(&mut module));
    assert_eq!(block_on(session.enter("ready", &invoice("inv_1"))).unwrap_err().code, "FRAGMENT_WAITS");
    assert!(module.calls.is_empty());
}

#[test]
fn a_run_that_reaches_the_module_call_ceiling_is_stopped() {
    let twice = "count(billing-[:Invoices]->) + count(billing-[:Invoices]->) > 0";
    let machine = with_condition(twice);
    let mut module = Billing::default();
    let mut session = Session::new(&machine, &billing::catalog(), Hosts::new().adapters(&mut module));
    session.limits = FragmentLimits { module_calls: Some(1), deadline: None };
    assert_eq!(block_on(session.step("draft", &invoice("inv_1"))).unwrap_err().code, "FRAGMENT_LIMIT_REACHED");
    assert_eq!(module.calls.len(), 1);
}

/// What starts the runs a `fire` asks for. A real host would queue them.
#[derive(Default)]
struct Queue {
    started: Vec<FireRequest>,
}

impl Runs for Queue {
    fn fire(&mut self, fire: FireRequest) -> HostFuture<FireAnswer> {
        self.started.push(fire);
        ready(Ok(FireAnswer::Started(format!("run_{}", self.started.len()))))
    }
}

#[test]
fn a_fire_goes_through_the_hook_with_its_function_and_the_record() {
    let machine = machine(&format!("effect ready: fire notify(invoice)\nfunctions:\n{NOTIFY}"));
    let mut module = Billing::default();
    let mut queue = Queue::default();
    let mut session = Session::new(&machine, &billing::catalog(), Hosts::new().adapters(&mut module).runs(&mut queue));
    block_on(session.enter("ready", &invoice("inv_1"))).unwrap();
    assert_eq!((queue.started[0].function.as_str(), queue.started[0].args.len()), ("notify", 1));
}

#[test]
fn a_fire_without_the_hook_is_refused() {
    let machine = machine(&format!("effect ready: fire notify(invoice)\nfunctions:\n{NOTIFY}"));
    let mut module = Billing::default();
    let mut session = Session::new(&machine, &billing::catalog(), Hosts::new().adapters(&mut module));
    assert_eq!(block_on(session.enter("ready", &invoice("inv_1"))).unwrap_err().code, "FRAGMENT_FIRES_WITHOUT_HOOK");
}

fn billing_scope(catalog: &Catalog, names: Vec<ScopeName>) -> FragmentScope {
    FragmentScope {
        language_version: LANGUAGE_VERSION.to_string(),
        catalog: catalog.clone(),
        connections: vec![ScopeConnection::new("billing", "connect `@acme/billing` using acme_billing")],
        names,
        companion: None,
    }
}

#[test]
fn a_list_of_invoices_is_named_supplied_and_returned() {
    let catalog = billing::catalog();
    let origin = Loc { line: 1, col: 1 };
    // The type a check returns for `[invoice]` is the text a name takes back.
    let one = billing_scope(&catalog, vec![ScopeName::new("invoice", "<billing-[:Invoice]->>")]);
    let piece = Piece { kind: PieceKind::Expression, text: "[invoice]", origin, expected: None };
    let returned = check_fragment(&piece, &one).unwrap().result_type.expect("a list of records is spelled");
    assert_eq!(returned, "<billing-[:Invoice]->[]>");

    let many = billing_scope(&catalog, vec![ScopeName::new("invoices", returned)]);
    let piece = Piece { kind: PieceKind::Expression, text: "Number.sum(invoices.Total)", origin, expected: Some("<number>".into()) };
    assert!(check_fragment(&piece, &many).unwrap().diagnostics.is_empty());
    let invoices = FragmentValue::List(vec![FragmentValue::Record(invoice("inv_1")), FragmentValue::Record(invoice("inv_2"))]);
    let input = FragmentRunInput { piece, scope: &many, values: vec![("invoices".into(), invoices)], now: "2026-12-15T12:00:00.000Z".into(), limits: FragmentLimits::default() };
    let mut module = Billing::default();
    let FragmentRun::Finished(done) = block_on(run_fragment(&mut Hosts::new().adapters(&mut module), &input)) else { panic!("the piece finishes") };
    assert_eq!(done.value.as_data(), Some(&Data::Number(240.0)));
}
