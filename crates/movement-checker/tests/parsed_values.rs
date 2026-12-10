//! 0.17: `Number.parse` takes text, and a function that reads a value as
//! one type, given a value of that type already, names the value itself
//! (`Number.parse(n)` is `n`, `DateTime.toDate(d)` is `d`). The retired
//! `Date.from(x)` and `DateTime.from(x)` are rewritten by what `x` is. Each
//! is held here in every place a call can be written, one diagnostic a
//! call, each fix made and checked again, and each call a message prints
//! substituted and checked.

#[path = "support/places.rs"]
mod places;
use places::*;

fn once(what: &str, source: &str) -> Diagnostic {
    let found = told(source);
    assert_eq!(found.len(), 1, "{what}: {source}\n{found:#?}");
    found.into_iter().next().unwrap()
}

fn errors(source: &str) -> Vec<Diagnostic> {
    told(source).into_iter().filter(|d| d.severity.is_none()).collect()
}

const INFINITE: &str = "; the old call answered absent for an infinite number (one past the largest a number holds), and read a number out of a number field a module handed back as text (7 for \"7\", absent for \"\"), where the value itself is kept as it is held, so `listen-fire upgrade --all` applies it";

/// What the retired date calls given a date say of an empty date field.
const EMPTY_HANDED_ON: &str = "; the old call answered absent for a date field that holds no readable date (an empty text, say), where the value itself is handed on as it is held, so `listen-fire upgrade --all` applies it";
const EMPTY_FAILS: &str = "; the old call answered absent for a date field that holds no readable date (an empty text, say), where `DateTime.at` fails the run, so `listen-fire upgrade --all` applies it";
/// What the rewrite of text says of a text that holds only a date.
const ONLY_A_DATE: &str = "; where the text holds only a date, `Date.parse(…)` reads the same";

#[test]
fn number_parse_takes_text() {
    for body in [
        "  a = Number.parse(\"12\")",
        "  a = Number.parse(t)",
        "  a = Number.parse(Text.regexExtract(t, \"[0-9]+\"))",
        "  a = Number.parse(null)",
        "  a = co-[o:Orders WHERE (Number.parse(o.Note) ?? 0) > 1 && (Number.parse(o.Status) ?? 0) > 1]->",
    ] {
        assert_eq!(told(&slot(body)), vec![], "{body}");
    }
    // A number is its own number, but the old call answered absent for an
    // infinite one: asked.
    let source = slot("  a = Number.parse(2)");
    let d = once("a number", &source);
    assert_eq!(d.code, "MOV_BUILTIN_ARG_TYPE");
    assert_eq!(d.message, format!("Number.parse reads a number out of text, and this is already a number: write `2`{INFINITE}"));
    assert!(d.fix.is_some() && !is_safe(&d));
    assert_eq!(applied(&source, &d), slot("  a = 2"));
    let source = slot("  a = Number.parse(n) ?? 0");
    let d = once("a fallback", &source);
    assert_eq!(applied(&source, &d), slot("  a = n ?? 0"));
    assert_eq!(errors(&applied(&source, &d)), vec![]);
    // A boolean, a date and a date and time always answered absent.
    for (arg, what) in [("true", "a boolean, which it always answered absent: write `… ? 1 : 0` if a number was meant"), ("@current_date", "a date, which it always answered absent"), ("@current_timestamp", "a date and time, which it always answered absent")] {
        let d = once(arg, &slot(&format!("  a = Number.parse({arg})")));
        assert_eq!((d.code.as_str(), d.message.as_str()), ("MOV_BUILTIN_ARG_TYPE", format!("Number.parse reads a number out of text, and this is {what}").as_str()));
        assert!(d.fix.is_none(), "{arg}");
        printed_calls_check_clean(&d.message, "", arg);
    }
    // A list, and a value that may be a number or text, are refused as
    // any function that takes text refuses them.
    let d = once("a list", &slot("  a = Number.parse(xs)"));
    assert_eq!(d.message, "Number.parse's 'text' takes text, and this is number[] — Number.parse(text)");
    let d = once("a union", &slot("  u = n > 1 ? n : t\n  a = Number.parse(u)"));
    assert_eq!(d.message, "Number.parse's 'text' takes text, and this is number | text — Number.parse(text)");
    // JSON is the opaque value rule's alone.
    assert_eq!(told(&slot("  a = Number.parse(j)")).into_iter().map(|d| d.code).collect::<Vec<_>>(), ["MOV_JSON_OPAQUE"]);
}

/// The older spellings of `Number.parse` given a number: one diagnostic,
/// whose fix makes the call the value itself in one edit.
#[test]
fn an_older_spelling_of_number_parse_given_a_number_is_one_diagnostic() {
    for old in ["NUMBER", "number"] {
        let source = slot(&format!("  a = {old}(2)"));
        let d = once(old, &source);
        assert_eq!(d.code, "MOV_V5_SPELLING", "{old}");
        assert_eq!(d.message, format!("the retired spelling `{old}` is written `Number.parse`, which reads a number out of text, and this is already a number: write `2`{INFINITE}"));
        assert_eq!(applied(&source, &d), slot("  a = 2"), "{old}");
    }
}

/// Inside walk brackets, in every place a walk is written.
#[test]
fn number_parse_of_a_number_inside_walk_brackets_is_asked_in_every_place() {
    for (place, source) in places("co-[o:Orders WHERE (Number.parse(o.Amount) ?? 0) > 2]->") {
        let d = once(place, &source);
        assert_eq!(d.code, "MOV_BUILTIN_ARG_TYPE", "{place}");
        assert!(!is_safe(&d), "{place}");
        let fixed = applied(&source, &d);
        assert_eq!(fixed, source.replacen("Number.parse(o.Amount)", "o.Amount", 1), "{place}");
        assert_eq!(told(&fixed), vec![], "{place}:\n{fixed}");
    }
}

/// Review 5: the parse functions take a value the checker cannot type, and
/// the first pass's remedy over a list of such values checks clean.
#[test]
fn the_parse_functions_take_a_value_the_checker_cannot_type() {
    for body in [
        "  w = ai(\"x\")\n  a = Number.parse(w)",
        "  w = ai(\"x\")\n  a = Date.parse(w)",
        "  w = ai(\"x\")\n  a = DateTime.parse(w)",
        "  w = ai(\"x\")\n  a = Number.sum(map(w, (x) => coalesce(Number.parse(x), 0)))",
    ] {
        assert_eq!(errors(&slot(body)), vec![], "{body}");
    }
}

/// Each row of the design's table, one diagnostic, its fix exact and
/// checked again; the calls it prints checked too.
fn respelled(rows: &[(&str, &str, Option<bool>, &str)]) {
    respelled_as("MOV_V5_SPELLING", rows);
}

/// `respelled`, for a function of today's spelling (its argument refused).
fn respelled_as(code: &str, rows: &[(&str, &str, Option<bool>, &str)]) {
    for (before, after, safe, message) in rows {
        let source = slot(before);
        let d = once(before, &source);
        assert_eq!((d.code.as_str(), d.message.as_str()), (code, *message), "{before}");
        match safe {
            Some(safe) => {
                assert_eq!(is_safe(&d), *safe, "{before}");
                let fixed = applied(&source, &d);
                assert_eq!(fixed, slot(after), "{before}");
                assert_eq!(errors(&fixed), vec![], "{fixed}");
            }
            None => assert!(d.fix.is_none(), "{before}"),
        }
        let bound = before.rsplit_once('\n').map_or("", |(lines, _)| lines);
        printed_calls_check_clean(message, &format!("{bound}\n"), "t");
    }
}

#[test]
fn date_from_is_respelled_by_what_it_is_given() {
    respelled(&[
        ("  d = Date.from(@current_date)", "  d = @current_date", Some(false), &format!("the retired spelling `Date.from` of a date is written `@current_date`{EMPTY_HANDED_ON}")),
        ("  d = Date.from(@current_timestamp)", "  d = DateTime.toDate(@current_timestamp)", Some(true), "the retired spelling `Date.from` of a date and time is written `DateTime.toDate(@current_timestamp)`"),
        ("  d = Date.from(t)", "  d = DateTime.toDate(DateTime.parse(t))", Some(true), &format!("the retired spelling `Date.from` of text is written `DateTime.toDate(DateTime.parse(t))`{ONLY_A_DATE}")),
        // An option is text here: it is read, not kept.
        ("  o = only(co-[o:Orders]->)\n  d = Date.from(o?.Status)", "  o = only(co-[o:Orders]->)\n  d = DateTime.toDate(DateTime.parse(o?.Status))", Some(true), &format!("the retired spelling `Date.from` of text is written `DateTime.toDate(DateTime.parse(o?.Status))`{ONLY_A_DATE}")),
        ("  d = Date.from(Text.regexExtract(t, \"x\"))", "  d = DateTime.toDate(DateTime.parse(Text.regexExtract(t, \"x\")))", Some(true), &format!("the retired spelling `Date.from` of text is written `DateTime.toDate(DateTime.parse(Text.regexExtract(t, \"x\")))`{ONLY_A_DATE}")),
        (
            "  w = ai(\"x\")\n  d = Date.from(w)",
            "  w = ai(\"x\")\n  d = DateTime.toDate(DateTime.parse(w))",
            Some(false),
            "the retired spelling `Date.from` cannot tell what this value is: `DateTime.toDate(DateTime.parse(w))` reads text as before, and may be absent; a number arriving at run time was read as milliseconds since 1970, so `listen-fire upgrade --all` applies it",
        ),
        ("  d = Date.from(2)", "", None, "the retired spelling `Date.from` of a number read it as milliseconds since 1970, and 0.17 reads no number as a date"),
        ("  d = Date.from(true)", "", None, "the retired spelling `Date.from` of a boolean always answered absent"),
        ("  d = Date.from(xs)", "", None, "the retired spelling `Date.from` is replaced by the value itself for a date, `DateTime.toDate` for a date and time or `DateTime.toDate(DateTime.parse(…))` for text, and this is a list"),
    ]);
}

/// The message for text prints both calls, and each checks clean.
#[test]
fn date_from_of_text_prints_the_parse_that_reads_a_date_alone() {
    let d = once("text", &slot("  d = Date.from(t)"));
    assert!(d.message.ends_with(ONLY_A_DATE), "{}", d.message);
    assert_eq!(printed_calls_check_clean(&d.message, "", "t"), 2);
}

#[test]
fn date_time_from_is_respelled_by_what_it_is_given() {
    respelled(&[
        (
            "  s = DateTime.from(@current_date)",
            "  s = DateTime.at(@current_date, \"00:00\", \"UTC\")",
            Some(false),
            &format!("the retired spelling `DateTime.from` of a date is written `DateTime.at(@current_date, \"00:00\", \"UTC\")`{EMPTY_FAILS}"),
        ),
        (
            "  s = DateTime.from(@current_timestamp)",
            "  s = @current_timestamp",
            Some(false),
            "the retired spelling `DateTime.from` of a date and time is written `@current_timestamp`; the old call rewrote its text in UTC, where the value itself is kept as it is held, so `listen-fire upgrade --all` applies it",
        ),
        ("  s = DateTime.from(t)", "  s = DateTime.parse(t)", Some(true), "the retired spelling `DateTime.from` of text is written `DateTime.parse(t)`"),
        (
            "  w = ai(\"x\")\n  s = DateTime.from(w)",
            "  w = ai(\"x\")\n  s = DateTime.parse(w)",
            Some(false),
            "the retired spelling `DateTime.from` cannot tell what this value is: `DateTime.parse(w)` reads text as before, and may be absent; a number arriving at run time was read as milliseconds since 1970, so `listen-fire upgrade --all` applies it",
        ),
        ("  s = DateTime.from(2)", "", None, "the retired spelling `DateTime.from` of a number read it as milliseconds since 1970, and 0.17 reads no number as a date and time"),
        ("  s = DateTime.from(false)", "", None, "the retired spelling `DateTime.from` of a boolean always answered absent"),
    ]);
}

/// A value that may be absent keeps its absence: the rewrite passes it on.
#[test]
fn a_date_from_of_a_value_that_may_be_absent_is_rewritten_alike() {
    for (before, after, safe) in [
        ("  m = Date.parse(t)\n  d = Date.from(m) ?? @current_date", "  m = Date.parse(t)\n  d = m ?? @current_date", false),
        ("  m = Date.parse(t)\n  s = DateTime.from(m) ?? @current_timestamp", "  m = Date.parse(t)\n  s = DateTime.at(m, \"00:00\", \"UTC\") ?? @current_timestamp", false),
        ("  m = DateTime.parse(t)\n  d = Date.from(m) ?? @current_date", "  m = DateTime.parse(t)\n  d = DateTime.toDate(m) ?? @current_date", true),
    ] {
        let source = slot(before);
        let d = once(before, &source);
        assert_eq!(is_safe(&d), safe, "{before}: {}", d.message);
        assert_eq!(applied(&source, &d), slot(after));
        assert_eq!(errors(&slot(after)), vec![], "{after}");
    }
}

/// The older spellings are the same retirement, said in their own name.
#[test]
fn the_older_spellings_of_the_retired_dates_are_respelled_alike() {
    for (old, new) in [("DATE", "DateTime.toDate(DateTime.parse(t))"), ("date.from", "DateTime.toDate(DateTime.parse(t))"), ("DATETIME", "DateTime.parse(t)"), ("datetime.from", "DateTime.parse(t)")] {
        let source = slot(&format!("  d = {old}(t)"));
        let d = once(old, &source);
        let said = if new.starts_with("DateTime.toDate") { ONLY_A_DATE } else { "" };
        assert_eq!(d.message, format!("the retired spelling `{old}` of text is written `{new}`{said}"));
        assert!(is_safe(&d));
        assert_eq!(applied(&source, &d), slot(&format!("  d = {new}")));
    }
}

/// Inside a hop's WHERE in every place. A fix is asked where it changes
/// whether the WHERE is handed to the module (`DateTime.from(o.At)` is the
/// value itself, asked anyway); here the other side is a call, so nothing
/// is handed to it either way.
#[test]
fn the_retired_dates_inside_walk_brackets_are_respelled_in_every_place() {
    for (call, rewrite, safe) in [
        ("Date.from(o.At) == Date.parse(\"2026-03-12\")", "DateTime.toDate(o.At) == Date.parse(\"2026-03-12\")", true),
        ("DATE(o.At) == Date.parse(\"2026-03-12\")", "DateTime.toDate(o.At) == Date.parse(\"2026-03-12\")", true),
        ("Date.from(o.Note) == Date.parse(\"2026-03-12\")", "DateTime.toDate(DateTime.parse(o.Note)) == Date.parse(\"2026-03-12\")", true),
        ("Date.from(o.Close) == Date.parse(\"2026-03-12\")", "o.Close == Date.parse(\"2026-03-12\")", false),
        ("DateTime.from(o.Note) == DateTime.parse(\"2026-03-12T10:00:00Z\")", "DateTime.parse(o.Note) == DateTime.parse(\"2026-03-12T10:00:00Z\")", true),
        ("DateTime.from(o.At) == DateTime.parse(\"2026-03-12T10:00:00Z\")", "o.At == DateTime.parse(\"2026-03-12T10:00:00Z\")", false),
        ("DateTime.from(o.Close) == DateTime.parse(\"2026-03-12T10:00:00Z\")", "DateTime.at(o.Close, \"00:00\", \"UTC\") == DateTime.parse(\"2026-03-12T10:00:00Z\")", false),
    ] {
        for (place, source) in places(&format!("co-[o:Orders WHERE {call}]->")) {
            let d = once(&format!("{call} in a {place}"), &source);
            assert_eq!(d.code, "MOV_V5_SPELLING", "{place}");
            assert_eq!(is_safe(&d), safe, "{call} in a {place}: {}", d.message);
            let fixed = applied(&source, &d);
            assert_eq!(fixed, source.replacen(call, rewrite, 1), "{place}");
            assert_eq!(told(&fixed), vec![], "{place}:\n{fixed}");
        }
    }
    // Where the fix starts the WHERE being handed to the module, asked.
    let source = slot("  a = co-[o:Orders WHERE Date.from(o.Close) == @current_date]->");
    let d = once("slot", &source);
    assert!(!is_safe(&d));
    assert_eq!(applied(&source, &d), slot("  a = co-[o:Orders WHERE o.Close == @current_date]->"));
    assert_eq!(d.message, format!("the retired spelling `Date.from` of a date is written `o.Close`{EMPTY_HANDED_ON}"));
    // The plan's own walk: a value from outside the walk, a date and time.
    let source = slot("  m = @current_timestamp\n  a = co-[o:Orders WHERE o.Close <= Date.from(m)]->");
    let d = once("outer", &source);
    assert!(is_safe(&d), "{}", d.message);
    assert_eq!(applied(&source, &d), slot("  m = @current_timestamp\n  a = co-[o:Orders WHERE o.Close <= DateTime.toDate(m)]->"));
}

/// An argument of another call, inside `map`, a ternary and a `??` chain.
#[test]
fn the_retired_dates_are_respelled_wherever_a_value_is_written() {
    for (before, after) in [
        ("  s = Date.format(Date.from(t) ?? @current_date, \"YYYY\")", "  s = Date.format(DateTime.toDate(DateTime.parse(t)) ?? @current_date, \"YYYY\")"),
        ("  s = map(ys, (y) => Date.from(y))", "  s = map(ys, (y) => DateTime.toDate(DateTime.parse(y)))"),
        ("  s = n > 1 ? DateTime.from(t) : null", "  s = n > 1 ? DateTime.parse(t) : null"),
        ("  s = DateTime.from(t) ?? DateTime.from(@current_date)", "  s = DateTime.parse(t) ?? DateTime.from(@current_date)"),
    ] {
        let source = slot(before);
        let found = told(&source);
        let d = found.first().unwrap_or_else(|| panic!("{before}"));
        assert!(is_safe(d), "{before}");
        assert_eq!(applied(&source, d), slot(after), "{before}");
    }
    // Two in one `??` chain: one diagnostic each.
    assert_eq!(told(&slot("  s = DateTime.from(t) ?? DateTime.from(@current_date)")).len(), 2);
}

/// A JSON value is the opaque value rule's alone, in every place: one
/// diagnostic, no fix. The rule does not read a write target's WHERE (nor
/// for any other function), so a retired call is still said there.
#[test]
fn a_retired_date_of_json_is_the_opaque_value_rule_s_alone() {
    for call in ["Date.from(j)", "DateTime.from(j)", "Number.parse(j)"] {
        assert_eq!(told(&slot(&format!("  s = {call}"))).into_iter().map(|d| d.code).collect::<Vec<_>>(), ["MOV_JSON_OPAQUE"], "{call}");
    }
    for (call, comparand) in [("Date.from(o.Data)", "Date.parse(\"2026-03-12\")"), ("DateTime.from(o.Data)", "DateTime.parse(\"2026-03-12T10:00:00Z\")"), ("Number.parse(o.Data)", "1")] {
        for (place, source) in places(&format!("co-[o:Orders WHERE {call} == {comparand}]->")) {
            let found = told(&source);
            let expected: &[&str] = match (place, call.starts_with("Number")) {
                ("write target", true) => &[],
                ("write target", false) => &["MOV_V5_SPELLING"],
                _ => &["MOV_JSON_OPAQUE"],
            };
            assert_eq!(found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), expected, "{call} in a {place}");
            assert!(found.iter().all(|d| d.fix.is_none()), "{call} in a {place}");
        }
    }
}

/// A type address has no value to type: the retired name's own refusal.
#[test]
fn a_retired_date_in_a_type_address_is_refused_by_name() {
    let source = format!("{PRELUDE}function go(o: <shop-[o:Orders WHERE Date.from(o.At) == Date.today(\"UTC\")]->>) {{\n  return 1\n}}\n");
    let found: Vec<Diagnostic> = told(&source).into_iter().filter(|d| d.code == "MOV_V5_SPELLING").collect();
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(found[0].message.starts_with("the retired spelling `Date.from` is replaced by the value itself for a date"), "{}", found[0].message);
}

/// A parse given the value it reads, or a date and time's date given a
/// date, is the value itself; given another type, it says what to write.
#[test]
fn a_parse_given_its_own_type_says_what_to_write() {
    respelled_as("MOV_BUILTIN_ARG_TYPE", &[
        (
            "  s = DateTime.toDate(@current_date)",
            "  s = @current_date",
            Some(false),
            &format!("DateTime.toDate takes a date and time, and this is already a date: write `@current_date`{EMPTY_HANDED_ON}"),
        ),
        ("  s = Date.parse(@current_date)", "  s = @current_date", Some(false), &format!("Date.parse reads a date out of text, and this is already a date: write `@current_date`{EMPTY_HANDED_ON}")),
        (
            "  s = DateTime.parse(@current_timestamp)",
            "  s = @current_timestamp",
            Some(false),
            "DateTime.parse reads a date and time out of text, and this is already a date and time: write `@current_timestamp`; the old call rewrote its text in UTC, where the value itself is kept as it is held, so `listen-fire upgrade --all` applies it",
        ),
        ("  s = Date.parse(@current_timestamp)", "", None, "Date.parse reads a date out of text, and this is a date and time: write `DateTime.toDate(@current_timestamp)`"),
        ("  s = DateTime.parse(@current_date)", "", None, "DateTime.parse reads a date and time out of text, and this is a date: write `DateTime.at(@current_date, \"00:00\", \"UTC\")`"),
    ]);
    let found: Vec<(String, String)> = errors(&slot("  s = DateTime.parse(2)")).into_iter().map(|d| (d.code, d.message)).collect();
    assert_eq!(found, [("MOV_BUILTIN_ARG_TYPE".to_string(), "DateTime.parse's 'text' takes text, and this is number — DateTime.parse(text)".to_string())]);
}

/// A type address has no value to type, so `Number.parse` of a number
/// there is not refused (nothing is retired by name; the call is left to
/// the run, which answers as it did).
#[test]
fn number_parse_of_a_number_in_a_type_address_is_not_typed() {
    let source = format!("{PRELUDE}function go(o: <co-[o:Orders WHERE Number.parse(o.Amount) > 1]->>) {{\n  return 1\n}}\n");
    let found: Vec<Diagnostic> = told(&source).into_iter().filter(|d| d.code == "MOV_BUILTIN_ARG_TYPE").collect();
    assert_eq!(found, vec![]);
}

/// A rewrite answers the type the old call did: the result goes on into a
/// `??` and into arithmetic on dates with no new refusal and no warning
/// (the old call was refused for its spelling alone).
#[test]
fn a_rewrite_has_the_type_the_old_call_had() {
    for (before, after) in [
        ("  a = Number.parse(n) ?? 0\n  b = a + 1", "  a = n ?? 0\n  b = a + 1"),
        ("  m = only(co-[o:Orders]->)\n  a = Number.parse(m?.Amount) ?? 0\n  b = a + 1", "  m = only(co-[o:Orders]->)\n  a = m?.Amount ?? 0\n  b = a + 1"),
        ("  a = Date.addDays(Date.from(t), 1)", "  a = Date.addDays(DateTime.toDate(DateTime.parse(t)), 1)"),
        ("  a = Date.addDays(Date.from(@current_timestamp), 1)", "  a = Date.addDays(DateTime.toDate(@current_timestamp), 1)"),
        ("  a = Date.addDays(Date.from(Date.parse(t)), 1)", "  a = Date.addDays(Date.parse(t), 1)"),
        ("  a = Date.from(t) ?? @current_date", "  a = DateTime.toDate(DateTime.parse(t)) ?? @current_date"),
        ("  a = DateTime.toIso(DateTime.from(t))", "  a = DateTime.toIso(DateTime.parse(t))"),
    ] {
        let source = slot(before);
        let retired = told(&source);
        assert_eq!(retired.iter().filter(|d| d.severity.is_none()).count(), 1, "{before}: {retired:#?}");
        let fixed = applied(&source, &retired[0]);
        assert_eq!(fixed, slot(after), "{before}");
        assert_eq!(told(&fixed), vec![], "{after}");
    }
}
