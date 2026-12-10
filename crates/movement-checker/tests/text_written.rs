//! 0.17: a value is written as text by its own type's function. The retired
//! `Text.from(x)` is rewritten to it (`Number.toText(x)`, `x` for text), and
//! `File.from` and `fail` take text, refusing any other value once with the
//! same call around it. Here: every place a call can be written (a slot, an
//! argument of another call, a closure, walk brackets, each block head, a
//! type address) and an argument the check hoists out of the slot.

#[path = "support/places.rs"]
mod places;
use places::*;
use movement_parser::catalog::types::CatalogSnapshot;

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
        ("Text.from(o.Amount) == \"5\"", "Number.toText(o.Amount) == \"5\"", false),
        ("Text.from(o.Done) == \"true\"", "Boolean.toText(o.Done) == \"true\"", false),
        ("Text.from(o.Close) == \"2026-03-12\"", "Date.format(o.Close, \"YYYY-MM-DD\") == \"2026-03-12\"", false),
        // A field alone may be filtered by the module itself: asked.
        ("Text.from(o.Note) == \"a\"", "o.Note == \"a\"", false),
        ("Text.from(o.Status) == \"open\"", "o.Status == \"open\"", false),
        // A call elsewhere in the WHERE already stops it being handed to the
        // module, so removing this one changes nothing there: unasked.
        ("Text.from(o.Note) == Text.lower(\"a\")", "o.Note == Text.lower(\"a\")", true),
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
    assert_eq!(d.message, "the retired spelling `Text.from` of a number is written `Number.toText(o.Amount)`; the old call wrote a number field that holds an empty text as that empty text, where `Number.toText` writes \"0\", so `listen-fire upgrade --all` applies it");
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
        ("  x = Text.from(f(n))", "  x = Number.toText(f(n))", "the retired spelling `Text.from` of a number is written `Number.toText`; the old call wrote a number field that holds an empty text as that empty text, where `Number.toText` writes \"0\", so `listen-fire upgrade --all` applies it"),
        ("  x = Text.from(f(n)) == \"1\"", "  x = Number.toText(f(n)) == \"1\"", "the retired spelling `Text.from` of a number is written `Number.toText`; the old call wrote a number field that holds an empty text as that empty text, where `Number.toText` writes \"0\", so `listen-fire upgrade --all` applies it"),
        ("  x = File.from(f(n), \"text\")", "  x = File.from(Number.toText(f(n)), \"text\")", "File.from takes text, and this is a number: write it as text first, with `Number.toText`; the old call wrote a number field that holds an empty text as that empty text, where `Number.toText` writes \"0\", so `listen-fire upgrade --all` applies it"),
        ("  x = n > 1 ? \"a\" : fail(f(n))", "  x = n > 1 ? \"a\" : fail(Number.toText(f(n)))", "fail takes text, and this is a number: write it as text first, with `Number.toText`; the old call wrote a number field that holds an empty text as that empty text, where `Number.toText` writes \"0\", so `listen-fire upgrade --all` applies it"),
        ("  if (n > 1) {\n    fail(f(n))\n  }", "  if (n > 1) {\n    fail(Number.toText(f(n)))\n  }", "fail takes text, and this is a number: write it as text first — `fail(Number.toText(f(n)))`; the old call wrote a number field that holds an empty text as that empty text, where `Number.toText` writes \"0\", so `listen-fire upgrade --all` applies it"),
    ] {
        let source = with(body);
        let d = once(body, &source);
        assert_eq!(d.message, message, "{body}");
        assert!(!is_safe(&d), "{body}");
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
        assert!(!is_safe(&d), "{body}");
        let fixed = applied(&source, &d);
        assert_eq!(fixed, source.replacen(body, after, 1), "{body}");
        assert_eq!(told(&fixed), vec![], "{body}:\n{fixed}");
    }
    // A value the checker cannot type is refused, once, with no fix
    // (tests/untyped_refused.rs).
    for body in ["  w = j.a\n  if (n > 1) {\n    fail(w)\n  }", "  w = j.a\n  x = Number.smallest(xs) ?? fail(w)"] {
        let found = told(&slot(body));
        assert_eq!(found.len(), 1, "{body}: {found:#?}");
        assert_eq!(found[0].message, "fail takes text, and the checker cannot tell what this is: write it as text first — `fail(\"${w}\")`, which writes an absent value as empty text", "{body}");
        assert!(found[0].fix.is_none(), "{body}");
    }
    // A value that may be absent, an untyped value interpolated, and
    // interpolated text are all taken.
    for body in [
        "  if (n > 1) {\n    fail(co-[o:Orders]->.Note[0] ?? t)\n  }",
        "  x = Number.smallest(xs) ?? fail(Text.regexExtract(t, \"a\"))",
        "  w = j.a\n  if (n > 1) {\n    fail(\"${w}\")\n  }",
        "  if (n > 1) {\n    fail(\"${n} left\")\n  }",
    ] {
        let codes: Vec<String> = told(&slot(body)).into_iter().map(|d| d.code).filter(|c| c != "MOV_FOLD_NEEDS_ORDER").collect();
        assert_eq!(codes, Vec::<String>::new(), "{body}");
    }
    // A list interpolated into the message is refused, as in any text
    // (tests/text_part_list.rs).
    let body = "  x = Number.smallest(xs) ?? fail(\"${xs} left\")";
    let d = once(body, &slot(body));
    assert_eq!(d.code, "MOV_TEXT_PART_LIST", "{body}");
    assert!(d.fix.is_none(), "{body}");
}

/// Text written over lines, or a call whose parentheses span a line: the
/// parentheses stay and only the callee goes, since outside parentheses a
/// line break ends the slot. With LF and with CRLF, and a comment inside.
#[test]
fn text_from_over_lines_keeps_its_parentheses() {
    for (body, after) in [
        ("  s = Text.from(\n    t\n  )", "  s = (\n    t\n  )"),
        ("  s = Text.from(\n    t\n  ) == \"a\"", "  s = (\n    t\n  ) == \"a\""),
        ("  s = Text.from(t\n  )", "  s = (t\n  )"),
        ("  s = Text.from(\n    t # the note\n  )", "  s = (\n    t # the note\n  )"),
        ("  s = Text.from(\n    # the note\n    t ?? \"a\"\n  ) == \"b\"", "  s = (\n    # the note\n    t ?? \"a\"\n  ) == \"b\""),
    ] {
        for eol in ["\n", "\r\n"] {
            let source = slot(body).replace('\n', eol);
            let d = once(body, &source);
            assert_eq!(d.code, "MOV_V5_SPELLING", "{body}");
            assert!(is_safe(&d), "{body}: {}", d.message);
            let fixed = applied(&source, &d);
            assert_eq!(fixed, slot(after).replace('\n', eol), "{body} ({eol:?})");
            assert_eq!(told(&fixed), vec![], "{body} ({eol:?}):\n{fixed}");
        }
    }
    // On one line the parentheses go where nothing around reads them.
    let source = slot("  s = Text.from(t) # the note");
    assert_eq!(applied(&source, &once("one line", &source)), slot("  s = t # the note"));
}

/// An option keeps its type when the call around it goes: a comparison with
/// text outside its options is then refused, so the rewrite is asked, and
/// the message prints the interpolation that writes it as plain text, which
/// checks clean where the value itself would not.
#[test]
fn text_from_of_an_option_is_asked_and_says_the_value_keeps_its_type() {
    let body = "  co-[o:Orders]-> {\n    if (Text.from(o.Status) == \"closed\") {\n      x = 1\n    }\n  }";
    let source = slot(body);
    let d = once(body, &source);
    assert_eq!(d.code, "MOV_V5_SPELLING");
    assert!(!is_safe(&d), "{}", d.message);
    assert_eq!(
        d.message,
        "the retired spelling `Text.from` of an option is written `o.Status`; the value keeps its type, so it is then refused in a comparison with text outside its options, and `\"${o.Status}\"` writes it as plain text (an absent value as empty text); `listen-fire upgrade --all` applies it"
    );
    let interpolated = source.replace("Text.from(o.Status)", "\"${o.Status}\"");
    assert_eq!(told(&interpolated), vec![], "{interpolated}");
    let fixed = applied(&source, &d);
    assert_eq!(fixed, source.replace("Text.from(o.Status)", "o.Status"));
    assert_eq!(told(&fixed).iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_ENUM_UNKNOWN_VALUE"]);
    // Plain text is its own text: unasked.
    let source = slot("  co-[o:Orders]-> {\n    if (Text.from(o.Note) == \"closed\") {\n      x = 1\n    }\n  }");
    let d = once("text", &source);
    assert!(is_safe(&d), "{}", d.message);
    assert_eq!(told(&applied(&source, &d)), vec![]);
}

/// A JSON value is refused as every function refuses one, once: no
/// retirement is said of it and no conversion is printed.
#[test]
fn text_from_of_json_is_the_opaque_value_rule_s_alone() {
    for body in ["  s = Text.from(j)", "  s = \"${Text.from(j)}\"", "  co-[o:Orders]-> {\n    s = Text.from(o.Data)\n  }", "  x = co-[o:Orders WHERE Text.from(o.Data) == \"a\"]->"] {
        let codes: Vec<String> = told(&slot(body)).into_iter().map(|d| d.code).collect();
        assert_eq!(codes, ["MOV_JSON_OPAQUE"], "{body}");
    }
}

/// Inside interpolation: one diagnostic, and the fix gives text that checks
/// clean.
#[test]
fn text_from_inside_interpolation_is_respelled_in_place() {
    for (body, after, safe) in [
        ("  s = \"${Text.from(n)} left\"", "  s = \"${Number.toText(n)} left\"", false),
        ("  s = \"é😀 ${Text.from(t)}\"", "  s = \"é😀 ${t}\"", true),
    ] {
        let source = slot(body);
        let d = once(body, &source);
        assert_eq!(is_safe(&d), safe, "{body}: {}", d.message);
        let fixed = applied(&source, &d);
        assert_eq!(fixed, slot(after), "{body}");
        assert_eq!(told(&fixed), vec![], "{body}:\n{fixed}");
    }
}

/// `File.from` inside a write's body, as the reference writes it
/// (`File: File.from(digest, "text")`), given a number: refused once, the
/// fix applied checks clean.
#[test]
fn file_from_in_a_write_body_takes_text() {
    const MAIL: &str = r#"{"adapters":{"mail":{"canFire":true,"constructionArgs":[],"schemas":{"":{"positions":{
      "Message":{"properties":{"Subject":"text","File":"file"},"edges":{}}},
      "collections":{"Messages":{"target":"Message","readable":false}},
      "writableRoots":{"Message":{"fields":{"Subject":"text","File":"file"},"resultShape":{"externalId":"text"}}}}}}
    },"credentials":{},"plugins":{}}"#;
    let told = |source: &str| check_source(source, &CatalogSnapshot::load(MAIL).unwrap(), options()).unwrap_or_else(|e| panic!("{source}: {e:?}"));
    let program = |content: &str| format!("import {{ mail }} from adapters\nma = connect mail\nfunction go(digest: <number>) {{\n  m = write ma-[:Messages]-> {{ Subject: \"a\", File: File.from({content}, \"text\") }}\n  return m\n}}\n");
    let source = program("digest");
    let found = told(&source);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].code, "MOV_BUILTIN_ARG_TYPE");
    assert_eq!(found[0].message, "File.from takes text, and this is a number: write it as text first — `File.from(Number.toText(digest), \"text\")`; the old call wrote a number field that holds an empty text as that empty text, where `Number.toText` writes \"0\", so `listen-fire upgrade --all` applies it");
    assert!(!is_safe(&found[0]));
    let fixed = applied(&source, &found[0]);
    assert_eq!(fixed, program("Number.toText(digest)"));
    assert_eq!(told(&fixed), vec![], "{fixed}");
}

/// An option bound to a name keeps its type there, and so does one read
/// inside a closure: the rewrite is asked in both.
#[test]
fn text_from_of_an_option_through_a_binding_or_a_closure_is_asked() {
    for body in [
        "  co-[o:Orders]-> {\n    s = o.Status\n    u = Text.from(s)\n  }",
        "  os = co-[:Orders]->\n  x = map(os, (o) => Text.from(o.Status))",
    ] {
        let source = slot(body);
        let d = once(body, &source);
        assert_eq!(d.code, "MOV_V5_SPELLING", "{body}");
        assert!(!is_safe(&d), "{body}: {}", d.message);
        assert!(d.message.contains("an option") && d.message.contains("the value keeps its type") && d.message.ends_with("`listen-fire upgrade --all` applies it"), "{body}: {}", d.message);
    }
}
