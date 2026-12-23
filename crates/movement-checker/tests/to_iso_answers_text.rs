//! 0.17: `DateTime.toIso(x)` answers text, where before it answered a date.
//! A program that compared that answer with a date and time, or handed it
//! to a function's parameter or a module's field that takes one, is refused
//! there by the one mismatch the place raises; where `x` is itself a date or
//! a date and time, the message names `x` and the fix removes the call,
//! asked (the call wrote the value in UTC; movement-engine's
//! embed::to_iso_value holds the differences).

#[path = "support/sides.rs"]
mod sides;
use sides::check_source;
#[path = "support/places.rs"]
mod places;
use places::{Diagnostic, applied, is_safe};
use movement_checker::CheckOptions;
use movement_parser::catalog::types::CatalogSnapshot;

const CATALOG: &str = r#"{"adapters":{"shop":{"canFire":true,"constructionArgs":[],"schemas":{"":{"positions":{
  "Order":{"properties":{"Note":"text","Close":"date","At":"datetime"},"edges":{}}},
  "collections":{"Orders":{"target":"Order","listenable":true}},
  "writableRoots":{"Order":{"fields":{"Note":"text","Close":"date","At":"datetime"},"resultShape":{"externalId":"text","At":"datetime"}}},"supportsInPlaceUpdate":true}}}
},"credentials":{},"plugins":{"remind":{"args":["at"],"requiredArgs":["at"],"argTypes":{"at":"datetime"},"output":{"kind":"value","type":"text"}}}}"#;

fn program(body: &str) -> String {
    format!("import {{ shop }} from adapters\nimport {{ remind }} from plugins\nco = connect shop\nfunction g(d: <datetime>) {{\n  return d\n}}\nfunction go(o: <co-[:Orders]->>, a: <datetime>, stamp: <datetime>, day: <date>, s: <text>, xs: <datetime[]>) {{\n{body}\n  return 1\n}}\n")
}

fn told(source: &str) -> Vec<Diagnostic> {
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(source, &CatalogSnapshot::load(CATALOG).unwrap(), options).unwrap().into_iter().filter(|d| d.code != "MOV_LAZY_RETIRED").collect()
}

const REMEDY: &str = "`DateTime.toIso` answers the text of a datetime, and the value itself is a datetime: write `a`; the call wrote it in UTC (and as absent where it read none), where the value itself is kept as it is held, so `listen-fire upgrade --all` applies it";

/// Each place a date and time is wanted: the one diagnostic, its message,
/// the fix's exact text (asked), and the fixed program clean.
#[test]
fn a_to_iso_answer_where_a_date_and_time_is_wanted_is_the_value_itself() {
    let iff = |condition: &str| format!("  if ({condition}) {{\n    return 2\n  }}");
    for (body, code, said, after) in [
        (iff("DateTime.toIso(a) > stamp"), "MOV_COMPARE_TYPE_MISMATCH", "Can't compare a text to a datetime", iff("a > stamp")),
        (iff("stamp == DateTime.toIso(a)"), "MOV_COMPARE_TYPE_MISMATCH", "Can't compare a datetime to a text", iff("stamp == a")),
        (iff("DateTime.toIso(a) > day"), "MOV_COMPARE_TYPE_MISMATCH", "Can't compare a text to a date", iff("a > day")),
        ("  x = g(DateTime.toIso(a))".to_string(), "MOV_CALL_ARG_TYPE", "'g' expects datetime for 'd' (argument 1), but this argument is text", "  x = g(a)".to_string()),
        // Over lines the parentheses stay, as `Text.from`'s do.
        (iff("DateTime.toIso(\n    a\n  ) > stamp"), "MOV_COMPARE_TYPE_MISMATCH", "Can't compare a text to a datetime", iff("(\n    a\n  ) > stamp")),
        (iff("DateTime.toIso(a\r\n  ) > stamp"), "MOV_COMPARE_TYPE_MISMATCH", "Can't compare a text to a datetime", iff("(a\r\n  ) > stamp")),
    ] {
        let source = program(&body);
        let found = told(&source);
        assert_eq!(found.len(), 1, "{body}\n{found:#?}");
        let d = &found[0];
        assert_eq!((d.code.as_str(), d.message.as_str()), (code, format!("{said}: {REMEDY}").as_str()), "{body}");
        assert!(!is_safe(d), "{body}");
        let fixed = applied(&source, d);
        assert_eq!(fixed, program(&after), "{body}");
        assert_eq!(told(&fixed), vec![], "{fixed}");
    }
}

/// Task 6.5's question: a date and time field is refused, and the message
/// names the value as the fix. From 0.17 a date field takes no computed text
/// either (MOV_DATE_PLAIN_TEXT), and its message reads the text as a date.
#[test]
fn a_to_iso_answer_written_to_a_date_and_time_field() {
    let source = program("  write co-[:Orders]-> { At: DateTime.toIso(a) }");
    let found = told(&source);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].code, "MOV_WRITE_FIELD_TYPE");
    assert_eq!(found[0].message, format!("'At' on Order is datetime, but this expression produces text: {REMEDY}"));
    assert!(!is_safe(&found[0]));
    let fixed = applied(&source, &found[0]);
    assert_eq!(fixed, program("  write co-[:Orders]-> { At: a }"));
    assert_eq!(told(&fixed), vec![]);
    let into_date = told(&program("  write co-[:Orders]-> { Close: DateTime.toIso(a) }"));
    assert_eq!(into_date.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_DATE_PLAIN_TEXT"]);
    assert!(into_date[0].message.contains("`Date.parse(DateTime.toIso(a))`") && into_date[0].message.contains("`DateTime.toDate(…)`"), "{}", into_date[0].message);
    // A date and time into a date field is refused, as before 0.17.
    assert_eq!(told(&program("  write co-[:Orders]-> { Close: a }")).iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_WRITE_FIELD_TYPE"]);
}

/// Where the value is not itself a date or a date and time, no fix, and the
/// remedy reads the text as the other side's type. Where text is the
/// intended use, the call checks clean.
#[test]
fn a_to_iso_of_text_has_no_fix_and_the_intended_uses_are_clean() {
    // `DateTime.toIso(s)` of text is refused for its argument too (`DateTime.parse(s)` is
    // what it takes); the comparison is the other refusal.
    let found = told(&program("  if (DateTime.toIso(s) == stamp) {\n    return 2\n  }"));
    assert_eq!(found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_BUILTIN_ARG_TYPE", "MOV_COMPARE_TYPE_MISMATCH"], "{found:#?}");
    let found: Vec<_> = found.into_iter().filter(|d| d.code == "MOV_COMPARE_TYPE_MISMATCH").collect();
    assert_eq!(found[0].message, "Can't compare a text to a datetime — read the text as a datetime first: `DateTime.parse(…)`");
    assert!(found[0].fix.is_none());
    for clean in [
        "  q = \"at ${DateTime.toIso(a)}\"",
        "  q = Text.concat(\"at \", DateTime.toIso(a))",
        "  q = Date.daysBetween(Date.parse(DateTime.toIso(a)), day)",
        "  if (DateTime.toIso(a) == \"2026-03-13T04:30:00.000Z\") {\n    return 2\n  }",
    ] {
        assert_eq!(told(&program(clean)), vec![], "{clean}");
    }
    // The text is read first, as any text handed where a date is wanted is.
    let source = program("  q = Date.daysBetween(DateTime.toIso(a), day)");
    let found = told(&source);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].message, "Date.daysBetween takes a date in every argument, and argument 1 is text: read it first — `Date.daysBetween(Date.parse(DateTime.toIso(a)), day)`");
    assert_eq!(applied(&source, &found[0]), program("  q = Date.daysBetween(Date.parse(DateTime.toIso(a)), day)"));
    // A plugin's argument is refused, as a function's argument is.
    let found = told(&program("  r = remind(DateTime.toIso(a))"));
    assert_eq!(found.iter().map(|d| (d.code.as_str(), d.severity.is_some())).collect::<Vec<_>>(), [("MOV_CALL_ARG_TYPE", false)]);
}

/// A comparison's remedy names this release's parse functions, the one for
/// the other side's type, and each printed call checks clean there.
#[test]
fn a_compare_mismatch_names_the_parse_of_the_other_side() {
    let iff = |condition: &str| program(&format!("  if ({condition}) {{\n    return 2\n  }}"));
    for (condition, message, printed) in [
        ("s == stamp", "Can't compare a text to a datetime — read the text as a datetime first: `DateTime.parse(…)`", "DateTime.parse(s) == stamp"),
        ("s > 1", "Can't compare a text to a number — read the text as a number first, with a fallback where it reads as none: `(Number.parse(…) ?? …)`", "(Number.parse(s) ?? 0) > 1"),
        ("day > s", "Can't compare a date to a text — read the text as a date first, with a fallback where it reads as none: `(Date.parse(…) ?? …)`", "day > (Date.parse(s) ?? day)"),
        ("s < stamp", "Can't compare a text to a datetime — read the text as a datetime first, with a fallback where it reads as none: `(DateTime.parse(…) ?? …)`", "(DateTime.parse(s) ?? stamp) < stamp"),
        ("true == 1", "Can't compare a boolean to a number.", "true == (1 > 0)"),
    ] {
        let found = told(&iff(condition));
        assert_eq!(found.iter().map(|d| d.message.as_str()).collect::<Vec<_>>(), [message], "{condition}");
        assert_eq!(told(&iff(printed)), vec![], "{printed}");
    }
}
