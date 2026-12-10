//! 0.17's date functions take a date (`Date.addDays`, `Date.daysBetween`,
//! `Date.format`, `DateTime.at`) or a date and time (`DateTime.toIso`).
//! Each old call (evaluated as the engine evaluates it; the checker now
//! refuses it) is held to its rewrite over every value its type allows and
//! over the values a module may hand back that the declared type does not
//! allow. Where the answers agree for every value the type allows, the
//! upgrade makes the rewrite unasked; where they differ for a value the
//! type allows, only with `--all`.
use super::text_joined::tried_answer;
use crate::js::Js;
use serde_json::{Value as Json, json};

fn outcome(text: &str, x: &Json) -> Result<Js, String> {
    tried_answer(text, json!({ "x": x, "y": x }))
}

/// The same answer: numbers by `same_value`, anything else by how it
/// reads; a failed run only against a failed run.
fn same(a: &Result<Js, String>, b: &Result<Js, String>) -> bool {
    match (a, b) {
        (Ok(Js::Number(x)), Ok(Js::Number(y))) => x == y || (x.is_nan() && y.is_nan()),
        (Ok(a), Ok(b)) => format!("{a:?}") == format!("{b:?}"),
        (Err(_), Err(_)) => true,
        _ => false,
    }
}

/// What a value is held as: a date and time with an offset, with a space
/// (which this release reads as one), a date, written out, text that reads
/// as none, empty, and absent.
const HELD: [&str; 6] = ["2026-03-12", "2026-03-12T23:30:00-05:00", "2026-03-12 23:30:00-05:00", "12 March 2026", "soon", ""];

fn held() -> Vec<Json> {
    HELD.into_iter().map(Json::from).chain([Json::Null]).collect()
}

/// What a call answers where it reads as a date: the written day, or
/// absent.
fn answered(text: &str, x: &Json) -> String {
    match outcome(text, x) {
        Ok(js) => format!("{js:?}"),
        Err(e) => format!("fails: {}", e.chars().take(60).collect::<String>()),
    }
}

/// Text handed to a function that reads a date, a date and time or a
/// pattern is read first, and the rewrite reads it as the old call did, for
/// every text (one that reads as none and an absent value included):
/// `Date.addDays` and `Date.daysBetween` read the date written at the start
/// of the text, `Date.parse` does too; `Date.format` and `DateTime.toIso`
/// read it as an instant, `DateTime.parse` does too.
#[test]
fn a_text_read_first_answers_what_the_text_answered() {
    for x in held() {
        for (old, new) in [
            ("Date.addDays(x, 7)", "Date.addDays(Date.parse(x), 7)"),
            // A text literal is text too: the upgrade reads both
            // (crates/lf upgrade's a_date_shift_of_text_is_rewritten_unasked).
            ("Date.daysBetween(x, \"2026-04-01\")", "Date.daysBetween(Date.parse(x), Date.parse(\"2026-04-01\"))"),
            ("Date.daysBetween(\"2026-04-01\", x)", "Date.daysBetween(Date.parse(\"2026-04-01\"), Date.parse(x))"),
            ("Date.daysBetween(x, y)", "Date.daysBetween(Date.parse(x), Date.parse(y))"),
            ("Date.format(x, \"YYYY-MM-DD HH:mm\")", "DateTime.format(DateTime.parse(x), \"YYYY-MM-DD HH:mm\")"),
            ("Date.format(x, \"MMMM D, YYYY\")", "DateTime.format(DateTime.parse(x), \"MMMM D, YYYY\")"),
            ("DateTime.toIso(x)", "DateTime.toIso(DateTime.parse(x))"),
        ] {
            assert!(same(&outcome(old, &x), &outcome(new, &x)), "{old} against {new} over {x}: {} against {}", answered(old, &x), answered(new, &x));
        }
    }
}

/// A date and time handed to `Date.format` is read as an instant, which
/// `DateTime.format` does too: the same for every one it holds.
#[test]
fn a_date_and_time_formatted_answers_what_the_date_format_answered() {
    for x in held() {
        for pattern in ["YYYY-MM-DD HH:mm", "MMMM D, YYYY", "dddd ss"] {
            let (old, new) = (format!("Date.format(x, \"{pattern}\")"), format!("DateTime.format(x, \"{pattern}\")"));
            assert!(same(&outcome(&old, &x), &outcome(&new, &x)), "{pattern} over {x}");
        }
    }
}

/// A date handed to `DateTime.toIso` is midnight UTC, which `DateTime.at`
/// answers for a date, absent included. A date field that holds a date and
/// time, or text that reads as no date, answers otherwise: a value a module
/// should not hand back for its declared type, so the rewrite is unasked.
#[test]
fn a_date_written_in_utc_is_midnight() {
    for x in ["2026-03-12", "2026-12-31", "12 March 2026"].into_iter().map(Json::from).chain([Json::Null]) {
        assert!(same(&outcome("DateTime.toIso(x)", &x), &outcome("DateTime.toIso(DateTime.at(x, \"00:00\", \"UTC\"))", &x)), "{x}");
    }
    // With a `T` and with a space, which this release reads as the same
    // instant: the old call wrote the UTC instant, the day is midnight of
    // the written day.
    for held in ["2026-03-12T23:30:00-05:00", "2026-03-12 23:30:00-05:00"].map(Json::from) {
        assert_eq!(answered("DateTime.toIso(x)", &held), "String(JsString(\"2026-03-13T04:30:00.000Z\"))", "{held}");
        assert_eq!(answered("DateTime.toIso(x)", &held), answered("DateTime.parse(x)", &held), "{held}");
        assert_eq!(answered("DateTime.toIso(DateTime.at(x, \"00:00\", \"UTC\"))", &held), "String(JsString(\"2026-03-12T00:00:00.000Z\"))", "{held}");
    }
    // Reads as no date: the old call answered absent, the day fails the run.
    for x in [json!("soon"), json!("")] {
        assert!(matches!(outcome("DateTime.toIso(x)", &x), Ok(Js::Null)), "{x}");
        assert!(outcome("DateTime.toIso(DateTime.at(x, \"00:00\", \"UTC\"))", &x).is_err(), "{x}");
    }
}

/// A date and time handed to a function that reads the date written at its
/// start (`Date.addDays`, `Date.daysBetween`, `DateTime.at`): the written
/// day is the 12th; `DateTime.toDate` takes the UTC day, the 13th. Both are
/// values the type allows, so the rewrite is made only with `--all`.
#[test]
fn a_date_and_time_read_as_its_utc_day_answers_otherwise() {
    for held in ["2026-03-12T23:30:00-05:00", "2026-03-12 23:30:00-05:00"].map(Json::from) {
        assert_eq!(answered("Date.addDays(x, 0)", &held), "String(JsString(\"2026-03-12\"))");
        assert_eq!(answered("Date.addDays(DateTime.toDate(x), 0)", &held), "String(JsString(\"2026-03-13\"))");
        assert_eq!(answered("Date.daysBetween(x, \"2026-03-12\")", &held), "Number(0.0)");
        assert_eq!(answered("Date.daysBetween(DateTime.toDate(x), \"2026-03-12\")", &held), "Number(-1.0)");
        assert_eq!(answered("DateTime.at(x, \"07:00\", \"Europe/Berlin\")", &held), "String(JsString(\"2026-03-12T06:00:00.000Z\"))");
        assert_eq!(answered("DateTime.at(DateTime.toDate(x), \"07:00\", \"Europe/Berlin\")", &held), "String(JsString(\"2026-03-13T06:00:00.000Z\"))");
    }
    // An instant in the evening of one zone and the morning of the next
    // that reads the same day either way is the same.
    let held = json!("2026-03-12T10:00:00Z");
    assert_eq!(answered("Date.addDays(x, 0)", &held), answered("Date.addDays(DateTime.toDate(x), 0)", &held));
}

/// Text handed to `DateTime.at` that reads as no date failed the run; read
/// by `Date.parse` first it answers absent. A date it reads is read as it
/// was: `--all` for this difference alone.
#[test]
fn a_wall_clock_on_unreadable_text_failed_and_now_answers_absent() {
    for x in held() {
        let (old, new) = ("DateTime.at(x, \"07:00\", \"Europe/Berlin\")", "DateTime.at(Date.parse(x), \"07:00\", \"Europe/Berlin\")");
        let unreadable = matches!(x.as_str(), Some("soon" | ""));
        assert_eq!(same(&outcome(old, &x), &outcome(new, &x)), !unreadable, "{x}");
        if unreadable {
            assert!(outcome(old, &x).is_err() && matches!(outcome(new, &x), Ok(Js::Null)), "{x}");
        }
    }
}
