//! A piece that fires, run through a host that starts the runs a fire asks for.

use super::fixture::{self, Billing};
use super::*;
use crate::embed::test_time::block_on;
use crate::embed::{Event, FireAnswer, FireRefusalKind, FireRequest, HostFuture, Hosts, Outcome, RunInput, Runs, ready};
use movement_parser::ast::Loc;

const NOW: &str = "2026-12-15T12:00:00.000Z";
const COMPANION: &str = "function notify(i: <billing-[:Invoice]->>) {\n  write i { Status: \"sent\" }\n}\n";

struct Hook {
    answer: Result<(), FireRefusalKind>,
    asked: Vec<FireRequest>,
}

impl Runs for Hook {
    fn fire(&mut self, fire: FireRequest) -> HostFuture<FireAnswer> {
        self.asked.push(fire);
        ready(Ok(match self.answer {
            Ok(()) => FireAnswer::Started("run_1".into()),
            Err(refusal) => FireAnswer::Refused { refusal, message: "no".into() },
        }))
    }
}

fn scope() -> FragmentScope {
    FragmentScope {
        names: vec![ScopeName::new("invoice", "<billing-[:Invoice]->>")],
        companion: Some(ScopeCompanion::new(COMPANION)),
        ..fixture::scope()
    }
}

fn invoice() -> FragmentValue {
    FragmentValue::Record(FragmentRecord { connection: "billing".into(), record_type: "Invoice".into(), id: "inv_1".into(), fields: vec![("Number".into(), Data::text("A-1"))] })
}

fn run_with(text: &str, answer: Result<(), FireRefusalKind>) -> (FragmentRun, Hook) {
    let scope = scope();
    let piece = Piece { kind: PieceKind::Block, text, origin: Loc { line: 1, col: 1 }, expected: None };
    let input = FragmentRunInput { piece, scope: &scope, values: vec![("invoice".into(), invoice())], now: NOW.into(), limits: FragmentLimits::default() };
    let mut hook = Hook { answer, asked: Vec::new() };
    let mut billing = Billing::default();
    let outcome = block_on(run_fragment(&mut Hosts::new().adapters(&mut billing).runs(&mut hook), &input));
    (outcome, hook)
}

fn run_firing(text: &str) -> (FragmentRun, Hook) {
    run_with(text, Ok(()))
}

#[test]
fn a_fire_reaches_the_hook_with_its_function_and_arguments() {
    let (outcome, hook) = run_firing("fire notify(invoice)\nreturn true");
    assert!(matches!(outcome, FragmentRun::Finished(_)), "{outcome:?}");
    assert_eq!((hook.asked[0].function.as_str(), hook.asked[0].file.as_deref(), hook.asked[0].imported), ("notify", None, false));
    assert_eq!(hook.asked[0].args.len(), 1);
}

#[test]
fn the_fired_function_runs_on_the_scope_program() {
    let (_, hook) = run_firing("fire notify(invoice)\nreturn true");
    let input = RunInput { args: Some(hook.asked[0].args.clone()), ..RunInput::new(scope().program_text(), Event::new("billing", Data::Null), NOW).function("notify").catalog(scope().catalog.clone()) };
    let mut billing = Billing::default();
    let Outcome::Finished(ran) = block_on(crate::embed::run(&mut Hosts::new().adapters(&mut billing), &input)).unwrap() else { panic!() };
    assert_eq!(ran.writes.len(), 1);
}

#[test]
fn a_hook_refusal_fails_the_piece_with_the_engines_code() {
    for (kind, code) in [(FireRefusalKind::Cap, "MOVENG_FIRE_CAP"), (FireRefusalKind::Missing, "MOVENG_FIRE_MISSING"), (FireRefusalKind::Misfit, "MOVENG_FIRE_MISFIT")] {
        let (outcome, _) = run_with("fire notify(invoice)\nreturn true", Err(kind));
        assert!(matches!(&outcome, FragmentRun::Failed { failure, .. } if failure.code.as_deref() == Some(code)), "{outcome:?}");
    }
}

#[test]
fn a_fire_is_not_counted_toward_the_module_call_ceiling() {
    let scope = scope();
    let piece = Piece { kind: PieceKind::Block, text: "fire notify(invoice)\nreturn true", origin: Loc { line: 1, col: 1 }, expected: None };
    let limits = FragmentLimits { module_calls: Some(0), deadline: None };
    let input = FragmentRunInput { piece, scope: &scope, values: vec![("invoice".into(), invoice())], now: NOW.into(), limits };
    let mut hook = Hook { answer: Ok(()), asked: Vec::new() };
    let mut billing = Billing::default();
    let outcome = block_on(run_fragment(&mut Hosts::new().adapters(&mut billing).runs(&mut hook), &input));
    assert!(matches!(outcome, FragmentRun::Finished(_)), "{outcome:?}");
}
