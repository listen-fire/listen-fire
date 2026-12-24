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
/// told, not only what is refused. The warning on a WHERE off the
/// connection, which this world declares nothing it filters by, is
/// hop_read.rs's to pin.
fn told(body: &str) -> Vec<Diagnostic> {
    let source = src(body);
    check_source(&source, &CatalogSnapshot::load(WORLD).unwrap(), options()).unwrap_or_else(|e| panic!("{source}: {e:?}")).into_iter().filter(|d| d.code != "MOV_HOP_FILTER_ENGINE").collect()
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
}

#[test]
fn the_fallback_message_says_why_and_what_to_write() {
    assert_eq!(
        messages("  v = coalesce(ys, [\"none\"])"),
        ["'ys' is a list, and a list is never absent (an empty list is not absent), so the fallback after it is never taken. Since 0.17 a field read over an edge that holds many is a list, empty for no record; in 0.16 it was absent. To act on an empty list, test `count(ys) == 0`."]
    );
    assert_eq!(
        messages("  v = monster-[:Lair]->.Title ?? [\"none\"]"),
        ["'monster-[:Lair]->.Title' is a list, and a list is never absent (an empty list is not absent), so the fallback after it is never taken. Since 0.17 a field read over an edge that holds many is a list, empty for no record; in 0.16 it was absent. To act on an empty list, test `count(monster-[:Lair]->.Title) == 0`."]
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
        ["'ys' is a list, and a list is never absent (an empty list is not absent), so testing it for null is always false. Since 0.17 a field read over an edge that holds many is a list, empty for no record; in 0.16 it was absent. To ask whether it is empty, test `count(ys) == 0`."]
    );
    assert_eq!(
        messages("  v = ys != null"),
        ["'ys' is a list, and a list is never absent (an empty list is not absent), so testing it for null is always true. Since 0.17 a field read over an edge that holds many is a list, empty for no record; in 0.16 it was absent. To ask whether it holds anything, test `count(ys) > 0`."]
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
        ["'ys' is a list, and a list is never absent (an empty list is not absent), so as a condition it is always true. Since 0.17 a field read over an edge that holds many is a list, empty for no record; in 0.16 it was absent. To ask whether it holds anything, test `count(ys) > 0`."]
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

// ── What the messages print is the program's own text ──

/// A plain list, written in place, given by a call or a parameter: the
/// message says what is true of every list, and the change in 0.17 as a
/// general fact, never that this value was absent in 0.16.
#[test]
fn the_messages_say_nothing_false_of_a_plain_list() {
    for body in ["  v = Text.split(tx, \",\") ?? []", "  v = [] ?? ys", "  v = ys == null", "  if (ys) {\n    v = 1\n  }"] {
        for message in messages(body) {
            assert!(!message.contains("was absent and") && !message.contains("made this test") && !message.contains("took as false"), "{body}: {message}");
            assert!(message.contains("Since 0.17 a field read over an edge that holds many is a list, empty for no record; in 0.16 it was absent."), "{body}: {message}");
        }
    }
}

/// The program around each list for the substitution tests: a backticked
/// name, a field with a space, a walk read through a bracketed alias.
const NAMED: &str = "  `my list` = Text.split(tx, \",\")\n  e = only(monster-[:Den]->)\n";

fn told_named(body: &str) -> Vec<Diagnostic> {
    told(&format!("{NAMED}{body}"))
}

/// Each refused use, with each list: the message names the list and prints
/// its test over the list exactly as written, and that test, put in place of
/// the refused one, checks clean.
#[test]
fn the_printed_test_is_the_list_as_written_and_checks_clean_in_its_place() {
    let lists = ["ys", "`my list`", "e.`Lead Tags`", "monster-[l:Lair]->.Title", "(ys)"];
    for list in lists {
        // (the refused program, what the printed test replaces, what follows it)
        for (refused_use, replaced) in [
            (format!("  v = {list} == null"), format!("{list} == null")),
            (format!("  v = {list} != null"), format!("{list} != null")),
            (format!("  v = coalesce({list}, [\"none\"])"), format!("coalesce({list}, [\"none\"])")),
            (format!("  v = {list} ? 1 : 2"), list.to_string()),
        ] {
            let found = told_named(&refused_use);
            assert_eq!(found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), [NEVER], "{refused_use}: {found:?}");
            let message = &found[0].message;
            assert!(message.starts_with(&format!("'{list}' is a list")), "{refused_use}: {message}");
            let printed = printed_test(message);
            assert_eq!(printed.strip_prefix("count(").and_then(|rest| rest.rsplit_once(')')).map(|(inner, _)| inner), Some(list), "{message}");
            let substituted = refused_use.replacen(&replaced, printed, 1);
            assert_eq!(told_named(&substituted).iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), Vec::<&str>::new(), "{substituted}");
        }
    }
}

/// The test a message prints last, out of its code quotes (single, or
/// double around a text that holds a backtick).
fn printed_test(message: &str) -> &str {
    let tail = message.rsplit_once(", test ").map(|(_, tail)| tail).unwrap_or_else(|| panic!("{message}"));
    let tail = tail.strip_suffix('.').unwrap_or(tail);
    tail.strip_prefix("`` ").and_then(|t| t.strip_suffix(" ``")).or_else(|| tail.strip_prefix('`').and_then(|t| t.strip_suffix('`'))).unwrap_or_else(|| panic!("{message}"))
}

/// A list in a walk's WHERE is printed as written too, and its test checks
/// clean there.
#[test]
fn a_list_in_a_walk_s_where_is_printed_as_written() {
    let body = "  v = only(game-[n:notes WHERE n.Tags]->)";
    let said = messages(body);
    assert_eq!(said.len(), 1, "{said:?}");
    let printed = printed_test(&said[0]);
    assert_eq!(printed, "count(n.Tags) > 0");
    clean(&body.replace("WHERE n.Tags", &format!("WHERE {printed}")));
}

/// A list written over two lines is not printed (a test on one line could
/// not hold it as written): the message says the test in words, never with a
/// placeholder.
#[test]
fn a_list_written_over_lines_is_told_in_words() {
    let said = messages("  v = coalesce([\n    \"a\"\n  ], \"x\")");
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].starts_with("This value is a list"), "{}", said[0]);
    assert!(said[0].ends_with("To act on an empty list, test whether its count is 0."), "{}", said[0]);
}

// ── A value that may be a list and is never absent ──

/// A union with a list arm that is never absent (`flag ? walk : "-"`): a
/// null test and a fallback say nothing of its list arm, whose answer
/// changed in 0.17, so they are refused. As a condition its text arm makes
/// it meaningful, so a condition keeps its meaning.
#[test]
fn a_null_test_or_a_fallback_on_a_value_that_may_be_a_list_is_refused() {
    let c = "  c = flag ? monster-[:Lair]->.Title : \"-\"\n";
    for test in ["v = c == null", "v = c != null", "v = null == c", "v = exists(c)", "v = c ?? \"x\"", "v = coalesce(c, \"x\")"] {
        refused(&format!("{c}  {test}"));
    }
    refused("  v = coalesce(flag ? ys : \"x\", \"y\")");
    refused("  v = (flag ? ys : \"x\") == null");
    let said = messages(&format!("{c}  v = c == null"));
    assert_eq!(
        said,
        ["'c' is never absent, and it may be a list (an empty list is not absent), so testing it for null is always false. Since 0.17 a field read over an edge that holds many is a list, empty for no record; in 0.16 it was absent. To ask whether it is empty, test whether its count is 0 where it is a list."]
    );
    // A condition on it keeps its meaning: the text arm decides.
    clean(&format!("{c}  if (c) {{\n    v = 1\n  }}"));
    clean(&format!("{c}  v = c ? 1 : 2"));
}

/// A value that may be absent or a list is refused where it is chosen
/// (rule 4), once: its null test and fallback are not refused again. A
/// list a module says may be absent keeps them: they say something.
#[test]
fn a_value_that_may_be_absent_or_a_list_is_refused_once_where_it_is_chosen() {
    let c = "  c = flag ? monster-[:Lair]->.Title : null\n";
    for test in ["v = c == null", "v = c != null", "v = exists(c)", "v = coalesce(c, [\"none\"])", "v = c ?? [\"none\"]"] {
        refused(&format!("{c}  {test}"));
        clean(&format!("  c = d.MaybeTags\n  {test}"));
    }
    // A union with a JSON arm is not judged: JSON may hold null.
    clean("  v = coalesce(flag ? ys : d.Data, \"y\")");
}

/// Two faults in one value, two diagnostics: the dead fallback, and the
/// name it falls back to that nothing binds.
#[test]
fn a_dead_fallback_to_an_unknown_name_draws_both() {
    let mut found = codes("  write game-[:notes]-> { Title: coalesce(ys, undefinedName) }");
    found.sort();
    assert_eq!(found, [NEVER, "MOV_NAME_UNRESOLVED"]);
}

/// A plain name that may be absent or a list keeps its meaning as a
/// condition: absent is false, any list true.
#[test]
fn a_name_that_may_be_absent_or_a_list_as_a_condition_is_unchanged() {
    clean("  xs = d.MaybeTags\n  if (xs) {\n    v = 1\n  }");
    // Chosen between a list and null, it is refused where it is chosen.
    refused("  xs = flag ? ys : null\n  if (xs) {\n    v = 1\n  }");
}

/// A name bound to a block's answers is a list, whatever the block returns:
/// each form of the test is refused once, as it is over a walk.
#[test]
fn a_null_test_on_what_a_block_answers_is_refused() {
    for bind in ["  xs = monster-[c:Lair]-> { return c.Title }", "  xs = monster-[c:Lair]-> { return c }"] {
        for test in ["xs == null", "xs != null", "exists(xs)"] {
            refused(&format!("{bind}\n  v = {test}"));
        }
    }
    // The name of the field read over many is the list it was.
    refused("  xs = monster-[c:Lair]-> { return c }\n  v = xs.Title == null");
    refused("  xs = monster-[c:Lair]-> { return c }\n  v = xs.Title != null");
}

/// A field read off a list of values that have no fields is refused as the
/// read off one such value is, and its null test is not refused again.
#[test]
fn a_field_read_off_a_list_of_text_is_refused_once() {
    for bind in ["  xs = monster-[c:Lair]-> { return c.Title }", "  xs = [\"a\"]", "  xs = ys"] {
        for read in ["xs.Title", "xs.Title == null", "xs.Title != null"] {
            let body = format!("{bind}\n  v = {read}");
            assert_eq!(codes(&body), ["MOV_TEXT_HAS_NO_FIELDS"], "{body}: {:?}", messages(&body));
        }
    }
}

/// `exists` of a list that is no walk nor read (a call's answer, a list
/// written out): one refusal, naming the count to test, and no rewrite
/// (`… != null` would be refused in its turn). Under a `!`, the count of
/// none. A value that is no list keeps its retirement.
#[test]
fn exists_of_a_list_that_is_no_walk_is_refused_once_with_no_rewrite() {
    for (body, count) in [
        ("  v = exists(Text.split(tx, \",\"))", "`count(Text.split(tx, \",\")) > 0`"),
        ("  v = !exists(Text.split(tx, \",\"))", "`count(Text.split(tx, \",\")) == 0`"),
        ("  v = EXISTS([\"a\"])", "`count([\"a\"]) > 0`"),
    ] {
        let found = told(body);
        assert_eq!(found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), [NEVER], "{body}: {:?}", messages(body));
        assert!(found[0].message.contains(count), "{body}: {}", found[0].message);
        assert!(found[0].fix.is_none(), "{body}");
    }
    let text = codes("  v = exists(Text.lower(tx))");
    assert!(text.contains(&"MOV_V5_SPELLING".to_string()) && !text.contains(&NEVER.to_string()), "{text:?}");
}

// ── Rule 4: a choice between a list and null ──

/// Every diagnostic a whole program draws, its program written after the
/// same head as the bodies above.
fn told_program(rest: &str) -> Vec<Diagnostic> {
    let source = format!("import {{ world }} from adapters\ngame = connect world\n{rest}");
    check_source(&source, &CatalogSnapshot::load(WORLD).unwrap(), options()).unwrap_or_else(|e| panic!("{source}: {e:?}")).into_iter().filter(|d| d.code != "MOV_HOP_FILTER_ENGINE").collect()
}

/// A list or `null`, chosen by a conditional or answered by a function, is
/// a list that may be absent: a type no program can declare, and one whose
/// null test and fallback mean nothing once the list is empty. So it is
/// refused where it is made, with the remedy of answering `[]` for none.
#[test]
fn a_choice_between_a_list_and_null_is_refused_where_it_is_made() {
    let mut wrong = Vec::new();
    for body in [
        "  x = flag ? [1] : null",
        "  x = flag ? null : [1]",
        "  x = flag ? [{ b: 1 }] : null",
        "  x = flag ? ys : null",
        "  x = flag ? monster-[:Lair]->.Title : null",
        "  x = flag ? [[1]] : null",
        "  x = [flag ? [1] : null]",
        "  x = num > 1 ? [1] : num > 2 ? [2] : null",
    ] {
        if codes(body) != [NEVER] {
            wrong.push(format!("{body}: {:?}", told(body).into_iter().map(|d| (d.code, d.message)).collect::<Vec<_>>()));
        }
    }
    for program in [
        "function h(n: <number>) {\n  return n > 1 ? [{ b: 1 }] : null\n}\nfunction m(n: <number>) {\n  return 1\n}\n",
        "function h(n: <number>) {\n  if (n > 1) {\n    return [1]\n  }\n  return null\n}\n",
        "function h(n: <number>) {\n  if (n > 1) {\n    return null\n  }\n  return [[1]]\n}\n",
    ] {
        let found = told_program(program);
        if found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>() != [NEVER] {
            wrong.push(format!("{program}: {:?}", found.into_iter().map(|d| (d.code, d.message)).collect::<Vec<_>>()));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// What is not such a choice keeps its meaning: a record that may be absent
/// holding a list, a list whose members may be absent, a list that may be
/// absent because a module says so, and a choice of a list or another list.
#[test]
fn what_is_not_a_choice_between_a_list_and_null_stays_clean() {
    for body in [
        "  x = flag ? { items: [1] } : null",
        "  x = [1, null]",
        "  x = flag ? [1, null] : [2]",
        "  x = flag ? [1] : []",
        "  x = flag ? d.MaybeTags : ys",
        "  x = d.MaybeTags",
        "  x = flag ? ys : []",
    ] {
        clean(body);
    }
    let found = told_program("function h(n: <number>) {\n  if (n > 1) {\n    return [1]\n  }\n  return []\n}\n");
    assert!(found.is_empty(), "{found:?}");
}

/// The refusal says where the null is and what to write in its place.
#[test]
fn the_choice_message_says_where_the_null_is_and_what_to_write() {
    assert_eq!(messages("  x = flag ? [1] : null"), ["This chooses between a list and null, and a list is never absent: an empty list is the absent list. Answer [] for none in place of null."]);
    let found = told_program("function h(n: <number>) {\n  if (n > 1) {\n    return [1]\n  }\n  return null\n}\n");
    assert_eq!(found.iter().map(|d| (d.message.as_str(), d.span.start.line)).collect::<Vec<_>>(), [("'h' returns a list on line 5 and null here, and a list is never absent: an empty list is the absent list. Return [] for none in place of null.", 7)]);
    let found = told_program("function h(n: <number>) {\n  if (n > 1) {\n    return [1]\n  }\n}\n");
    assert_eq!(found.iter().map(|d| (d.message.as_str(), d.span.start.line)).collect::<Vec<_>>(), [("'h' returns a list here, and null where its body ends without a 'return', and a list is never absent: an empty list is the absent list. End the body with 'return []' for none.", 5)]);
}
