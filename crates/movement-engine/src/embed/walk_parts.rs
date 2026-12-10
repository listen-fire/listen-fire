//! A walk read for a field (`m-[:Lair]->.Title`) is one value per record the
//! walk lands on: over an edge that holds many (`Lair`), their list. What
//! a run holds and writes for such a read, in each form a program writes it,
//! is held here for a walk landing on no record, one and two. The programs
//! are run as the engine runs any program: the checker, which refuses some
//! of them, is not asked.

use super::test_time::block_on;
use super::*;
use serde_json::json;

fn catalog() -> Catalog {
    let json = json!({
        "adapters": { "world": { "constructionArgs": [], "canFire": true, "schemas": { "": {
            "positions": {
                "Monster": { "properties": { "Name": "text", "Flag": "boolean" }, "edges": { "Lair": { "target": "Note" }, "Home": { "target": "Note", "holds": "oneOrZero" } } },
                "Note": { "properties": { "Title": "text" }, "edges": { "Team": { "target": "Note" } } }
            },
            "collections": { "notes": { "target": "Note" }, "Monster": { "target": "Monster", "readable": false, "listenable": true, "delivery": "connection" } },
            "writableRoots": { "Note": { "fields": { "Title": "text" }, "resultShape": { "externalId": "text" } } }
        } } } },
        "credentials": {},
        "plugins": {}
    });
    Catalog::from_json(&json.to_string()).unwrap()
}

/// A world whose monster's lair holds one note per title.
struct Lair {
    titles: Vec<&'static str>,
    calls: Vec<(String, Data)>,
}

impl Adapters for Lair {
    fn resolve(&mut self, request: AdapterRequest) -> HostFuture<AdapterInstance> {
        assert_eq!(request.adapter_type, "world");
        ready(Ok(AdapterInstance { id: "w".into(), methods: ["createRecord", "resolveEntity", "getRelated", "getFieldValue", "describe"].map(String::from).to_vec() }))
    }

    fn call(&mut self, call: AdapterCall) -> HostFuture<AdapterReply> {
        self.calls.push((call.method.clone(), call.args.clone()));
        ready(Ok(match call.method.as_str() {
            "getRelated" => AdapterReply::ok(Data::List(
                self.titles
                    .iter()
                    .enumerate()
                    .map(|(i, title)| {
                        Data::map([(
                            "position",
                            Data::map([
                                ("recordType", Data::text("Note")),
                                ("identity", Data::map([("kind", Data::text("stable")), ("recordId", Data::text(format!("note-{i}"))), ("data", Data::map([("Title", Data::text(*title))]))])),
                            ]),
                        )])
                    })
                    .collect(),
            )),
            "getFieldValue" => {
                let field = call.args.get("fieldId").and_then(Data::as_text).unwrap_or_default().to_string();
                let data = call.args.get("position").and_then(|p| p.get("identity")).and_then(|i| i.get("data")).cloned();
                AdapterReply::ok(data.and_then(|d| d.get(&field).cloned()).unwrap_or(Data::Null))
            }
            "describe" => AdapterReply::ok(Data::Null),
            "resolveEntity" => AdapterReply::ok(Data::map([("candidates", Data::List(Vec::new()))])),
            "createRecord" => {
                let fields = call.args.get("fields").cloned().unwrap_or(Data::Null);
                AdapterReply::ok(Data::map([("adapterType", Data::text("world")), ("externalId", Data::text("n1")), ("recordType", Data::text("Note")), ("data", fields)]))
            }
            other => AdapterReply::error("adapter_error", format!("the world does not answer {other}")),
        }))
    }
}

pub(super) fn source(lines: &str, title: &str) -> String {
    format!(
        "import {{ world }} from adapters\ngame = connect world\nfunction m(monster: <game-[:Monster]->>) {{\n{lines}  write game-[:notes]-> {{ Title: {title} }}\n}}\nlisten to game-[:Monster]-> fire m\n"
    )
}

/// What a run of `Title: title` after `lines` writes, the lair holding
/// `titles`: the value written, or the run's failure.
fn ran(lines: &str, title: &str, titles: &[&'static str]) -> Result<Data, String> {
    let source = source(lines, title);
    let event = Event::new("world", Data::map([("Name", Data::text("Dragon")), ("Flag", Data::Bool(true))])).of_type("monster").about("Monster", "m1");
    let input = RunInput::new(&source, event, "2026-12-10T12:00:00.000Z").function("m").catalog(catalog());
    let mut world = Lair { titles: titles.to_vec(), calls: Vec::new() };
    match block_on(run(&mut Hosts::new().adapters(&mut world), &input)).unwrap() {
        Outcome::Finished(_) => {}
        Outcome::Failed(failure) => return Err(failure.message),
        other => panic!("not finished: {other:?}\n{source}"),
    }
    let (_, args) = world.calls.iter().find(|(method, _)| method == "createRecord").unwrap_or_else(|| panic!("nothing written: {:?}", world.calls));
    Ok(args.get("fields").and_then(|f| f.get("Title")).cloned().unwrap_or(Data::Null))
}

/// The run's failure where `Home`, which holds one record or none, answers
/// two.
const HOME_TWO: &str = "'Monster-[:Home]->' answered 2 records for the Monster 'm1' in module 'world', and the module declares the edge holds one record or none. The module's declaration or its data is wrong: a walk over this edge cannot be read as many.";

/// For no record, one and two.
fn over(lines: &str, title: &str) -> [Result<Data, String>; 3] {
    [ran(lines, title, &[]), ran(lines, title, &["A"]), ran(lines, title, &["A", "B"])]
}

fn text(t: &str) -> Result<Data, String> {
    Ok(Data::text(t))
}

fn texts(each: [&str; 3]) -> [Result<Data, String>; 3] {
    each.map(text)
}

/// The run's own check refuses `body`'s program with `code`, whatever the
/// lair holds.
fn refused_by_the_check(lines: &str, title: &str, code: &str) {
    for each in over(lines, title) {
        let message = each.expect_err(title);
        assert!(message.starts_with("the movement program failed checking:\n  ") && message.contains(&format!("  {code} (line ")), "{title}: {message}");
    }
}

/// A walk read written as a text field's value: a list, so the run's own
/// check refuses it (MOV_WRITE_FIELD_TYPE), in place, off a name, as a
/// condition's arm and under a fallback. This file has no way to run a
/// program unchecked, so the values these forms wrote under 0.16 are kept
/// here only as words: for no record, one and two, absent, "A" and "A, B"
/// (two joined by a comma and a space); a fallback over the read was written
/// where the walk landed on nothing ("unknown", "x"). That the run holds
/// an empty list for the read over no record is pinned by a test against
/// `null` (`a_walk_read_compared_and_given_to_a_text_function`).
#[test]
fn a_walk_read_written_into_a_text_field_is_refused_as_a_list() {
    for (lines, title) in [
        ("", "monster-[:Lair]->.Title"),
        ("  lair = monster-[:Lair]->\n", "lair.Title"),
        ("", "monster.Flag ? monster-[:Lair]->.Title : \"-\""),
    ] {
        refused_by_the_check(lines, title, "MOV_WRITE_FIELD_TYPE");
    }
    // A fallback after the read is never taken (a list is never absent): that
    // is the fault the check says, once, not the field it is written into.
    for title in ["coalesce(monster-[:Lair]->.Title, \"unknown\")", "monster-[:Lair]->.Title ?? \"x\""] {
        refused_by_the_check("", title, "MOV_LIST_NEVER_ABSENT");
    }
}

/// What each form of a walk read writes as a part of a text, for no record,
/// one and two. The read is a list, so the run's own check refuses it as a
/// part (MOV_TEXT_PART_LIST) in place, off a name bound to the walk, as the
/// arm of a condition, and under a fallback, written in place or bound to a
/// name. (Before task E2 typed the read as a list, the arm and the
/// fallbacks checked clean and wrote nothing or the fallback, the one
/// value, and both joined by a comma.)
#[test]
fn a_walk_read_written_into_text_in_each_form() {
    for (lines, part) in [
        ("", "monster-[:Lair]->.Title"),
        ("", "monster.Flag ? monster-[:Lair]->.Title : \"-\""),
        ("  lair = monster-[:Lair]->\n", "lair.Title"),
        ("  lair = monster-[:Lair]->\n", "monster.Flag ? lair.Title : \"-\""),
    ] {
        refused_by_the_check(lines, &format!("\"${{{part}}}\""), "MOV_TEXT_PART_LIST");
    }
    // Under a fallback the check says the fallback is never taken, not that
    // the part is a list.
    for (lines, part) in [
        ("", "coalesce(monster-[:Lair]->.Title, \"unknown\")"),
        ("", "monster-[:Lair]->.Title ?? \"x\""),
        ("  c = coalesce(monster-[:Lair]->.Title, \"unknown\")\n", "c"),
        ("  c = monster-[:Lair]->.Title ?? \"x\"\n", "c"),
    ] {
        refused_by_the_check(lines, &format!("\"${{{part}}}\""), "MOV_LIST_NEVER_ABSENT");
    }
    // One record read off the walk: the run fails where there are two.
    let [none, one, two] = over("", "\"${only(monster-[:Lair]->)?.Title}\"");
    assert_eq!((none, one), (text(""), text("A")));
    assert_eq!(two, Err("ONLY(only(monster-[:Lair]->)) says there is exactly one, and there are 2. Narrow it until there is.".to_string()));
    // The first of a walk in no particular order is refused; ordered, it is
    // the first.
    refused_by_the_check("", "\"${first(monster-[:Lair]->.Title)}\"", "MOV_FOLD_NEEDS_ORDER");
    assert_eq!(over("", "\"${first(monster-[n:Lair ORDER BY n.Title DESC]->.Title)}\""), texts(["", "A", "B"]));
    // A name bound to the read: joined, it writes what the read wrote. In no
    // particular order the join is refused through the name, as in place.
    refused_by_the_check("  names = monster-[:Lair]->.Title\n", "\"${Text.join(names, \",\")}\"", "MOV_FOLD_NEEDS_ORDER");
    assert_eq!(over("  names = monster-[n:Lair ORDER BY n.Title]->.Title\n", "\"${Text.join(names, \",\")}\""), texts(["", "A", "A,B"]));
}

/// The fix `listen-fire upgrade --all` makes of a walk read in no particular
/// order written as a part (`only(walk)?.Field`; `only(lair)?.Field` for a
/// name bound to the walk, `only(names)` for one bound to the read): where the walk lands on no record or one, it
/// writes what the part wrote; where it lands on two, the part wrote both
/// and the run now fails. The old part, and the condition with it as an arm
/// that this test read it through before, are refused by the run's check
/// now, so what it wrote is the one measured that way under 0.16.
#[test]
fn the_read_off_one_record_writes_what_the_part_wrote_for_none_and_one() {
    for (lines, _old, new, failed) in [
        ("", "monster-[:Lair]->.Title", "only(monster-[:Lair]->)?.Title", "ONLY(only(monster-[:Lair]->)) says there is exactly one, and there are 2. Narrow it until there is."),
        ("  lair = monster-[:Lair]->\n", "lair.Title", "only(lair)?.Title", "ONLY(lair) says there is exactly one, and there are 2. Narrow it until there is, or fold with something that takes many."),
        ("  names = monster-[:Lair]->.Title\n", "names", "only(names)", "ONLY(names) says there is exactly one, and there are 2. Narrow it until there is, or fold with something that takes many."),
    ] {
        let [fixed_none, fixed_one, fixed_two] = over(lines, &format!("\"Lair: ${{{new}}}\""));
        assert_eq!((fixed_none, fixed_one), (text("Lair: "), text("Lair: A")), "{new}");
        assert_eq!(fixed_two, Err(failed.to_string()), "{new}");
    }
}

/// What a run holds for a walk read in the single value places the other
/// tests do not cover, for no record, one and two: a comparison, and the
/// argument of a text function. The read is a list, empty for none, so a
/// test against `null` says some for each (under 0.16 the read was absent
/// for none, and it said none). A comparison with one value and a text
/// function are refused by the run's check now that the read is typed as a
/// list; before, `== "A"` gave no, yes, no (two compared as one value equal
/// to neither), and a text function lowered two as "a,b".
#[test]
fn a_walk_read_compared_and_given_to_a_text_function() {
    refused_by_the_check("", "monster-[:Lair]->.Title == \"A\" ? \"yes\" : \"no\"", "MOV_COMPARE_TYPE_MISMATCH");
    // The test against `null` is refused now (a list is never absent); the
    // count says what it said, that the run holds an empty list for none.
    // (Before: `== null ? "none" : "some"` gave some, some, some.)
    refused_by_the_check("", "monster-[:Lair]->.Title == null ? \"none\" : \"some\"", "MOV_LIST_NEVER_ABSENT");
    assert_eq!(over("", "count(monster-[:Lair]->.Title) == 0 ? \"none\" : \"some\""), texts(["none", "some", "some"]));
    refused_by_the_check("", "Text.lower(monster-[:Lair]->.Title)", "MOV_BUILTIN_ARG_TYPE");
}

/// `map` over a walk read for a field, which the checker takes as the list
/// it is: the run holds that list, empty for none (under 0.16 `map` failed
/// over none and one, the read being absent and one text there).
#[test]
fn a_walk_read_mapped() {
    assert_eq!(over("", "Text.join(map(monster-[n:Lair ORDER BY n.Title]->.Title, (x) => Text.upper(x)), \",\")"), texts(["", "A", "A,B"]));
}

/// `?.` after a walk over an edge that holds one record or none parses,
/// checks and runs: absent for none (so the fallback), the field for one.
/// Two answered fail the run, at the hop.
#[test]
fn an_optional_read_after_a_walk_runs() {
    assert_eq!(over("", "monster-[:Home]->?.Title ?? \"none\""), [text("none"), text("A"), Err(HOME_TWO.to_string())]);
    let [none, one, _] = over("", "\"${monster-[:Home]->?.Title}\"");
    assert_eq!((none, one), (text(""), text("A")));
}

/// A walk read in the WHERE of an outer walk, for no record, one and two (the
/// lair's titles; every edge of this world answers them). Over an edge that
/// holds many the comparison is refused by the run's check (a list against
/// one text). Over an edge that holds one or none, read with `?.`, the run
/// holds what the read is: a hop's filter that matches the one record, or
/// none where the read is absent; two answered for the edge that holds one
/// fail the run (under 0.16 the two titles were matched as one value, equal
/// to neither, and the count was 0).
#[test]
fn a_walk_read_in_the_where_of_an_outer_walk() {
    refused_by_the_check("  hits = monster-[n:Lair WHERE n.Title == monster-[:Lair]->.Title]->\n", "\"${count(hits)}\"", "MOV_COMPARE_TYPE_MISMATCH");
    assert_eq!(over("  hits = monster-[n:Lair WHERE n.Title == monster-[:Home]->?.Title]->\n", "\"${count(hits)}\""), [text("0"), text("1"), Err(HOME_TWO.to_string())]);
}

/// A walk read as a condition's arm bound to a name (`c = flag ? walk.F :
/// "-"`): typed as text or a list of text, so the name cannot be written as
/// one text or into text (the run's check refuses both). What the run holds
/// is the same as for the read in place: a list, empty for none, so a test
/// against `null` is refused by the check (it is never absent, and its list
/// arm's answer changed in 0.17: under 0.16, none for none; the run's answer
/// is pinned in `edge_count` over a value that may be absent or a list);
/// joined by a comma it is "", "A" and "A,B".
#[test]
fn a_walk_read_as_a_condition_s_arm_bound_to_a_name() {
    let lines = "  c = monster.Flag ? monster-[:Lair]->.Title : \"-\"\n";
    refused_by_the_check(lines, "c", "MOV_WRITE_FIELD_TYPE");
    refused_by_the_check(lines, "\"${c}\"", "MOV_TEXT_PART_LIST");
    refused_by_the_check(lines, "c == null ? \"none\" : \"some\"", "MOV_LIST_NEVER_ABSENT");
    assert_eq!(over(lines, "Text.join(c, \",\")"), texts(["", "A", "A,B"]));
}
