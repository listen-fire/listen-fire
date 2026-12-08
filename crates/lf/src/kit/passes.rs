//! What each pass of the kit asks of a run. Here, the rule every pass applies:
//! the run's own account of its writes agrees with what reached the fake.

use std::collections::BTreeMap;

use super::compare::RunResult;
use super::proxy::{Answered, Exchange};
use crate::json::Js;

/// One write as the fake saw it: two requests with the same key are the same write sent again.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum WriteKey {
    /// The value of the module's declared repeat header.
    Repeat(String),
    Request { method: String, path: String, body: Vec<u8> },
}

/// Each distinct write that reached the fake, with how many times it did.
pub fn writes_reached(exchanges: &[Exchange], repeat_header: Option<&str>) -> BTreeMap<WriteKey, usize> {
    let mut reached = BTreeMap::new();
    for exchange in exchanges.iter().filter(|e| e.write) {
        let arrived = match &exchange.answer {
            Answered::Passed { status, .. } => (200..300).contains(status),
            Answered::Dropped { .. } => true,
            Answered::Troubled { .. } | Answered::Unreachable { .. } => false,
        };
        if !arrived {
            continue;
        }
        let repeat = repeat_header.and_then(|header| exchange.headers.iter().find(|(name, _)| name.eq_ignore_ascii_case(header))).map(|(_, value)| value.clone());
        let key = match repeat {
            Some(value) => WriteKey::Repeat(value),
            None => WriteKey::Request { method: exchange.method.clone(), path: exchange.path.clone(), body: exchange.body.clone() },
        };
        *reached.entry(key).or_insert(0) += 1;
    }
    reached
}

const WRITING_ACTIONS: &[&str] = &["create", "update", "delete", "link", "unlink"];

/// A run that says it wrote more than reached the fake: the module reported a write it never made.
pub fn account_failure(run: &RunResult, reached: &BTreeMap<WriteKey, usize>) -> Option<String> {
    let said = run
        .write_records
        .iter()
        .filter(|record| Js::is_true(record.get("committed")) && record.get("action").and_then(Js::as_str).is_some_and(|action| WRITING_ACTIONS.contains(&action)))
        .count();
    match (said, reached.len()) {
        (said, reached) if said <= reached => None,
        (_, 0) => Some("the run says it wrote, but no write reached the vendor".into()),
        (said, reached) => Some(format!("the run says it made {said} writes, but only {reached} reached the vendor")),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::time::Instant;

    use super::*;
    use crate::kit::compare::tests::run_returning;

    pub(crate) fn exchange(method: &str, path: &str, query: &str, answer: Answered) -> Exchange {
        Exchange { method: method.into(), path: path.into(), query: query.into(), headers: vec![], body: vec![], write: method != "GET", sent_at: Instant::now(), answer }
    }

    pub(crate) fn passed(status: u16) -> Answered {
        Answered::Passed { status, headers: vec![], body: vec![], at: Instant::now() }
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
}
