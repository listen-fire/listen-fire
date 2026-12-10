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

const INFINITE: &str = "; the old call answered absent for an infinite number (one past the largest a number holds), where the value itself is kept, so `listen-fire upgrade --all` applies it";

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
