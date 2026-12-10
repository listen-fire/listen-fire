//! 0.17's rewrites of a function that reads a value as one type, given a
//! value whose type the checker knows: `Number.parse(n)` is `n`, the retired
//! `Date.from(x)` and `DateTime.from(x)` are named by what `x` is. Each old
//! call (evaluated as the engine evaluates it; the checker now refuses it)
//! is held here to its rewrite over the values its type allows, and over
//! the values a module may hand back that its declared type does not allow,
//! where the answers differ and the rewrite goes by the declared type.
use super::text_joined::{held_answer, tried_answer};
use crate::js::Js;
use serde_json::{Value as Json, json};

fn answer(text: &str, x: &Json) -> Js {
    held_answer(text, json!({ "x": x, "big": 1e308 }))
}

/// The same value: numbers by `same_value` (`NaN` is itself), text by its
/// characters.
fn same(a: &Js, b: &Js) -> bool {
    match (a, b) {
        (Js::Number(x), Js::Number(y)) => x == y || (x.is_nan() && y.is_nan()),
        _ => format!("{a:?}") == format!("{b:?}"),
    }
}

/// A number is its own number, present or absent. An infinite one (a sum
/// past the largest number) the old call answered absent: the rewrite is
/// made only with `--all`.
#[test]
fn number_parse_of_a_number_is_the_number_unless_it_is_infinite() {
    for x in [json!(7), json!(1.5), json!(-0.0), json!(0), json!(1.7e12), json!(-3.25), Json::Null] {
        let (old, new) = (answer("Number.parse(x)", &x), answer("x", &x));
        assert!(same(&old, &new), "{x}: {old:?} against {new:?}");
    }
    for (old, new) in [("Number.parse(big * 10)", "big * 10"), ("Number.parse(-big * 10)", "-big * 10")] {
        assert!(matches!(answer(old, &Json::Null), Js::Null), "{old}");
        assert!(matches!(answer(new, &Json::Null), Js::Number(n) if n.is_infinite()), "{new}");
    }
    // Arithmetic answers absent where JavaScript answers NaN or an
    // infinity of a division: neither reaches the call.
    for divided in ["1 / 0", "0 / 0"] {
        assert!(matches!(answer(divided, &Json::Null), Js::Null), "{divided}");
    }
}

/// A module that declared a number and hands back text: the old call read
/// the number out of it, the value itself is the text (the rewrite goes by
/// the declared type).
#[test]
fn number_parse_of_a_number_held_as_text_read_it_where_the_value_itself_is_the_text() {
    for (held, old) in [("7", Some(7.0)), (" 7 ", Some(7.0)), ("1,000", None), ("", None)] {
        let x = json!(held);
        match (answer("Number.parse(x)", &x), old) {
            (Js::Number(n), Some(want)) => assert_eq!(n, want, "{held:?}"),
            (Js::Null, None) => {}
            (other, _) => panic!("{held:?}: {other:?}"),
        }
        assert!(same(&answer("x", &x), &Js::str(held)), "{held:?}");
    }
}

/// Texts a date or a date and time arrives as, and ones that read as none.
const TEXTS: [&str; 10] = ["2026-03-12", "12 March 2026", "2026-03-12T23:30:00-05:00", "2026-03-12 10:00:30+01:00", "2026-03-12T10:00", " 2026-03-12T10:00:00Z ", "2026-02-30T09:30", "12/03/2026", "soon", ""];

/// `Date.from` of text is `DateTime.toDate(DateTime.parse(x))`, of a date
/// and time `DateTime.toDate(x)`, of a date the value itself: the same
/// answer for every value of each type (a written date, absent included).
#[test]
fn date_from_is_its_rewrite_for_every_value_of_each_type() {
    for text in TEXTS.into_iter().map(Json::from).chain([Json::Null]) {
        assert!(same(&answer("Date.from(x)", &text), &answer("DateTime.toDate(DateTime.parse(x))", &text)), "{text}");
    }
    for at in ["2026-03-12T23:30:00-05:00", "2026-03-12T10:00:00.000Z"].into_iter().map(Json::from).chain([Json::Null]) {
        assert!(same(&answer("Date.from(DateTime.parse(x))", &at), &answer("DateTime.toDate(DateTime.parse(x))", &at)), "{at}");
    }
    for day in ["2026-03-12", "2026-12-31"].into_iter().map(Json::from).chain([Json::Null]) {
        assert!(same(&answer("Date.from(Date.parse(x))", &day), &answer("Date.parse(x)", &day)), "{day}");
    }
}

/// `DateTime.from` of text is `DateTime.parse(x)`; of a date
/// `DateTime.at(x, "00:00", "UTC")`. Of a date and time it wrote the
/// instant again in UTC with milliseconds, where the value itself is kept as
/// it is held: the same instant, other text (so `--all`).
#[test]
fn date_time_from_is_its_rewrite_but_of_a_date_and_time_held_with_an_offset() {
    for text in TEXTS.into_iter().map(Json::from).chain([Json::Null]) {
        assert!(same(&answer("DateTime.from(x)", &text), &answer("DateTime.parse(x)", &text)), "{text}");
    }
    for day in ["2026-03-12", "2026-12-31"].into_iter().map(Json::from).chain([Json::Null]) {
        assert!(same(&answer("DateTime.from(Date.parse(x))", &day), &answer("DateTime.at(Date.parse(x), \"00:00\", \"UTC\")", &day)), "{day}");
    }
    let held = json!("2026-03-12T23:30:00-05:00");
    assert!(same(&answer("DateTime.from(x)", &held), &Js::str("2026-03-13T04:30:00.000Z")));
    assert!(same(&answer("x", &held), &Js::str("2026-03-12T23:30:00-05:00")));
}

/// A module that declared a date or a date and time and hands back
/// something else: the rewrite goes by the declared type, and answers
/// otherwise. Pinned for the migration guide.
#[test]
fn a_retired_date_of_a_value_a_module_should_not_hand_back_answers_otherwise() {
    // A date field holding a date and time: the old call took the UTC day,
    // the value itself is the text; `DateTime.at` reads the written date.
    let x = json!("2026-03-12T23:30:00-05:00");
    assert!(same(&answer("Date.from(x)", &x), &Js::str("2026-03-13")));
    assert!(same(&answer("x", &x), &Js::str("2026-03-12T23:30:00-05:00")));
    assert!(same(&answer("DateTime.from(x)", &x), &Js::str("2026-03-13T04:30:00.000Z")));
    assert!(same(&answer("DateTime.at(x, \"00:00\", \"UTC\")", &x), &Js::str("2026-03-12T00:00:00.000Z")));
    // A date field holding text that reads as no date, or a boolean: the
    // old call answered absent; `DateTime.at` fails the run. Holding a
    // number, the old call read it as milliseconds since 1970.
    for x in [json!("soon"), json!(""), json!(true)] {
        assert!(matches!(answer("DateTime.from(x)", &x), Js::Null), "{x}");
        assert!(tried_answer("DateTime.at(x, \"00:00\", \"UTC\")", json!({ "x": x })).is_err(), "{x}");
    }
    let x = json!(1.7e12);
    assert!(same(&answer("DateTime.from(x)", &x), &Js::str("2023-11-14T22:13:20.000Z")));
    assert!(tried_answer("DateTime.at(x, \"00:00\", \"UTC\")", json!({ "x": x })).is_err());
    // A date and time field holding a number: `DateTime.toDate` reads it as
    // the old call did; the value itself in place of `DateTime.from` is the
    // number (that row is `--all` already).
    assert!(same(&answer("Date.from(x)", &x), &answer("DateTime.toDate(x)", &x)));
    assert!(same(&answer("x", &x), &Js::Number(1.7e12)));
}

/// The refusals of a parse or `DateTime.toDate` given the type it already
/// holds: the value itself, over the values the type allows (a date
/// written, absent included).
#[test]
fn a_parse_given_its_own_type_is_the_value_itself() {
    for day in ["2026-03-12", "2026-12-31"].into_iter().map(Json::from).chain([Json::Null]) {
        assert!(same(&answer("Date.parse(Date.parse(x))", &day), &answer("Date.parse(x)", &day)), "{day}");
        assert!(same(&answer("DateTime.toDate(Date.parse(x))", &day), &answer("Date.parse(x)", &day)), "{day}");
    }
    // A date and time is the same instant, written as it is held.
    let held = json!("2026-03-12T23:30:00-05:00");
    let instant = answer("DateTime.parse(x)", &held);
    assert!(same(&instant, &Js::str("2026-03-13T04:30:00.000Z")));
    assert!(same(&answer("DateTime.parse(DateTime.parse(x))", &held), &instant));
    assert!(same(&answer("DateTime.parse(x)", &json!("2026-03-12")), &answer("DateTime.at(Date.parse(x), \"00:00\", \"UTC\")", &json!("2026-03-12"))));
}

/// `Date.parse` of a date and time, and `DateTime.parse` of a date: the
/// remedy the checker names answers the same.
#[test]
fn a_parse_given_the_other_type_is_its_remedy() {
    for text in TEXTS.into_iter().map(Json::from).chain([Json::Null]) {
        assert!(same(&answer("Date.parse(DateTime.parse(x))", &text), &answer("DateTime.toDate(DateTime.parse(x))", &text)), "{text}");
    }
    for day in ["2026-03-12", "2026-12-31"].into_iter().map(Json::from).chain([Json::Null]) {
        assert!(same(&answer("DateTime.parse(Date.parse(x))", &day), &answer("DateTime.at(Date.parse(x), \"00:00\", \"UTC\")", &day)), "{day}");
    }
}

/// A date field a sheet like source holds empty reaches the program as the
/// empty text (`empty_date.rs`), not as absent. Every old call of it
/// answered absent: the value itself is the empty text, and `DateTime.at`
/// fails the run. So each rewrite of a date is made only with `--all`.
#[test]
fn an_empty_date_field_answers_absent_from_the_old_call_and_otherwise_from_its_rewrite() {
    let x = json!("");
    for (old, new) in [("Date.from(x)", "x"), ("Date.parse(x)", "x"), ("DateTime.toDate(x)", "x")] {
        assert!(matches!(answer(old, &x), Js::Null), "{old}");
        assert!(same(&answer(new, &x), &Js::str("")), "{new}");
    }
    assert!(matches!(answer("DateTime.from(x)", &x), Js::Null));
    assert!(matches!(answer("DateTime.parse(x)", &x), Js::Null));
    assert!(matches!(answer("DateTime.toIso(x)", &x), Js::Null));
    for new in ["DateTime.at(x, \"00:00\", \"UTC\")", "DateTime.toIso(DateTime.at(x, \"00:00\", \"UTC\"))"] {
        assert!(tried_answer(new, json!({ "x": x })).is_err(), "{new}");
    }
    // A date and time field held empty: the value itself was never the
    // answer of `DateTime.toDate`, which answers absent as the old call did.
    assert!(same(&answer("Date.from(x)", &x), &answer("DateTime.toDate(x)", &x)));
}

/// A number that is not one is reachable: arithmetic past the largest number
/// gives an infinity, and an infinity minus itself, times 0, or modulo
/// anything is `NaN` (only division and modulo by 0 are answered absent). A
/// module's JSON cannot carry one, but a program can make one and sort it.
#[test]
fn arithmetic_past_the_largest_number_can_make_a_number_that_is_not_one() {
    for made in ["big * 10 - big * 10", "big * 10 * 0", "big * 10 % 2", "-big * 10 + big * 10"] {
        assert!(matches!(answer(made, &Json::Null), Js::Number(n) if n.is_nan()), "{made}");
    }
}

/// `TONUMBER` is not a rename of `Number.parse`: it read an absent value as
/// 0, and an infinite text as an infinity, where `Number.parse` answers
/// absent for both. The rewrite is made only with `--all`.
#[test]
fn tonumber_and_number_parse_answer_alike_except_for_an_absent_value_and_an_infinity() {
    let number = |n: f64| format!("{:?}", Js::Number(n));
    let cases = [
        (Json::Null, number(0.0), "Null".to_string()),
        (json!(""), "Null".to_string(), "Null".to_string()),
        (json!("12"), number(12.0), number(12.0)),
        (json!("abc"), "Null".to_string(), "Null".to_string()),
        (json!("Infinity"), number(f64::INFINITY), "Null".to_string()),
    ];
    for (x, old, new) in cases {
        let (got_old, got_new) = (format!("{:?}", answer("TONUMBER(x)", &x)), format!("{:?}", answer("Number.parse(x)", &x)));
        assert_eq!((got_old, got_new), (old, new), "{x}");
    }
}

/// A list's length and its existence, written as the older language wrote
/// them (`length(x)`, `EXISTS(x)`), against their rewrites (`count(x)`,
/// `count(x) > 0`): over a list, an empty list and an absent one they answer
/// alike, and so does the existence of a list a module hands back as the
/// empty text (as a sheet does for an empty cell), but its length does not:
/// it was no characters long, where it is one member to a count.
#[test]
fn a_lists_existence_is_its_rewrite_and_its_length_is_not_for_an_empty_text() {
    let shown = |text: &str, x: &Json| format!("{:?}", answer(text, x));
    for x in [json!([1, 2, 3]), json!([]), json!([null]), Json::Null] {
        assert_eq!(shown("length(x)", &x), shown("count(x)", &x), "length of {x}");
    }
    for x in [json!([1, 2, 3]), json!([]), json!([null]), Json::Null, json!("")] {
        assert_eq!(shown("EXISTS(x)", &x), shown("count(x) > 0", &x), "exists of {x}");
    }
    let x = json!("");
    assert_eq!((shown("length(x)", &x), shown("count(x)", &x)), ("Number(0.0)".to_string(), "Number(1.0)".to_string()));
}
