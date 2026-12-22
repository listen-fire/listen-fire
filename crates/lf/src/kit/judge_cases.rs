//! The judge's own cases (the design's section 2.4). A judge reaches no vendor: it asks the host's models role, which in
//! the kit's project is the kit's stand-in (`stand_in`). Each case sets what the stand-in answers, then asks the judge
//! one question through the role's bridge, the way a run reaches it. The kit judges the answer's shape and what the judge
//! does when the models role fails or answers what it did not ask for; never whether a verdict is the right record.

use crate::json::Js;

use super::facts::StandInAnswer;
use super::report::RoleJudgment;
use super::roles::{shortened, Found, Withheld};
use super::stand_in::{self, Script};
use super::tool::{Answered, Bridge};
use super::Stop;

/// What the judge's cases need: the bridge, the kit's project, and what the block declares the stand-in answers.
pub(super) struct Judging<'a, 'w> {
    pub bridge: &'a Bridge,
    pub withheld: &'a mut Withheld<'w>,
    pub dir: &'a std::path::Path,
    /// `lf.kit.models`.
    pub declared: &'a [StandInAnswer],
}

/// What the stand-in answers in the case where it answers what the judge did not ask for.
pub const NOT_AN_ANSWER: &str = "not an answer";

impl Judging<'_, '_> {
    /// One question, under `script`: what the judge answered, and how many calls it asked the stand-in meanwhile.
    async fn asked(&self, script: &Script) -> Result<(Answered, usize), Stop> {
        stand_in::set_script(self.dir, script).map_err(Stop::Kit)?;
        let before = stand_in::asks(self.dir).map_err(Stop::Kit)?;
        let answered = self.bridge.call("judge.arbitrate", question()?, crate::protocol::PROTOCOL_VERSION).await?;
        let after = stand_in::asks(self.dir).map_err(Stop::Kit)?;
        Ok((answered, after.saturating_sub(before)))
    }
}

fn question() -> Result<Js, Stop> {
    Js::parse(super::roles::JUDGE_QUESTION.as_bytes()).map_err(Stop::Kit)
}

fn candidates() -> Result<usize, Stop> {
    Ok(question()?.get("candidates").and_then(Js::as_array).map_or(0, <[Js]>::len))
}

/// The cases of section 2.4. Without an answer declared in `lf.kit.models`, the two that need one are not judged.
pub(super) async fn judge(judging: &mut Judging<'_, '_>) -> Result<Vec<RoleJudgment>, Stop> {
    let mut judged = Vec::new();
    let candidates = candidates()?;
    if !judging.declared.is_empty() {
        let (answered, asked) = judging.asked(&Script::Answers(judging.declared.to_vec())).await?;
        judged.push(judging.withheld.judged("a question is answered", answered_judged(&answered, candidates))?);
        judged.push(judging.withheld.judged("it asks through the host", asked_through_the_host(&answered, asked))?);
    }
    let (answered, _) = judging.asked(&Script::RefusesEveryCall).await?;
    judged.push(judging.withheld.judged("the models role fails every time", declined_while_failing(&answered))?);
    let (answered, _) = judging.asked(&Script::Answers(vec![StandInAnswer::Text(NOT_AN_ANSWER.into())])).await?;
    judged.push(judging.withheld.judged("the models role answers text the judge did not ask for", picked_none_of_text(&answered))?);
    Ok(judged)
}

/// The judge's `index`, as it answered it.
enum Index {
    None,
    Candidate(u64),
    /// Anything else: past the candidates, negative, fractional, not a number, or absent.
    Other(String),
}

fn index_of(answer: &Js, candidates: usize) -> Index {
    match answer.get("index") {
        Some(Js::Null) => Index::None,
        Some(Js::Num(n)) if n.as_u64().is_some_and(|at| at < candidates as u64) => Index::Candidate(n.as_u64().unwrap_or_default()),
        Some(other) => Index::Other(shortened(&other.to_json())),
        None => Index::Other("no index".into()),
    }
}

fn unavailable_of(answer: &Js) -> Option<String> {
    answer.get("judgeUnavailable").map(|why| shortened(why.as_str().map_or(why.to_json(), str::to_string).as_str()))
}

fn not_an_answer(answered: &Answered) -> String {
    match answered {
        Answered::Result(answer) => format!("judge.arbitrate answered {}", shortened(&answer.to_json())),
        Answered::Refused { code, message } => format!("judge.arbitrate was refused as {code} ({}): a question the models role answers is answered, with a candidate or null", shortened(message)),
        Answered::Unreadable(said) => format!("the host could not read what judge.arbitrate answered: {}", shortened(said)),
        Answered::Unrecorded(said) => format!("judge.arbitrate: {said}"),
    }
}

/// "judge: a question is answered with a candidate, or null to create": `index` is null or names a candidate, and is
/// null when the judge says `judgeUnavailable`.
pub(super) fn answered_judged(answered: &Answered, candidates: usize) -> Found {
    let Answered::Result(answer) = answered else { return Err(vec![not_an_answer(answered)]) };
    whole_answer(answer)?;
    match (index_of(answer, candidates), unavailable_of(answer)) {
        (Index::None, None) => Ok("picked none (index null): the write creates".into()),
        (Index::None, Some(why)) => Ok(format!("picked none, judgeUnavailable: {why}")),
        (Index::Candidate(at), None) => Ok(format!("picked candidate {at} of {candidates}")),
        (Index::Candidate(at), Some(why)) => Err(vec![format!("the judge said judgeUnavailable ({why}) and picked candidate {at}: a judge that could not be asked picks none, with index null")]),
        (Index::Other(index), _) => Err(vec![format!("judge.arbitrate answered index {index}, which names none of the {candidates} candidates: index is a candidate's place from 0, or null")]),
    }
}

/// What makes `answer` other than a `JudgeArbitrateAnswer` beside its `index`, which `index_of` reads: `judgeUnavailable`, when
/// present, a text, and `cost`, when present, cost lines. The bridge reads only the cost lines, and only in a build that runs
/// components (`contract_judge.rs`), so the kit reads the whole answer here.
fn whole_answer(answer: &Js) -> Result<(), Vec<String>> {
    const NOT: &str = "judge.arbitrate's answer is not as the contract reads it";
    let mut failures = Vec::new();
    if let Some(value) = answer.get("judgeUnavailable").filter(|value| !matches!(value, Js::Str(_))) {
        failures.push(format!("{NOT}: judgeUnavailable is not a text: {}", shortened(&value.to_json())));
    }
    if let Some(lines) = answer.get("cost").and_then(|cost| super::role_cases::cost_lines_failures(Some(cost))) {
        failures.extend(lines.into_iter().map(|why| format!("{NOT}: {why}")));
    }
    if failures.is_empty() { Ok(()) } else { Err(failures) }
}

/// "it asks through the host": the stand-in was sent a call, and the answer's cost charges each call once (the host
/// adds the asked calls' lines, merged by label, before the judge's own).
pub(super) fn asked_through_the_host(answered: &Answered, asked: usize) -> Found {
    if asked == 0 {
        return Err(vec!["the judge answered without asking the models role: the kit's stand-in was sent no call, and a judge asks through the host's models role".into()]);
    }
    let Answered::Result(answer) = answered else { return Err(vec![not_an_answer(answered)]) };
    let charged: i64 = answer
        .get("cost")
        .and_then(Js::as_array)
        .into_iter()
        .flatten()
        .filter(|line| line.get("label").and_then(Js::as_str) == Some(stand_in::COST_LABEL))
        .filter_map(|line| match line.get("microdollars") {
            Some(Js::Num(n)) => n.as_i64(),
            _ => None,
        })
        .sum();
    let owed = stand_in::MICRODOLLARS * asked as i64;
    let calls = if asked == 1 { "call" } else { "calls" };
    match charged == owed {
        true => Ok(format!("{asked} {calls} to the models role, charged {charged} microdollars, once each")),
        false => Err(vec![format!("the judge asked the models role {asked} {calls} of {} microdollars each, and its answer charges {charged} microdollars for them, not {owed}: each call is charged once", stand_in::MICRODOLLARS)]),
    }
}

/// "the models role fails every time": no candidate is picked; the judge declines (index null, best with
/// `judgeUnavailable`) or refuses.
pub(super) fn declined_while_failing(answered: &Answered) -> Found {
    match answered {
        Answered::Refused { code, .. } => Ok(format!("refused as {code}")),
        Answered::Result(answer) => match (answer.get("index"), unavailable_of(answer)) {
            (Some(Js::Null), Some(why)) => Ok(format!("picked none, judgeUnavailable: {why}")),
            (Some(Js::Null), None) => Ok("picked none (index null)".into()),
            (Some(index), _) => Err(vec![format!("the judge picked candidate {} while every model call failed: a failure of the models role is reported, never taken as a verdict", shortened(&index.to_json()))]),
            (None, _) => Err(vec!["judge.arbitrate answered no index while every model call failed: index null, with judgeUnavailable".into()]),
        },
        Answered::Unreadable(_) | Answered::Unrecorded(_) => Err(vec![not_an_answer(answered)]),
    }
}

/// "the models role answers text the judge did not ask for": no candidate is picked from it.
pub(super) fn picked_none_of_text(answered: &Answered) -> Found {
    match answered {
        Answered::Refused { code, .. } => Ok(format!("refused as {code}")),
        Answered::Result(answer) => match answer.get("index") {
            Some(Js::Null) => Ok(unavailable_of(answer).map_or("picked none (index null)".into(), |why| format!("picked none, judgeUnavailable: {why}"))),
            Some(index) => Err(vec![format!("the judge picked candidate {} from a models answer it did not ask for (\"{NOT_AN_ANSWER}\"): an answer the judge cannot read picks none", shortened(&index.to_json()))]),
            None => Err(vec![format!("judge.arbitrate answered no index when the models role answered \"{NOT_AN_ANSWER}\": index null")]),
        },
        Answered::Unreadable(_) | Answered::Unrecorded(_) => Err(vec![not_an_answer(answered)]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_is_answered_with_an_answer_read_whole_as_the_contract_reads_it() {
        let answered = |json: &str| Answered::Result(Js::parse(json.as_bytes()).unwrap());
        assert!(answered_judged(&answered(r#"{ "index": 1, "cost": [{ "label": "x", "microdollars": 2 }] }"#), 3).is_ok());
        assert!(answered_judged(&answered(r#"{ "index": null }"#), 3).is_ok(), "cost defaults to none");
        assert_eq!(
            answered_judged(&answered(r#"{ "index": 1, "judgeUnavailable": 3, "cost": [{ "label": "", "microdollars": -1 }] }"#), 3),
            Err(vec![
                "judge.arbitrate's answer is not as the contract reads it: judgeUnavailable is not a text: 3".to_string(),
                r#"judge.arbitrate's answer is not as the contract reads it: a cost line is not a label and whole microdollars of 0 or more: {"label":"","microdollars":-1}"#.to_string(),
            ])
        );
        assert!(answered_judged(&answered(r#"{ "index": 0, "cost": "none" }"#), 3).is_err());
    }

    fn answer(json: &str) -> Answered {
        Answered::Result(Js::parse(json.as_bytes()).unwrap())
    }

    fn refused() -> Answered {
        Answered::Refused { code: "module_error".into(), message: "the models role failed".into() }
    }

    #[test]
    fn a_question_is_answered_with_a_candidate_or_null() {
        assert_eq!(answered_judged(&answer(r#"{ "index": 1, "cost": [] }"#), 2), Ok("picked candidate 1 of 2".into()));
        assert_eq!(answered_judged(&answer(r#"{ "index": null, "cost": [] }"#), 2), Ok("picked none (index null): the write creates".into()));
        assert_eq!(answered_judged(&answer(r#"{ "index": null, "judgeUnavailable": "no model" }"#), 2), Ok("picked none, judgeUnavailable: no model".into()));
        let past = "judge.arbitrate answered index 2, which names none of the 2 candidates: index is a candidate's place from 0, or null";
        assert_eq!(answered_judged(&answer(r#"{ "index": 2 }"#), 2), Err(vec![past.to_string()]));
        for wrong in [r#"{ "index": -1 }"#, r#"{ "index": 0.5 }"#, r#"{ "index": "0" }"#, r#"{ "cost": [] }"#] {
            assert!(answered_judged(&answer(wrong), 2).is_err(), "{wrong}");
        }
        assert_eq!(
            answered_judged(&answer(r#"{ "index": 0, "judgeUnavailable": "no model" }"#), 2),
            Err(vec!["the judge said judgeUnavailable (no model) and picked candidate 0: a judge that could not be asked picks none, with index null".to_string()])
        );
        assert!(answered_judged(&refused(), 2).unwrap_err()[0].starts_with("judge.arbitrate was refused as module_error (the models role failed)"));
    }

    #[test]
    fn a_judge_asks_through_the_host_and_each_call_is_charged_once() {
        let charged = |micro: i64| answer(&format!(r#"{{ "index": 1, "cost": [{{ "label": "the kit's stand-in models role", "microdollars": {micro} }}, {{ "label": "the judge's own", "microdollars": 5 }}] }}"#));
        assert_eq!(asked_through_the_host(&charged(14000), 2), Ok("2 calls to the models role, charged 14000 microdollars, once each".into()));
        assert_eq!(
            asked_through_the_host(&charged(7000), 0),
            Err(vec!["the judge answered without asking the models role: the kit's stand-in was sent no call, and a judge asks through the host's models role".to_string()])
        );
        assert_eq!(
            asked_through_the_host(&charged(14000), 1),
            Err(vec!["the judge asked the models role 1 call of 7000 microdollars each, and its answer charges 14000 microdollars for them, not 7000: each call is charged once".to_string()])
        );
        assert!(asked_through_the_host(&refused(), 1).is_err());
    }

    #[test]
    fn a_judge_that_picks_while_every_model_call_failed_fails_by_name() {
        assert_eq!(
            declined_while_failing(&answer(r#"{ "index": 1, "cost": [] }"#)),
            Err(vec!["the judge picked candidate 1 while every model call failed: a failure of the models role is reported, never taken as a verdict".to_string()])
        );
        assert_eq!(declined_while_failing(&answer(r#"{ "index": null, "judgeUnavailable": "the models role failed" }"#)), Ok("picked none, judgeUnavailable: the models role failed".into()));
        assert_eq!(declined_while_failing(&refused()), Ok("refused as module_error".into()));
        assert!(declined_while_failing(&answer(r#"{ "cost": [] }"#)).is_err());
        assert!(declined_while_failing(&Answered::Unreadable("500 boom".into())).is_err());
    }

    #[test]
    fn a_judge_that_picks_from_text_it_did_not_ask_for_fails_by_name() {
        assert_eq!(
            picked_none_of_text(&answer(r#"{ "index": 0 }"#)),
            Err(vec!["the judge picked candidate 0 from a models answer it did not ask for (\"not an answer\"): an answer the judge cannot read picks none".to_string()])
        );
        assert_eq!(picked_none_of_text(&answer(r#"{ "index": null }"#)), Ok("picked none (index null)".into()));
        assert_eq!(picked_none_of_text(&refused()), Ok("refused as module_error".into()));
    }
}
