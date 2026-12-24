//! A list where one value is taken is refused, by its type, whatever wrote
//! it: a field read off a walk over an edge that holds many, `Text.split`,
//! a `coalesce`, `??` or condition with a list on one side. A field that
//! holds one value refuses it (MOV_WRITE_FIELD_TYPE), and so does a
//! comparison with one value (MOV_COMPARE_TYPE_MISMATCH), in a statement, a
//! condition and a walk's WHERE alike. `coalesce`, `??` and a condition are
//! not refused themselves: each is typed as what its sides can give.

#[path = "support/places.rs"]
mod places;
use movement_parser::ast::Loc;
use movement_parser::catalog::types::CatalogSnapshot;
use movement_parser::stmt::parse_program;
use places::{Diagnostic, applied, check_source, options};

/// `Lair` holds many notes, `Home` one or none. A note's `Tags` holds a
/// list of text; `Data` any data.
const WORLD: &str = include_str!("fixtures/list_world.json");

/// The lines before `body`; `ys` is a plain list of text, `deck` a node the
/// run builds, whose `Card` has a text and a text that may be absent.
const BEFORE: &str = "import { world } from adapters\ngame = connect world\nnode Card {\n  title: <text>\n  note: <text | null>\n}\nfunction m(monster: <game-[:Monster]->>, flag: <boolean>) {\n  deck = node { cards: <Card> }\n  ys = Text.split(\"a,b\", \",\")\n";

fn src(body: &str) -> String {
    format!("{BEFORE}{body}\n  return 1\n}}\n")
}

fn told_of(source: &str) -> Vec<Diagnostic> {
    check_source(source, &CatalogSnapshot::load(WORLD).unwrap(), options()).unwrap_or_else(|e| panic!("{source}: {e:?}"))
}

fn errors(body: &str) -> Vec<Diagnostic> {
    told_of(&src(body)).into_iter().filter(|d| d.severity.is_none()).collect()
}

fn codes(body: &str) -> Vec<String> {
    errors(body).into_iter().map(|d| d.code).collect()
}

/// The type the checker binds `v` to at the end of `body`.
fn type_of(body: &str) -> Option<String> {
    let source = src(body);
    let program = parse_program(&source, false).unwrap_or_else(|e| panic!("{source}: {e:?}"));
    let analysis = movement_checker::query::analyze(&program, &CatalogSnapshot::load(WORLD).unwrap(), options());
    let last = BEFORE.lines().count() + body.lines().count() + 1;
    let id = analysis.resolve(Loc { line: last, col: 3 }, "v").unwrap_or_else(|| panic!("v is not bound in {body}"));
    analysis.type_text(id)
}

/// The two lists every table is run over: a plain list, and a field read
/// off a walk over an edge that holds many.
const LISTS: [&str; 2] = ["ys", "monster-[:Lair]->.Title"];

const REMEDY: &str = "a list is not one value: read one of its members, with `only(…)` where it holds one (the run fails where it holds more) or `first(…)` once it is in order, or join them into one text with `Text.join`";

/// `REMEDY` for `list`: a walk read over many is in no order, which
/// `Text.join` refuses too, so its join waits for one.
fn remedy_for(list: &str) -> String {
    format!("{REMEDY}{}", if list.starts_with("monster-[:Lair]->") { " once it is in order" } else { "" })
}

/// What a value that may be a list or one value (`flag ? xs : "x"`) draws:
/// no join, as `Text.join` takes no value that may not be a list.
const REMEDY_OF_EITHER: &str = "a list is not one value: read one of its members, with `only(…)` where it holds one (the run fails where it holds more) or `first(…)` once it is in order";

/// What `coalesce`, `??` and a condition with a list on one side are typed
/// as: what their sides can give, as TypeScript types them. A list that may
/// be absent, or a fallback that is a list, gives either; a condition gives
/// either arm. A list that is never absent with a fallback after it is
/// refused, and answers no type.
#[test]
fn a_fallback_or_a_condition_with_a_list_on_one_side_is_typed_as_what_its_sides_give() {
    for l in LISTS {
        for (body, ty) in [
            (format!("  v = flag ? {l} : \"x\""), "text | text[]"),
            (format!("  v = flag ? \"x\" : {l}"), "text | text[]"),
            (format!("  v = coalesce(\"x\", {l})"), "text"),
            (format!("  v = coalesce(monster-[:Home]->?.Title, {l})"), "text | text[]"),
            (format!("  v = monster-[:Home]->?.Title ?? {l}"), "text | text[]"),
        ] {
            assert_eq!((type_of(&body).as_deref(), codes(&body)), (Some(ty), vec![]), "{body}");
        }
        // A list is never absent, so a fallback after it is never taken: it
        // is refused (tests/list_never_absent.rs) and answers no type.
        for body in [format!("  v = coalesce({l}, \"x\")"), format!("  v = {l} ?? \"x\"")] {
            assert_eq!((type_of(&body), codes(&body)), (None, vec!["MOV_LIST_NEVER_ABSENT".to_string()]), "{body}");
        }
    }
    for (body, ty) in [
        ("  v = coalesce(monster-[:Home]->?.Tags, \"x\")", "text | text[]"),
        ("  v = monster-[:Home]->?.Tags ?? \"x\"", "text | text[]"),
        ("  v = flag ? ys : 3", "number | text[]"),
        ("  v = \"a\" ?? \"b\"", "text"),
    ] {
        assert_eq!((type_of(body).as_deref(), codes(body)), (Some(ty), vec![]), "{body}");
    }
}

/// A list written into a field that holds one value: a module's field and a
/// node's the run builds alike, required or not, and the list as it is or
/// through a fallback or a condition. Before, a module's field took it
/// without a word (its fit read the list's members); a node's field
/// refused it with no remedy.
#[test]
fn a_list_written_into_a_field_that_holds_one_value_is_refused() {
    for l in LISTS {
        for (body, said) in [
            (format!("  write game-[:notes]-> {{ Title: {l} }}"), "'Title' on Note is text, but this expression produces text[]"),
            (format!("  write game-[:notes]-> {{ Title: \"t\", Body: {l} }}"), "'Body' on Note is text | null, but this expression produces text[]"),
            (format!("  write game-[:notes]-> {{ Title: \"t\", Kind ?: {l} }}"), "'Kind' on Note is text, but this expression produces text[]"),
            (format!("  write game-[:notes]-> {{ Title: coalesce(monster-[:Home]->?.Title, {l}) }}"), "'Title' on Note is text, but this expression produces text | text[]"),
            (format!("  write game-[:notes]-> {{ Title: monster-[:Home]->?.Title ?? {l} }}"), "'Title' on Note is text, but this expression produces text | text[]"),
            (format!("  write game-[:notes]-> {{ Title: flag ? {l} : \"x\" }}"), "'Title' on Note is text, but this expression produces text | text[]"),
            (format!("  write deck-[:cards]-> {{ title: {l} }}"), "'title' on 'cards' on a node this run built is text, and this is text[]"),
            (format!("  write deck-[:cards]-> {{ title: \"t\", note: {l} }}"), "'note' on 'cards' on a node this run built is text | null, and this is text[]"),
            (format!("  write deck-[:cards]-> {{ title: coalesce(monster-[:Home]->?.Title, {l}) }}"), "'title' on 'cards' on a node this run built is text, and this is text | text[]"),
        ] {
            let found = errors(&body);
            assert_eq!(found.len(), 1, "{body}: {found:#?}");
            assert_eq!(found[0].code, "MOV_WRITE_FIELD_TYPE", "{body}");
            let remedy = if said.contains(" | text[]") { REMEDY_OF_EITHER.to_string() } else { remedy_for(l) };
            assert!(found[0].message.starts_with(&format!("{said}: {remedy}")), "{body}: {}", found[0].message);
        }
        // Not text: no join is offered.
        assert_eq!(
            errors(&format!("  write game-[:notes]-> {{ Title: \"t\", Size: {l} }}")).iter().map(|d| d.message.clone()).collect::<Vec<_>>(),
            ["'Size' on Note is number, but this expression produces text[]: a list is not one value: read one of its members, with `only(…)` where it holds one (the run fails where it holds more) or `first(…)` once it is in order"]
        );
    }
    // A name bound to the list is the list.
    assert_eq!(codes("  u = ys\n  write game-[:notes]-> { Title: u }"), ["MOV_WRITE_FIELD_TYPE"]);
    assert_eq!(codes("  write game-[:notes]-> { Title: [\"a\"] }"), ["MOV_WRITE_FIELD_TYPE"]);
    assert_eq!(codes("  write game-[:notes]-> { Title: [] }"), ["MOV_WRITE_FIELD_TYPE"]);
}

/// A field the catalog declares to hold a list (`{"kind":"list",…}`) takes
/// a list, and one that holds any data (`json`) takes one too; one value
/// into a list field draws what it drew before (nothing). An append into a
/// field that holds one value draws what it drew before.
#[test]
fn a_field_that_holds_a_list_takes_one() {
    for l in LISTS {
        for body in [
            format!("  write game-[:notes]-> {{ Title: \"t\", Tags: {l} }}"),
            format!("  write game-[:notes]-> {{ Title: \"t\", Tags: flag ? {l} : \"x\" }}"),
            format!("  write game-[:notes]-> {{ Title: \"t\", Data: {l} }}"),
            format!("  write game-[:notes]-> {{ Title: \"t\", Tags +: {l} }}"),
        ] {
            assert_eq!(codes(&body), Vec::<String>::new(), "{body}");
        }
        assert_eq!(codes(&format!("  write game-[:notes]-> {{ Title: \"t\", Kind +: {l} }}")), ["MOV_WRITE_APPEND_NOT_MULTI"], "{l}");
        assert_eq!(codes(&format!("  write game-[:notes]-> {{ Title: \"t\", Size +: {l} }}")), ["MOV_WRITE_APPEND_NOT_MULTI", "MOV_WRITE_FIELD_TYPE"], "{l}");
    }
    for body in ["  write game-[:notes]-> { Title: \"t\", Tags: \"a\" }", "  write game-[:notes]-> { Title: \"t\", Tags: [\"a\"] }", "  write game-[:notes]-> { Title: \"t\", Tags +: \"a\" }"] {
        assert_eq!(codes(body), Vec::<String>::new(), "{body}");
    }
}

/// A list compared with one value, with `==`, `!=` or an ordering, in a
/// statement, a condition, a condition's test and a walk's WHERE alike.
/// Before, `==` and `!=` compared each member without a word and an
/// ordering was refused with no remedy. A list on both sides, `in`,
/// `contains` are as they were (a test against `null` is refused for its
/// own reason: tests/list_never_absent.rs).
#[test]
fn a_list_compared_with_one_value_is_refused() {
    for l in LISTS {
        for (body, said, asks) in [
            (format!("  v = {l} == \"x\""), "Can't compare a text[] to a text", true),
            (format!("  v = \"x\" == {l}"), "Can't compare a text to a text[]", true),
            (format!("  v = {l} != \"x\""), "Can't compare a text[] to a text", true),
            (format!("  v = {l} > \"x\""), "Can't compare a text[] to a text", false),
            (format!("  v = coalesce(monster-[:Home]->?.Title, {l}) == \"x\""), "Can't compare a text | text[] to a text", false),
            (format!("  v = (monster-[:Home]->?.Title ?? {l}) == \"x\""), "Can't compare a text | text[] to a text", false),
            (format!("  v = (flag ? {l} : \"x\") == \"x\""), "Can't compare a text | text[] to a text", false),
            (format!("  if ({l} == \"x\") {{\n    w = 1\n  }}"), "Can't compare a text[] to a text", true),
            (format!("  v = {l} == \"x\" ? 1 : 2"), "Can't compare a text[] to a text", true),
            (format!("  v = only(game-[n:notes WHERE n.Title == {l}]->)"), "Can't compare a text to a text[]", true),
        ] {
            let found = errors(&body);
            assert_eq!(found.len(), 1, "{body}: {found:#?}");
            assert_eq!(found[0].code, "MOV_COMPARE_TYPE_MISMATCH", "{body}");
            if asks {
                assert!(found[0].message.starts_with(&format!("{said}: a list is not one value: ask whether it holds the value with `")), "{body}: {}", found[0].message);
            } else {
                let remedy = if said.contains(" | text[]") { REMEDY_OF_EITHER.to_string() } else { remedy_for(l) };
                assert!(found[0].message.starts_with(&format!("{said}: {remedy}")), "{body}: {}", found[0].message);
            }
        }
        assert_eq!(
            errors(&format!("  v = {l} == 3")).iter().map(|d| d.message.clone()).collect::<Vec<_>>(),
            ["Can't compare a text[] to a number: a list is not one value: read one of its members, with `only(…)` where it holds one (the run fails where it holds more) or `first(…)` once it is in order"]
        );
        for body in [
            format!("  v = {l} == {l}"),
            format!("  v = only(game-[n:notes WHERE n.Title IN {l}]->)"),
            format!("  v = only(game-[n:notes WHERE n.Tags == {l}]->)"),
        ] {
            assert_eq!(codes(&body), Vec::<String>::new(), "{body}");
        }
        // Outside walk brackets `in` and `contains` are retired spellings,
        // as before.
        assert_eq!(codes(&format!("  v = \"a\" in {l}")), ["MOV_V5_SPELLING"]);
        assert_eq!(codes(&format!("  v = {l} contains \"a\"")), ["MOV_V5_SPELLING"]);
    }
    // A field that holds a list, compared with one value in a WHERE.
    assert_eq!(codes("  v = only(game-[n:notes WHERE n.Tags == \"a\"]->)"), ["MOV_COMPARE_TYPE_MISMATCH"]);
    assert_eq!(codes("  v = only(game-[n:notes WHERE List.includes(n.Tags, \"a\")]->)"), Vec::<String>::new());
}

/// One fault, one diagnostic in each place it is taken as one value, as a
/// wrong type is: a comparison and the field the condition is written into
/// each say it once, and a name bound to a refused comparison is not
/// refused again.
#[test]
fn each_place_says_it_once() {
    for (body, drawn) in [
        ("  write game-[:notes]-> { Title: ys == \"a\" ? ys : \"b\" }", vec!["MOV_COMPARE_TYPE_MISMATCH", "MOV_WRITE_FIELD_TYPE"]),
        ("  write game-[:notes]-> { Title: \"t\", Size: Text.lower(ys) }", vec!["MOV_BUILTIN_ARG_TYPE", "MOV_WRITE_FIELD_TYPE"]),
        ("  u = ys == \"a\"\n  v = u ? 1 : 2", vec!["MOV_COMPARE_TYPE_MISMATCH"]),
        // The fallback is the fault; the field it is written into is not refused again.
        ("  u = coalesce(ys, \"x\")\n  write game-[:notes]-> { Title: u }", vec!["MOV_LIST_NEVER_ABSENT"]),
    ] {
        assert_eq!(codes(body), drawn, "{body}");
    }
    // The same shape with a number where text is compared draws the same.
    assert_eq!(codes("  write game-[:notes]-> { Title: \"t\", Size: 3 > \"a\" ? \"t\" : 1 }"), ["MOV_COMPARE_TYPE_MISMATCH", "MOV_WRITE_FIELD_TYPE"]);
}

/// The fix of a field read off a walk written in place into a field that
/// holds one value: read off the walk's one record, `only(walk)?.Field`,
/// never unasked. Offered only where that read fits the place: a field that
/// takes an absent value or is written set-if-empty. A comparison carries
/// the membership test instead (it does not fail the run where the walk
/// holds more). Each applied text checks clean.
#[test]
fn a_walk_read_in_place_is_read_off_its_one_record_under_all() {
    let w = "monster-[:Lair]->.Title";
    let one = "only(monster-[:Lair]->)?.Title";
    for body in [
        format!("  write game-[:notes]-> {{ Title: \"t\", Body: {w} }}"),
        format!("  write game-[:notes]-> {{ Title: \"t\", Kind ?: {w} }}"),
        format!("  write deck-[:cards]-> {{ title: \"t\", note: {w} }}"),
        "  write game-[:notes]-> { Title: \"t\", Body: monster-[:Lair]->-[:Team]->.Title }".to_string(),
    ] {
        let source = src(&body);
        let found = errors(&body);
        assert_eq!(found.len(), 1, "{body}: {found:#?}");
        let fix = found[0].fix.as_ref().unwrap_or_else(|| panic!("{body}: no fix"));
        assert_eq!(fix.get("safe"), None, "{body}");
        let after = applied(&source, &found[0]);
        let expected = source.replace("monster-[:Lair]->-[:Team]->.Title", "only(monster-[:Lair]->-[:Team]->)?.Title").replace(w, one);
        assert_eq!(after, expected, "{body}");
        let again: Vec<_> = told_of(&after).into_iter().filter(|d| d.severity.is_none()).collect();
        assert!(again.is_empty(), "{after}: {again:#?}");
    }
    assert_eq!(
        errors(&format!("  write game-[:notes]-> {{ Title: \"t\", Body: {w} }}"))[0].message,
        format!("'Body' on Note is text | null, but this expression produces text[]: {}; where it holds one record, read the field off that one — `{one}`, so `listen-fire upgrade --all` applies it", remedy_for(w))
    );
    // No fix where the read would not fit: a required field, a field that
    // takes no absent value, an ordering, a member of another type; nor
    // where the list is no walk read in place.
    for body in [
        format!("  write game-[:notes]-> {{ Title: {w} }}"),
        format!("  write game-[:notes]-> {{ Title: \"t\", Kind: {w} }}"),
        format!("  write deck-[:cards]-> {{ title: {w} }}"),
        format!("  write game-[:notes]-> {{ Title: \"t\", Size: {w} }}"),
        format!("  v = {w} > \"x\""),
        format!("  v = {w} == 3"),
        "  v = monster-[:Lair]->.Tags == \"x\"".to_string(),
        format!("  write game-[:notes]-> {{ Title: coalesce({w}, \"x\") }}"),
    ] {
        let found = errors(&body);
        assert!(!found.is_empty(), "{body}");
        assert!(found.iter().all(|d| d.fix.is_none()), "{body}: {found:#?}");
    }
}

/// What a refusal of a list compared with a value of its member type says
/// first: the membership test, printed over the program's own two operands,
/// then the way to read one member.
fn membership_remedy(form: &str, unordered: bool) -> String {
    let join = if unordered { ", or join them into one text with `Text.join` once it is in order" } else { ", or join them into one text with `Text.join`" };
    format!("a list is not one value: ask whether it holds the value with `{form}`, or read one of its members, with `only(…)` where it holds one (the run fails where it holds more) or `first(…)` once it is in order{join}")
}

/// Which spellings of "this list holds this value" check clean today, in a
/// statement and inside a walk's brackets, and the negated form of each.
/// (Facts, pinned. The retired `CONTAINS` on a list field is membership: the
/// engine answers a list's `contains` v as "some member equals v", and
/// text's as a substring.)
#[test]
fn the_spellings_of_membership_that_check_clean() {
    for body in [
        "  v = List.includes(ys, \"a\")",
        "  v = !List.includes(ys, \"a\")",
        "  v = List.includes(monster-[:Lair]->.Title, \"a\")",
        "  v = [\"a\", \"b\"]\n  w = List.includes(v, \"a\")",
        "  v = only(game-[n:notes WHERE List.includes(n.Tags, \"a\")]->)",
        "  v = only(game-[n:notes WHERE NOT List.includes(n.Tags, \"a\")]->)",
        "  v = only(game-[n:notes WHERE !List.includes(n.Tags, \"a\")]->)",
        "  v = only(game-[n:notes WHERE List.includes(n.Cats, \"Lead\")]->)",
        "  v = only(game-[n:notes WHERE NOT List.includes(n.Cats, \"Lead\")]->)",
        "  v = only(game-[n:notes WHERE List.includes(ys, \"a\")]->)",
    ] {
        assert_eq!(codes(body), Vec::<String>::new(), "{body}");
    }
    // The retired spellings inside brackets (0.17), each fixed to the call.
    for body in [
        "  v = only(game-[n:notes WHERE \"a\" IN n.Tags]->)",
        "  v = only(game-[n:notes WHERE NOT (\"Lead\" IN n.Cats)]->)",
        "  v = only(game-[n:notes WHERE \"a\" IN ys]->)",
        "  v = only(game-[n:notes WHERE n.Tags CONTAINS \"a\"]->)",
        "  v = only(game-[n:notes WHERE n.Cats CONTAINS \"Lead\"]->)",
    ] {
        assert_eq!(codes(body), ["MOV_V5_SPELLING"], "{body}");
    }
    // The retired spellings outside brackets.
    assert_eq!(codes("  v = \"a\" IN ys"), ["MOV_V5_SPELLING"]);
    assert_eq!(codes("  v = NOT (List.includes(ys, \"a\"))"), ["MOV_V5_SPELLING"]);
}

/// A list compared by `==` or `!=` with a value of its member type: the
/// message names membership first, printed over the program's own operands
/// (the call, inside walk brackets and outside them), and every form it
/// prints checks clean in place of the comparison.
#[test]
fn a_list_compared_with_one_of_its_members_is_told_to_ask_whether_it_holds_it() {
    for (body, compared, form, said) in [
        ("  v = ys == \"x\"", "ys == \"x\"", "List.includes(ys, \"x\")", "Can't compare a text[] to a text"),
        ("  v = ys != \"x\"", "ys != \"x\"", "!List.includes(ys, \"x\")", "Can't compare a text[] to a text"),
        ("  v = \"x\" == ys", "\"x\" == ys", "List.includes(ys, \"x\")", "Can't compare a text to a text[]"),
        ("  v = \"x\" != ys", "\"x\" != ys", "!List.includes(ys, \"x\")", "Can't compare a text to a text[]"),
        ("  v = monster-[:Lair]->.Title == \"x\"", "monster-[:Lair]->.Title == \"x\"", "List.includes(monster-[:Lair]->.Title, \"x\")", "Can't compare a text[] to a text"),
        ("  v = [\"a\", \"b\"] == \"a\"", "[\"a\", \"b\"] == \"a\"", "List.includes([\"a\", \"b\"], \"a\")", "Can't compare a text[] to a text"),
        ("  v = ys == monster-[:Home]->?.Title", "ys == monster-[:Home]->?.Title", "List.includes(ys, monster-[:Home]->?.Title)", "Can't compare a text[] to a text | null"),
        ("  v = only(game-[n:notes WHERE n.Cats == \"Lead\"]->)", "n.Cats == \"Lead\"", "List.includes(n.Cats, \"Lead\")", "Can't compare a (\"Lead\" | \"Cold\")[] to a text"),
        ("  v = only(game-[n:notes WHERE n.Cats != \"Lead\"]->)", "n.Cats != \"Lead\"", "NOT List.includes(n.Cats, \"Lead\")", "Can't compare a (\"Lead\" | \"Cold\")[] to a text"),
        ("  v = only(game-[n:notes WHERE \"Lead\" == n.Cats]->)", "\"Lead\" == n.Cats", "List.includes(n.Cats, \"Lead\")", "Can't compare a text to a (\"Lead\" | \"Cold\")[]"),
        ("  v = only(game-[n:notes WHERE n.Title == ys]->)", "n.Title == ys", "List.includes(ys, n.Title)", "Can't compare a text to a text[]"),
        ("  v = only(game-[n:notes WHERE n.`Lead Tags` == \"x\"]->)", "n.`Lead Tags` == \"x\"", "List.includes(n.`Lead Tags`, \"x\")", "Can't compare a text[] to a text"),
    ] {
        let found = errors(body);
        assert_eq!(found.len(), 1, "{body}: {found:#?}");
        assert_eq!(found[0].code, "MOV_COMPARE_TYPE_MISMATCH", "{body}");
        let expected = format!("{said}: {}", membership_remedy(form, body.contains("monster-[:Lair]->")));
        assert!(found[0].message.starts_with(&expected), "{body}:\n{}\n{expected}", found[0].message);
        let printed = src(body).replace(compared, form);
        let again: Vec<_> = told_of(&printed).into_iter().filter(|d| d.severity.is_none()).collect();
        assert!(again.is_empty(), "{printed}: {again:#?}");
    }
    // Not a member of the list: the remedy is the one value's.
    for (body, said) in [
        ("  v = ys == 3", "Can't compare a text[] to a number"),
        ("  v = ys > \"x\"", "Can't compare a text[] to a text"),
        ("  v = (flag ? ys : \"x\") == \"x\"", "Can't compare a text | text[] to a text"),
        ("  v = monster-[:Home]->?.Tags == \"x\"", "Can't compare a text[] | null to a text"),
    ] {
        let found = errors(body);
        assert_eq!(found.len(), 1, "{body}: {found:#?}");
        assert!(!found[0].message.contains("ask whether it holds"), "{body}: {}", found[0].message);
        assert!(found[0].message.starts_with(said), "{body}: {}", found[0].message);
        assert!(found[0].fix.is_none(), "{body}");
    }
}

/// The fix of a list compared with one of its members, under `--all` only
/// (where no module took the filter, the old answer was always false): the
/// membership test, over the operands' own text. One fix for a diagnostic:
/// a walk read compared carries this one and not the read off its one
/// record, which fails the run where the walk holds more. Each applied text
/// checks clean.
#[test]
fn a_list_compared_with_one_of_its_members_is_asked_whether_it_holds_it_under_all() {
    for (body, expected) in [
        ("  v = ys == \"x\"", "  v = List.includes(ys, \"x\")"),
        ("  v = ys != \"x\"", "  v = !List.includes(ys, \"x\")"),
        ("  v = \"x\" == ys", "  v = List.includes(ys, \"x\")"),
        ("  v = monster-[:Lair]->.Title == \"x\"", "  v = List.includes(monster-[:Lair]->.Title, \"x\")"),
        ("  v = monster-[:Lair]->.Title != \"x\"", "  v = !List.includes(monster-[:Lair]->.Title, \"x\")"),
        ("  if (ys == \"x\") {\n    w = 1\n  }", "  if (List.includes(ys, \"x\")) {\n    w = 1\n  }"),
        ("  v = flag && ys != \"x\"", "  v = flag && !List.includes(ys, \"x\")"),
        ("  v = !(ys == \"x\")", "  v = !(List.includes(ys, \"x\"))"),
        ("  v = flag ? [\"é→\"] == \"é\" : false", "  v = flag ? List.includes([\"é→\"], \"é\") : false"),
        ("  v = only(game-[n:notes WHERE n.Cats == \"Lead\"]->)", "  v = only(game-[n:notes WHERE List.includes(n.Cats, \"Lead\")]->)"),
        ("  v = only(game-[n:notes WHERE n.Cats != \"Lead\"]->)", "  v = only(game-[n:notes WHERE NOT List.includes(n.Cats, \"Lead\")]->)"),
        ("  v = only(game-[n:notes WHERE \"Lead\" == n.Cats]->)", "  v = only(game-[n:notes WHERE List.includes(n.Cats, \"Lead\")]->)"),
        ("  v = only(game-[n:notes WHERE n.Cats == \"Lead\" AND n.Size == 1]->)", "  v = only(game-[n:notes WHERE List.includes(n.Cats, \"Lead\") AND n.Size == 1]->)"),
        ("  v = only(game-[n:notes WHERE n.Size == 1 OR n.Cats != \"Lead\"]->)", "  v = only(game-[n:notes WHERE n.Size == 1 OR NOT List.includes(n.Cats, \"Lead\")]->)"),
        ("  v = only(game-[n:notes WHERE n.`Lead Tags` == \"é\"]->)", "  v = only(game-[n:notes WHERE List.includes(n.`Lead Tags`, \"é\")]->)"),
    ] {
        let source = src(body);
        let found = errors(body);
        assert_eq!(found.len(), 1, "{body}: {found:#?}");
        let fix = found[0].fix.as_ref().unwrap_or_else(|| panic!("{body}: no fix"));
        assert_eq!(fix.get("safe"), None, "{body}");
        let after = applied(&source, &found[0]);
        assert_eq!(after, src(expected), "{body}");
        let again: Vec<_> = told_of(&after).into_iter().filter(|d| d.severity.is_none()).collect();
        assert!(again.is_empty(), "{after}: {again:#?}");
    }
    // Two comparisons in one statement each carry their own fix.
    let found = errors("  v = ys == \"a\" && ys != \"b\"");
    assert_eq!(found.len(), 2);
    assert_eq!(applied(&src("  v = ys == \"a\" && ys != \"b\""), &found[0]), src("  v = List.includes(ys, \"a\") && ys != \"b\""));
    assert_eq!(applied(&src("  v = ys == \"a\" && ys != \"b\""), &found[1]), src("  v = ys == \"a\" && !List.includes(ys, \"b\")"));
    // No fix: an ordering, a list against a number, a union, an operand over
    // two lines.
    for body in [
        "  v = ys > \"x\"",
        "  v = ys == 3",
        "  v = (flag ? ys : \"x\") == \"x\"",
        "  v = (ys ==\n    \"x\")",
        "  v = only(game-[n:notes WHERE n.Cats == 3]->)",
    ] {
        let found = errors(body);
        assert!(!found.is_empty(), "{body}");
        assert!(found.iter().all(|d| d.fix.is_none()), "{body}: {found:#?}");
    }
}

/// `[]` is a list of nothing, as TypeScript types it (`never[]`): it fits
/// any list and no one value. Before, it had no type at all, so nothing read
/// it: `Title: []` and `Text.upper([])` were clean.
#[test]
fn an_empty_list_is_a_list_of_nothing() {
    // Where one value is taken: the same refusal as any list.
    for (body, field) in [("  write game-[:notes]-> { Title: [] }", "'Title' on Note is text"), ("  write game-[:notes]-> { Title: \"t\", Size: [] }", "'Size' on Note is number"), ("  u = []\n  write game-[:notes]-> { Title: u }", "'Title' on Note is text")] {
        let found = errors(body);
        assert_eq!(found.len(), 1, "{body}: {found:#?}");
        assert_eq!(found[0].code, "MOV_WRITE_FIELD_TYPE", "{body}");
        assert!(found[0].message.starts_with(&format!("{field}, but this expression produces never[]: a list is not one value")), "{body}: {}", found[0].message);
    }
    // Where a list is taken: clearing a list field, an append, any data, a
    // default for a list that may be absent.
    for body in [
        "  write game-[:notes]-> { Title: \"t\", Tags: [] }",
        "  write game-[:notes]-> { Title: \"t\", Tags +: [] }",
        "  write game-[:notes]-> { Title: \"t\", Tags +?: [] }",
        "  write game-[:notes]-> { Title: \"t\", Data: [] }",
        "  e = []\n  write game-[:notes]-> { Title: \"t\", Tags: e }",
        "  write game-[:notes]-> { Title: \"t\", Tags: coalesce(monster-[:Home]->?.Tags, []) }",
        "  write game-[:notes]-> { Title: \"t\", Tags: monster-[:Home]->?.Tags ?? [] }",
        "  v = Text.join([], \",\")",
        "  e = []\n  v = Text.join(e, \",\")",
        "  e = []\n  v = count(e)",
        "  e = []\n  v = Number.sum(e)",
        "  e = []\n  v = map(e, (x) => x)",
        "  v = map([], (x) => x + 1)",
        "  v = map([], (x) => Text.upper(x))",
        "  v = map([], (x) => x.Name)",
        "  v = map([], (x) => x == \"a\")",
        "  v = map([], (x) => x ? 1 : 2)",
        "  v = map([], (x) => x > 1)",
        "  e = []\n  v = [\"a\", ...e]",
        "  e = []\n  v = flag ? e : ys",
        "  e = []\n  v = e == e",
        "  v = only(game-[n:notes WHERE n.Tags == []]->)",
        "  v = only(game-[n:notes WHERE n.Title IN []]->)",
        "  v = ys == []",
    ] {
        assert_eq!(codes(body), Vec::<String>::new(), "{body}");
    }
    assert_eq!(type_of("  v = coalesce(monster-[:Home]->?.Tags, [])").as_deref(), Some("text[]"));
    assert_eq!(type_of("  v = flag ? [] : ys").as_deref(), Some("text[]"));
    assert_eq!(type_of("  e = []\n  v = map(e, (x) => x)").as_deref(), Some("never[]"));
    // Where text or one value is taken, or a comparison with one value.
    for (body, code) in [
        ("  e = []\n  v = \"${e}\"", "MOV_TEXT_PART_LIST"),
        ("  e = []\n  v = Text.upper(e)", "MOV_BUILTIN_ARG_TYPE"),
        ("  e = []\n  v = e == \"a\"", "MOV_COMPARE_TYPE_MISMATCH"),
        ("  e = []\n  v = e > 3", "MOV_COMPARE_TYPE_MISMATCH"),
        ("  v = [] != \"a\"", "MOV_COMPARE_TYPE_MISMATCH"),
    ] {
        assert_eq!(codes(body), [code], "{body}");
    }
    // A comparison with a member has no membership test to offer: the list
    // holds nothing of that type.
    assert!(!errors("  e = []\n  v = e == \"a\"")[0].message.contains("ask whether"));
}

/// A brand narrows what it wraps: a union holding a list is still one that
/// may be a list, and a JSON field is still one that takes any data. (A
/// catalog's field is never branded, so the rows are the predicates' own.)
#[test]
fn a_brand_around_a_union_or_json_is_seen_through() {
    use movement_checker::types::Ty;
    use movement_checker::types::field::{branded, may_be_list, takes_a_list};
    let list = Ty::list(Ty::Text);
    let union = Ty::Union(std::rc::Rc::new(vec![Ty::Text, list.clone()]));
    let brand = |ty: Ty| branded(ty, ["claim:x".to_string()]);
    for (ty, may, takes) in [
        (list.clone(), true, true),
        (brand(list.clone()), true, true),
        (union.clone(), true, true),
        (brand(union.clone()), true, true),
        (Ty::Text, false, false),
        (brand(Ty::Text), false, false),
        (Ty::Json, false, true),
        (brand(Ty::Json), false, true),
        (movement_checker::types::field::maybe_absent(brand(Ty::Json)), false, true),
    ] {
        assert_eq!((may_be_list(&ty), takes_a_list(&ty)), (may, takes), "{ty:?}");
    }
}

/// Inside a walk's brackets a list that is a walk read written in the WHERE
/// (a walk of its own, off a name the function holds) is read off its one
/// record under `--all`, as outside them, and the applied text checks clean;
/// a comparison there is given the membership test. A field of the hop's own
/// record that holds a list (`n.Tags`) has no walk to read off, so no fix of
/// that kind exists for it: its comparison carries the membership test too.
#[test]
fn a_walk_read_inside_walk_brackets_is_read_off_its_one_record_under_all() {
    let body = "  v = only(game-[n:notes WHERE n.Kind == \"${monster-[:Lair]->.Title}\"]->)";
    let found = errors(body);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].code, "MOV_TEXT_PART_LIST");
    let after = applied(&src(body), &found[0]);
    assert_eq!(after, src(&body.replace("monster-[:Lair]->.Title", "only(monster-[:Lair]->)?.Title")));
    assert!(told_of(&after).into_iter().all(|d| d.severity.is_some()), "{after}");
    let found = errors("  v = only(game-[n:notes WHERE n.Title == monster-[:Lair]->.Title]->)");
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(applied(&src("  v = only(game-[n:notes WHERE n.Title == monster-[:Lair]->.Title]->)"), &found[0]), src("  v = only(game-[n:notes WHERE List.includes(monster-[:Lair]->.Title, n.Title)]->)"));
}

/// What each other place a list can be written into draws: an option field,
/// a field that holds one record (the catalog's `record`, written as data,
/// so the list is refused by the field's kind and not by its type), `+?:`, a list of numbers into text (the
/// join the remedy names must be one that checks clean), one list into two
/// fields, a refused comparison inside a WHERE inside a refused write.
#[test]
fn what_a_list_draws_in_the_other_places_it_is_written() {
    for l in LISTS {
        // An option field: no join, the option is not text.
        let found = errors(&format!("  write game-[:notes]-> {{ Title: \"t\", Status: {l} }}"));
        assert_eq!(found.len(), 1, "{found:#?}");
        assert_eq!(found[0].message, "'Status' on Note is \"open\" | \"done\", but this expression produces text[]: a list is not one value: read one of its members, with `only(…)` where it holds one (the run fails where it holds more) or `first(…)` once it is in order");
        // A field the catalog says holds one record takes no list; the
        // remedy has no join (a record is no text).
        let found = errors(&format!("  write game-[:notes]-> {{ Title: \"t\", Owner: {l} }}"));
        assert_eq!(found.len(), 1, "{found:#?}");
        assert_eq!(found[0].code, "MOV_WRITE_FIELD_TYPE");
        assert_eq!(found[0].message, "'Owner' on Note is Monster, but this expression produces text[]: a list is not one value: read one of its members, with `only(…)` where it holds one (the run fails where it holds more) or `first(…)` once it is in order");
        // `+?:` is judged as `+:` is.
        assert_eq!(codes(&format!("  write game-[:notes]-> {{ Title: \"t\", Tags +?: {l} }}")), Vec::<String>::new());
        assert_eq!(codes(&format!("  write game-[:notes]-> {{ Title: \"t\", Kind +?: {l} }}")), ["MOV_WRITE_APPEND_NOT_MULTI"]);
        // One list written into two fields is refused once for each.
        let found = errors(&format!("  u = {l}\n  write game-[:notes]-> {{ Title: u, Kind: u }}"));
        assert_eq!(found.iter().map(|d| (d.code.as_str(), d.span.start.col)).collect::<Vec<_>>().len(), 2, "{found:#?}");
        assert!(found.iter().all(|d| d.code == "MOV_WRITE_FIELD_TYPE"));
    }
    // A list of numbers, booleans, dates or date and times into text:
    // `Text.join` refuses its members, so the remedy names the join over
    // members written as text first, each as the release's one table writes
    // it (`table::as_text`), which checks clean once its places are filled.
    // A member type of no entry names no join (a list of lists).
    for (pre, list, member, written) in [
        ("  ns = [1, 2]\n", "ns", "number", "Number.toText(x)"),
        ("", "monster-[:Lair]->.Size", "number", "Number.toText(x)"),
        ("", "monster-[:Lair]->.Done", "boolean", "Boolean.toText(x)"),
        ("", "monster-[:Lair]->.Due", "date", "Date.format(x, \"YYYY-MM-DD\")"),
        ("", "monster-[:Lair]->.At", "datetime", "DateTime.toIso(x)"),
    ] {
        let found = errors(&format!("{pre}  write game-[:notes]-> {{ Title: {list} }}"));
        assert_eq!(found.len(), 1, "{found:#?}");
        let once = if list == "ns" { "" } else { " once it is in order" };
        let said = format!("'Title' on Note is text, but this expression produces {member}[]: a list is not one value: read one of its members, with `only(…)` where it holds one (the run fails where it holds more) or `first(…)` once it is in order, or join them into one text with each member written as text first, `Text.join(map(…, (x) => {written}), …)`{once}");
        assert_eq!(found[0].message, said);
        // A walk read is in no order: the join waits for one.
        let joined = format!("{pre}  write game-[:notes]-> {{ Title: Text.join(map({list}, (x) => {written}), \",\") }}");
        assert_eq!(codes(&joined), if list == "ns" { vec![] } else { vec!["MOV_FOLD_NEEDS_ORDER"] }, "{joined}");
        assert_eq!(codes(&format!("{pre}  v = Text.join({list}, \",\")")), if list == "ns" { vec!["MOV_BUILTIN_ARG_TYPE"] } else { vec!["MOV_BUILTIN_ARG_TYPE", "MOV_FOLD_NEEDS_ORDER"] }, "Text.join over {member}s is refused");
    }
    // A list of lists is no list `Text.join` takes, mapped or not: no join.
    let found = errors("  ls = [[1], [2]]\n  write game-[:notes]-> { Title: ls }");
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(!found[0].message.contains("Text.join"), "{}", found[0].message);
    // A comparison inside a WHERE inside a refused write: each fault once.
    let found = errors("  write game-[:notes]-> { Title: \"t\", Kind: only(game-[n:notes WHERE n.Tags == \"x\"]->)?.Title ?? ys }");
    assert_eq!(found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_COMPARE_TYPE_MISMATCH", "MOV_WRITE_FIELD_TYPE"]);
}

/// A walk read over many is in no order: a join of it waits for one, as
/// `first` does; a plain list is joined as it is. (`Text.join` of a walk
/// read draws MOV_FOLD_NEEDS_ORDER.)
#[test]
fn a_join_of_a_walk_read_waits_for_an_order() {
    assert_eq!(codes("  v = Text.join(monster-[:Lair]->.Title, \",\")"), ["MOV_FOLD_NEEDS_ORDER"]);
    assert_eq!(codes("  v = Text.join(ys, \",\")"), Vec::<String>::new());
    let found = errors("  write game-[:notes]-> { Title: monster-[:Lair]->.Title }");
    assert!(found[0].message.ends_with("or join them into one text with `Text.join` once it is in order"), "{}", found[0].message);
}

/// A comparison with a number is no place for text: its message names no
/// join, whatever the list holds.
#[test]
fn a_comparison_with_a_number_names_no_join() {
    let found = errors("  ns = [1, 2]\n  v = ns == 1");
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(!found[0].message.contains("Text.join"), "{}", found[0].message);
}

/// A list of options compared with a text that is none of the options: the
/// unknown option is the one fault (MOV_ENUM_UNKNOWN_VALUE), as it is for
/// `List.includes(n.Cats, "Nope")`; the membership test the list refusal
/// would print (`List.includes(c.Cats, "Nope")`) is one the option check refuses, so it is not
/// printed. Before, `==` drew the list refusal alone, carrying that form and
/// its `--all` fix. An option, in either place, keeps the membership test.
#[test]
fn a_list_of_options_compared_with_a_text_that_is_no_option_draws_the_unknown_option_only() {
    for body in [
        "  v = only(game-[c:notes WHERE c.Cats == \"Nope\"]->)",
        "  v = only(game-[c:notes WHERE c.Cats != \"Nope\"]->)",
        "  v = only(game-[c:notes WHERE \"Nope\" == c.Cats]->)",
        "  v = only(game-[c:notes WHERE c.Cats == \"Nope\" AND c.Size > 1]->)",
        "  v = only(game-[c:notes WHERE List.includes(c.Cats, \"Nope\")]->)",
        "  n = only(game-[:notes]->) ?? fail(\"none\")\n  v = n.Cats == \"Nope\"",
        "  n = only(game-[:notes]->) ?? fail(\"none\")\n  v = n.Cats != \"Nope\"",
        "  n = only(game-[:notes]->) ?? fail(\"none\")\n  v = \"Nope\" == n.Cats\n",
        "  n = only(game-[:notes]->) ?? fail(\"none\")\n  v = n.Cats == \"Nope\" ? 1 : 2",
        "  n = only(game-[:notes]->) ?? fail(\"none\")\n  v = List.includes(n.Cats, \"Nope\")",
    ] {
        let found = errors(body);
        assert_eq!(found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_ENUM_UNKNOWN_VALUE"], "{body}");
        assert_eq!(found[0].message, "\"Nope\" isn't a value of \"Lead\" | \"Cold\" — expected one of: Lead | Cold.", "{body}");
        assert!(found[0].fix.is_none(), "{body}");
    }
    // An option keeps the membership test, and the applied fix checks clean.
    for body in ["  v = only(game-[c:notes WHERE c.Cats == \"Lead\"]->)", "  n = only(game-[:notes]->) ?? fail(\"none\")\n  v = n.Cats == \"Lead\""] {
        let found = errors(body);
        assert_eq!(found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_COMPARE_TYPE_MISMATCH"], "{body}");
        assert!(told_of(&applied(&src(body), &found[0])).into_iter().all(|d| d.severity.is_some()), "{body}");
    }
}

/// A field the catalog says holds one record (`kind: record`) holds the
/// record's members as a value (the protocol's `record`; a link is an edge):
/// a value of `Monster`'s members goes in, and an id, a number or a map of
/// other keys does not, nor a list, whatever wrote it.
#[test]
fn a_field_that_holds_one_record_takes_no_list() {
    for op in [":", "?:"] {
        assert_eq!(codes(&format!("  write game-[:notes]-> {{ Title: \"t\", Owner {op} {{ Name: \"n\", Flag: true }} }}")), Vec::<String>::new(), "{op}");
        for value in ["\"id1\"", "1", "true", "coalesce(monster-[:Home]->?.Title, \"x\")"] {
            assert_eq!(codes(&format!("  write game-[:notes]-> {{ Title: \"t\", Owner {op} {value} }}")), ["MOV_WRITE_FIELD_TYPE"], "{op} {value}");
        }
        // Missing `Name` and `Flag`, and `a` is no member: one refusal each, as at a typed variable.
        assert_eq!(codes(&format!("  write game-[:notes]-> {{ Title: \"t\", Owner {op} {{ a: 1 }} }}")), ["MOV_WRITE_FIELD_TYPE", "MOV_WRITE_FIELD_TYPE"], "{op}");
    }
    for value in ["ys", "[]", "[\"a\"]", "coalesce(monster-[:Home]->?.Title, ys)", "flag ? ys : \"x\"", "monster-[:Lair]->.Title", "Text.split(\"a\", \",\")"] {
        for op in [":", "?:"] {
            assert_eq!(codes(&format!("  write game-[:notes]-> {{ Title: \"t\", Owner {op} {value} }}")), ["MOV_WRITE_FIELD_TYPE"], "{op} {value}");
        }
    }
    // One reference to a note, the same.
    assert_eq!(codes("  write game-[:notes]-> { Title: \"t\", Team: ys }"), ["MOV_WRITE_FIELD_TYPE"]);
    // A record handle stays refused as it was, by its own rule.
    assert_eq!(codes("  write game-[:notes]-> { Title: \"t\", Owner: monster }"), ["MOV_WRITE_FIELD_TYPE"]);
    // A list read through `only` is one member: text, not a list, and no record's members either.
    let only = errors("  write game-[:notes]-> { Title: \"t\", Owner: only(ys) ?? \"x\" }");
    assert_eq!(only.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_WRITE_FIELD_TYPE"]);
    assert!(only[0].message.ends_with("but this is text"), "{}", only[0].message);
    // An append to a field that holds one record stays refused as it was.
    assert_eq!(codes("  write game-[:notes]-> { Title: \"t\", Owner +: ys }"), ["MOV_WRITE_APPEND_NOT_MULTI"]);
}

/// What an empty list's members are: `first(e)` and `only(e)` are the absent
/// value (typed `null`), and arithmetic on `[]` is refused.
///
/// The absent value written into a field the catalog requires is refused,
/// whether written as `null`, as an answer typed exactly absent, or through
/// a name; a field that is not required takes it (it clears the field).
#[test]
fn an_empty_list_s_first_and_only_are_absent_and_arithmetic_on_it_is_refused() {
    assert_eq!(type_of("  e = []\n  v = first(e)").as_deref(), Some("null"));
    assert_eq!(type_of("  e = []\n  v = only(e)").as_deref(), Some("null"));
    for body in ["  e = []\n  x = first(e)\n  write game-[:notes]-> { Title: x }", "  e = []\n  x = only(e)\n  write game-[:notes]-> { Title: x }", "  write game-[:notes]-> { Title: first([]) }", "  write game-[:notes]-> { Title: null }"] {
        assert_eq!(codes(body), ["MOV_ABSENT_REQUIRED"], "{body}");
    }
    // Not required: a field the catalog does not require takes it, clearing the field; so does a fill.
    for body in ["  write game-[:notes]-> { Title: \"t\", Kind: null }", "  write game-[:notes]-> { Title: \"t\", Kind: first([]) }", "  write game-[:notes]-> { Title: \"t\", Body: null }", "  write game-[:notes]-> { Title: \"t\", Kind ?: null }"] {
        assert_eq!(codes(body), Vec::<String>::new(), "{body}");
    }
    assert_eq!(codes("  e = []\n  x = only(e) ?? \"d\"\n  write game-[:notes]-> { Title: x }"), Vec::<String>::new());
    assert_eq!(codes("  v = [] + 1"), ["MOV_ARITH_NON_NUMERIC"]);
    assert_eq!(codes("  v = 1 + []"), ["MOV_ARITH_NON_NUMERIC"]);
}

/// The membership fix applied in the other places a comparison stands:
/// a condition's test, an `&&`, an AND inside brackets, and an ORDER BY key.
/// Inside the brackets and out, the fix is the call.
#[test]
fn the_membership_fix_is_applied_and_checks_clean_in_each_place() {
    for (body, form, fixed) in [
        ("  v = ys == \"a\" ? 1 : 2", "List.includes(ys, \"a\")", "  v = List.includes(ys, \"a\") ? 1 : 2"),
        ("  v = flag && ys == \"a\"", "List.includes(ys, \"a\")", "  v = flag && List.includes(ys, \"a\")"),
        ("  v = only(game-[c:notes WHERE flag AND c.Tags == \"a\"]->)", "List.includes(c.Tags, \"a\")", "  v = only(game-[c:notes WHERE flag AND List.includes(c.Tags, \"a\")]->)"),
        ("  v = only(game-[c:notes WHERE c.Tags == \"a\" AND c.Size > 1]->)", "List.includes(c.Tags, \"a\")", "  v = only(game-[c:notes WHERE List.includes(c.Tags, \"a\") AND c.Size > 1]->)"),
        ("  v = only(game-[c:notes WHERE c.Size > 1 ORDER BY c.Tags == \"a\" LIMIT 1]->)", "List.includes(c.Tags, \"a\")", "  v = only(game-[c:notes WHERE c.Size > 1 ORDER BY List.includes(c.Tags, \"a\") LIMIT 1]->)"),
    ] {
        let found = errors(body);
        assert_eq!(found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_COMPARE_TYPE_MISMATCH"], "{body}");
        assert!(found[0].message.contains(&format!("ask whether it holds the value with `{form}`")), "{body}: {}", found[0].message);
        let after = applied(&src(body), &found[0]);
        assert_eq!(after, src(fixed), "{body}");
        assert!(told_of(&after).into_iter().all(|d| d.severity.is_some()), "{after}");
    }
    // An ORDER BY key written with `IN` is the retired spelling, as in the WHERE.
    assert_eq!(codes("  v = only(game-[c:notes ORDER BY \"a\" IN c.Tags]->)"), ["MOV_V5_SPELLING"]);
}

/// A field that holds a LIST of records takes a list: the rule for a field
/// that holds one record (a list is not one value) does not match it. Each
/// member is held to the record's members, so a list of text is refused,
/// and so is text appended. (A list of record handles is refused for being
/// records, as one record handle is.)
#[test]
fn a_field_that_holds_a_list_of_records_takes_a_list() {
    assert_eq!(codes("  write game-[:notes]-> { Title: \"t\", Crew: [] }"), Vec::<String>::new());
    for body in ["  write game-[:notes]-> { Title: \"t\", Crew: ys }", "  write game-[:notes]-> { Title: \"t\", Crew +: \"a\" }"] {
        assert_eq!(codes(body), ["MOV_WRITE_FIELD_TYPE"], "{body}");
    }
    // The one record field still refuses a list.
    assert_eq!(codes("  write game-[:notes]-> { Title: \"t\", Owner: ys }"), ["MOV_WRITE_FIELD_TYPE"]);
}

/// A value that never arrives (a member of `[]`) meets every type by one
/// rule: in arithmetic, a comparison, a comparison member by member, and as
/// a closure's parameter over `[]` (which never runs), as TypeScript's
/// `never` is assignable to every type.
#[test]
fn a_member_of_an_empty_list_meets_every_type_by_one_rule() {
    for body in [
        "  v = map([], (r) => r.Title)",
        "  v = map([], (r) => r + 1)",
        "  v = map([], (r) => r == \"a\")",
        "  v = map([], (r) => r > @current_date)",
        "  v = [] == ys",
        "  v = ys == []",
    ] {
        assert_eq!(codes(body), Vec::<String>::new(), "{body}");
    }
}
