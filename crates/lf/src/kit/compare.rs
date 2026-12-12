//! One program's run as the kit reads it back, and where two such runs differ.

use std::time::Duration;

use crate::json::Js;
use crate::segment::WriteRefused;

pub struct RunResult {
    pub run_id: String,
    pub status: String,
    /// What the program returned, unwrapped from `{ "value" }` when it has that form.
    pub returned: Js,
    pub write_records: Vec<Js>,
    pub error: Option<String>,
    pub write_failed: Option<String>,
    /// The kind a module refused the run's write with, and the record type written.
    pub write_refused: Option<WriteRefused>,
    /// Each function of a module the run called, by its catalog key (`@acme/dictionary/define`), in the order its trace has them.
    pub functions_called: Vec<String>,
    pub took: Duration,
}

/// Why the kit has no run of a program to read back.
#[derive(Debug)]
pub enum NoRun {
    /// `listen-fire run` failed before a run existed, as it does when the module's types come from the account and reading them failed.
    BeforeStart { error: String, took: Duration, said: String },
    /// It never started, printed no JSON, ran past its limit, or could not be read back.
    Unreadable(String),
    /// The kit could not start its own `listen-fire`: never judged, it stops the kit.
    Kit(String),
}

impl NoRun {
    /// What the report says of it.
    pub fn why(&self) -> &str {
        match self {
            NoRun::BeforeStart { said, .. } => said,
            NoRun::Unreadable(why) | NoRun::Kit(why) => why,
        }
    }
}

impl From<String> for NoRun {
    fn from(why: String) -> NoRun {
        NoRun::Unreadable(why)
    }
}

impl From<super::Stop> for NoRun {
    fn from(stop: super::Stop) -> NoRun {
        match stop {
            super::Stop::Module(why) => NoRun::Unreadable(why),
            super::Stop::Kit(why) => NoRun::Kit(why),
        }
    }
}

/// The first place two runs' results differ, ignoring run ids and timings: "<path>: <clean value> in the clean run, <other value> here".
pub fn first_difference(clean: &RunResult, other: &RunResult) -> Option<String> {
    if clean.status != other.status {
        return Some(format!("status: {} in the clean run, {} here", Js::str(&clean.status).to_json(), Js::str(&other.status).to_json()));
    }
    difference("returned", Some(&clean.returned), Some(&other.returned))
        .or_else(|| difference("writeRecords", Some(&Js::Arr(clean.write_records.clone())), Some(&Js::Arr(other.write_records.clone()))))
}

fn difference(path: &str, clean: Option<&Js>, other: Option<&Js>) -> Option<String> {
    match (clean, other) {
        (Some(Js::Arr(a)), Some(Js::Arr(b))) => (0..a.len().max(b.len())).find_map(|i| difference(&format!("{path}[{i}]"), a.get(i), b.get(i))),
        (Some(Js::Obj(a)), Some(Js::Obj(b))) => a.keys().chain(b.keys().filter(|key| !a.contains_key(*key))).find_map(|key| difference(&member(path, key), a.get(key), b.get(key))),
        (a, b) if a == b => None,
        (a, b) => Some(format!("{path}: {} in the clean run, {} here", shown(a), shown(b))),
    }
}

fn member(path: &str, key: &str) -> String {
    let plain = key.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if plain { format!("{path}.{key}") } else { format!("{path}[{}]", Js::str(key).to_json()) }
}

const SHOWN_AT_MOST: usize = 120;

fn shown(value: Option<&Js>) -> String {
    let Some(value) = value else { return "nothing".into() };
    let json = value.to_json();
    match json.char_indices().nth(SHOWN_AT_MOST) {
        Some((cut, _)) => format!("{}…", &json[..cut]),
        None => json,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn run_returning(returned: &str) -> RunResult {
        RunResult {
            run_id: "run-1".into(),
            status: "completed".into(),
            returned: Js::parse(returned.as_bytes()).unwrap(),
            write_records: vec![],
            error: None,
            write_failed: None,
            write_refused: None,
            functions_called: vec![],
            took: Duration::from_millis(100),
        }
    }

    #[test]
    fn identical_runs_have_no_difference() {
        let clean = run_returning(r#"{"Things":[{"Name":"a"}]}"#);
        let other = RunResult { run_id: "run-2".into(), took: Duration::from_secs(3), ..run_returning(r#"{"Things":[{"Name":"a"}]}"#) };
        assert_eq!(first_difference(&clean, &other), None);
    }

    #[test]
    fn first_difference_names_the_path_and_both_values() {
        let clean = run_returning(r#"{"Things":[{"Name":"z"},{"Name":"a"}]}"#);
        let other = run_returning(r#"{"Things":[{"Name":"z"},{"Name":"b"}]}"#);
        assert_eq!(first_difference(&clean, &other).as_deref(), Some(r#"returned.Things[1].Name: "a" in the clean run, "b" here"#));
    }

    #[test]
    fn a_missing_record_and_a_different_status_are_differences() {
        let clean = run_returning(r#"{"Things":[{"Name":"a"}]}"#);
        let shorter = run_returning(r#"{"Things":[]}"#);
        assert_eq!(first_difference(&clean, &shorter).as_deref(), Some(r#"returned.Things[0]: {"Name":"a"} in the clean run, nothing here"#));
        let failed = RunResult { status: "failed".into(), ..run_returning(r#"{"Things":[{"Name":"a"}]}"#) };
        assert_eq!(first_difference(&clean, &failed).as_deref(), Some(r#"status: "completed" in the clean run, "failed" here"#));
    }

    #[test]
    fn write_records_are_compared_ids_included() {
        let clean = RunResult { write_records: vec![Js::parse(br#"{"recordId":"1000","action":"create"}"#).unwrap()], ..run_returning("null") };
        let other = RunResult { write_records: vec![Js::parse(br#"{"recordId":"1001","action":"create"}"#).unwrap()], ..run_returning("null") };
        assert_eq!(first_difference(&clean, &other).as_deref(), Some(r#"writeRecords[0].recordId: "1000" in the clean run, "1001" here"#));
    }
}
