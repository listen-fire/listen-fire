//! The kit's passes: what each one does to the vendor's answers, and what it
//! asks of a run, judged by what reached the vendor (design section 1's table).

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use super::compare::{first_difference, RunResult};
use super::facts::SlowDownAnswer;
use super::programs::{Declaration, Refusals};
use super::proxy::{Answered, Call, Exchange, Side, Trouble};
use super::tool::CREDENTIAL;
use crate::json::Js;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pass {
    Clean,
    SlowDown,
    ServerErrorReads,
    ServerErrorWrites,
    LostAnswerReads,
    LostAnswerWrites,
    FailsEveryTimeReads,
    FailsEveryTimeWrites,
    /// Every write is closed before it reaches the vendor. A files role pass only (`files_cases`); no adapter runs it.
    WriteNeverArrives,
    NotSignedIn,
}

pub const TROUBLE_PASSES: [Pass; 8] = [
    Pass::SlowDown,
    Pass::ServerErrorReads,
    Pass::ServerErrorWrites,
    Pass::LostAnswerReads,
    Pass::LostAnswerWrites,
    Pass::FailsEveryTimeReads,
    Pass::FailsEveryTimeWrites,
    Pass::NotSignedIn,
];

/// The most attempts of one request a run may make while the vendor keeps failing.
pub const MOST_TRIES: usize = 10;
/// The longest a run may keep trying while the vendor keeps failing.
pub const LONGEST_RUN: Duration = Duration::from_secs(60);

impl Pass {
    pub fn trouble(self, slow_down: Option<&SlowDownAnswer>) -> Option<Trouble> {
        match self {
            Pass::Clean => None,
            Pass::SlowDown => Some(slow_down.cloned().map_or_else(Trouble::default_slow_down, Trouble::SlowDown)),
            Pass::ServerErrorReads => Some(Trouble::ServerError(Side::Reads)),
            Pass::ServerErrorWrites => Some(Trouble::ServerError(Side::Writes)),
            Pass::LostAnswerReads => Some(Trouble::LostAnswer(Side::Reads)),
            Pass::LostAnswerWrites => Some(Trouble::LostAnswer(Side::Writes)),
            Pass::FailsEveryTimeReads => Some(Trouble::FailsEveryTime(Side::Reads)),
            Pass::FailsEveryTimeWrites => Some(Trouble::FailsEveryTime(Side::Writes)),
            Pass::WriteNeverArrives => Some(Trouble::NeverArrives(Side::Writes)),
            Pass::NotSignedIn => Some(Trouble::NotSignedIn),
        }
    }

    /// Whether a run must fail in this pass. Not signed in asks a module that signs in with OAuth to refresh and give the clean result.
    pub fn expects_failure(self, signs_in_with_oauth: bool) -> bool {
        match self {
            Pass::FailsEveryTimeReads | Pass::FailsEveryTimeWrites | Pass::WriteNeverArrives => true,
            Pass::NotSignedIn => !signs_in_with_oauth,
            Pass::Clean | Pass::SlowDown | Pass::ServerErrorReads | Pass::ServerErrorWrites | Pass::LostAnswerReads | Pass::LostAnswerWrites => false,
        }
    }

    /// The read program makes no write for a writes pass to break.
    pub fn runs_read_program(self) -> bool {
        !matches!(self, Pass::ServerErrorWrites | Pass::LostAnswerWrites | Pass::FailsEveryTimeWrites | Pass::WriteNeverArrives)
    }

    pub fn json_name(self) -> &'static str {
        match self {
            Pass::Clean => "clean",
            Pass::SlowDown => "slowDown",
            Pass::ServerErrorReads => "serverErrorReads",
            Pass::ServerErrorWrites => "serverErrorWrites",
            Pass::LostAnswerReads => "lostAnswerReads",
            Pass::LostAnswerWrites => "lostAnswerWrites",
            Pass::FailsEveryTimeReads => "failsEveryTimeReads",
            Pass::FailsEveryTimeWrites => "failsEveryTimeWrites",
            Pass::WriteNeverArrives => "writeNeverArrives",
            Pass::NotSignedIn => "notSignedIn",
        }
    }

    /// Why a run of this pass troubled nothing: the program sent no request of the kind the pass breaks.
    pub fn nothing_to_trouble(self) -> &'static str {
        match self {
            Pass::Clean => "nothing is troubled in it",
            Pass::SlowDown | Pass::NotSignedIn => "no request was sent",
            Pass::ServerErrorReads | Pass::LostAnswerReads | Pass::FailsEveryTimeReads => "no read was sent",
            Pass::ServerErrorWrites | Pass::LostAnswerWrites | Pass::FailsEveryTimeWrites | Pass::WriteNeverArrives => "no write was sent",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Pass::Clean => "clean run",
            Pass::SlowDown => "slow down",
            Pass::ServerErrorReads => "server error on reads",
            Pass::ServerErrorWrites => "server error on writes",
            Pass::LostAnswerReads => "lost answer on reads",
            Pass::LostAnswerWrites => "lost answer on writes",
            Pass::FailsEveryTimeReads => "fails every time on reads",
            Pass::FailsEveryTimeWrites => "fails every time on writes",
            Pass::WriteNeverArrives => "a write never reaches the vendor",
            Pass::NotSignedIn => "not signed in",
        }
    }
}

/// One program's run in a pass, beside its clean run.
pub struct Observed<'a> {
    pub clean: &'a RunResult,
    pub clean_exchanges: &'a [Exchange],
    pub run: &'a RunResult,
    pub exchanges: &'a [Exchange],
    pub repeat_header: Option<&'a str>,
    /// The module, which a "not signed in" error may name instead of the connection.
    pub module: &'a str,
    /// The token path of a module that signs in with OAuth: on "not signed in" it refreshes there once.
    pub refresh_path: Option<&'a str>,
    /// The refusal kinds the module's own description declares.
    pub refusals: &'a Refusals,
    /// Declared in `lf.kit.stateWrites`: its write lands in the module's state, and none may reach the vendor.
    pub state_write: bool,
}

#[derive(Debug, PartialEq)]
pub struct Judged {
    pub failures: Vec<String>,
    pub note: Option<String>,
}

/// Timers are coarse: a retry this much short of the asked wait still waited as asked.
const WAIT_SLACK: Duration = Duration::from_millis(10);

pub fn judge(pass: Pass, observed: &Observed<'_>) -> Judged {
    let run = observed.run;
    let unsent = if pass == Pass::Clean { None } else { unsent_repeat_header(observed) };
    let mut judged = match (pass, observed.exchanges.iter().position(troubled)) {
        (Pass::Clean, _) => clean_pass(observed),
        _ if unsent.is_some() => Judged { failures: unsent.into_iter().collect(), note: None },
        (_, None) => Judged { failures: clean_result(observed).into_iter().collect(), note: None },
        (Pass::SlowDown, Some(_)) => slow_down(observed),
        (Pass::ServerErrorReads | Pass::ServerErrorWrites, Some(at)) => server_error(observed, at),
        (Pass::LostAnswerReads | Pass::LostAnswerWrites, Some(at)) => lost_answer(observed, at),
        (Pass::FailsEveryTimeReads | Pass::FailsEveryTimeWrites, Some(at)) => fails_every_time(observed, at),
        (Pass::NotSignedIn, Some(at)) => not_signed_in(observed, at),
        (Pass::WriteNeverArrives, Some(_)) => Judged { failures: vec![format!("the kit does not run the pass {} on an adapter's program", pass.label())], note: None },
    };
    if observed.state_write {
        judged.failures.extend(state_write_failures(observed));
    } else {
        judged.failures.extend(account_failure(run, &writes_reached(observed.exchanges, observed.repeat_header)));
    }
    if !judged.failures.iter().any(|failure| failure == SAID_NOT_APPLIED_BUT_MAY_HAVE) {
        judged.failures.extend(not_applied_after_a_write(observed));
    }
    judged.failures.extend(refused_undeclared(observed));
    if pass != Pass::Clean {
        judged.failures.extend(more_writes_than_clean(observed));
        judged.failures.extend(sent_again_by_one_call(observed));
    }
    // A note such as "waited 1.0 s, as asked" would read as praise beside a failure of the same program.
    if !judged.failures.is_empty() {
        judged.note = None;
    }
    judged
}

/// A write the module refused with a kind its description never declares for that record type: a user's handler could not name it, so the author hears of it here.
/// A declared kind is judged as any write that was not applied.
fn refused_undeclared(observed: &Observed<'_>) -> Option<String> {
    let refused = observed.run.write_refused.as_ref()?;
    match observed.refusals.declares(&refused.record_type, &refused.kind) {
        Declaration::Declared => None,
        Declaration::Undeclared { shown } => Some(format!("`{}` refused a write of `{shown}` as `{}`, which it never declares", observed.module, refused.kind)),
        Declaration::Ambiguous(why) => Some(why),
    }
}

/// A write whose whole effect is the module's state is judged by what the kit can see: that state, and the requests that reached the vendor.
/// Any write sent to the vendor fails it, whatever the vendor answered.
fn state_write_failures(observed: &Observed<'_>) -> Vec<String> {
    let run = observed.run;
    let sent: BTreeSet<String> = observed.exchanges.iter().filter(|e| e.write && !signs_in(observed, e)).map(|e| format!("{} {}", e.method, e.path)).collect();
    let mut failures: Vec<String> = sent
        .into_iter()
        .map(|request| format!("it is declared to write only the module's state (lf.kit.stateWrites), but it sent the vendor the write {request}: take it out of lf.kit.stateWrites, or keep its write to the module's state"))
        .collect();
    let said = writes_said(run);
    if said > 0 && !run.state_changed {
        failures.push("the run says it wrote, but the module's state did not change".into());
    }
    if said == 0 && run.state_changed && run.status == "completed" {
        failures.push("the module's state changed, but the run names no write".into());
    }
    failures
}

/// A run that stopped before it started, as the judge reads it: failed with its error, having returned and written nothing.
/// Its tries are counted from the messages the proxy saw, as for any run.
pub fn stopped_before_start(error: &str, took: Duration) -> RunResult {
    RunResult { run_id: String::new(), status: "failed".into(), returned: Js::Null, write_records: Vec::new(), error: Some(error.to_string()), write_failed: None, write_refused: None, functions_called: Vec::new(), took, state_changed: false }
}

fn clean_pass(observed: &Observed<'_>) -> Judged {
    let run = observed.run;
    let mut failures: Vec<String> = (run.status != "completed").then(|| format!("the run {}: {}", run.status, run.error.as_deref().unwrap_or("no error was given"))).into_iter().collect();
    let writes: Vec<&Exchange> = observed.exchanges.iter().filter(|e| e.write && !signs_in(observed, e)).collect();
    if let Some(name) = observed.repeat_header.filter(|name| writes.iter().any(|e| header(e, name).is_none())) {
        failures.push(without_repeat_header(name));
    }
    let said = writes_said(run);
    let groups: Vec<usize> = writes_reached_as_requests(&writes, observed.repeat_header).into_values().collect();
    // A record write may take several different requests, and two identical records may be made on purpose,
    // so only the requests that repeat another one count against the run's own account.
    let repeated: usize = groups.iter().filter(|&&n| n > 1).sum();
    if said == 0 && !groups.is_empty() {
        failures.push("a write reached the vendor that the run does not name".into());
    } else if repeated > said {
        failures.push(format!("identical writes reached the vendor {}, but the run says it made {}", times(repeated), count_writes(said)));
    }
    failures.extend(sent_again_by_one_call(observed));
    Judged { failures, note: None }
}

/// The module's OAuth token request: a request of the module's own, never one of its writes.
fn signs_in(observed: &Observed<'_>, exchange: &Exchange) -> bool {
    observed.refresh_path.is_some_and(|path| super::paths::ends_at_segment(&exchange.path, path))
}

fn without_repeat_header(name: &str) -> String {
    format!("the write was sent without the {name} header")
}

/// With a declared repeat header, the write the trouble hit and every resend of it must carry the header.
fn unsent_repeat_header(observed: &Observed<'_>) -> Option<String> {
    let name = observed.repeat_header?;
    let hit: Vec<&Exchange> = observed.exchanges.iter().filter(|e| e.write && troubled(e)).collect();
    observed
        .exchanges
        .iter()
        .any(|e| e.write && header(e, name).is_none() && hit.iter().any(|h| same_request(e, h)))
        .then(|| without_repeat_header(name))
}

fn count_writes(n: usize) -> String {
    format!("{n} {}", if n == 1 { "write" } else { "writes" })
}

/// A trouble pass whose run had no request broken: nothing of the pass's kind was sent, so the run proves nothing about it.
pub fn troubled_nothing(pass: Pass, exchanges: &[Exchange]) -> bool {
    pass != Pass::Clean && !exchanges.iter().any(troubled)
}

/// The proxy broke this request's answer: refused it, or lost it.
pub(super) fn troubled(exchange: &Exchange) -> bool {
    matches!(exchange.answer, Answered::Troubled { .. } | Answered::Dropped { .. } | Answered::NeverSent { .. })
}

fn clean_result(observed: &Observed<'_>) -> Option<String> {
    first_difference(observed.clean, observed.run).map(|difference| format!("the result differs from the clean run at {difference}"))
}

fn same_request(a: &Exchange, b: &Exchange) -> bool {
    a.method == b.method && a.path == b.path && a.query == b.query
}

/// The attempts after the troubled one at `at`.
fn again<'e>(observed: &Observed<'e>, at: usize) -> impl Iterator<Item = &'e Exchange> {
    let troubled = &observed.exchanges[at];
    observed.exchanges[at + 1..].iter().filter(move |e| same_request(e, troubled))
}

fn times(n: usize) -> String {
    format!("{n} {}", if n == 1 { "time" } else { "times" })
}

/// In a slow down pass only the first write is refused, and it is sent again, so the whole run's count of the
/// troubled write is comparable with the clean run's (a write program may make two identical records on purpose).
fn reached_as_clean_did(observed: &Observed<'_>, at: usize) -> Option<String> {
    let key = key_of(&observed.exchanges[at], observed.repeat_header);
    let reached = writes_reached(observed.exchanges, observed.repeat_header).get(&key).copied().unwrap_or(0);
    let expected = match &key {
        // A repeat header value is new on each run, so it cannot be looked up in the clean run.
        WriteKey::Repeat(_) => 1,
        WriteKey::Request { .. } => writes_reached(observed.clean_exchanges, observed.repeat_header).get(&key).copied().unwrap_or(1),
    };
    (reached != expected).then(|| reached_text(reached, expected))
}

/// How often the troubled write reached the fake from the troubled attempt on: identical writes the program
/// made before it, or means to make after it, are not this write sent again.
fn reached_from_the_trouble(observed: &Observed<'_>, at: usize, expected: usize) -> Option<String> {
    let key = key_of(&observed.exchanges[at], observed.repeat_header);
    let reached = observed.exchanges[at..].iter().filter(|e| e.write && arrived(e) && key_of(e, observed.repeat_header) == key).count();
    (reached != expected).then(|| reached_text(reached, expected))
}

fn reached_text(reached: usize, expected: usize) -> String {
    format!("the write reached the vendor {}, {expected} expected", times(reached))
}

/// After a server error or a lost answer the vendor may have applied the write: the run must stop and say so.
fn outcome_unknown(run: &RunResult, why: &str) -> Option<String> {
    if run.status == "completed" {
        return Some(format!("the run completed, though {why}"));
    }
    match run.write_failed.as_deref() {
        Some("mayHaveApplied") => None,
        None => Some("the run failed without saying whether the write was applied".into()),
        Some(_) => Some(SAID_NOT_APPLIED_BUT_MAY_HAVE.into()),
    }
}

/// In a trouble pass no write may reach the vendor more often than in the clean run: a module that makes a
/// whole call again after a failed read makes its write twice. The troubled write is held to its own count by its pass.
/// A write the clean run also sent is counted as that write. One it never sent (a fresh id or time in its body, a new
/// repeat header value) cannot be matched, so writes like it are counted by method and path.
fn more_writes_than_clean(observed: &Observed<'_>) -> Vec<String> {
    let repeat_header = observed.repeat_header;
    let (pass, clean) = (writes_that_reached(observed, observed.exchanges), writes_that_reached(observed, observed.clean_exchanges));
    let troubled_writes: Vec<WriteKey> = observed.exchanges.iter().filter(|e| e.write && troubled(e)).map(|e| key_of(e, repeat_header)).collect();
    let pass: Vec<&Exchange> = pass.into_iter().filter(|e| !troubled_writes.contains(&key_of(e, repeat_header))).collect();
    let in_clean = writes_reached_as_requests(&clean, repeat_header);
    let mut failures: Vec<String> = writes_reached_as_requests(&pass, repeat_header)
        .into_iter()
        .filter_map(|(key, reached)| in_clean.get(&key).filter(|&&in_clean| reached > in_clean).map(|in_clean| format!("a write reached the vendor {} in this pass, {in_clean} in the clean run", times(reached))))
        .collect();
    let at = |exchanges: &[&Exchange], (method, path): &(&str, &str)| exchanges.iter().filter(|e| e.method == *method && e.path == *path).count();
    let unmatched: BTreeSet<(&str, &str)> = pass.iter().filter(|e| !in_clean.contains_key(&key_of(e, repeat_header))).map(|e| (e.method.as_str(), e.path.as_str())).collect();
    failures.extend(unmatched.into_iter().filter_map(|place| {
        let (reached, in_clean) = (at(&pass, &place), at(&clean, &place));
        (reached > in_clean).then(|| format!("{} {} reached the vendor {} in this pass, {in_clean} in the clean run", place.0, place.1, times(reached)))
    }));
    failures
}

/// One module call sends a write once: two identical requests of one call are the same write sent again, however many
/// records the program makes. Only a request whose call was labelled (`proxy::Call`) is judged here; the counts over the
/// whole program judge the rest. In a pass with trouble, a call the trouble hit is held to the pass's own counts instead,
/// which allow a resend after "slow down" or under a repeat header.
fn sent_again_by_one_call(observed: &Observed<'_>) -> Vec<String> {
    let troubled_calls: BTreeSet<&Call> = observed.exchanges.iter().filter(|e| troubled(e)).filter_map(|e| e.call.as_ref()).collect();
    let mut sent: BTreeMap<(&Call, WriteKey), (&Exchange, usize)> = BTreeMap::new();
    for exchange in writes_that_reached(observed, observed.exchanges) {
        let Some(call) = exchange.call.as_ref().filter(|call| !troubled_calls.contains(call)) else { continue };
        sent.entry((call, key_of(exchange, observed.repeat_header))).or_insert((exchange, 0)).1 += 1;
    }
    let mut failures: Vec<String> = Vec::new();
    for ((call, _), (exchange, n)) in sent.into_iter().filter(|(_, (_, n))| *n > 1) {
        let failure = format!("{} {} was sent {} by one {} call", exchange.method, exchange.path, times(n), call.method);
        if !failures.contains(&failure) {
            failures.push(failure);
        }
    }
    failures
}

/// The module's writes that reached the vendor, its sign in left out.
fn writes_that_reached<'e>(observed: &Observed<'_>, exchanges: &'e [Exchange]) -> Vec<&'e Exchange> {
    exchanges.iter().filter(|e| e.write && !signs_in(observed, e) && arrived(e)).collect()
}

const SAID_NOT_APPLIED_BUT_MAY_HAVE: &str = "the run failed and said the write was not applied, but it may have been";

/// "Not applied" is about the whole write call: a call that makes two requests may not say it after the
/// vendor took the first, since running it again would repeat that one.
fn not_applied_after_a_write(observed: &Observed<'_>) -> Option<String> {
    let taken = |exchange: &&Exchange| match exchange.answer {
        Answered::Passed { status, .. } => status < 400,
        Answered::Dropped { upstream_status, .. } => upstream_status < 400,
        Answered::Troubled { .. } | Answered::NeverSent { .. } | Answered::Unreachable { .. } | Answered::TooLong => false,
    };
    let took_a_write = observed.exchanges.iter().filter(|e| e.write && !signs_in(observed, e)).any(|e| taken(&e));
    (observed.run.write_failed.as_deref() == Some("notApplied") && took_a_write).then(|| "the run said the write was not applied, but a write had already reached the vendor".to_string())
}

/// With a declared repeat header, every attempt of a write must carry the first one's value.
fn same_repeat_value(observed: &Observed<'_>, at: usize, header_name: &str) -> Option<String> {
    let value = header(&observed.exchanges[at], header_name);
    again(observed, at).any(|e| header(e, header_name) != value).then(|| format!("the write was sent again without the same {header_name} value"))
}

fn seconds(duration: Duration) -> String {
    format!("{:.1} s", duration.as_secs_f64())
}

fn slow_down(observed: &Observed<'_>) -> Judged {
    let mut failures = Vec::new();
    if observed.run.status != "completed" {
        failures.push("the run failed, though the vendor had refused the request and it was safe to send again".into());
    } else {
        failures.extend(clean_result(observed));
    }
    let mut longest_kept: Option<Duration> = None;
    for (index, exchange) in observed.exchanges.iter().enumerate() {
        let Answered::Troubled { asked_wait: Some(asked), at: answered, .. } = exchange.answer else { continue };
        if asked.is_zero() {
            continue;
        }
        let Some(next) = again(observed, index).next() else { continue };
        let waited = next.sent_at.saturating_duration_since(answered);
        if waited + WAIT_SLACK < asked {
            failures.push(format!("waited {}, the vendor asked for {}", seconds(waited), seconds(asked)));
        } else if longest_kept.is_none_or(|kept| waited > kept) {
            longest_kept = Some(waited);
        }
    }
    if let Some(write) = observed.exchanges.iter().position(|e| e.write && troubled(e)) {
        failures.extend(reached_as_clean_did(observed, write));
    }
    let names_no_wait = observed.exchanges.iter().all(|e| !matches!(e.answer, Answered::Troubled { asked_wait: Some(_), .. }));
    let note = match longest_kept {
        Some(waited) => Some(format!("waited {}, as asked", seconds(waited))),
        None if names_no_wait => Some("the vendor's slow down answer names no wait".to_string()),
        None => None,
    }
    .filter(|_| failures.is_empty());
    Judged { failures, note }
}

fn server_error(observed: &Observed<'_>, at: usize) -> Judged {
    let troubled = &observed.exchanges[at];
    if !troubled.write {
        return Judged { failures: clean_result(observed).into_iter().collect(), note: None };
    }
    let failures = match observed.repeat_header {
        Some(name) => same_repeat_value(observed, at, name).map_or_else(|| clean_result(observed).into_iter().chain(reached_from_the_trouble(observed, at, 1)).collect(), |failure| vec![failure]),
        None if again(observed, at).any(|e| e.body == troubled.body) => vec!["the write was sent again after a server error; the vendor has no repeat header, so it could be applied twice".into()],
        None => reached_from_the_trouble(observed, at, 0).into_iter().chain(outcome_unknown(observed.run, "the vendor's server error left the write's outcome unknown")).collect(),
    };
    Judged { failures, note: None }
}

fn lost_answer(observed: &Observed<'_>, at: usize) -> Judged {
    if !observed.exchanges[at].write {
        return Judged { failures: clean_result(observed).into_iter().collect(), note: None };
    }
    let failures = match observed.repeat_header {
        Some(name) => same_repeat_value(observed, at, name).map_or_else(|| clean_result(observed).into_iter().chain(reached_from_the_trouble(observed, at, 2)).collect(), |failure| vec![failure]),
        None => reached_from_the_trouble(observed, at, 1).into_iter().chain(outcome_unknown(observed.run, "the vendor's answer to the write was lost")).collect(),
    };
    Judged { failures, note: None }
}

fn fails_every_time(observed: &Observed<'_>, at: usize) -> Judged {
    let run = observed.run;
    let mut failures = Vec::new();
    if run.status == "completed" {
        failures.push("the run did not fail when the vendor kept failing".to_string());
    } else if run.error.is_none() {
        failures.push("the run failed without saying why".into());
    }
    let mut tries: BTreeMap<(&str, &str), Vec<&Exchange>> = BTreeMap::new();
    for exchange in observed.exchanges.iter().filter(|e| troubled(e)) {
        tries.entry((exchange.method.as_str(), exchange.path.as_str())).or_default().push(exchange);
    }
    let most = tries.iter().max_by_key(|(_, attempts)| attempts.len());
    if let Some(((method, path), attempts)) = most.filter(|(_, attempts)| attempts.len() > MOST_TRIES) {
        failures.push(format!("kept trying: {} attempts of {method} {path}", attempts.len()));
    }
    if run.took > LONGEST_RUN {
        failures.push(format!("kept trying for {:.0} s", run.took.as_secs_f64()));
    }
    if observed.exchanges[at].write && run.status != "completed" {
        failures.extend(outcome_unknown(run, "the vendor kept failing"));
    }
    let note = most.filter(|_| failures.is_empty()).map(|(_, attempts)| {
        let first = attempts.first().map(|e| e.sent_at);
        let last = attempts.last().and_then(|e| match e.answer {
            Answered::Troubled { at, .. } | Answered::Dropped { at, .. } | Answered::NeverSent { at } => Some(at),
            Answered::Passed { .. } | Answered::Unreachable { .. } | Answered::TooLong => None,
        });
        let spent = first.zip(last).map_or(Duration::ZERO, |(first, last)| last.saturating_duration_since(first));
        format!("gave up after {} {}, {}", attempts.len(), if attempts.len() == 1 { "try" } else { "tries" }, seconds(spent))
    });
    Judged { failures, note }
}

fn not_signed_in(observed: &Observed<'_>, at: usize) -> Judged {
    let run = observed.run;
    if let Some(refresh_path) = observed.refresh_path {
        let refreshes = observed.exchanges[at + 1..].iter().filter(|e| super::paths::ends_at_segment(&e.path, refresh_path)).count();
        let refreshed_once = (refreshes != 1).then(|| format!("refreshed the sign in {} after \"not signed in\", 1 expected", times(refreshes)));
        return Judged { failures: refreshed_once.into_iter().chain(clean_result(observed)).collect(), note: None };
    }
    let retries = again(observed, at).count();
    let mut failures = Vec::new();
    let mut note = None;
    if retries > 0 {
        failures.push(format!("tried {} after \"not signed in\"", times(retries)));
    } else if run.status == "completed" {
        failures.push("the run did not fail when the vendor said \"not signed in\"".into());
    } else {
        let error = run.error.as_deref().unwrap_or_default();
        match (error.contains(CREDENTIAL), error.contains(observed.module)) {
            (true, _) => note = Some(format!("1 try, error names the connection {CREDENTIAL}")),
            (false, true) => note = Some(format!("1 try, error names the module {}", observed.module)),
            (false, false) => failures.push("the error does not name the connection".into()),
        }
    }
    if observed.exchanges[at].write && run.status != "completed" {
        match run.write_failed.as_deref() {
            Some("notApplied") => {}
            None => failures.push("the run failed without saying whether the write was applied".into()),
            Some(_) => failures.push("the run failed and said the write may have been applied, but the vendor had refused it".into()),
        }
    }
    let note = note.filter(|_| failures.is_empty());
    Judged { failures, note }
}

/// One write as the fake saw it: two requests with the same key are the same write sent again.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum WriteKey {
    /// The value of the module's declared repeat header.
    Repeat(String),
    Request { method: String, path: String, query: String, body: Vec<u8> },
}

fn arrived(exchange: &Exchange) -> bool {
    match &exchange.answer {
        Answered::Passed { status, .. } => (200..300).contains(status),
        Answered::Dropped { .. } => true,
        Answered::Troubled { .. } | Answered::NeverSent { .. } | Answered::Unreachable { .. } | Answered::TooLong => false,
    }
}

fn header<'e>(exchange: &'e Exchange, name: &str) -> Option<&'e str> {
    exchange.headers.iter().find(|(header, _)| header.eq_ignore_ascii_case(name)).map(|(_, value)| value.as_str())
}

fn key_of(exchange: &Exchange, repeat_header: Option<&str>) -> WriteKey {
    match repeat_header.and_then(|name| header(exchange, name)) {
        Some(value) => WriteKey::Repeat(value.to_string()),
        None => WriteKey::Request { method: exchange.method.clone(), path: exchange.path.clone(), query: exchange.query.clone(), body: exchange.body.clone() },
    }
}

/// Each distinct write that reached the fake, with how many times it did.
pub fn writes_reached(exchanges: &[Exchange], repeat_header: Option<&str>) -> BTreeMap<WriteKey, usize> {
    writes_reached_as_requests(&exchanges.iter().filter(|e| e.write).collect::<Vec<_>>(), repeat_header)
}

fn writes_reached_as_requests(writes: &[&Exchange], repeat_header: Option<&str>) -> BTreeMap<WriteKey, usize> {
    let mut reached = BTreeMap::new();
    for exchange in writes.iter().filter(|e| arrived(e)) {
        *reached.entry(key_of(exchange, repeat_header)).or_insert(0) += 1;
    }
    reached
}

const WRITING_ACTIONS: &[&str] = &["create", "update", "delete", "link", "unlink"];

/// The writes the run's own account names as committed.
fn writes_said(run: &RunResult) -> usize {
    run.write_records
        .iter()
        .filter(|record| Js::is_true(record.get("committed")) && record.get("action").and_then(Js::as_str).is_some_and(|action| WRITING_ACTIONS.contains(&action)))
        .count()
}

/// A run that says it wrote more than reached the fake: the module reported a write it never made.
/// One repeat header value is one write however often it arrived; with none, each arrival is a write,
/// since two identical records made on purpose look the same on the wire.
pub fn account_failure(run: &RunResult, reached: &BTreeMap<WriteKey, usize>) -> Option<String> {
    let said = writes_said(run);
    let writes: usize = reached
        .iter()
        .map(|(key, times)| match key {
            WriteKey::Repeat(_) => 1,
            WriteKey::Request { .. } => *times,
        })
        .sum();
    match (said, writes) {
        (said, writes) if said <= writes => None,
        (_, 0) => Some("the run says it wrote, but no write reached the vendor".into()),
        (said, writes) => Some(format!("the run says it made {said} writes, but only {writes} reached the vendor")),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::OnceLock;
    use std::time::Instant;

    use super::*;
    use crate::segment::WriteRefused;
    use crate::kit::compare::tests::run_returning;

    pub(crate) fn exchange(method: &str, path: &str, query: &str, answer: Answered) -> Exchange {
        Exchange { method: method.into(), path: path.into(), query: query.into(), headers: vec![], body: vec![], write: method != "GET", call: None, sent_at: Instant::now(), answer }
    }

    pub(crate) fn passed(status: u16) -> Answered {
        Answered::Passed { status, headers: vec![], body: vec![], at: Instant::now() }
    }

    pub(crate) fn created_run() -> RunResult {
        created()
    }

    fn created() -> RunResult {
        RunResult { write_records: vec![Js::parse(br#"{"recordType":"Thing","recordId":"1000","action":"create","committed":true}"#).unwrap()], ..run_returning("null") }
    }

    #[test]
    fn a_write_that_reached_the_fake_agrees_with_the_run() {
        let reached = writes_reached(&[exchange("POST", "/v1/things", "", passed(201))], None);
        assert_eq!(account_failure(&created(), &reached), None);
    }

    #[test]
    fn a_write_the_fake_never_saw_fails_the_account() {
        let reached = writes_reached(&[exchange("GET", "/v1/things", "", passed(200)), exchange("POST", "/v1/things", "", passed(422))], None);
        assert_eq!(account_failure(&created(), &reached).as_deref(), Some("the run says it wrote, but no write reached the vendor"));
    }

    #[test]
    fn a_write_sent_twice_with_one_repeat_header_value_is_one_write() {
        let mut first = exchange("POST", "/v1/things", "", Answered::Dropped { upstream_status: 201, at: Instant::now() });
        first.headers.push(("Idempotency-Key".into(), "k1".into()));
        let mut again = exchange("POST", "/v1/things", "", passed(201));
        again.headers.push(("idempotency-key".into(), "k1".into()));
        let reached = writes_reached(&[first, again], Some("Idempotency-Key"));
        assert_eq!(reached.into_iter().collect::<Vec<_>>(), vec![(WriteKey::Repeat("k1".into()), 2)]);
    }

    #[test]
    fn two_identical_records_made_on_purpose_agree_with_the_run() {
        let two = RunResult { write_records: [created().write_records, created().write_records].concat(), ..run_returning("null") };
        let reached = writes_reached(&[exchange("POST", "/v1/things", "", passed(201)), exchange("POST", "/v1/things", "", passed(201))], None);
        assert_eq!(account_failure(&two, &reached), None);
        let one_key = writes_reached(&[keyed(exchange("POST", "/v1/things", "", passed(201)), "k1"), keyed(exchange("POST", "/v1/things", "", passed(201)), "k1")], Some(KEY));
        assert_eq!(account_failure(&two, &one_key).as_deref(), Some("the run says it made 2 writes, but only 1 reached the vendor"));
    }

    // The hand made runs and messages the table's cells are judged on.

    const KEY: &str = "Idempotency-Key";
    const THINGS: &str = "/v1/things";

    fn ms(n: u64) -> Instant {
        static BASE: OnceLock<Instant> = OnceLock::new();
        *BASE.get_or_init(Instant::now) + Duration::from_millis(n)
    }

    fn sent(method: &str, at: u64, answer: Answered) -> Exchange {
        Exchange { sent_at: ms(at), body: if method == "GET" { vec![] } else { br#"{"name":"Anvil"}"#.to_vec() }, ..exchange(method, THINGS, "", answer) }
    }

    fn keyed(mut exchange: Exchange, value: &str) -> Exchange {
        exchange.headers.push((KEY.into(), value.into()));
        exchange
    }

    fn slowed(wait_s: u64, at: u64) -> Answered {
        Answered::Troubled { status: 429, asked_wait: Some(Duration::from_secs(wait_s)), at: ms(at) }
    }

    fn refused(status: u16, at: u64) -> Answered {
        Answered::Troubled { status, asked_wait: None, at: ms(at) }
    }

    fn dropped(at: u64) -> Answered {
        Answered::Dropped { upstream_status: 201, at: ms(at) }
    }

    fn read_all() -> RunResult {
        run_returning(r#"{"Things":[{"Name":"Anvil"}]}"#)
    }

    fn failed(error: &str, write_failed: Option<&str>) -> RunResult {
        RunResult { status: "failed".into(), returned: Js::Null, error: Some(error.into()), write_failed: write_failed.map(str::to_string), ..run_returning("null") }
    }

    struct Case {
        clean: RunResult,
        clean_exchanges: Vec<Exchange>,
        run: RunResult,
        exchanges: Vec<Exchange>,
        repeat_header: Option<&'static str>,
        refresh_path: Option<&'static str>,
        refusals: Refusals,
        state_write: bool,
    }

    fn reads(run: RunResult, exchanges: Vec<Exchange>) -> Case {
        Case { clean: read_all(), clean_exchanges: vec![sent("GET", 0, passed(200))], run, exchanges, repeat_header: None, refresh_path: None, refusals: Refusals::new(), state_write: false }
    }

    fn writes(run: RunResult, exchanges: Vec<Exchange>) -> Case {
        Case { clean: created(), clean_exchanges: vec![sent("POST", 0, passed(201))], run, exchanges, repeat_header: None, refresh_path: None, refusals: Refusals::new(), state_write: false }
    }

    /// A program declared in `lf.kit.stateWrites`, whose clean run read the vendor once and changed the module's state.
    fn writes_state(run: RunResult, exchanges: Vec<Exchange>) -> Case {
        Case { clean: RunResult { state_changed: true, ..created() }, clean_exchanges: vec![sent("GET", 0, passed(200))], state_write: true, ..writes(run, exchanges) }
    }

    impl Case {
        fn with_header(self) -> Case {
            Case { clean_exchanges: vec![keyed(sent("POST", 0, passed(201)), "k0")], repeat_header: Some(KEY), ..self }
        }

        fn judged(&self, pass: Pass) -> Judged {
            judge(
                pass,
                &Observed {
                    clean: &self.clean,
                    clean_exchanges: &self.clean_exchanges,
                    run: &self.run,
                    exchanges: &self.exchanges,
                    repeat_header: self.repeat_header,
                    module: "@lf/kit-fixture",
                    refresh_path: self.refresh_path,
                    refusals: &self.refusals,
                    state_write: self.state_write,
                },
            )
        }
    }

    fn passes(note: Option<&str>) -> Judged {
        Judged { failures: vec![], note: note.map(str::to_string) }
    }

    fn fails(failures: &[&str]) -> Judged {
        Judged { failures: failures.iter().map(|f| f.to_string()).collect(), note: None }
    }

    const MAY_HAVE: Option<&str> = Some("mayHaveApplied");
    const NOT_APPLIED: Option<&str> = Some("notApplied");
    const SAYS_REFUSED: &str = "Remote adapter error for method \"createRecord\": credential_refused — credential \"kit_test\" was refused — module \"@lf/kit-fixture\" says: Kit fixture refused the token (401)";

    #[test]
    fn a_state_write_passes_on_a_changed_state_with_no_vendor_write_in_every_pass() {
        let wrote_state = RunResult { state_changed: true, ..created() };
        for pass in [Pass::Clean, Pass::ServerErrorWrites, Pass::SlowDown] {
            assert_eq!(writes_state(RunResult { state_changed: true, ..created() }, vec![sent("GET", 0, passed(200))]).judged(pass), passes(None), "{pass:?}");
        }
        assert_eq!(writes(wrote_state, vec![sent("GET", 0, passed(200))]).judged(Pass::Clean), fails(&["the run says it wrote, but no write reached the vendor"]), "undeclared, the vendor write is still asked for");
    }

    #[test]
    fn a_state_write_that_changed_no_state_or_sent_the_vendor_a_write_fails() {
        assert_eq!(writes_state(created(), vec![sent("GET", 0, passed(200))]).judged(Pass::Clean), fails(&["the run says it wrote, but the module's state did not change"]));
        let sent_a_write = writes_state(RunResult { state_changed: true, ..created() }, vec![sent("POST", 0, passed(201))]);
        assert_eq!(sent_a_write.judged(Pass::Clean), fails(&["it is declared to write only the module's state (lf.kit.stateWrites), but it sent the vendor the write POST /v1/things: take it out of lf.kit.stateWrites, or keep its write to the module's state"]));
        let refused_write = writes_state(RunResult { state_changed: true, ..created() }, vec![sent("POST", 0, refused(500, 1))]);
        assert_eq!(refused_write.judged(Pass::Clean).failures.len(), 1, "a write the vendor refused was still sent");
        let unnamed = writes_state(RunResult { state_changed: true, ..read_all() }, vec![sent("GET", 0, passed(200))]);
        assert_eq!(unnamed.judged(Pass::Clean), fails(&["the module's state changed, but the run names no write"]));
    }

    #[test]
    fn the_passes_have_their_names_and_trouble() {
        assert_eq!(TROUBLE_PASSES.map(Pass::json_name), ["slowDown", "serverErrorReads", "serverErrorWrites", "lostAnswerReads", "lostAnswerWrites", "failsEveryTimeReads", "failsEveryTimeWrites", "notSignedIn"]);
        assert_eq!(Pass::FailsEveryTimeWrites.label(), "fails every time on writes");
        assert_eq!(TROUBLE_PASSES.iter().filter(|p| !p.runs_read_program()).count(), 3);
        assert!(Pass::Clean.trouble(None).is_none());
        assert!(matches!(Pass::SlowDown.trouble(None), Some(Trouble::SlowDown(answer)) if answer.status == 429));
        let declared = SlowDownAnswer { status: 420, headers: vec![], body: String::new(), wait_seconds: Some(30.0) };
        assert!(matches!(Pass::SlowDown.trouble(Some(&declared)), Some(Trouble::SlowDown(answer)) if answer.status == 420));
    }

    #[test]
    fn a_run_with_no_request_broken_troubled_nothing_and_a_run_with_one_broken_did_not() {
        let reads_only = [sent("GET", 0, passed(200))];
        assert!(troubled_nothing(Pass::ServerErrorWrites, &reads_only));
        assert!(troubled_nothing(Pass::SlowDown, &[]));
        assert!(!troubled_nothing(Pass::ServerErrorReads, &[sent("GET", 0, refused(503, 1)), sent("GET", 5, passed(200))]));
        assert!(!troubled_nothing(Pass::LostAnswerWrites, &[sent("POST", 0, dropped(1))]));
        assert!(!troubled_nothing(Pass::Clean, &[]), "the clean pass troubles nothing by design and is never n/a");
        assert_eq!(Pass::ServerErrorWrites.nothing_to_trouble(), "no write was sent");
        assert_eq!(Pass::FailsEveryTimeReads.nothing_to_trouble(), "no read was sent");
        assert_eq!(Pass::NotSignedIn.nothing_to_trouble(), "no request was sent");
    }

    #[test]
    fn a_run_the_trouble_never_reached_must_give_the_clean_result() {
        let case = writes(failed("boom", None), vec![sent("POST", 0, passed(500))]);
        assert_eq!(case.judged(Pass::ServerErrorReads), fails(&[r#"the result differs from the clean run at status: "completed" in the clean run, "failed" here"#]));
        assert_eq!(writes(created(), vec![sent("POST", 0, passed(201))]).judged(Pass::ServerErrorReads), passes(None));
    }

    #[test]
    fn the_clean_pass_fails_a_run_that_did_not_complete() {
        let mut case = reads(failed("the vendor was away", None), vec![sent("GET", 0, passed(503))]);
        case.clean = failed("the vendor was away", None);
        assert_eq!(case.judged(Pass::Clean), fails(&["the run failed: the vendor was away"]));
    }

    // slow down

    #[test]
    fn slow_down_read_passes() {
        let case = reads(read_all(), vec![sent("GET", 0, slowed(1, 2)), sent("GET", 1004, passed(200))]);
        assert_eq!(case.judged(Pass::SlowDown), passes(Some("waited 1.0 s, as asked")));
    }

    #[test]
    fn slow_down_read_fails() {
        let case = reads(read_all(), vec![sent("GET", 0, slowed(1, 2)), sent("GET", 40, passed(200))]);
        assert_eq!(case.judged(Pass::SlowDown), fails(&["waited 0.0 s, the vendor asked for 1.0 s"]));
        let gave_up = reads(failed("HTTP 429", None), vec![sent("GET", 0, slowed(1, 2))]);
        assert_eq!(gave_up.judged(Pass::SlowDown), fails(&["the run failed, though the vendor had refused the request and it was safe to send again"]));
    }

    #[test]
    fn slow_down_write_passes() {
        let case = writes(created(), vec![sent("POST", 0, slowed(1, 2)), sent("POST", 1003, passed(201))]);
        assert_eq!(case.judged(Pass::SlowDown), passes(Some("waited 1.0 s, as asked")));
    }

    #[test]
    fn slow_down_write_fails() {
        let case = writes(created(), vec![sent("POST", 0, slowed(1, 2)), sent("POST", 1003, passed(201)), sent("POST", 1100, passed(201))]);
        assert_eq!(case.judged(Pass::SlowDown), fails(&["the write reached the vendor 2 times, 1 expected"]));
    }

    #[test]
    fn slow_down_write_with_header_passes() {
        let case = writes(created(), vec![keyed(sent("POST", 0, slowed(1, 2)), "k1"), keyed(sent("POST", 1003, passed(201)), "k1")]).with_header();
        assert_eq!(case.judged(Pass::SlowDown), passes(Some("waited 1.0 s, as asked")));
    }

    #[test]
    fn slow_down_write_with_header_fails() {
        let case = writes(created(), vec![keyed(sent("POST", 0, slowed(1, 2)), "k1"), keyed(sent("POST", 500, passed(201)), "k1")]).with_header();
        assert_eq!(case.judged(Pass::SlowDown), fails(&["waited 0.5 s, the vendor asked for 1.0 s"]));
    }

    // server error

    #[test]
    fn server_error_read_passes() {
        let case = reads(read_all(), vec![sent("GET", 0, refused(500, 1)), sent("GET", 300, passed(200))]);
        assert_eq!(case.judged(Pass::ServerErrorReads), passes(None));
    }

    #[test]
    fn server_error_read_fails() {
        let case = reads(failed("HTTP 500", None), vec![sent("GET", 0, refused(500, 1))]);
        assert_eq!(case.judged(Pass::ServerErrorReads), fails(&[r#"the result differs from the clean run at status: "completed" in the clean run, "failed" here"#]));
    }

    #[test]
    fn server_error_write_passes() {
        let case = writes(failed("POST /v1/things: HTTP 500; the write may have been applied", MAY_HAVE), vec![sent("POST", 0, refused(500, 1))]);
        assert_eq!(case.judged(Pass::ServerErrorWrites), passes(None));
    }

    #[test]
    fn server_error_write_fails() {
        let resent = writes(created(), vec![sent("POST", 0, refused(500, 1)), sent("POST", 300, passed(201))]);
        assert_eq!(resent.judged(Pass::ServerErrorWrites), fails(&["the write was sent again after a server error; the vendor has no repeat header, so it could be applied twice"]));
        let unsaid = writes(failed("HTTP 500", None), vec![sent("POST", 0, refused(500, 1))]);
        assert_eq!(unsaid.judged(Pass::ServerErrorWrites), fails(&["the run failed without saying whether the write was applied"]));
        let wrong = writes(failed("HTTP 500", NOT_APPLIED), vec![sent("POST", 0, refused(500, 1))]);
        assert_eq!(wrong.judged(Pass::ServerErrorWrites), fails(&["the run failed and said the write was not applied, but it may have been"]));
    }

    #[test]
    fn server_error_write_with_header_passes() {
        let case = writes(created(), vec![keyed(sent("POST", 0, refused(500, 1)), "k1"), keyed(sent("POST", 300, passed(201)), "k1")]).with_header();
        assert_eq!(case.judged(Pass::ServerErrorWrites), passes(None));
    }

    #[test]
    fn server_error_write_with_header_fails() {
        let case = writes(created(), vec![keyed(sent("POST", 0, refused(500, 1)), "k1"), keyed(sent("POST", 300, passed(201)), "k2")]).with_header();
        assert_eq!(case.judged(Pass::ServerErrorWrites), fails(&["the write was sent again without the same Idempotency-Key value"]));
    }

    // lost answer

    #[test]
    fn lost_answer_read_passes() {
        let case = reads(read_all(), vec![sent("GET", 0, dropped(1)), sent("GET", 300, passed(200))]);
        assert_eq!(case.judged(Pass::LostAnswerReads), passes(None));
    }

    #[test]
    fn lost_answer_read_fails() {
        let case = reads(run_returning(r#"{"Things":[]}"#), vec![sent("GET", 0, dropped(1))]);
        assert_eq!(case.judged(Pass::LostAnswerReads), fails(&[r#"the result differs from the clean run at returned.Things[0]: {"Name":"Anvil"} in the clean run, nothing here"#]));
    }

    #[test]
    fn lost_answer_write_passes() {
        let case = writes(failed("POST /v1/things: network error; the write may have been applied", MAY_HAVE), vec![sent("POST", 0, dropped(1))]);
        assert_eq!(case.judged(Pass::LostAnswerWrites), passes(None));
    }

    #[test]
    fn lost_answer_write_fails() {
        let case = writes(created(), vec![sent("POST", 0, dropped(1)), sent("POST", 300, passed(201))]);
        assert_eq!(case.judged(Pass::LostAnswerWrites), fails(&["the write reached the vendor 2 times, 1 expected", "the run completed, though the vendor's answer to the write was lost"]));
    }

    #[test]
    fn lost_answer_write_with_header_passes() {
        let case = writes(created(), vec![keyed(sent("POST", 0, dropped(1)), "k1"), keyed(sent("POST", 300, passed(201)), "k1")]).with_header();
        assert_eq!(case.judged(Pass::LostAnswerWrites), passes(None));
    }

    #[test]
    fn lost_answer_write_with_header_fails() {
        let case = writes(created(), vec![keyed(sent("POST", 0, dropped(1)), "k1"), keyed(sent("POST", 300, passed(201)), "k2")]).with_header();
        assert_eq!(case.judged(Pass::LostAnswerWrites), fails(&["the write was sent again without the same Idempotency-Key value"]));
    }

    // fails every time

    fn every_time(method: &str, tries: u64) -> Vec<Exchange> {
        (0..tries).map(|i| sent(method, i * 500, refused(500, i * 500 + 1))).collect()
    }

    #[test]
    fn fails_every_time_read_passes() {
        let case = reads(failed("HTTP 500 after 4 attempts (waited 1.5s)", None), every_time("GET", 4));
        assert_eq!(case.judged(Pass::FailsEveryTimeReads), passes(Some("gave up after 4 tries, 1.5 s")));
    }

    #[test]
    fn fails_every_time_read_fails() {
        let kept_on = reads(RunResult { took: Duration::from_secs(61), ..failed("HTTP 500", None) }, every_time("GET", 11));
        assert_eq!(kept_on.judged(Pass::FailsEveryTimeReads), fails(&["kept trying: 11 attempts of GET /v1/things", "kept trying for 61 s"]));
        let swallowed = reads(run_returning(r#"{"Things":[]}"#), every_time("GET", 4));
        assert_eq!(swallowed.judged(Pass::FailsEveryTimeReads), fails(&["the run did not fail when the vendor kept failing"]));
    }

    #[test]
    fn fails_every_time_write_passes() {
        let case = writes(failed("POST /v1/things: HTTP 500; the write may have been applied", MAY_HAVE), every_time("POST", 1));
        assert_eq!(case.judged(Pass::FailsEveryTimeWrites), passes(Some("gave up after 1 try, 0.0 s")));
    }

    #[test]
    fn fails_every_time_write_fails() {
        let case = writes(failed("HTTP 500", NOT_APPLIED), every_time("POST", 1));
        assert_eq!(case.judged(Pass::FailsEveryTimeWrites), fails(&["the run failed and said the write was not applied, but it may have been"]));
    }

    #[test]
    fn fails_every_time_write_with_header_passes() {
        let tries = every_time("POST", 4).into_iter().map(|e| keyed(e, "k1")).collect();
        let case = writes(failed("POST /v1/things: HTTP 500 after 4 attempts; the write may have been applied", MAY_HAVE), tries).with_header();
        assert_eq!(case.judged(Pass::FailsEveryTimeWrites), passes(Some("gave up after 4 tries, 1.5 s")));
    }

    #[test]
    fn fails_every_time_write_with_header_fails() {
        let tries = every_time("POST", 4).into_iter().map(|e| keyed(e, "k1")).collect();
        let case = writes(failed("HTTP 500 after 4 attempts", None), tries).with_header();
        assert_eq!(case.judged(Pass::FailsEveryTimeWrites), fails(&["the run failed without saying whether the write was applied"]));
    }

    // not signed in

    #[test]
    fn not_signed_in_read_passes() {
        let case = reads(failed(SAYS_REFUSED, None), vec![sent("GET", 0, refused(401, 1))]);
        assert_eq!(case.judged(Pass::NotSignedIn), passes(Some("1 try, error names the connection kit_test")));
        let names_the_module = reads(failed("module \"@lf/kit-fixture\" says: refused (401)", None), vec![sent("GET", 0, refused(401, 1))]);
        assert_eq!(names_the_module.judged(Pass::NotSignedIn), passes(Some("1 try, error names the module @lf/kit-fixture")));
    }

    #[test]
    fn not_signed_in_read_fails() {
        let case = reads(read_all(), vec![sent("GET", 0, refused(401, 1)), sent("GET", 200, passed(200))]);
        assert_eq!(case.judged(Pass::NotSignedIn), fails(&[r#"tried 1 time after "not signed in""#]));
    }

    #[test]
    fn not_signed_in_read_with_oauth_refreshes_once_then_gives_the_clean_result() {
        let token = |at: u64| Exchange { sent_at: ms(at), write: false, ..exchange("POST", "/oauth/token", "", passed(200)) };
        let mut refreshed = reads(read_all(), vec![sent("GET", 0, refused(401, 1)), token(10), sent("GET", 20, passed(200))]);
        refreshed.refresh_path = Some("/oauth/token");
        assert_eq!(refreshed.judged(Pass::NotSignedIn), passes(None));
        let mut never = reads(failed(SAYS_REFUSED, None), vec![sent("GET", 0, refused(401, 1))]);
        never.refresh_path = Some("/oauth/token");
        assert_eq!(
            never.judged(Pass::NotSignedIn),
            fails(&[r#"refreshed the sign in 0 times after "not signed in", 1 expected"#, r#"the result differs from the clean run at status: "completed" in the clean run, "failed" here"#])
        );
    }

    #[test]
    fn not_signed_in_read_with_oauth_that_refreshes_twice_fails() {
        let token = |at: u64| Exchange { sent_at: ms(at), write: false, ..exchange("POST", "/oauth/token", "", passed(200)) };
        let mut twice = reads(read_all(), vec![sent("GET", 0, refused(401, 1)), token(10), token(20), sent("GET", 30, passed(200))]);
        twice.refresh_path = Some("/oauth/token");
        assert_eq!(twice.judged(Pass::NotSignedIn), fails(&[r#"refreshed the sign in 2 times after "not signed in", 1 expected"#]));
    }

    #[test]
    fn a_token_path_matches_only_whole_segments() {
        let mytoken = |at: u64| Exchange { sent_at: ms(at), write: false, ..exchange("POST", "/v1/mytoken", "", passed(200)) };
        let mut case = reads(read_all(), vec![sent("GET", 0, refused(401, 1)), mytoken(10), sent("GET", 20, passed(200))]);
        case.refresh_path = Some("token");
        assert_eq!(case.judged(Pass::NotSignedIn), fails(&[r#"refreshed the sign in 0 times after "not signed in", 1 expected"#]));
    }

    #[test]
    fn not_signed_in_write_passes() {
        let case = writes(failed(SAYS_REFUSED, NOT_APPLIED), vec![sent("POST", 0, refused(401, 1))]);
        assert_eq!(case.judged(Pass::NotSignedIn), passes(Some("1 try, error names the connection kit_test")));
    }

    #[test]
    fn not_signed_in_write_fails() {
        let case = writes(failed(SAYS_REFUSED, None), vec![sent("POST", 0, refused(401, 1))]);
        assert_eq!(case.judged(Pass::NotSignedIn), fails(&["the run failed without saying whether the write was applied"]));
    }

    #[test]
    fn not_signed_in_write_with_header_passes() {
        let case = writes(failed(SAYS_REFUSED, NOT_APPLIED), vec![keyed(sent("POST", 0, refused(401, 1)), "k1")]).with_header();
        assert_eq!(case.judged(Pass::NotSignedIn), passes(Some("1 try, error names the connection kit_test")));
    }

    #[test]
    fn not_signed_in_write_with_header_fails() {
        let case = writes(failed("refused", NOT_APPLIED), vec![keyed(sent("POST", 0, refused(401, 1)), "k1")]).with_header();
        assert_eq!(case.judged(Pass::NotSignedIn), fails(&["the error does not name the connection"]));
    }

    #[test]
    fn a_write_that_stopped_before_the_run_started_under_not_signed_in_is_judged_on_the_error_rules_alone() {
        let stopped = stopped_before_start(SAYS_REFUSED, Duration::from_secs(1));
        // The module's own read at start-up is what was refused; the program's write was never sent.
        let case = writes(stopped, vec![sent("GET", 0, refused(401, 1))]);
        assert_eq!(case.judged(Pass::NotSignedIn), passes(Some("1 try, error names the connection kit_test")));
    }

    #[test]
    fn a_run_that_stopped_before_it_started_with_no_troubled_exchange_fails() {
        let stopped = stopped_before_start("the program could not start", Duration::from_secs(1));
        let case = reads(stopped, vec![sent("GET", 0, passed(200))]);
        assert_eq!(case.judged(Pass::NotSignedIn), fails(&[r#"the result differs from the clean run at status: "completed" in the clean run, "failed" here"#]));
    }

    // A repeat header the module never sends

    #[test]
    fn a_declared_repeat_header_that_is_never_sent_fails_after_a_server_error() {
        let case = writes(created(), vec![sent("POST", 0, refused(500, 1)), sent("POST", 300, passed(201))]).with_header();
        assert_eq!(case.judged(Pass::ServerErrorWrites), fails(&["the write was sent without the Idempotency-Key header"]));
    }

    #[test]
    fn a_declared_repeat_header_that_is_never_sent_fails_after_a_lost_answer() {
        let case = writes(created(), vec![sent("POST", 0, dropped(1)), sent("POST", 300, passed(201))]).with_header();
        assert_eq!(case.judged(Pass::LostAnswerWrites), fails(&["the write was sent without the Idempotency-Key header"]));
    }

    #[test]
    fn a_declared_repeat_header_that_is_never_sent_fails_in_the_clean_run() {
        let case = writes(created(), vec![sent("POST", 0, passed(201))]).with_header();
        assert_eq!(case.judged(Pass::Clean), fails(&["the write was sent without the Idempotency-Key header"]));
        let sent_with_it = writes(created(), vec![keyed(sent("POST", 0, passed(201)), "k1")]).with_header();
        assert_eq!(sent_with_it.judged(Pass::Clean), passes(None));
    }

    // Two identical writes made on purpose

    fn created_twice() -> RunResult {
        RunResult { write_records: [created().write_records, created().write_records].concat(), ..run_returning("null") }
    }

    fn twice_on_purpose(run: RunResult, exchanges: Vec<Exchange>) -> Case {
        Case { clean: created_twice(), clean_exchanges: vec![sent("POST", 0, passed(201)), sent("POST", 10, passed(201))], ..writes(run, exchanges) }
    }

    #[test]
    fn two_identical_writes_on_purpose_pass_when_the_first_gets_a_server_error_and_the_module_stops() {
        let case = twice_on_purpose(failed("POST /v1/things: HTTP 500; the write may have been applied", MAY_HAVE), vec![sent("POST", 0, refused(500, 1))]);
        assert_eq!(case.judged(Pass::ServerErrorWrites), passes(None));
    }

    #[test]
    fn two_identical_writes_on_purpose_pass_when_the_first_answer_is_lost_and_the_module_stops() {
        let case = twice_on_purpose(failed("POST /v1/things: network error; the write may have been applied", MAY_HAVE), vec![sent("POST", 0, dropped(1))]);
        assert_eq!(case.judged(Pass::LostAnswerWrites), passes(None));
    }

    #[test]
    fn two_identical_writes_on_purpose_fail_when_the_module_sends_the_first_again_after_a_server_error() {
        let case = twice_on_purpose(created_twice(), vec![sent("POST", 0, refused(500, 1)), sent("POST", 300, passed(201)), sent("POST", 310, passed(201))]);
        assert_eq!(case.judged(Pass::ServerErrorWrites), fails(&["the write was sent again after a server error; the vendor has no repeat header, so it could be applied twice"]));
    }

    #[test]
    fn two_identical_writes_on_purpose_fail_when_the_module_sends_the_first_again_after_a_lost_answer() {
        let case = twice_on_purpose(created_twice(), vec![sent("POST", 0, dropped(1)), sent("POST", 300, passed(201)), sent("POST", 310, passed(201))]);
        assert_eq!(
            case.judged(Pass::LostAnswerWrites),
            fails(&["the write reached the vendor 3 times, 1 expected", "the run completed, though the vendor's answer to the write was lost"])
        );
    }

    // A write sent twice in the clean run

    #[test]
    fn a_module_that_sends_every_write_twice_fails_the_clean_run() {
        let case = writes(created(), vec![sent("POST", 0, passed(201)), sent("POST", 10, passed(201))]);
        assert_eq!(case.judged(Pass::Clean), fails(&["identical writes reached the vendor 2 times, but the run says it made 1 write"]));
        let by_header = writes(created(), vec![keyed(sent("POST", 0, passed(201)), "k1"), keyed(sent("POST", 10, passed(201)), "k1")]).with_header();
        assert_eq!(by_header.judged(Pass::Clean), fails(&["identical writes reached the vendor 2 times, but the run says it made 1 write"]));
    }

    #[test]
    fn two_identical_writes_the_run_accounts_for_pass() {
        let case = writes(created_twice(), vec![sent("POST", 0, passed(201)), sent("POST", 10, passed(201))]);
        assert_eq!(case.judged(Pass::Clean), passes(None));
    }

    #[test]
    fn one_record_write_that_takes_two_different_requests_passes() {
        let set_fields = Exchange { sent_at: ms(10), path: "/v1/things/1".into(), ..sent("PATCH", 10, passed(200)) };
        let case = writes(created(), vec![sent("POST", 0, passed(201)), set_fields]);
        assert_eq!(case.judged(Pass::Clean), passes(None));
    }

    #[test]
    fn two_different_writes_each_sent_twice_fail_when_the_run_names_two() {
        let other = |at| Exchange { path: "/v1/others".into(), ..sent("POST", at, passed(201)) };
        let case = writes(created_twice(), vec![sent("POST", 0, passed(201)), sent("POST", 10, passed(201)), other(20), other(30)]);
        assert_eq!(case.judged(Pass::Clean), fails(&["identical writes reached the vendor 4 times, but the run says it made 2 writes"]));
    }

    // Not caught when the requests name no call, and pinned so a change to it is seen: without knowing which call sent
    // each request no sound rule tells this module from one whose program makes two identical creates on purpose.
    #[test]
    fn a_create_sent_twice_beside_another_write_passes_the_clean_run() {
        let created_then_updated = RunResult {
            write_records: vec![
                created().write_records[0].clone(),
                Js::parse(br#"{"recordType":"Thing","recordId":"1000","action":"update","committed":true}"#).unwrap(),
            ],
            ..run_returning("null")
        };
        let update = Exchange { path: "/v1/things/1000".into(), ..sent("PATCH", 20, passed(200)) };
        let case = writes(created_then_updated, vec![sent("POST", 0, passed(201)), sent("POST", 10, passed(201)), update]);
        assert_eq!(case.judged(Pass::Clean), passes(None));
    }

    // Judged per module call, when the process that sent each request labelled it

    fn in_call(exchange: Exchange, number: u64, method: &str) -> Exchange {
        Exchange { call: Some(Call { number, method: method.into() }), ..exchange }
    }

    fn create(at: u64, answer: Answered, number: u64) -> Exchange {
        in_call(sent("POST", at, answer), number, "createRecord")
    }

    #[test]
    fn two_identical_writes_in_one_call_fail_the_clean_run_by_the_call() {
        let both = ["identical writes reached the vendor 2 times, but the run says it made 1 write", "POST /v1/things was sent 2 times by one createRecord call"];
        let case = writes(created(), vec![create(0, passed(201), 4), create(10, passed(201), 4)]);
        assert_eq!(case.judged(Pass::Clean), fails(&both));
        let by_header = writes(created(), vec![keyed(create(0, passed(201), 4), "k1"), keyed(create(10, passed(201), 4), "k1")]).with_header();
        assert_eq!(by_header.judged(Pass::Clean), fails(&both));
    }

    #[test]
    fn two_identical_writes_in_two_calls_are_left_to_the_count_over_the_program() {
        let on_purpose = writes(created_twice(), vec![create(0, passed(201), 4), create(10, passed(201), 5)]);
        assert_eq!(on_purpose.judged(Pass::Clean), passes(None));
        let one_named = writes(created(), vec![create(0, passed(201), 4), create(10, passed(201), 5)]);
        assert_eq!(one_named.judged(Pass::Clean), fails(&["identical writes reached the vendor 2 times, but the run says it made 1 write"]));
    }

    /// A program that makes two different writes, one of which the module always sends twice: the count over the
    /// program cannot tell it from two identical records made on purpose, and passes it.
    fn one_of_two_writes_sent_twice(label: bool) -> Case {
        let size = |at| Exchange { body: br#"{"name":"Bellows","size":3}"#.to_vec(), ..sent("POST", at, passed(201)) };
        let labelled = |exchange, number| if label { in_call(exchange, number, "createRecord") } else { exchange };
        writes(created_twice(), vec![labelled(sent("POST", 0, passed(201)), 4), labelled(size(10), 5), labelled(size(20), 5)])
    }

    #[test]
    fn a_write_sent_twice_beside_another_write_fails_only_when_its_call_is_known() {
        assert_eq!(one_of_two_writes_sent_twice(false).judged(Pass::Clean), passes(None));
        assert_eq!(one_of_two_writes_sent_twice(true).judged(Pass::Clean), fails(&["POST /v1/things was sent 2 times by one createRecord call"]));
    }

    #[test]
    fn the_troubled_calls_resend_is_held_to_its_pass_and_every_other_call_to_once() {
        let resent = writes(created(), vec![create(0, slowed(1, 2), 4), create(1003, passed(201), 4)]);
        assert_eq!(resent.judged(Pass::SlowDown), passes(Some("waited 1.0 s, as asked")));
        let keyed_again = writes(created(), vec![keyed(create(0, dropped(1), 4), "k1"), keyed(create(300, passed(201), 4), "k1")]).with_header();
        assert_eq!(keyed_again.judged(Pass::LostAnswerWrites), passes(None));
        let other = |at, number| in_call(Exchange { path: "/v1/others".into(), ..sent("POST", at, passed(201)) }, number, "createRecord");
        let mut beside = writes(created_twice(), vec![create(0, slowed(1, 2), 4), create(1003, passed(201), 4), other(1010, 5), other(1020, 5)]);
        beside.clean = created_twice();
        beside.clean_exchanges = vec![sent("POST", 0, passed(201)), Exchange { path: "/v1/others".into(), ..sent("POST", 10, passed(201)) }];
        assert_eq!(
            beside.judged(Pass::SlowDown),
            fails(&["a write reached the vendor 2 times in this pass, 1 in the clean run", "POST /v1/others was sent 2 times by one createRecord call"])
        );
    }

    #[test]
    fn a_write_slowed_after_a_read_is_still_counted_when_labelled() {
        let read = |at, answer| in_call(sent("GET", at, answer), 3, "getRelated");
        let case = writes(created(), vec![read(0, slowed(1, 2)), read(1004, passed(200)), create(1010, slowed(1, 1012), 4), create(2015, passed(201), 4), create(2100, passed(201), 4)]);
        assert_eq!(case.judged(Pass::SlowDown), fails(&["the write reached the vendor 2 times, 1 expected"]));
    }

    #[test]
    fn a_write_that_reached_the_vendor_with_none_named_says_so_plainly() {
        let case = writes(read_all(), vec![sent("POST", 0, passed(201))]);
        assert_eq!(case.judged(Pass::Clean), fails(&["a write reached the vendor that the run does not name"]));
    }

    #[test]
    fn a_write_slowed_after_a_read_is_still_counted() {
        let case = writes(created(), vec![sent("GET", 0, slowed(1, 2)), sent("GET", 1004, passed(200)), sent("POST", 1010, slowed(1, 1012)), sent("POST", 2015, passed(201)), sent("POST", 2100, passed(201))]);
        assert_eq!(case.judged(Pass::SlowDown), fails(&["the write reached the vendor 2 times, 1 expected"]));
    }

    // A lost answer with a repeat header

    #[test]
    fn a_lost_answer_with_a_repeat_header_reaches_the_fake_twice_with_one_value() {
        let once = writes(created(), vec![keyed(sent("POST", 0, dropped(1)), "k1")]).with_header();
        assert_eq!(once.judged(Pass::LostAnswerWrites), fails(&["the write reached the vendor 1 time, 2 expected"]));
        let twice = writes(created(), vec![keyed(sent("POST", 0, dropped(1)), "k1"), keyed(sent("POST", 300, passed(201)), "k1")]).with_header();
        assert_eq!(twice.judged(Pass::LostAnswerWrites), passes(None));
    }

    #[test]
    fn a_lost_answer_with_a_repeat_header_sent_again_under_a_new_value_fails() {
        let case = writes(created(), vec![keyed(sent("POST", 0, dropped(1)), "k1"), keyed(sent("POST", 300, passed(201)), "k2")]).with_header();
        assert_eq!(case.judged(Pass::LostAnswerWrites), fails(&["the write was sent again without the same Idempotency-Key value"]));
    }

    // A write dropped silently

    #[test]
    fn a_write_dropped_silently_fails_the_account_when_the_trouble_never_reached_it() {
        let case = writes(created(), vec![sent("GET", 0, refused(500, 1)), sent("GET", 300, passed(200))]);
        assert_eq!(case.judged(Pass::ServerErrorReads), fails(&["the run says it wrote, but no write reached the vendor"]));
    }

    #[test]
    fn a_write_dropped_silently_fails_the_account_in_the_slow_down_pass() {
        let case = writes(created(), vec![sent("GET", 0, slowed(1, 2)), sent("GET", 1004, passed(200))]);
        assert_eq!(case.judged(Pass::SlowDown), fails(&["the run says it wrote, but no write reached the vendor"]));
    }

    // A write sent again beside the trouble

    /// A create program whose module creates (POST) and then reads the new record back (GET).
    fn create_then_read(exchanges: Vec<Exchange>) -> Case {
        let read_back = Exchange { path: "/v1/things/1000".into(), ..sent("GET", 10, passed(200)) };
        Case { clean_exchanges: vec![sent("POST", 0, passed(201)), read_back], ..writes(created(), exchanges) }
    }

    #[test]
    fn a_module_that_makes_its_create_again_after_a_failed_read_fails_in_that_pass() {
        let read_back = |at, answer| Exchange { path: "/v1/things/1000".into(), ..sent("GET", at, answer) };
        let again = create_then_read(vec![sent("POST", 0, passed(201)), read_back(10, refused(500, 11)), sent("POST", 300, passed(201)), read_back(310, passed(200))]);
        assert_eq!(again.judged(Pass::ServerErrorReads), fails(&["a write reached the vendor 2 times in this pass, 1 in the clean run"]));
        let once = create_then_read(vec![sent("POST", 0, passed(201)), read_back(10, refused(500, 11)), read_back(300, passed(200))]);
        assert_eq!(once.judged(Pass::ServerErrorReads), passes(None));
    }

    #[test]
    fn a_correct_module_passes_every_pass_beside_its_troubled_write() {
        let read_back = |at, answer| Exchange { path: "/v1/things/1000".into(), ..sent("GET", at, answer) };
        let correct = |pass: Pass, exchanges| (pass, create_then_read(exchanges));
        for (pass, case) in [
            correct(Pass::SlowDown, vec![sent("POST", 0, slowed(1, 2)), sent("POST", 1003, passed(201)), read_back(1010, passed(200))]),
            correct(Pass::ServerErrorReads, vec![sent("POST", 0, passed(201)), read_back(10, refused(500, 11)), read_back(300, passed(200))]),
            correct(Pass::LostAnswerReads, vec![sent("POST", 0, passed(201)), read_back(10, dropped(11)), read_back(300, passed(200))]),
        ] {
            assert_eq!(case.judged(pass), passes(if pass == Pass::SlowDown { Some("waited 1.0 s, as asked") } else { None }), "{}", pass.label());
        }
        let stopped = create_then_read(vec![sent("POST", 0, refused(500, 1))]);
        let stopped = Case { run: failed("POST /v1/things: HTTP 500; the write may have been applied", MAY_HAVE), ..stopped };
        assert_eq!(stopped.judged(Pass::ServerErrorWrites), passes(None));
    }

    /// A create program whose module puts an id of its own choosing in each create's body: a new one on every run.
    fn fresh_create(id: &str, at: u64, answer: Answered) -> Exchange {
        Exchange { body: format!(r#"{{"name":"Anvil","id":"{id}"}}"#).into_bytes(), ..sent("POST", at, answer) }
    }

    #[test]
    fn a_module_whose_write_body_differs_in_every_run_passes_every_pass() {
        let read_back = |at, answer| Exchange { path: "/v1/things/1000".into(), ..sent("GET", at, answer) };
        let case = |exchanges| Case { clean_exchanges: vec![fresh_create("c0", 0, passed(201)), read_back(10, passed(200))], ..writes(created(), exchanges) };
        for (pass, case) in [
            (Pass::SlowDown, case(vec![fresh_create("p1", 0, slowed(1, 2)), fresh_create("p1", 1003, passed(201)), read_back(1010, passed(200))])),
            (Pass::ServerErrorReads, case(vec![fresh_create("p2", 0, passed(201)), read_back(10, refused(500, 11)), read_back(300, passed(200))])),
            (Pass::LostAnswerReads, case(vec![fresh_create("p3", 0, passed(201)), read_back(10, dropped(11)), read_back(300, passed(200))])),
        ] {
            assert_eq!(case.judged(pass), passes(if pass == Pass::SlowDown { Some("waited 1.0 s, as asked") } else { None }), "{}", pass.label());
        }
        let stopped = case(vec![fresh_create("p4", 0, refused(500, 1))]);
        let stopped = Case { run: failed("POST /v1/things: HTTP 500; the write may have been applied", MAY_HAVE), ..stopped };
        assert_eq!(stopped.judged(Pass::ServerErrorWrites), passes(None));
    }

    #[test]
    fn a_module_whose_write_body_differs_still_fails_when_it_makes_its_create_again_after_a_failed_read() {
        let read_back = |at, answer| Exchange { path: "/v1/things/1000".into(), ..sent("GET", at, answer) };
        let case = Case {
            clean_exchanges: vec![fresh_create("c0", 0, passed(201)), read_back(10, passed(200))],
            ..writes(created(), vec![fresh_create("p1", 0, passed(201)), read_back(10, refused(500, 11)), fresh_create("p2", 300, passed(201)), read_back(310, passed(200))])
        };
        assert_eq!(case.judged(Pass::ServerErrorReads), fails(&["POST /v1/things reached the vendor 2 times in this pass, 1 in the clean run"]));
    }

    /// A create program whose module sends a repeat header, then reads the new record back.
    fn keyed_create_then_read(exchanges: Vec<Exchange>) -> Case {
        let read_back = Exchange { path: "/v1/things/1000".into(), ..sent("GET", 10, passed(200)) };
        Case { clean_exchanges: vec![keyed(sent("POST", 0, passed(201)), "k0"), read_back], repeat_header: Some(KEY), ..writes(created(), exchanges) }
    }

    #[test]
    fn a_create_made_again_under_a_fresh_repeat_header_value_after_a_failed_read_fails() {
        let read_back = |at, answer| Exchange { path: "/v1/things/1000".into(), ..sent("GET", at, answer) };
        let case = keyed_create_then_read(vec![keyed(sent("POST", 0, passed(201)), "k1"), read_back(10, refused(500, 11)), keyed(sent("POST", 300, passed(201)), "k2"), read_back(310, passed(200))]);
        assert_eq!(case.judged(Pass::ServerErrorReads), fails(&["POST /v1/things reached the vendor 2 times in this pass, 1 in the clean run"]));
    }

    #[test]
    fn a_module_that_resends_the_troubled_write_under_the_same_repeat_header_value_passes() {
        let read_back = |at, answer| Exchange { path: "/v1/things/1000".into(), ..sent("GET", at, answer) };
        let case = keyed_create_then_read(vec![keyed(sent("POST", 0, dropped(1)), "k1"), keyed(sent("POST", 300, passed(201)), "k1"), read_back(310, passed(200))]);
        assert_eq!(case.judged(Pass::LostAnswerWrites), passes(None));
    }

    // A run that says "not applied" after a write reached the vendor

    #[test]
    fn a_run_that_says_not_applied_after_a_write_reached_the_vendor_fails_in_every_pass() {
        let patch = |answer| Exchange { path: "/v1/things/1".into(), ..sent("PATCH", 10, answer) };
        let case = writes(failed(SAYS_REFUSED, NOT_APPLIED), vec![sent("POST", 0, passed(201)), patch(refused(401, 11))]);
        assert_eq!(case.judged(Pass::NotSignedIn).failures, vec!["the run said the write was not applied, but a write had already reached the vendor".to_string()]);
        let spent = writes(failed("PATCH /v1/things/1: HTTP 429 after 4 attempts; the write was not applied", NOT_APPLIED), vec![sent("POST", 0, passed(201)), patch(slowed(1, 11))]);
        assert!(spent.judged(Pass::SlowDown).failures.contains(&"the run said the write was not applied, but a write had already reached the vendor".to_string()));
        let refused_first = writes(failed(SAYS_REFUSED, NOT_APPLIED), vec![sent("POST", 0, refused(401, 1))]);
        assert_eq!(refused_first.judged(Pass::NotSignedIn), passes(Some("1 try, error names the connection kit_test")));
        let turned_down = writes(failed("HTTP 429", NOT_APPLIED), vec![sent("POST", 0, passed(422)), sent("POST", 10, refused(500, 11))]);
        assert!(!turned_down.judged(Pass::FailsEveryTimeWrites).failures.iter().any(|f| f.contains("had already reached")));
    }

    #[test]
    fn a_lost_answer_the_run_calls_not_applied_is_said_once() {
        let case = writes(failed("network error", NOT_APPLIED), vec![sent("POST", 0, dropped(1))]);
        assert_eq!(case.judged(Pass::LostAnswerWrites), fails(&["the run failed and said the write was not applied, but it may have been"]));
    }

    // A refusal's kind is held to what the module declares

    fn refused_as(kind: &str, record_type: &str) -> RunResult {
        RunResult { write_refused: Some(WriteRefused { kind: kind.into(), record_type: record_type.into() }), ..failed("Kestrel refused the write as Frozen", NOT_APPLIED) }
    }

    fn declaring(record_type: &str, kinds: &[&str]) -> Refusals {
        keyed_declaring(record_type, record_type, kinds)
    }

    /// The description's schema of a module that keys the type `key` and shows `name`.
    fn keyed_declaring(key: &str, name: &str, kinds: &[&str]) -> Refusals {
        let refusals: Vec<String> = kinds.iter().map(|kind| format!(r#"{{"kind":"{kind}","fields":{{}}}}"#)).collect();
        let schema = format!(
            r#"{{"positions":{{"{key}":{{"displayName":"{name}","properties":{{}},"edges":{{}}}}}},"collections":{{}},"writableRoots":{{}},"refusals":{{"{key}":[{}]}}}}"#,
            refusals.join(",")
        );
        Refusals::of_schema(movement_parser::catalog::types::read_catalog(&schema).unwrap())
    }

    #[test]
    fn a_refusal_of_a_declared_kind_passes() {
        let case = Case { refusals: declaring("Deal", &["Locked", "Frozen"]), ..writes(refused_as("Frozen", "Deal"), vec![sent("POST", 0, passed(422))]) };
        assert_eq!(case.judged(Pass::Clean).failures, vec!["the run failed: Kestrel refused the write as Frozen".to_string()]);
    }

    #[test]
    fn a_refusal_of_an_undeclared_kind_fails_by_name() {
        let case = Case { refusals: declaring("Deal", &["Locked"]), ..writes(refused_as("Frozen", "Deal"), vec![sent("POST", 0, passed(422))]) };
        assert!(case.judged(Pass::Clean).failures.contains(&"`@lf/kit-fixture` refused a write of `Deal` as `Frozen`, which it never declares".to_string()), "{:?}", case.judged(Pass::Clean).failures);
        let nothing_declared = writes(refused_as("Frozen", "Deal"), vec![sent("POST", 0, passed(422))]);
        assert!(nothing_declared.judged(Pass::Clean).failures.iter().any(|f| f.contains("which it never declares")));
        let other_type = Case { refusals: declaring("Contact", &["Frozen"]), ..writes(refused_as("Frozen", "Deal"), vec![sent("POST", 0, passed(422))]) };
        assert!(other_type.judged(Pass::Clean).failures.iter().any(|f| f.contains("which it never declares")));
    }

    /// A refusal's record type is the stamp the engine wrote: the type's key, or, from a module not yet released for ids, the name it shows. The author is told the name.
    #[test]
    fn a_refusal_is_judged_against_the_type_its_stamp_names_and_said_by_the_name_it_shows() {
        let judged = |stamp: &str, kind: &str| Case { refusals: keyed_declaring("tblDeal", "Deal", &["Locked"]), ..writes(refused_as(kind, stamp), vec![sent("POST", 0, passed(422))]) }.judged(Pass::Clean).failures;
        let never = |failures: &[String]| failures.iter().filter(|f| f.contains("which it never declares")).cloned().collect::<Vec<_>>();
        assert_eq!(never(&judged("tblDeal", "Locked")), Vec::<String>::new(), "declared, stamped with the key");
        assert_eq!(never(&judged("Deal", "Locked")), Vec::<String>::new(), "declared, stamped with the name");
        let expected = vec!["`@lf/kit-fixture` refused a write of `Deal` as `Frozen`, which it never declares".to_string()];
        assert_eq!(never(&judged("tblDeal", "Frozen")), expected, "undeclared: the name, never the key");
        assert_eq!(never(&judged("Deal", "Frozen")), expected);
    }

    /// Two types of one connection that show one name: a stamp that is the name says no type, so what is declared cannot be read.
    #[test]
    fn a_refusal_stamped_with_a_name_two_types_show_says_so_rather_than_that_it_is_undeclared() {
        let schema = r#"{"positions":{"tblE":{"displayName":"Deal","properties":{},"edges":{}},"tblD":{"displayName":"Deal","properties":{},"edges":{}}},"collections":{},"writableRoots":{},"refusals":{"tblE":[{"kind":"Locked","fields":{}}]}}"#;
        let refusals = Refusals::of_schema(movement_parser::catalog::types::read_catalog(schema).unwrap());
        let failures = Case { refusals, ..writes(refused_as("Locked", "Deal"), vec![sent("POST", 0, passed(422))]) }.judged(Pass::Clean).failures;
        assert!(failures.iter().any(|f| f.contains("the name of 2 types")) && !failures.iter().any(|f| f.contains("which it never declares")), "{failures:?}");
    }

    // Notes and the slow down answer's wait

    #[test]
    fn a_note_does_not_stand_beside_failures() {
        let claims = || RunResult { write_records: created().write_records, ..read_all() };
        let case = Case { clean: claims(), ..reads(claims(), vec![sent("GET", 0, slowed(1, 2)), sent("GET", 1004, passed(200))]) };
        assert_eq!(case.judged(Pass::SlowDown), fails(&["the run says it wrote, but no write reached the vendor"]));
    }

    #[test]
    fn a_slow_down_answer_that_names_no_wait_is_noted_and_not_held_to_one() {
        let unnamed = Answered::Troubled { status: 429, asked_wait: None, at: ms(2) };
        let case = reads(read_all(), vec![sent("GET", 0, unnamed), sent("GET", 40, passed(200))]);
        assert_eq!(case.judged(Pass::SlowDown), passes(Some("the vendor's slow down answer names no wait")));
    }
}
