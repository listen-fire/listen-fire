//! 0.17: a value is written as text by its own type's function. The retired
//! `Text.from(x)` is rewritten to it (`Number.toText(x)`, `x` for text), and
//! `File.from` and `fail` take text, refusing any other value once with the
//! same call around it. Here: every place a call can be written (a slot, an
//! argument of another call, a closure, walk brackets, each block head, a
//! type address) and an argument the check hoists out of the slot.

#[path = "support/places.rs"]
mod places;
use places::*;

/// The one diagnostic `source` says.
fn once(what: &str, source: &str) -> Diagnostic {
    let found = told(source);
    assert_eq!(found.len(), 1, "{what}: {source}\n{found:#?}");
    found.into_iter().next().unwrap()
}

/// In each place, inside a hop's WHERE: the call, its rewrite, and whether
/// the rewrite is applied unasked.
#[test]
fn text_from_inside_walk_brackets_is_respelled_in_every_place() {
    for (call, rewrite, safe) in [
        ("Text.from(o.Amount) == \"5\"", "Number.toText(o.Amount) == \"5\"", true),
        ("Text.from(o.Done) == \"true\"", "Boolean.toText(o.Done) == \"true\"", true),
        ("Text.from(o.Close) == \"2026-03-12\"", "Date.format(o.Close, \"YYYY-MM-DD\") == \"2026-03-12\"", true),
        // A field alone may be filtered by the module itself: asked.
        ("Text.from(o.Note) == \"a\"", "o.Note == \"a\"", false),
        ("Text.from(o.Status) == \"open\"", "o.Status == \"open\"", false),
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
    // A date and time is written in UTC: asked, everywhere.
    for (place, source) in places("co-[o:Orders WHERE Text.from(o.At) == \"x\"]->") {
        let d = once(place, &source);
        assert!(!is_safe(&d) && d.message.contains("`listen-fire upgrade --all` applies it"), "{place}: {}", d.message);
        let fixed = applied(&source, &d);
        assert_eq!(fixed, source.replacen("Text.from(o.At)", "DateTime.toIso(o.At)", 1), "{place}");
        assert_eq!(told(&fixed), vec![], "{place}:\n{fixed}");
    }
}

/// The message inside brackets is the one outside, the field as written.
#[test]
fn text_from_inside_brackets_says_what_it_says_outside() {
    let d = once("slot", &slot("  x = co-[o:Orders WHERE Text.from(o.Amount) == \"5\"]->"));
    assert_eq!(d.message, "the retired spelling `Text.from` of a number is written `Number.toText(o.Amount)`");
    let d = once("slot", &slot("  x = co-[o:Orders WHERE Text.from(o.Note) == \"a\"]->"));
    assert_eq!(
        d.message,
        "the retired spelling `Text.from` of text is written `o.Note`; inside walk brackets the field alone may be filtered by the module itself, which can compare text otherwise, so `listen-fire upgrade --all` applies it"
    );
}

/// A type address has no value to type: the retired name's own refusal, no
/// fix.
#[test]
fn text_from_in_a_type_address_is_refused_by_name() {
    let source = format!("{PRELUDE}function go(o: <shop-[o:Orders WHERE Text.from(o.Amount) == \"5\"]->>) {{\n  return 1\n}}\n");
    let found: Vec<Diagnostic> = told(&source).into_iter().filter(|d| d.code == "MOV_V5_SPELLING").collect();
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(found[0].message.starts_with("the retired spelling `Text.from` is replaced by the value itself for text, `Number.toText` for a number"), "{}", found[0].message);
}

/// A call the check hoists out of the slot (a function of the program's
/// own) is not quoted, and each fix leaves it as it is written.
#[test]
fn a_hoisted_argument_is_left_as_written() {
    let with = |body: &str| format!("{PRELUDE}function f(n: <number>) {{\n  return n\n}}\nfunction go({PARAMS}) {{\n{body}\n  return 1\n}}\n");
    for (body, after, message) in [
        ("  x = Text.from(f(n))", "  x = Number.toText(f(n))", "the retired spelling `Text.from` of a number is written `Number.toText`"),
        ("  x = Text.from(f(n)) == \"1\"", "  x = Number.toText(f(n)) == \"1\"", "the retired spelling `Text.from` of a number is written `Number.toText`"),
        ("  x = File.from(f(n), \"text\")", "  x = File.from(Number.toText(f(n)), \"text\")", "File.from takes text, and this is a number: write it as text first, with `Number.toText`"),
        ("  x = n > 1 ? \"a\" : fail(f(n))", "  x = n > 1 ? \"a\" : fail(Number.toText(f(n)))", "fail takes text, and this is a number: write it as text first, with `Number.toText`"),
        ("  if (n > 1) {\n    fail(f(n))\n  }", "  if (n > 1) {\n    fail(Number.toText(f(n)))\n  }", "fail takes text, and this is a number: write it as text first — `fail(Number.toText(f(n)))`"),
    ] {
        let source = with(body);
        let d = once(body, &source);
        assert_eq!(d.message, message, "{body}");
        assert!(is_safe(&d), "{body}");
        let fixed = applied(&source, &d);
        assert_eq!(fixed, source.replacen(body, after, 1), "{body}");
        assert_eq!(told(&fixed), vec![], "{body}:\n{fixed}");
    }
}

/// `fail` in every form it is written: a statement, a value in a `??`
/// chain and in a ternary arm, inside a closure, and inside a block over a
/// walk. Each holds its message to text with one diagnostic.
#[test]
fn every_form_of_fail_takes_text() {
    for (body, after) in [
        ("  if (n > 1) {\n    fail(n)\n  }", "  if (n > 1) {\n    fail(Number.toText(n))\n  }"),
        ("  x = Number.smallest(xs) ?? fail(n)", "  x = Number.smallest(xs) ?? fail(Number.toText(n))"),
        ("  x = n > 1 ? t : fail(n)", "  x = n > 1 ? t : fail(Number.toText(n))"),
        ("  x = map(xs, (v) => v > 1 ? v : fail(v))", "  x = map(xs, (v) => v > 1 ? v : fail(Number.toText(v)))"),
        ("  co-[o:Orders]-> {\n    if (o.Amount > 1) {\n      fail(o.Amount)\n    }\n  }", "  co-[o:Orders]-> {\n    if (o.Amount > 1) {\n      fail(Number.toText(o.Amount))\n    }\n  }"),
    ] {
        let source = slot(body);
        let d = once(body, &source);
        assert_eq!(d.code, "MOV_BUILTIN_ARG_TYPE", "{body}");
        assert!(is_safe(&d), "{body}");
        let fixed = applied(&source, &d);
        assert_eq!(fixed, source.replacen(body, after, 1), "{body}");
        assert_eq!(told(&fixed), vec![], "{body}:\n{fixed}");
    }
    // A value that may be absent, a value the checker cannot type, and
    // interpolated text are all taken.
    for body in [
        "  if (n > 1) {\n    fail(co-[o:Orders]->.Note[0] ?? t)\n  }",
        "  x = Number.smallest(xs) ?? fail(Text.regexExtract(t, \"a\"))",
        "  w = ai(\"a word\")\n  if (n > 1) {\n    fail(w)\n  }",
        "  if (n > 1) {\n    fail(\"${n} left\")\n  }",
        "  x = Number.smallest(xs) ?? fail(\"${xs} left\")",
    ] {
        let codes: Vec<String> = told(&slot(body)).into_iter().map(|d| d.code).filter(|c| c != "MOV_FOLD_NEEDS_ORDER").collect();
        assert_eq!(codes, Vec::<String>::new(), "{body}");
    }
}
