//! 0.17: `Text.length` takes text only. A list's length is `count(xs)`; the
//! call given a list is refused once, by the typed rewrite (the call's own
//! argument check leaves a list to it), with the author's own argument in
//! the remedy and a fix that renames the callee alone.

#[path = "support/places.rs"]
mod places;
use places::*;

const MESSAGE: &str = "`Text.length` takes text; a list's length is `count";
const MESSAGE_UNQUOTED: &str = "`Text.length` takes text; a list is counted with `count`";
/// Why the fix is asked for: a list field holding an empty text (engine
/// `a_lists_existence_is_its_rewrite_and_its_length_is_not_for_an_empty_text`).
const ASKED: &str = "; the old call answered 0 for a list field that holds an empty text, where `count` answers 1, so `listen-fire upgrade --all` applies it";

/// The one diagnostic `source` says, with the fix that renames the callee.
fn refused_once(place: &str, source: &str, list: &str) -> Diagnostic {
    let found = told(source);
    assert_eq!(found.len(), 1, "{place}: {source}\n{found:#?}");
    let d = found.into_iter().next().unwrap();
    assert_eq!(d.code, "MOV_BUILTIN_ARG_TYPE", "{place}");
    assert_eq!(d.message, if list.is_empty() { format!("{MESSAGE_UNQUOTED}{ASKED}") } else { format!("{MESSAGE}({list})`{ASKED}") }, "{place}");
    assert_eq!(replaced(source, &d), ["Text.length"], "{place}: the callee alone");
    d
}

#[test]
fn a_list_given_text_length_is_refused_once_in_a_slot_with_its_own_argument_in_the_remedy() {
    for list in ["ys", "xs", "rs", "ls", "[]", "[\"a\", \"b\"]", "Text.sort(ys)", "co-[o:Orders]->", "co-[o:Orders]->.Tags", "co-[o:Orders]->.MaybeTags"] {
        let source = slot(&format!("  x = Text.length({list})"));
        let d = refused_once("slot", &source, list);
        assert!(!is_safe(&d), "{list}: an empty text is counted as one");
        let fixed = applied(&source, &d);
        assert_eq!(fixed, source.replacen("Text.length(", "count(", 1), "{list}");
        assert_eq!(told(&fixed), vec![], "{list}: the remedy checks clean");
    }
}

/// The cases the rule is pinned over: what the argument is, how many
/// diagnostics, and whether a fix is attached.
#[test]
fn what_text_length_is_given_decides_its_answer() {
    let cases: [(&str, &str, &[&str]); 9] = [
        // a text, an option (text that is one of a fixed set), a walk read of text
        ("  x = Text.length(t)", "text", &[]),
        ("  x = Text.length(co-[o:Orders]->.Note)", "a walk read for text, a list of it", &["MOV_BUILTIN_ARG_TYPE"]),
        ("  x = Text.length(Text.upper(t))", "a call's text", &[]),
        // a value that may be text or a list
        ("  u = n > 1 ? ys : t\n  x = Text.length(u)", "text or a list", &["MOV_BUILTIN_ARG_TYPE"]),
        // a JSON value: the opaque value rule, as for every function that reads a value
        ("  x = Text.length(j)", "json", &["MOV_JSON_OPAQUE"]),
        // a number is no text
        ("  x = Text.length(n)", "a number", &["MOV_BUILTIN_ARG_TYPE"]),
        // a list handed to count, which takes it
        ("  x = count(ys)", "count of a list", &[]),
        ("  x = Text.length(first(ys))", "the first text of a list", &[]),
        ("  x = Text.length(first(ls))", "the first text of a list", &[]),
    ];
    for (body, what, want) in cases {
        let found = told(&slot(body));
        let codes: Vec<&str> = found.iter().map(|d| d.code.as_str()).collect();
        assert_eq!(codes, want, "{what}: {found:#?}");
    }
}

#[test]
fn text_or_a_list_is_refused_with_no_fix_and_the_signature_message() {
    let found = told(&slot("  u = n > 1 ? ys : t\n  x = Text.length(u)"));
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].message, "Text.length's 'text' takes text, and this is text | text[] — Text.length(text)");
    assert!(found[0].fix.is_none());
}

#[test]
fn an_empty_list_is_a_list_where_text_is_taken() {
    // `[]` is a list of nothing (`never[]`): a list is not text.
    let found = told(&slot("  e = []\n  y = Text.upper(e)"));
    assert_eq!(found.iter().map(|d| (d.code.as_str(), d.message.as_str())).collect::<Vec<_>>(), [("MOV_BUILTIN_ARG_TYPE", "Text.upper's 'text' takes text, and this is never[] — Text.upper(text)")]);
}

#[test]
fn a_list_in_a_nested_call_and_in_a_closure_is_refused_once() {
    for (body, list) in [
        ("  x = Number.abs(Text.length(ys))", "ys"),
        ("  x = coalesce(Text.length(xs), 0)", "xs"),
        ("  x = Text.length(Text.sort(ys)) + 1", "Text.sort(ys)"),
        ("  x = Number.sum(map(ls, (l) => Text.length(l)))", "l"),
        ("  x = map(ls, (l) => Text.length(l))", "l"),
        ("  x = filter(ls, (l) => Text.length(l) > 1)", "l"),
    ] {
        let source = slot(body);
        let d = refused_once(body, &source, list);
        assert!(!is_safe(&d), "{body}");
        assert_eq!(told(&applied(&source, &d)), vec![], "{body}");
    }
}

#[test]
fn a_list_in_a_walk_s_brackets_and_in_every_head_is_refused_once_and_its_fix_is_the_author_s() {
    for predicate in ["Text.length(o.Tags) > 1", "Text.length(o.MaybeTags) > 1"] {
        let list = &predicate["Text.length(".len()..predicate.find(')').unwrap()];
        for (position, tail) in [("WHERE", ""), ("ORDER BY", "")] {
            let walk = if position == "WHERE" { format!("co-[o:Orders WHERE {predicate}]->") } else { format!("co-[o:Orders ORDER BY {}{tail}]->", predicate.trim_end_matches(" > 1")) };
            for (place, source) in places(&walk) {
                let d = refused_once(&format!("{position} in a {place}"), &source, list);
                assert!(!is_safe(&d), "{position} in a {place}");
                // `count` inside brackets is no refusal: its fix checks clean there too.
                let fixed = applied(&source, &d);
                assert_eq!(told(&fixed), vec![], "{position} in a {place}:\n{fixed}");
            }
        }
    }
}

#[test]
fn count_inside_a_walk_s_brackets_checks_clean_in_a_slot_and_in_every_head() {
    for (place, source) in places("co-[o:Orders WHERE count(o.Tags) > 1 && Text.length(o.Note) > 1]->") {
        assert_eq!(told(&source), vec![], "{place}");
    }
    for (place, source) in places("co-[o:Orders ORDER BY count(o.Tags)]->") {
        assert_eq!(told(&source), vec![], "{place}");
    }
}

#[test]
fn text_inside_a_walk_s_brackets_is_clean_and_an_option_is_text() {
    for predicate in ["Text.length(o.Note) > 1", "Text.length(o.Status) > 1"] {
        for (place, source) in places(&format!("co-[o:Orders WHERE {predicate}]->")) {
            assert_eq!(told(&source), vec![], "{predicate} in a {place}");
        }
    }
    // A JSON value is the opaque value rule's, as for any function that reads
    // one: `Text.upper` says what `Text.length` says, in every place (a write
    // target's brackets are read for no value at all).
    for (place, source) in places("co-[o:Orders WHERE Text.length(o.Data) > 1]->") {
        let codes: Vec<String> = told(&source).into_iter().map(|d| d.code).collect();
        let upper: Vec<String> = told(&source.replace("Text.length(o.Data) > 1", "Text.upper(o.Data) == \"a\"")).into_iter().map(|d| d.code).collect();
        assert_eq!(codes, upper, "{place}");
        assert_eq!(codes, if place == "write target" { vec![] } else { vec!["MOV_JSON_OPAQUE"] }, "{place}");
    }
}

/// A list of records, and a walk answering records, are lists too: one
/// diagnostic, not the record or opaque value rule's as well.
#[test]
fn a_list_of_records_is_one_diagnostic() {
    for list in ["rs", "co-[o:Orders]->"] {
        let source = slot(&format!("  x = Text.length({list})"));
        refused_once("records", &source, list);
    }
}

/// A call the check hoisted out of the slot is not in the place its text
/// was: no call is printed (the remedy would not be the author's text), and
/// the fix, which renames the callee alone, is as it is everywhere.
#[test]
fn a_hoisted_argument_prints_no_call_and_keeps_its_fix() {
    for list in ["map(ys, (y) => y)", "filter(ys, (y) => true)"] {
        let source = slot(&format!("  x = Text.length({list})"));
        let d = refused_once("hoisted", &source, "");
        assert!(!is_safe(&d));
        let fixed = applied(&source, &d);
        assert_eq!(fixed, source.replacen("Text.length(", "count(", 1));
        assert_eq!(told(&fixed), vec![], "{list}");
    }
}

/// The older spellings of a length (`LENGTH`, `length`) of a list say what
/// `Text.length` says, once, in a slot, in brackets and in every head: the
/// callee becomes `count`, its argument untouched.
#[test]
fn an_older_spelling_of_a_list_s_length_is_one_diagnostic_with_the_authors_argument() {
    for written in ["LENGTH", "length", "Length"] {
        let source = slot(&format!("  x = {written}(ys)"));
        let found = told(&source);
        assert_eq!(found.len(), 1, "{written}: {found:#?}");
        assert_eq!(found[0].message, format!("the retired spelling `{written}` of a list is written `count(ys)`{ASKED}"));
        assert_eq!(replaced(&source, &found[0]), [written], "the callee alone");
        assert!(!is_safe(&found[0]));
        assert_eq!(told(&applied(&source, &found[0])), vec![]);
        for (place, source) in places(&format!("co-[o:Orders WHERE {written}(o.Tags) > 1]->")) {
            let found = told(&source);
            assert_eq!(found.len(), 1, "{written} in a {place}: {found:#?}");
            assert_eq!(found[0].message, format!("inside walk brackets `{written}` of a list is written `count(o.Tags)`, as it is outside them{ASKED}"), "{place}");
            assert_eq!(replaced(&source, &found[0]), [written], "{place}: the callee alone");
            assert!(!is_safe(&found[0]), "{place}");
            assert_eq!(told(&applied(&source, &found[0])), vec![], "{place}");
        }
    }
}

/// The call check leaves a list to the typed rewrite; a list the call check
/// types through a narrowing or a closure's parameter is one the rewrite
/// refuses too, so the call is never left unsaid.
#[test]
fn a_list_typed_through_a_narrowing_or_a_closure_parameter_is_refused_once() {
    for (body, list) in [
        ("  r = n > 1 ? { l: ys } : null\n  v = r?.l\n  if (v != null) {\n    x = Text.length(v)\n  }", "v"),
        ("  k = ls[0]\n  x = Text.length(k)", "k"),
        ("  x = Text.length(ls[0])", "ls[0]"),
        ("  x = map(co-[o:Orders]->, (o) => Text.length(o.Tags))", "o.Tags"),
        ("  co-[o:Orders]-> {\n    x = Text.length(o.Tags)\n  }", "o.Tags"),
        ("  x = map(ls, (l) => Text.length(l))", "l"),
        ("  x = map(ls, (l) => Text.length(map(l, (w) => w)))", ""),
    ] {
        let source = slot(body);
        let d = refused_once(body, &source, list);
        assert!(!is_safe(&d), "{body}");
        assert_eq!(told(&applied(&source, &d)), vec![], "{body}");
    }
    // Text read through the same closure is text, and clean.
    assert_eq!(told(&slot("  x = map(ls, (l) => Text.length(l[0]))")), vec![]);
}
