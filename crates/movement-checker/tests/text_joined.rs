//! 0.17: `Text.concat` takes text in every argument and `Text.join` a list
//! of text. A number, a boolean, a date or a date and time handed to either
//! is written as text by its own type's function first (`table::as_text`):
//! an argument of `Text.concat` is wrapped in it, a list given to
//! `Text.join` is mapped through it. Each wrong argument draws one
//! diagnostic, in every place a call can be written, and each fix is made of
//! edits around the argument, never of its text.

#[path = "support/places.rs"]
mod places;
use places::*;

const P: &str = "t: <text>, n: <number>, xs: <number[]>, ys: <text[]>, bs: <boolean[]>, ds: <date[]>, dts: <datetime[]>, ls: <number[][]>, rs: <{ a: number }[]>, j: <json>, flag: <boolean>, day: <date>, stamp: <datetime>, rec: <{ a: number }>";

fn src(body: &str) -> String {
    format!("{PRELUDE}function go({P}) {{\n{body}\n  return 1\n}}\n")
}

/// The errors and warnings a body draws, information left out.
fn said(body: &str) -> Vec<Diagnostic> {
    told(&src(body)).into_iter().filter(|d| d.severity != Some(movement_checker::Severity::Info)).collect()
}

fn errors(body: &str) -> Vec<(String, String)> {
    said(body).into_iter().map(|d| (d.code, d.message)).collect()
}

fn codes(body: &str) -> Vec<String> {
    said(body).into_iter().map(|d| d.code).collect()
}

/// The one diagnostic `body` draws.
fn refused(body: &str) -> Diagnostic {
    let found = said(body);
    assert_eq!(found.len(), 1, "{body}: {found:#?}");
    found.into_iter().next().unwrap()
}

/// `body` with the fix made.
fn fixed(body: &str, d: &Diagnostic) -> String {
    let whole = applied(&src(body), d);
    let head = src("");
    let (start, end) = (head.find("{\n").unwrap() + 2, "\n  return 1\n}\n".len());
    whole[start..whole.len() - end].to_string()
}

/// `body` with every diagnostic's fix made at once, as one upgrade pass
/// makes them.
fn fixed_all(body: &str) -> String {
    let mut source = src(body);
    let found = said(body);
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    for d in &found {
        let units: Vec<u16> = source.encode_utf16().collect();
        let mut starts = vec![0usize];
        starts.extend(units.iter().enumerate().filter(|(_, u)| **u == u16::from(b'\n')).map(|(i, _)| i + 1));
        let offset = |at: &serde_json::Value| starts[at["line"].as_u64().unwrap() as usize - 1] + at["col"].as_u64().unwrap() as usize - 1;
        for e in d.fix.as_ref().unwrap_or_else(|| panic!("no fix: {d:?}"))["edits"].as_array().unwrap() {
            edits.push((offset(&e["span"]["start"]), offset(&e["span"]["end"]), e["text"].as_str().unwrap().to_string()));
        }
    }
    edits.sort_by_key(|(from, _, _)| std::cmp::Reverse(*from));
    let mut units: Vec<u16> = source.encode_utf16().collect();
    for (from, to, text) in edits {
        units.splice(from..to, text.encode_utf16());
    }
    source = String::from_utf16(&units).unwrap();
    let head = src("");
    let (start, end) = (head.find("{\n").unwrap() + 2, "\n  return 1\n}\n".len());
    source[start..source.len() - end].to_string()
}

/// Each call a message prints between backticks, substituted into a slot
/// after `before`: it checks clean. The number printed.
fn printed_calls_check_clean(message: &str, before: &str) -> usize {
    let Some((_, printed)) = message.split_once(" — ") else { return 0 };
    let printed = printed.split("; the old call").next().unwrap();
    let calls: Vec<&str> = printed.split('`').skip(1).step_by(2).collect();
    for call in &calls {
        let body = format!("{before}  s = {call}");
        assert_eq!(errors(&body), vec![], "{message}\n{body}");
    }
    calls.len()
}

/// Why a date written as text is asked for: a date field holding empty text.
const EMPTY_DATE_WRITTEN: &str = "; the old call wrote a date field that holds an empty text as that empty text, where `Date.format` answers absent for it, so `listen-fire upgrade --all` applies it";
const UTC: &str = "; the old call kept the text as it was held, where `DateTime.toIso` writes it in UTC, so `listen-fire upgrade --all` applies it";

#[test]
fn text_concat_takes_text() {
    assert_eq!(errors("  s = Text.concat(\"a\", \"b\")"), vec![]);
    let d = refused("  s = Text.concat(\"Total: \", 2)");
    assert_eq!(d.code, "MOV_BUILTIN_ARG_TYPE");
    assert_eq!(d.message, "Text.concat takes text in every argument, and argument 2 is a number: write it as text first — `Text.concat(\"Total: \", Number.toText(2))`; the old call wrote a number field that holds an empty text as that empty text, where `Number.toText` writes \"0\", so `listen-fire upgrade --all` applies it");
    assert!(!is_safe(&d));
    assert_eq!(fixed("  s = Text.concat(\"Total: \", 2)", &d), "  s = Text.concat(\"Total: \", Number.toText(2))");
    assert_eq!(codes("  s = Text.concat(2, true)"), vec!["MOV_BUILTIN_ARG_TYPE", "MOV_BUILTIN_ARG_TYPE"]);
    assert!(!is_safe(&refused("  s = Text.concat(\"at \", @current_timestamp)")));
    // A list is the refusal of a list written into text
    // (tests/text_part_list.rs).
    let d = refused("  s = Text.concat(\"tags: \", ys)");
    assert_eq!(d.code, "MOV_TEXT_PART_LIST");
    assert!(is_safe(&d));
    assert_eq!(fixed("  s = Text.concat(\"tags: \", ys)", &d), "  s = Text.concat(\"tags: \", Text.join(ys, \",\"))");
}

/// Review 3: `Text.concat` and interpolation lower to one tree, and only the
/// call is narrowed: interpolation writes any one plain value. A list it
/// refuses, as the call does (tests/text_part_list.rs).
#[test]
fn interpolation_still_writes_any_plain_value() {
    assert_eq!(errors("  n2 = 2\n  s = \"${n2} ${true} ${@current_date}\""), vec![]);
    assert_eq!(errors("  s = \"${n} ${flag} ${day} ${stamp}\""), vec![]);
    assert_eq!(codes("  s = \"${n} ${ys}\""), vec!["MOV_TEXT_PART_LIST"]);
}

/// Each type an argument can be: its message, its fix and whether unasked,
/// and the text after it, which checks clean.
#[test]
fn a_concat_argument_is_written_as_text_by_its_type() {
    for (before, after, message, safe) in [
        ("  s = Text.concat(\"a\", n)", "  s = Text.concat(\"a\", Number.toText(n))", "Text.concat takes text in every argument, and argument 2 is a number: write it as text first — `Text.concat(\"a\", Number.toText(n))`; the old call wrote a number field that holds an empty text as that empty text, where `Number.toText` writes \"0\", so `listen-fire upgrade --all` applies it".to_string(), false),
        ("  s = Text.concat(\"a\", flag)", "  s = Text.concat(\"a\", Boolean.toText(flag))", "Text.concat takes text in every argument, and argument 2 is a boolean: write it as text first — `Text.concat(\"a\", Boolean.toText(flag))`; the old call wrote a boolean field that holds an empty text as that empty text, where `Boolean.toText` writes \"false\", so `listen-fire upgrade --all` applies it".into(), false),
        ("  s = Text.concat(\"a\", day)", "  s = Text.concat(\"a\", Date.format(day, \"YYYY-MM-DD\"))", format!("Text.concat takes text in every argument, and argument 2 is a date: write it as text first — `Text.concat(\"a\", Date.format(day, \"YYYY-MM-DD\"))`{EMPTY_DATE_WRITTEN}"), false),
        ("  s = Text.concat(\"a\", stamp)", "  s = Text.concat(\"a\", DateTime.toIso(stamp))", format!("Text.concat takes text in every argument, and argument 2 is a date and time: write it as text first — `Text.concat(\"a\", DateTime.toIso(stamp))`{UTC}"), false),
        ("  s = Text.concat(\"at \", @current_timestamp)", "  s = Text.concat(\"at \", DateTime.toIso(@current_timestamp))", format!("Text.concat takes text in every argument, and argument 2 is a date and time: write it as text first — `Text.concat(\"at \", DateTime.toIso(@current_timestamp))`{UTC}"), false),
        // A value that may be absent: absent adds nothing either way.
        ("  s = Text.concat(\"a\", Number.smallest(xs))", "  s = Text.concat(\"a\", Number.toText(Number.smallest(xs)))", "Text.concat takes text in every argument, and argument 2 is a number: write it as text first — `Text.concat(\"a\", Number.toText(Number.smallest(xs)))`; the old call wrote a number field that holds an empty text as that empty text, where `Number.toText` writes \"0\", so `listen-fire upgrade --all` applies it".into(), false),
        ("  s = Text.concat(n, \"a\")", "  s = Text.concat(Number.toText(n), \"a\")", "Text.concat takes text in every argument, and argument 1 is a number: write it as text first — `Text.concat(Number.toText(n), \"a\")`; the old call wrote a number field that holds an empty text as that empty text, where `Number.toText` writes \"0\", so `listen-fire upgrade --all` applies it".into(), false),
    ] {
        let d = refused(before);
        assert_eq!((d.code.as_str(), d.message.as_str()), ("MOV_BUILTIN_ARG_TYPE", message.as_str()), "{before}");
        assert_eq!(is_safe(&d), safe, "{before}");
        assert_eq!(fixed(before, &d), after, "{before}");
        assert_eq!(errors(after), vec![], "{after}");
        assert_eq!(printed_calls_check_clean(&d.message, ""), 1, "{before}");
    }
}

/// What a concat takes as it is: text, an option, text that may be absent,
/// a call of a conversion. A value the checker cannot type is refused
/// (tests/untyped_refused.rs); interpolated, it is written as before.
#[test]
fn a_concat_of_text_checks_clean_and_an_untyped_value_is_refused() {
    let found = said("  w = j.a\n  s = Text.concat(\"a\", w)");
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].message, "Text.concat takes text in every argument, and the checker cannot tell what argument 2 is: write it as text first — `Text.concat(\"a\", \"${w}\")`, which writes an absent value as empty text");
    assert!(found[0].fix.is_none());
    for body in [
        "  s = Text.concat(t, \"a\", t)",
        "  s = Text.concat(\"a\", only(co-[o:Orders]->.Status) ?? \"x\")",
        "  s = Text.concat(\"a\", only(co-[o:Orders]->.Status))",
        "  s = Text.concat(\"a\", Text.regexExtract(t, \"a\"))",
        "  w = j.a\n  s = Text.concat(\"a\", \"${w}\")",
        "  w = j.a\n  s = \"a${w}\"",
        "  s = Text.concat(\"a\", Number.toText(n), Boolean.toText(flag))",
        "  s = Text.concat(\"a\", \"${n}\")",
    ] {
        assert_eq!(errors(body), vec![], "{body}");
    }
}

/// What the text rule refuses already is refused once, by it: JSON, a
/// record, a dict, a file. A list and a union are the typed rewrite's, with
/// no fix: the old call wrote a list's members joined by a comma, an absent
/// one as empty text.
#[test]
fn a_concat_of_what_is_not_one_plain_value() {
    for (body, code) in [
        ("  s = Text.concat(\"a\", j)", "MOV_JSON_OPAQUE"),
        ("  s = Text.concat(\"a\", only(co-[o:Orders]->))", "MOV_RECORD_NOT_A_VALUE"),
        ("  s = Text.concat(\"a\", { a: 1 })", "MOV_JSON_OPAQUE"),
        ("  s = Text.concat(\"a\", rec)", "MOV_JSON_OPAQUE"),
        ("  s = Text.concat(\"a\", rs)", "MOV_JSON_OPAQUE"),
        ("  fl = File.from(\"a\", \"text\")\n  s = Text.concat(\"a\", fl)", "MOV_FILE_IN_TEXT"),
    ] {
        assert_eq!(codes(body), vec![code], "{body}");
    }
    // A list is the refusal of a list written into text, the one an
    // interpolated part draws (tests/text_part_list.rs).
    for (body, code, message) in [
        ("  s = Text.concat(\"a\", xs)", "MOV_TEXT_PART_LIST", "Text.concat takes text in every argument, and argument 2 is a list: join it first — `Text.join(map(xs, (x) => Number.toText(x)), \",\")`"),
        ("  s = Text.concat(\"a\", ls)", "MOV_TEXT_PART_LIST", "Text.concat takes text in every argument, and argument 2 is a list; this list's members are number[]: write each as text first, then join them with `Text.join`"),
        ("  s = Text.concat(\"a\", n > 1 ? t : n)", "MOV_BUILTIN_ARG_TYPE", "Text.concat takes text in every argument, and argument 2 is number | text"),
    ] {
        let d = refused(body);
        assert_eq!((d.code.as_str(), d.message.as_str()), (code, message), "{body}");
        assert!(d.fix.is_none(), "{body}");
        printed_calls_check_clean(message, "");
    }
}

/// Several wrong arguments: one diagnostic and one fix each, made together
/// in one pass.
#[test]
fn each_wrong_argument_of_a_concat_is_its_own_diagnostic() {
    let body = "  s = Text.concat(n, \" and \", flag, \" on \", day)";
    let found = said(body);
    assert_eq!(found.len(), 3, "{found:#?}");
    assert!(found.iter().all(|d| d.code == "MOV_BUILTIN_ARG_TYPE"));
    // A number, a boolean and a date are each asked for.
    assert_eq!(found.iter().filter(|d| is_safe(d)).count(), 0);
    let after = fixed_all(body);
    assert_eq!(after, "  s = Text.concat(Number.toText(n), \" and \", Boolean.toText(flag), \" on \", Date.format(day, \"YYYY-MM-DD\"))");
    assert_eq!(errors(&after), vec![]);
    // Nested: each call judged on its own; the outer is given text.
    let body = "  s = Text.concat(\"a\", Text.concat(\"b\", 2))";
    let d = refused(body);
    assert_eq!(fixed(body, &d), "  s = Text.concat(\"a\", Text.concat(\"b\", Number.toText(2)))");
    // Two calls on one line.
    let body = "  s = [Text.concat(\"a\", n), Text.concat(\"b\", flag)]";
    assert_eq!(fixed_all(body), "  s = [Text.concat(\"a\", Number.toText(n)), Text.concat(\"b\", Boolean.toText(flag))]");
}

/// The fix is edits around the argument as written: a nested call, a call
/// over lines, a wide character before it.
#[test]
fn a_concat_fix_leaves_the_argument_as_written() {
    for (before, after) in [
        ("  s = Text.concat(\"a\", Number.sum(xs))", "  s = Text.concat(\"a\", Number.toText(Number.sum(xs)))"),
        ("  s = Text.concat(\n    \"a\",\n    n\n  )", "  s = Text.concat(\n    \"a\",\n    Number.toText(n)\n  )"),
        ("  s = Text.concat(\n    \"a\",\n    day\n  )", "  s = Text.concat(\n    \"a\",\n    Date.format(day, \"YYYY-MM-DD\")\n  )"),
        ("  s = [\"é😀\", Text.concat(\"é😀\", n)]", "  s = [\"é😀\", Text.concat(\"é😀\", Number.toText(n))]"),
        ("  s = Text.concat(\"a\", n + 1)", "  s = Text.concat(\"a\", Number.toText(n + 1))"),
    ] {
        let d = refused(before);
        assert_eq!(fixed(before, &d), after, "{before}");
        assert_eq!(errors(after), vec![], "{after}");
    }
    // CRLF.
    let body = "  s = Text.concat(\r\n    \"a\",\r\n    n\r\n  )";
    let source = src(body);
    let found = told(&source);
    assert_eq!(found.len(), 1, "{found:#?}");
    let after = applied(&source, &found[0]);
    assert_eq!(after, source.replace("    n\r\n", "    Number.toText(n)\r\n"));
    assert_eq!(told(&after), vec![]);
}

#[test]
fn text_join_takes_a_list_of_text() {
    for body in [
        "  s = Text.join([\"a\", \"b\"], \", \")",
        "  s = Text.join(ys)",
        "  s = Text.join(map(Text.sort(co-[o:Orders]->.Note), (p) => Text.trim(p)), \", \")",
        "  s = Text.join(co-[o:Orders ORDER BY o.Note]->.Note, \", \")",
        "  s = Text.join([], \", \")",
        "  s = Text.join([t, null], \", \")",
        "  s = Text.join([Text.regexExtract(t, \"a\"), t], \", \")",
        "  s = Text.join(map(xs, (x) => Number.toText(x)), \", \")",
    ] {
        assert_eq!(errors(body), vec![], "{body}");
    }
    for (before, after, message, safe) in [
        ("  s = Text.join(xs, \", \")", "  s = Text.join(map(xs, (x) => Number.toText(x)), \", \")", "Text.join takes a list of text, and this list's members are numbers: write them as text first — `Text.join(map(xs, (x) => Number.toText(x)), \", \")`; the old call wrote a number field that holds an empty text as that empty text, where `Number.toText` writes \"0\", so `listen-fire upgrade --all` applies it".to_string(), false),
        ("  s = Text.join([1, 2], \", \")", "  s = Text.join(map([1, 2], (x) => Number.toText(x)), \", \")", "Text.join takes a list of text, and this list's members are numbers: write them as text first — `Text.join(map([1, 2], (x) => Number.toText(x)), \", \")`; the old call wrote a number field that holds an empty text as that empty text, where `Number.toText` writes \"0\", so `listen-fire upgrade --all` applies it".into(), false),
        ("  s = Text.join(xs)", "  s = Text.join(map(xs, (x) => Number.toText(x)))", "Text.join takes a list of text, and this list's members are numbers: write them as text first — `Text.join(map(xs, (x) => Number.toText(x)))`; the old call wrote a number field that holds an empty text as that empty text, where `Number.toText` writes \"0\", so `listen-fire upgrade --all` applies it".into(), false),
        ("  s = Text.join(bs, \"-\")", "  s = Text.join(map(bs, (x) => Boolean.toText(x)), \"-\")", "Text.join takes a list of text, and this list's members are booleans: write them as text first — `Text.join(map(bs, (x) => Boolean.toText(x)), \"-\")`; the old call wrote a boolean field that holds an empty text as that empty text, where `Boolean.toText` writes \"false\", so `listen-fire upgrade --all` applies it".into(), false),
        ("  s = Text.join(ds, \", \")", "  s = Text.join(map(ds, (x) => Date.format(x, \"YYYY-MM-DD\")), \", \")", format!("Text.join takes a list of text, and this list's members are dates: write them as text first — `Text.join(map(ds, (x) => Date.format(x, \"YYYY-MM-DD\")), \", \")`{EMPTY_DATE_WRITTEN}"), false),
        ("  s = Text.join(dts, \", \")", "  s = Text.join(map(dts, (x) => DateTime.toIso(x)), \", \")", format!("Text.join takes a list of text, and this list's members are date and times: write them as text first — `Text.join(map(dts, (x) => DateTime.toIso(x)), \", \")`{UTC}"), false),
        ("  s = Text.join([n, null], \", \")", "  s = Text.join(map([n, null], (x) => Number.toText(x)), \", \")", "Text.join takes a list of text, and this list's members are numbers: write them as text first — `Text.join(map([n, null], (x) => Number.toText(x)), \", \")`; the old call wrote a number field that holds an empty text as that empty text, where `Number.toText` writes \"0\", so `listen-fire upgrade --all` applies it".into(), false),
    ] {
        let d = refused(before);
        assert_eq!((d.code.as_str(), d.message.as_str()), ("MOV_BUILTIN_ARG_TYPE", message.as_str()), "{before}");
        assert_eq!(is_safe(&d), safe, "{before}");
        assert_eq!(fixed(before, &d), after, "{before}");
        assert_eq!(errors(after), vec![], "{after}");
        assert_eq!(printed_calls_check_clean(&d.message, ""), 1, "{before}");
    }
    // Options: a closed type's members.
    let options = format!("{PRELUDE}type Thesis = <\"Consumer\" | \"Infra\">\nfunction go({P}) {{\n  s = Text.join(members(<Thesis>), \", \")\n  return 1\n}}\n");
    assert_eq!(told(&options), vec![]);
    // Lists, a mixture: no fix. A mixture of plain values is each written
    // out by interpolation; a list interpolation refuses.
    for (body, message, printed) in [
        ("  s = Text.join(ls, \", \")", "Text.join takes a list of text, and this list's members are number[]: write each as text first", 0),
        ("  s = Text.join([t, n], \" \")", "Text.join takes a list of text, and this list's members are number | text: convert them first; this writes text, numbers, booleans and dates as their text, and an absent member as empty text; it is not for records or lists — `Text.join(map([t, n], (x) => \"${x}\"), \" \")`", 1),
    ] {
        let d = refused(body);
        assert_eq!((d.code.as_str(), d.message.as_str()), ("MOV_BUILTIN_ARG_TYPE", message), "{body}");
        assert!(d.fix.is_none());
        assert_eq!(printed_calls_check_clean(message, ""), printed, "{body}");
    }
    // What the join rule refuses already, once: JSON, records.
    assert_eq!(codes("  s = Text.join(j, \", \")"), vec!["MOV_JSON_OPAQUE"]);
    assert_eq!(codes("  s = Text.join(rs, \", \")"), vec!["MOV_JSON_OPAQUE"]);
    // Members the checker cannot type: no fix, each written out by hand.
    let d = refused("  w = j.a\n  s = Text.join(w, \", \")");
    assert_eq!(
        d.message,
        "Text.join takes a list of text, and the checker does not know what this list's members are: convert them first; this writes text, numbers, booleans and dates as their text, and an absent member as empty text; it is not for records or lists — `Text.join(map(w, (x) => \"${x}\"), \", \")`"
    );
    assert!(d.fix.is_none());
    assert_eq!(printed_calls_check_clean(&d.message, "  w = j.a\n"), 1);
}

/// A list that may itself be absent (read off a record that may be absent)
/// is mapped as `xs ?? []`: `map` of
/// nothing fails the run, where the old join answered empty text.
#[test]
fn a_list_that_may_be_absent_is_mapped_as_empty() {
    for (before, after) in [
        ("  r = n > 1 ? { l: xs } : null\n  ms = r?.l\n  s = Text.join(ms, \", \")", "  r = n > 1 ? { l: xs } : null\n  ms = r?.l\n  s = Text.join(map(ms ?? [], (x) => Number.toText(x)), \", \")"),
        ("  r = n > 1 ? { l: xs } : null\n  s = Text.join(r?.l, \", \")", "  r = n > 1 ? { l: xs } : null\n  s = Text.join(map(r?.l ?? [], (x) => Number.toText(x)), \", \")"),
    ] {
        let d = refused(before);
        assert!(!is_safe(&d), "{before}");
        assert_eq!(fixed(before, &d), after, "{before}");
        assert_eq!(errors(after), vec![], "{after}");
        printed_calls_check_clean(&d.message, "  r = n > 1 ? { l: xs } : null\n  ms = r?.l\n");
    }
}

/// Review 1: the rewrite maps an ordered list, which keeps its order.
#[test]
fn a_join_of_sorted_numbers_is_rewritten_and_checks_clean() {
    let body = "  s = Text.join(Number.sort(xs), \", \")";
    let d = refused(body);
    let after = fixed(body, &d);
    assert_eq!(after, "  s = Text.join(map(Number.sort(xs), (x) => Number.toText(x)), \", \")");
    assert_eq!(errors(&after), vec![]);
    // A walk's records ordered and mapped: the order is kept.
    assert_eq!(errors("  s = Text.join(map(co-[o:Orders ORDER BY o.Amount]->, (o) => Number.toText(o.Amount)), \", \")"), vec![]);
}

/// A walk of numbers read for a field is mapped over the walk's records,
/// which runs whatever the walk lands on: no fix.
#[test]
fn a_join_of_a_walk_of_numbers_is_rewritten_and_checks_clean() {
    let body = "  s = Text.join(co-[o:Orders ORDER BY o.Amount]->.Amount, \", \")";
    let d = refused(body);
    assert_eq!(
        d.message,
        "Text.join takes a list of text, and this list's members are numbers: write them as text first, over the walk's records — `Text.join(map(co-[o:Orders ORDER BY o.Amount]->, (o) => Number.toText(o.Amount)), \", \")`; the old call wrote a number field that holds an empty text as that empty text, where `Number.toText` writes \"0\", so `listen-fire upgrade --all` applies it"
    );
    assert!(d.fix.is_none());
    assert_eq!(printed_calls_check_clean(&d.message, ""), 1);
    // A walk read bound to a name is a list of numbers like any other, and
    // is mapped as one.
    let d = refused("  amounts = co-[o:Orders ORDER BY o.Amount]->.Amount\n  s = Text.join(amounts, \", \")");
    assert_eq!(d.message, "Text.join takes a list of text, and this list's members are numbers: write them as text first — `Text.join(map(amounts, (x) => Number.toText(x)), \", \")`; the old call wrote a number field that holds an empty text as that empty text, where `Number.toText` writes \"0\", so `listen-fire upgrade --all` applies it");
    // Asked for, as every number written as text is.
    assert!(!is_safe(&d));
}

/// The closure's parameter is a name nothing else in the slot or the scope
/// holds: a binding would be shadowed (MOV_SHADOWED_NAME), a closure's own
/// parameter too.
#[test]
fn the_rewrite_s_parameter_is_a_free_name() {
    assert_eq!(codes("  x = 1\n  s = map(xs, (x) => Number.toText(x))"), vec!["MOV_SHADOWED_NAME"]);
    // The printed call is substituted after `bound`: the closure's own
    // list stands in for its parameter.
    for (before, after, bound, printed) in [
        ("  x = 1\n  s = Text.join(xs, \", \")", "  x = 1\n  s = Text.join(map(xs, (y) => Number.toText(y)), \", \")", "  x = 1\n", 1),
        ("  s = Text.join(map(ls, (x) => Number.sum(x)), \", \")", "  s = Text.join(map(map(ls, (x) => Number.sum(x)), (y) => Number.toText(y)), \", \")", "", 0),
        ("  s = map(ls, (x) => Text.join(x, \"-\"))", "  s = map(ls, (x) => Text.join(map(x, (y) => Number.toText(y)), \"-\"))", "  x = [1]\n", 1),
        ("  s = Text.concat(\"a\", Text.join(xs))", "  s = Text.concat(\"a\", Text.join(map(xs, (x) => Number.toText(x))))", "", 1),
        ("  x = 1\n  y = 2\n  z = 3\n  s = Text.join(xs)", "  x = 1\n  y = 2\n  z = 3\n  s = Text.join(map(xs, (v) => Number.toText(v)))", "  x = 1\n  y = 2\n  z = 3\n", 1),
    ] {
        let d = refused(before);
        assert_eq!(fixed(before, &d), after, "{before}");
        assert_eq!(errors(after), vec![], "{after}");
        // A `map` the check hoists out of the slot is not quoted.
        assert_eq!(printed_calls_check_clean(&d.message, bound), printed, "{before}");
    }
    // A name bound further down counts as bound.
    let before = "  s = Text.join(xs)\n  x = 1";
    let d = refused(before);
    assert_eq!(fixed(before, &d), "  s = Text.join(map(xs, (y) => Number.toText(y)))\n  x = 1");
    // The printed list remedy of a concat takes the free name too.
    let d = refused("  x = 1\n  s = Text.concat(\"a\", xs)");
    assert!(d.message.ends_with("`Text.join(map(xs, (y) => Number.toText(y)), \",\")`"), "{}", d.message);
    printed_calls_check_clean(&d.message, "  x = 1\n");
}

/// A nested join, a join over lines, a wide character, CRLF.
#[test]
fn a_join_fix_leaves_the_list_as_written() {
    for (before, after) in [
        ("  s = Text.join(\n    xs,\n    \", \"\n  )", "  s = Text.join(\n    map(xs, (x) => Number.toText(x)),\n    \", \"\n  )"),
        ("  s = [\"é😀\", Text.join(xs)]", "  s = [\"é😀\", Text.join(map(xs, (x) => Number.toText(x)))]"),
        ("  s = Text.join(map(ls, (l) => Text.join(l, \"-\")), \", \")", "  s = Text.join(map(ls, (l) => Text.join(map(l, (x) => Number.toText(x)), \"-\")), \", \")"),
    ] {
        let d = refused(before);
        assert_eq!(fixed(before, &d), after, "{before}");
        assert_eq!(errors(after), vec![], "{after}");
    }
    let body = "  s = [Text.join(xs), Text.join(bs)]";
    assert_eq!(fixed_all(body), "  s = [Text.join(map(xs, (x) => Number.toText(x))), Text.join(map(bs, (x) => Boolean.toText(x)))]");
    let source = src("  s = Text.join(\r\n    xs\r\n  )");
    let found = told(&source);
    assert_eq!(found.len(), 1, "{found:#?}");
    let after = applied(&source, &found[0]);
    assert_eq!(after, source.replace("    xs\r\n", "    map(xs, (x) => Number.toText(x))\r\n"));
    assert_eq!(told(&after), vec![]);
}

/// A list a hoisted call answers (a program's own function) is not quoted:
/// the fix is still made around it, and no call is printed.
#[test]
fn a_hoisted_list_is_left_as_written() {
    let with = |body: &str| format!("{PRELUDE}function f(n: <number>) {{\n  return [n]\n}}\nfunction g(n: <number>) {{\n  return n\n}}\nfunction go({P}) {{\n{body}\n  return 1\n}}\n");
    for (body, after, message) in [
        ("  s = Text.join(f(n), \", \")", "  s = Text.join(map(f(n), (x) => Number.toText(x)), \", \")", "Text.join takes a list of text, and this list's members are numbers: write them as text first, with `Number.toText`; the old call wrote a number field that holds an empty text as that empty text, where `Number.toText` writes \"0\", so `listen-fire upgrade --all` applies it"),
        ("  s = Text.concat(\"a\", g(n))", "  s = Text.concat(\"a\", Number.toText(g(n)))", "Text.concat takes text in every argument, and argument 2 is a number: write it as text first, with `Number.toText`; the old call wrote a number field that holds an empty text as that empty text, where `Number.toText` writes \"0\", so `listen-fire upgrade --all` applies it"),
    ] {
        let source = with(body);
        let found = told(&source);
        assert_eq!(found.len(), 1, "{body}: {found:#?}");
        assert_eq!(found[0].message, message, "{body}");
        let fixed = applied(&source, &found[0]);
        assert_eq!(fixed, with(after), "{body}");
        assert_eq!(told(&fixed), vec![], "{body}");
    }
}

/// In each place a walk is written, inside its brackets: a concat's fix is
/// made, and asked, since the old text could be built by the module the
/// walk is handed to. A join of numbers there has no fix: no closure can be
/// written inside walk brackets.
#[test]
fn inside_walk_brackets() {
    for (place, source) in places("co-[o:Orders WHERE Text.concat(\"a\", o.Amount) == \"a5\"]->") {
        let found = told(&source);
        assert_eq!(found.len(), 1, "{place}: {found:#?}");
        let d = &found[0];
        assert_eq!(d.code, "MOV_BUILTIN_ARG_TYPE", "{place}");
        assert_eq!(
            d.message,
            "Text.concat takes text in every argument, and argument 2 is a number: write it as text first — `Text.concat(\"a\", Number.toText(o.Amount))`; the old call wrote a number field that holds an empty text as that empty text, where `Number.toText` writes \"0\", so `listen-fire upgrade --all` applies it",
            "{place}"
        );
        assert!(!is_safe(d), "{place}");
        let after = applied(&source, d);
        assert_eq!(after, source.replacen("o.Amount)", "Number.toText(o.Amount))", 1), "{place}");
        assert_eq!(told(&after), vec![], "{place}:\n{after}");
    }
    for (place, source) in places("co-[o:Orders WHERE Text.join(o.Scores, \",\") == \"1,2\"]->") {
        let found = told(&source);
        assert_eq!(found.len(), 1, "{place}: {found:#?}");
        let d = &found[0];
        // Where the host judges the WHERE, what testing the list elsewhere
        // changes; no form written there writes the members as text.
        let instead = match place {
            "listen" => "; in a listen's head the test decides which arrivals start a run, and tested in the block instead every arrival starts one",
            "await" => "; in a wait's head the test decides which arrival the wait takes, and tested after the wait it takes the first, whatever its list holds",
            _ => ", so test the list after the walk instead",
        };
        assert_eq!(d.message, format!("Text.join takes a list of text, and this list's members are numbers: inside walk brackets no function can write them as text{instead}"), "{place}");
        assert!(d.fix.is_none(), "{place}");
    }
    // Asked for either way: the number is the reason. The fix reads the same
    // whether or not it stops the WHERE being handed to the module
    // (`walks::is_pure_predicate`).
    for (filter, safe) in [("Text.concat(\"a\", o.Amount, Text.concat(\"b\")) == \"ab5\"", false), ("Text.concat(\"a\", o.Amount) == \"a5\" && Text.length(o.Note) > 0", false)] {
        for (place, source) in places(&format!("co-[o:Orders WHERE {filter}]->")) {
            let found = told(&source);
            assert_eq!(found.len(), 1, "{place}: {found:#?}");
            assert_eq!(is_safe(&found[0]), safe, "{filter} in a {place}: {}", found[0].message);
            let after = applied(&source, &found[0]);
            assert_eq!(after, source.replacen("o.Amount", "Number.toText(o.Amount)", 1), "{place}");
            assert_eq!(told(&after), vec![], "{place}:\n{after}");
        }
    }
    // Text, and a list of text, check clean there.
    for walk in ["co-[o:Orders WHERE Text.concat(\"a\", o.Note) == \"a5\"]->", "co-[o:Orders WHERE Text.join(o.Tags, \",\") == \"x,y\"]->"] {
        for (place, source) in places(walk) {
            assert_eq!(told(&source), vec![], "{place}: {walk}");
        }
    }
}

/// An argument of another call, inside `map`, a ternary arm, a `??` chain:
/// one diagnostic each, the fix clean after.
#[test]
fn in_every_place_a_value_is_written() {
    for (before, after) in [
        ("  s = Text.upper(Text.concat(\"a\", n))", "  s = Text.upper(Text.concat(\"a\", Number.toText(n)))"),
        ("  s = map(xs, (v) => Text.concat(\"#\", v))", "  s = map(xs, (v) => Text.concat(\"#\", Number.toText(v)))"),
        ("  s = n > 1 ? Text.join(xs) : \"none\"", "  s = n > 1 ? Text.join(map(xs, (x) => Number.toText(x))) : \"none\""),
        ("  s = Text.regexExtract(t, \"a\") ?? Text.concat(\"a\", n)", "  s = Text.regexExtract(t, \"a\") ?? Text.concat(\"a\", Number.toText(n))"),
        ("  if (Text.join(xs) == \"1\") {\n    s = 1\n  }", "  if (Text.join(map(xs, (x) => Number.toText(x))) == \"1\") {\n    s = 1\n  }"),
    ] {
        let d = refused(before);
        assert_eq!(fixed(before, &d), after, "{before}");
        assert_eq!(errors(after), vec![], "{after}");
    }
}


/// A type address's WHERE is typed as the same WHERE in a body's walk is,
/// so an unknown field is refused there with the body's code. A built-in's
/// argument held to its parameter (`Text.length` of a list, a number handed
/// to `Text.concat` or `Text.join`) is the body's slot check's, not the
/// walk's typing's, so a type's WHERE does not say it: pinned, as it stands.
#[test]
fn a_type_address_is_typed_as_a_body_s_walk_is() {
    let error_codes = |source: String| -> Vec<String> { told(&source).into_iter().filter(|d| d.severity.is_none()).map(|d| d.code).collect() };
    let typed = |filter: &str| error_codes(format!("{PRELUDE}function go(o: <co-[o:Orders WHERE {filter}]->>) {{\n  return 1\n}}\nlisten to co-[:Orders]-> fire go\n"));
    let walked = |filter: &str| error_codes(format!("{PRELUDE}function go() {{\n  return co-[o:Orders WHERE {filter}]->\n}}\n"));
    assert_eq!(typed("o.Nope == 1"), ["MOV_UNKNOWN_PROPERTY"]);
    assert_eq!(typed("o.Nope == 1"), walked("o.Nope == 1"));
    for filter in ["Text.length(o.Tags) > 1", "Text.concat(\"a\", o.Amount) == \"a5\"", "Text.join(o.Scores, \",\") == \"5\""] {
        assert_eq!((typed(filter), walked(filter)), (vec![], vec!["MOV_BUILTIN_ARG_TYPE".to_string()]), "{filter}");
    }
}
