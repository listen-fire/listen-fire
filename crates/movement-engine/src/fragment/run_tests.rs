//! A piece run inside its generated program: plain values in, a value and
//! the writes out, refused before it starts where it cannot run.

use std::future::Future;
use std::task::{Context, Poll, Waker};
use std::time::Instant;

use movement_parser::ast::Loc;

use super::fixture::{self, Billing};
use super::*;
use crate::embed::test_time::block_on;
use crate::embed::{FileRef, Hosts};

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

fn run_input<'a>(piece: Piece<'a>, scope: &'a FragmentScope, values: Vec<(&str, FragmentValue)>, limits: FragmentLimits) -> FragmentRunInput<'a> {
    FragmentRunInput { piece, scope, values: values.into_iter().map(|(name, value)| (name.to_string(), value)).collect(), now: NOW.into(), limits }
}

/// `text` with `n` a number, given 3, against the billing module.
fn run_with_billing(kind: PieceKind, text: &str) -> (FragmentRun, Billing) {
    run_limited(kind, text, FragmentLimits::default())
}

fn run_limited(kind: PieceKind, text: &str, limits: FragmentLimits) -> (FragmentRun, Billing) {
    let scope = names(&[("n", "<number>")]);
    let input = run_input(piece(kind, text), &scope, vec![("n", num(3.0))], limits);
    let mut billing = Billing::default();
    let outcome = block_on(run_fragment(&mut Hosts::new().adapters(&mut billing), &input));
    (outcome, billing)
}

fn run(kind: PieceKind, text: &str) -> FragmentRun {
    run_with_billing(kind, text).0
}

fn finished(kind: PieceKind, text: &str) -> FragmentResult {
    match run(kind, text) {
        FragmentRun::Finished(result) => result,
        other => panic!("not finished: {other:?}"),
    }
}

fn run_with_companion(text: &str, companion: &str) -> FragmentRun {
    let scope = FragmentScope { companion: Some(ScopeCompanion::new(companion)), ..names(&[("n", "<number>")]) };
    let input = run_input(piece(PieceKind::Block, text), &scope, vec![("n", num(3.0))], FragmentLimits::default());
    block_on(run_fragment(&mut Hosts::new(), &input))
}

fn run_values(values: Vec<(&str, FragmentValue)>) -> FragmentRun {
    let scope = names(&[("n", "<number>")]);
    let input = run_input(piece(PieceKind::Expression, "n > 0"), &scope, values, FragmentLimits::default());
    block_on(run_fragment(&mut Hosts::new(), &input))
}

#[test]
fn a_pure_expression_returns_a_boolean_on_the_first_poll() {
    let scope = names(&[("n", "<number>")]);
    let input = run_input(piece(PieceKind::Expression, "n > 0"), &scope, vec![("n", num(3.0))], FragmentLimits::default());
    let mut hosts = Hosts::new();
    let run = std::pin::pin!(run_fragment(&mut hosts, &input));
    let Poll::Ready(FragmentRun::Finished(result)) = run.poll(&mut Context::from_waker(Waker::noop())) else { panic!("not finished on the first poll") };
    assert_eq!(result.value, FragmentReturn::Value(Data::Bool(true)));
    assert!(result.writes.is_empty());
}

#[test]
fn a_block_returns_what_it_returns_and_nothing_without_a_return() {
    assert_eq!(finished(PieceKind::Block, "x = n * 2\nreturn x").value, FragmentReturn::Value(Data::Number(6.0)));
    assert_eq!(finished(PieceKind::Block, "x = n * 2").value, FragmentReturn::Nothing);
}

#[test]
fn a_piece_that_does_not_check_is_refused_with_placed_diagnostics() {
    let FragmentRun::Refused(FragmentRefusal::DoesNotCheck(found)) = run(PieceKind::Expression, "nope") else { panic!() };
    assert!(matches!(found[0].place, FragmentPlace::Piece(_)));
}

#[test]
fn a_piece_that_waits_is_refused_before_any_host_is_asked() {
    let (outcome, billing) = run_with_billing(PieceKind::Block, "await sleep(1h)\nreturn 1");
    assert!(matches!(outcome, FragmentRun::Refused(FragmentRefusal::Suspends)), "{outcome:?}");
    assert!(billing.calls.is_empty());
}

#[test]
fn a_piece_that_fires_is_refused_without_a_hook() {
    let outcome = run_with_companion("fire notify(n)", "function notify(x: <number>) {\n  return x\n}\n");
    assert!(matches!(outcome, FragmentRun::Refused(FragmentRefusal::FiresWithoutHook)), "{outcome:?}");
}

#[test]
fn values_are_one_per_name_and_fit_their_types() {
    assert!(matches!(run_values(vec![]), FragmentRun::Refused(FragmentRefusal::MissingValue(n)) if n == "n"));
    assert!(matches!(run_values(vec![("n", num(1.0)), ("m", num(2.0))]), FragmentRun::Refused(FragmentRefusal::UnknownValue(m)) if m == "m"));
    assert!(matches!(run_values(vec![("n", FragmentValue::Data(Data::text("x")))]), FragmentRun::Refused(FragmentRefusal::ValueMisfit(_))));
    let file = FragmentValue::Data(Data::File(FileRef { id: 1, descriptor: None }));
    assert!(matches!(run_values(vec![("n", file)]), FragmentRun::Refused(FragmentRefusal::UnsupportedValue { .. })));
}

// One collection read is one module call, so the piece reads twice to pass a ceiling of one.
#[test]
fn the_module_call_ceiling_stops_the_run_naming_it() {
    let twice = "count(billing-[:Invoices]->) + count(billing-[:Invoices]->)";
    let (outcome, billing) = run_limited(PieceKind::Expression, twice, FragmentLimits { module_calls: Some(1), deadline: None });
    assert!(matches!(outcome, FragmentRun::Refused(FragmentRefusal::LimitReached { limit: FragmentLimit::ModuleCalls(1), .. })), "{outcome:?}");
    assert_eq!(billing.calls.len(), 1, "{:?}", billing.calls);
}

#[test]
fn a_passed_deadline_stops_the_run_at_its_first_request() {
    let (outcome, billing) = run_limited(PieceKind::Expression, "count(billing-[:Invoices]->)", FragmentLimits { module_calls: None, deadline: Some(Instant::now()) });
    assert!(matches!(outcome, FragmentRun::Refused(FragmentRefusal::LimitReached { limit: FragmentLimit::Deadline, .. })), "{outcome:?}");
    assert!(billing.calls.is_empty());
}

#[test]
fn a_limit_hit_inside_exists_still_stops_the_run() {
    let (outcome, _) = run_limited(PieceKind::Block, "found = exists(billing-[:Invoices]->)\nreturn 1", FragmentLimits { module_calls: Some(0), deadline: None });
    assert!(matches!(outcome, FragmentRun::Refused(FragmentRefusal::LimitReached { .. })), "{outcome:?}");
}

#[test]
fn a_script_is_not_runnable() {
    assert!(matches!(run(PieceKind::Script, "x = 1\n"), FragmentRun::Refused(FragmentRefusal::NotRunnable(PieceKind::Script))));
}

#[test]
fn a_check_that_cannot_say_what_the_piece_does_refuses_the_run() {
    let checked = FragmentCheck { diagnostics: Vec::new(), result_type: None, effects: None };
    assert_eq!(run::effects_of(checked), Err(FragmentRefusal::EffectsUnknown));
}

#[test]
fn a_finished_run_is_ok_and_its_boolean_reads_directly() {
    let result = run(PieceKind::Expression, "n > 0").into_result().expect("it finishes");
    assert_eq!(result.value.as_bool(), Some(true));
    assert_eq!(finished(PieceKind::Block, "return n * 2").value.as_data().and_then(Data::as_number), Some(6.0));
    assert_eq!(FragmentReturn::Nothing.as_bool(), None);
}

#[test]
fn a_failed_or_refused_run_is_an_error_carrying_its_writes() {
    let write = Data::map([("Status", Data::text("sent"))]);
    let failed = FragmentRun::Failed { failure: RunFailure { code: Some("MOVENG_RUNTIME".into()), message: "the module refused the write".into(), host: None }, writes: vec![write.clone()] };
    let error = failed.into_result().unwrap_err();
    assert_eq!((error.to_string(), error.code(), error.writes()), ("the module refused the write".to_string(), Some("MOVENG_RUNTIME"), &[write.clone()][..]));
    let stopped = FragmentRun::Refused(FragmentRefusal::LimitReached { limit: FragmentLimit::Deadline, writes: vec![write.clone()] });
    let error = stopped.into_result().unwrap_err();
    assert_eq!((error.code(), error.writes()), (Some("FRAGMENT_LIMIT_REACHED"), &[write][..]));
    let error: Box<dyn std::error::Error> = Box::new(run(PieceKind::Script, "x = 1\n").into_result().unwrap_err());
    assert_eq!(error.to_string(), "a script cannot run; only an expression or a block can");
}

#[test]
fn a_piece_that_needs_no_host_runs_now_without_an_executor() {
    let scope = names(&[("n", "<number>")]);
    let input = run_input(piece(PieceKind::Expression, "n > 0"), &scope, vec![("n", num(3.0))], FragmentLimits::default());
    assert_eq!(run_fragment_now(&input).into_result().map(|done| done.value.as_bool()), Ok(Some(true)));
}

#[test]
fn a_piece_that_reads_is_refused_by_the_run_now() {
    let scope = names(&[("n", "<number>")]);
    let input = run_input(piece(PieceKind::Expression, "count(billing-[:Invoices]->) > n"), &scope, vec![("n", num(3.0))], FragmentLimits::default());
    let FragmentRun::Refused(refusal) = run_fragment_now(&input) else { panic!("not refused") };
    assert_eq!(refusal.code(), "FRAGMENT_NEEDS_HOSTS");
    assert!(matches!(&refusal, FragmentRefusal::NeedsHosts(effects) if effects.reads == ["billing"]), "{refusal:?}");
    assert_eq!(refusal.to_string(), "the piece reads billing, so it needs hosts: run it with run_fragment");
}

#[test]
fn a_piece_with_any_effect_or_effects_partly_unseen_needs_hosts() {
    assert!(run::needs_hosts(&FragmentEffects { partial: true, ..FragmentEffects::default() }));
    assert!(run::needs_hosts(&FragmentEffects { now: true, ..FragmentEffects::default() }));
    assert!(!run::needs_hosts(&FragmentEffects::default()));
}
