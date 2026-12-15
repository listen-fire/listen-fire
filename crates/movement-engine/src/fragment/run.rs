//! A piece run as the body of its generated function, through the
//! embedding's own drive loop, after every refusal that can be made before
//! a host is asked anything.

use movement_parser::util::form::form_of_text;
use serde_json::Value as Json;

use crate::embed::{Bounds, Data, Event, Hosts, RunFailure, RunInput, Severity, drive_bounded};

use super::wrapper::{self, WRAPPER};
use super::{FragmentCheck, FragmentEffects, FragmentLimits, FragmentRefusal, FragmentResult, FragmentReturn, FragmentRun, FragmentRunInput, PieceKind, check_fragment, values};

pub(crate) async fn run(hosts: &mut Hosts<'_>, input: &FragmentRunInput<'_>) -> FragmentRun {
    let run_input = match prepare(input, hosts.has_runs()) {
        Ok(run_input) => run_input,
        Err(refusal) => return FragmentRun::Refused(refusal),
    };
    let driven = match drive_bounded(hosts, &run_input, bounds(input.limits)).await {
        Ok(driven) => driven,
        Err(misuse) => return FragmentRun::Failed { failure: RunFailure { code: None, message: misuse.0, host: None }, writes: Vec::new() },
    };
    let outcome = crate::embed::outcome(&driven.done, &driven.failures);
    let writes = writes_of(&driven.done);
    if let Some(limit) = driven.stopped {
        return FragmentRun::Refused(FragmentRefusal::LimitReached { limit, writes });
    }
    match outcome {
        crate::embed::Outcome::Finished(_) => FragmentRun::Finished(FragmentResult { value: returned(&driven.done), writes }),
        crate::embed::Outcome::Failed(failure) => FragmentRun::Failed { failure, writes },
        // A piece that waits was refused before it started, and nothing here resumes one.
        crate::embed::Outcome::Parked(_) | crate::embed::Outcome::Cancelled(_) => {
            FragmentRun::Failed { failure: RunFailure { code: None, message: "the piece stopped before its end, which a piece run cannot resume".into(), host: None }, writes }
        }
        crate::embed::Outcome::Refused(reason) => FragmentRun::Failed { failure: RunFailure { code: None, message: reason, host: None }, writes },
    }
}

/// The run's input, or the first refusal, in the order a caller can act on them.
fn prepare(input: &FragmentRunInput<'_>, has_runs: bool) -> Result<RunInput, FragmentRefusal> {
    let piece = &input.piece;
    match piece.kind {
        PieceKind::Expression | PieceKind::Block => {}
        PieceKind::Script | PieceKind::Connect | PieceKind::Type => return Err(FragmentRefusal::NotRunnable(piece.kind)),
    }
    let effects = effects_of(check_fragment(piece, input.scope)?)?;
    if effects.suspends {
        return Err(FragmentRefusal::Suspends);
    }
    if effects.fires && !has_runs {
        return Err(FragmentRefusal::FiresWithoutHook);
    }
    let wrapped = wrapper::wrap(piece, input.scope);
    let args = values::descriptors(input.scope, &input.values, &wrapped.text)?;
    let mut run_input = RunInput::new(form_of_text(&wrapped.text).into_owned(), Event::new("", Data::Null), input.now.clone()).function(WRAPPER).catalog(input.scope.catalog.clone());
    run_input.language_version = input.scope.language_version.clone();
    run_input.args = Some(args);
    Ok(run_input)
}

/// What a checked piece may do, or why it is not run: an error in its
/// check, or a check that could not say.
pub(crate) fn effects_of(checked: FragmentCheck) -> Result<FragmentEffects, FragmentRefusal> {
    if checked.diagnostics.iter().any(|d| d.severity == Severity::Error) {
        return Err(FragmentRefusal::DoesNotCheck(checked.diagnostics));
    }
    checked.effects.ok_or(FragmentRefusal::EffectsUnknown)
}

fn bounds(limits: FragmentLimits) -> Bounds {
    Bounds { module_calls: limits.module_calls, deadline: limits.deadline, records_returned: true }
}

fn writes_of(done: &Json) -> Vec<Data> {
    let result = done.get("result").or_else(|| done.get("failed").and_then(|failed| failed.get("result")));
    match result.and_then(|result| result.get("writes")).map(Data::from_wire) {
        Some(Ok(Data::List(writes))) => writes,
        _ => Vec::new(),
    }
}

fn returned(done: &Json) -> FragmentReturn {
    let result = &done["result"];
    if let Some(why) = result.get("returnedUnwritable") {
        return FragmentReturn::Unwritable(why.as_str().map_or_else(|| why.to_string(), str::to_string));
    }
    match result.get("returned").map(Data::from_wire) {
        None => FragmentReturn::Nothing,
        Some(Ok(value)) => FragmentReturn::Value(value),
        Some(Err(why)) => FragmentReturn::Unwritable(why),
    }
}
