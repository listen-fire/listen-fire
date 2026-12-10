//! A list that can never be absent is not tested as if it could be. Since
//! 0.17 a field read over an edge that holds many is a list, empty for no
//! record, where 0.16 read it as absent. Three kinds of program check clean
//! under both and now answer differently, so each is refused
//! (MOV_LIST_NEVER_ABSENT): a fallback that is never taken, a null test, and
//! the list standing as a condition. A list that MAY be absent
//! (`text[] | null`), a JSON value and a value of no known type are not such
//! a list, and keep their meaning.

#[path = "support/places.rs"]
mod places;
use movement_parser::catalog::types::CatalogSnapshot;
use places::{Diagnostic, check_source, options};

const WORLD: &str = include_str!("fixtures/list_world.json");

/// `ys` a plain list of text; `d` the one note an edge that holds one gives,
/// whose `MaybeTags` may be absent and `Body` text that may be.
const BEFORE: &str = "import { world } from adapters\ngame = connect world\nfunction m(monster: <game-[:Monster]->>, flag: <boolean>) {\n  ys = Text.split(\"a,b\", \",\")\n  d = only(monster-[:Den]->)\n  tx = \"a\"\n  num = 3\n";

const NEVER: &str = "MOV_LIST_NEVER_ABSENT";

fn src(body: &str) -> String {
    format!("{BEFORE}{body}\n  return 1\n}}\n")
}

/// Every diagnostic the body draws, the Info ones too: a row says what is
/// told, not only what is refused.
fn told(body: &str) -> Vec<Diagnostic> {
    let source = src(body);
    check_source(&source, &CatalogSnapshot::load(WORLD).unwrap(), options()).unwrap_or_else(|e| panic!("{source}: {e:?}"))
}

fn codes(body: &str) -> Vec<String> {
    told(body).into_iter().map(|d| d.code).collect()
}

fn messages(body: &str) -> Vec<String> {
    told(body).into_iter().map(|d| d.message).collect()
}

fn refused(body: &str) {
    assert_eq!(codes(body), [NEVER], "{body}: {:?}", messages(body));
}

fn clean(body: &str) {
    assert_eq!(codes(body), Vec::<String>::new(), "{body}: {:?}", messages(body));
}

/// The two lists every table is run over: a plain list, and a field read off
/// a walk over an edge that holds many.
const LISTS: [&str; 2] = ["ys", "monster-[:Lair]->.Title"];

// ── Rule 1: a fallback after a list that is never absent ──

#[test]
fn a_fallback_after_a_list_that_is_never_absent_is_refused() {
    for l in LISTS {
        refused(&format!("  v = coalesce({l}, [\"none\"])"));
        refused(&format!("  v = {l} ?? [\"none\"]"));
        refused(&format!("  v = coalesce({l}, \"x\")"));
        refused(&format!("  v = coalesce({l}, ys, [\"z\"])"));
        refused(&format!("  v = coalesce(num, {l}, [\"z\"])"));
    }
    // An empty list written in place is a list that is never absent too.
    refused("  v = coalesce([], \"x\")");
}

#[test]
fn a_fallback_that_can_be_taken_stays_clean() {
    for l in LISTS {
        // The list is the fallback, the last, which is always reached.
        clean(&format!("  v = coalesce(d.Body, {l})"));
        clean(&format!("  v = d.Body ?? {l}"));
        clean(&format!("  v = coalesce({l})"));
    }
    // A list that may be absent: a field of a record that may be absent.
    clean("  v = coalesce(d.MaybeTags, [\"x\"])");
    clean("  v = d.MaybeTags ?? [\"x\"]");
    clean("  v = coalesce(d.MaybeTags, ys)");
    // A JSON value is not a list.
    clean("  v = coalesce(d.Data, [\"x\"])");
    clean("  v = d.Data ?? \"x\"");
    clean("  v = coalesce(d.Body, \"x\")");
    // A value that is a list only on one arm.
    clean("  v = coalesce(flag ? ys : \"x\", \"y\")");
}

#[test]
fn the_fallback_message_says_why_and_what_to_write() {
    assert_eq!(
        messages("  v = coalesce(ys, [\"none\"])"),
        ["'ys' is a list, and a list is never absent (an empty list is not absent), so the fallback after it is never taken. Under 0.16 a read over an edge with no record was absent and took it; to act on an empty list, test `count(ys) == 0`."]
    );
    assert_eq!(
        messages("  v = monster-[:Lair]->.Title ?? [\"none\"]"),
        ["this value is a list, and a list is never absent (an empty list is not absent), so the fallback after it is never taken. Under 0.16 a read over an edge with no record was absent and took it; to act on an empty list, test `count(…) == 0`."]
    );
}

/// One fault, one diagnostic: the fallback is the fault, and it says why the
/// value is a list; what is made of it is not refused again.
#[test]
fn a_refused_fallback_is_not_refused_again_where_its_value_is_used() {
    for body in [
        "  v = \"${coalesce(monster-[:Lair]->.Title, \"unknown\")}\"",
        "  v = \"a ${monster-[:Lair]->.Title ?? \"unknown\"}\"",
        "  write game-[:notes]-> { Title: monster-[:Lair]->.Title ?? \"x\" }",
        "  write game-[:notes]-> { Title: \"t\", Tags: coalesce(monster-[:Lair]->.Title, [\"none\"]) }",
        "  write game-[:notes]-> { Title: \"t\", Size: coalesce(ys, 1) }",
        "  w = coalesce(ys, \"x\")\n  v = \"${w}\"",
        "  v = coalesce(ys, \"x\") == \"a\"",
    ] {
        refused(body);
    }
}

// ── Rule 2: a null test on a list that is never absent ──

#[test]
fn a_null_test_on_a_list_that_is_never_absent_is_refused_alone() {
    for l in LISTS {
        for test in [format!("{l} == null"), format!("{l} != null"), format!("null == {l}"), format!("null != {l}")] {
            refused(&format!("  v = {test}"));
            refused(&format!("  if ({test}) {{\n    v = 1\n  }}"));
        }
    }
    // The Info that said the test was constant is gone: the refusal says it.
    refused("  v = exists(ys)");
    // A walk itself is a different construct.
    clean("  v = exists(monster-[:Lair]->)");
}

#[test]
fn a_null_test_that_says_something_stays_clean() {
    clean("  v = d.MaybeTags == null");
    clean("  v = d.MaybeTags != null");
    clean("  v = d.Body == null");
    clean("  v = exists(d.MaybeTags)");
}

#[test]
fn the_null_test_message_says_what_it_was_and_what_to_write() {
    assert_eq!(
        messages("  v = ys == null"),
        ["'ys' is a list, and a list is never absent (an empty list is not absent), so testing it for null is always false. Under 0.16 a read over an edge with no record was absent, which made this test true; to ask whether it is empty, test `count(ys) == 0`."]
    );
    assert_eq!(
        messages("  v = ys != null"),
        ["'ys' is a list, and a list is never absent (an empty list is not absent), so testing it for null is always true. Under 0.16 a read over an edge with no record was absent, which made this test false; to ask whether it holds anything, test `count(ys) > 0`."]
    );
}

/// Every form a message prints checks clean when it is put in place.
#[test]
fn the_forms_the_messages_print_check_clean() {
    for body in [
        "  v = count(ys) == 0",
        "  v = count(ys) > 0",
        "  v = count(monster-[:Lair]->.Title) == 0",
        "  v = count(d.MaybeTags) > 0",
        "  if (count(ys) > 0) {\n    v = 1\n  }",
    ] {
        clean(body);
    }
}

// ── Rule 3: a list that is never absent as a condition ──

#[test]
fn a_list_that_is_never_absent_as_a_condition_is_refused() {
    for l in LISTS {
        refused(&format!("  if ({l}) {{\n    v = 1\n  }}"));
        refused(&format!("  v = {l} ? 1 : 2"));
        refused(&format!("  v = !{l}"));
        refused(&format!("  v = {l} || flag"));
        refused(&format!("  v = flag && {l}"));
        refused(&format!("  v = flag || {l}"));
        refused(&format!("  if (flag && {l}) {{\n    v = 1\n  }}"));
    }
    refused("  v = only(game-[n:notes WHERE n.Tags]->)");
    refused("  v = only(game-[n:notes WHERE flag AND n.Tags]->)");
    refused("  v = exists(game-[n:notes WHERE n.Tags]->)");
}

#[test]
fn a_condition_that_is_not_such_a_list_keeps_its_meaning() {
    // Any value is a condition by truthiness; these are today's meanings.
    for body in [
        "  if (d.MaybeTags) {\n    v = 1\n  }",
        "  v = d.MaybeTags ? 1 : 2",
        "  v = !d.MaybeTags",
        "  if (d.Body) {\n    v = 1\n  }",
        "  if (tx) {\n    v = 1\n  }",
        "  if (num) {\n    v = 1\n  }",
        "  v = num || flag",
        "  v = flag ? 1 : 2",
        "  v = count(ys) > 0 ? 1 : 2",
        "  v = only(game-[n:notes WHERE n.Title]->)",
        "  v = only(game-[n:notes WHERE n.MaybeTags]->)",
        "  v = only(game-[n:notes WHERE n.Size]->)",
    ] {
        clean(body);
    }
}

#[test]
fn the_condition_message_says_what_it_was_and_what_to_write() {
    assert_eq!(
        messages("  v = ys ? 1 : 2"),
        ["'ys' is a list, and a list is never absent (an empty list is not absent), so as a condition it is always true. Under 0.16 a read over an edge with no record was absent, which a condition took as false; to ask whether it holds anything, test `count(ys) > 0`."]
    );
}

// ── The null test goes by type alone, whatever the value's shape ──

/// A list that is never absent, tested for null, is refused whether it is a
/// name, a call, a read two fields deep, an index read or a parenthesised
/// value: the fallback and condition rules went by type alone already.
#[test]
fn a_null_test_on_a_list_is_judged_by_its_type_whatever_its_shape() {
    for subject in [
        "(ys)",
        "(monster-[:Lair]->.Title)",
        "lists[0]",
        "r.inner.tags",
        "Text.split(tx, \",\")",
        "f(monster)",
    ] {
        for test in [format!("{subject} == null"), format!("{subject} != null"), format!("null == {subject}")] {
            let body = format!("  lists = [ys, ys]\n  r = {{ inner: {{ tags: ys }} }}\n  f = (x: <game-[:Monster]->>) => x-[:Lair]->.Title\n  v = {test}");
            assert_eq!(codes(&body), [NEVER], "{body}: {:?}", messages(&body));
        }
    }
    // `exists` of a value is its null test.
    refused("  r = { inner: { tags: ys } }\n  v = exists(r.inner.tags)");
}
