//! An edge can say how many records it holds off one record (`holds` in the
//! catalog: `"one"`, `"oneOrZero"`, absent for any number). The checker
//! types a walk by that count; the run must hold what the type says, and
//! fail where the module answers a number the edge does not hold. Each
//! program here is checked for the type of `v` and run over a world whose
//! every edge answers no record, one and two: the type and the three run
//! values sit side by side in one table.

use super::test_time::block_on;
use super::*;
use movement_parser::ast::Loc;
use movement_parser::catalog::types::CatalogSnapshot;
use serde_json::json;

/// `Lair` holds many notes, `Home` one or none, `Den` exactly one; a note's
/// `Team` many, `Spot` one or none, `Site` exactly one and its own `Lair`
/// (named as a monster's) exactly one. `Data` takes any
/// value, so what a run holds is written as it is.
fn catalog_json(holds: bool) -> String {
    let counted = |count: &str| if holds { json!({ "target": "Note", "holds": count }) } else { json!({ "target": "Note" }) };
    json!({
        "adapters": { "world": { "constructionArgs": [], "canFire": true, "schemas": { "": {
            "positions": {
                "Monster": { "properties": { "Name": "text" }, "edges": { "Lair": { "target": "Note" }, "Home": counted("oneOrZero"), "Den": counted("one") } },
                "Note": {
                    "properties": {
                        "Title": "text", "Rank": "number", "Counts": { "kind": "list", "of": "number" },
                        "Extra": { "kind": "record", "position": { "kind": "position", "position": "Keeper" } },
                        "Nick": { "kind": "maybeAbsent", "of": "text" },
                        "Spare": { "kind": "maybeAbsent", "of": { "kind": "record", "position": { "kind": "position", "position": "Keeper" } } }
                    },
                    "edges": { "Team": { "target": "Note" }, "Spot": counted("oneOrZero"), "Site": counted("one"), "Any": { "target": "Note", "polymorphic": true, "holds": "one" }, "Lair": counted("one") }
                },
                "Keeper": { "properties": {
                    "Owner": "text", "Pet": { "kind": "maybeAbsent", "of": "text" }, "Items": { "kind": "list", "of": "text" },
                    "Inner": { "kind": "record", "position": { "kind": "position", "position": "Depth" } },
                    "Hollow": { "kind": "maybeAbsent", "of": { "kind": "record", "position": { "kind": "position", "position": "Depth" } } }
                }, "edges": {} },
                "Depth": { "properties": { "Name": "text", "Tag": { "kind": "maybeAbsent", "of": "text" }, "Marks": { "kind": "list", "of": "text" } }, "edges": {} }
            },
            "collections": { "notes": { "target": "Note" }, "Monster": { "target": "Monster", "readable": false, "listenable": true, "delivery": "connection" } },
            "supportsInPlaceUpdate": true,
            "writableRoots": { "Note": { "fields": { "Data": { "kind": "maybeAbsent", "of": "json" }, "Title": { "kind": "maybeAbsent", "of": "text" }, "Tags": { "kind": "list", "of": "text" }, "Labels": { "kind": "list", "of": "text" } }, "resultShape": { "externalId": "text" } } }
        } } } },
        "credentials": {},
        "plugins": {}
    })
    .to_string()
}

/// The program around `lines`: `prelude` at the top of the file (a function
/// of its own), `lines` in the listener's body, then a note written with
/// `Data: v`.
fn source(lines: &str) -> String {
    program("", lines, "Data: v")
}

/// `lines`, then a note written with `fields`.
fn writing(lines: &str, fields: &str) -> String {
    program("", lines, fields)
}

fn program(prelude: &str, lines: &str, fields: &str) -> String {
    format!("import {{ world }} from adapters\ngame = connect world\n{prelude}function m(monster: <game-[:Monster]->>) {{\n{lines}  write game-[:notes]-> {{ {fields} }}\n}}\nlisten to game-[:Monster]-> fire m\n")
}

/// The type the checker gives `v` in `source`, bound before its last write
/// (on line `at`); `None` where it gives none. Errors the check draws are
/// `run`'s to report.
fn typed_at(source: &str, at: usize) -> Option<String> {
    let program = movement_parser::stmt::parse_program(source, false).unwrap_or_else(|e| panic!("{source}: {e:?}"));
    let options = movement_checker::CheckOptions { upgrading_from: None, limiting_function: None, zones: &crate::env_services::EnvZones };
    let analysis = movement_checker::query::analyze(&program, &CatalogSnapshot::load(&catalog_json(true)).unwrap(), options);
    let id = analysis.resolve(Loc { line: at, col: 3 }, "v")?;
    analysis.type_text(id)
}

/// The line of a program's last write: where `v` is read.
fn last_write_line(source: &str) -> usize {
    source.lines().position(|line| line.starts_with("  write game-[:notes]-> { Data: v }")).expect("the write of v") + 1
}

fn typed(lines: &str) -> Option<String> {
    let source = source(lines);
    typed_at(&source, last_write_line(&source))
}

/// The notes `n` titles name.
fn titles(n: usize) -> Vec<&'static str> {
    ["A", "B", "C"][..n].to_vec()
}

/// What each edge answers off any record: the notes it holds, by title (a
/// note's id is its title, so a title answered twice is one note answered
/// twice); an edge not named answers `rest`.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Answers {
    rest: Vec<&'static str>,
    edges: Vec<(&'static str, Vec<&'static str>)>,
}

impl Answers {
    /// Every edge answers `n` notes.
    fn all(n: usize) -> Self {
        Answers { rest: titles(n), edges: Vec::new() }
    }

    /// Each named edge answers its count; every other edge one note.
    fn each(counts: &[(&'static str, usize)]) -> Self {
        Answers { rest: titles(1), edges: counts.iter().map(|(edge, n)| (*edge, titles(*n))).collect() }
    }

    /// `edge` answers the one note `A` twice; every other edge it once.
    fn twice(edge: &'static str) -> Self {
        Answers { rest: titles(1), edges: vec![(edge, vec!["A", "A"])] }
    }

    fn of(&self, edge: &str) -> &[&'static str] {
        self.edges.iter().find(|(named, _)| *named == edge).map_or(&self.rest, |(_, titles)| titles)
    }
}

/// A world whose every edge answers what `answers` says, a note per title:
/// its `Rank` its place from one, its `Counts` that place and ten, its
/// `Extra` a record whose `Owner` is the title lowered. A note's type is
/// `Note`, or `answered_as` where that is set (a module that answers a type
/// other than its edge's target). A write whose fields hold `"match-me"`
/// finds the note `found`.
pub(super) struct World {
    pub(super) answers: Answers,
    pub(super) answered_as: Option<&'static str>,
    pub(super) calls: Vec<(String, Data)>,
    /// What each note leaves out, by title: a field's path
    /// (`Extra.Inner.Name`), the last name of it left out.
    pub(super) gaps: Vec<(&'static str, &'static str)>,
    /// What an edge answers off one record, by the record's id, before
    /// `answers`: (edge, record id, titles).
    pub(super) off: Vec<(&'static str, &'static str, Vec<&'static str>)>,
}

impl World {
    fn new(answers: Answers) -> Self {
        World { answers, answered_as: None, calls: Vec::new(), gaps: Vec::new(), off: Vec::new() }
    }
}

/// A note's data, its title `title` and its place `place` from one: a
/// field held in a field is lowered title text (`Extra.Owner` "a",
/// `Extra.Inner.Name` "na"), its last name's first letter before it.
fn note_data(title: &str, place: usize, gaps: &[(&str, &str)]) -> Data {
    let low = title.to_lowercase();
    let mut data = Data::map([
        ("Title", Data::text(title)),
        ("Rank", Data::Number(place as f64)),
        ("Counts", Data::List(vec![Data::Number(place as f64), Data::Number(10.0)])),
        ("Nick", Data::text(format!("{title}!"))),
        (
            "Extra",
            Data::map([
                ("Owner", Data::text(low.clone())),
                ("Pet", Data::text(format!("p{low}"))),
                ("Inner", Data::map([("Name", Data::text(format!("n{low}"))), ("Tag", Data::text(format!("t{low}")))])),
                ("Hollow", Data::map([("Name", Data::text(format!("h{low}")))])),
            ]),
        ),
        ("Spare", Data::map([("Owner", Data::text(format!("s{low}")))])),
    ]);
    for (_, path) in gaps.iter().filter(|(gap, _)| *gap == title) {
        let names: Vec<&str> = path.split('.').collect();
        let (last, within) = names.split_last().unwrap();
        let mut at = &mut data;
        for name in within {
            let Data::Map(fields) = at else { panic!("{path}") };
            at = fields.iter_mut().find(|(key, _)| key == name).map(|(_, value)| value).unwrap_or_else(|| panic!("{path}"));
        }
        let Data::Map(fields) = at else { panic!("{path}") };
        fields.retain(|(key, _)| key != last);
    }
    data
}

fn written_record(id: &str, fields: Data) -> Data {
    Data::map([("adapterType", Data::text("world")), ("externalId", Data::text(id)), ("recordType", Data::text("Note")), ("data", fields)])
}

impl Adapters for World {
    fn resolve(&mut self, request: AdapterRequest) -> HostFuture<AdapterInstance> {
        assert_eq!(request.adapter_type, "world");
        ready(Ok(AdapterInstance { id: "w".into(), methods: ["createRecord", "updateRecord", "resolveEntity", "getRelated", "getFieldValue", "describe"].map(String::from).to_vec() }))
    }

    fn call(&mut self, call: AdapterCall) -> HostFuture<AdapterReply> {
        self.calls.push((call.method.clone(), call.args.clone()));
        ready(Ok(match call.method.as_str() {
            "getRelated" => {
                let edge = call.args.get("fieldId").and_then(Data::as_text).unwrap_or_default().to_string();
                let from = call.args.get("position").and_then(|p| p.get("identity")).and_then(|i| i.get("recordId")).and_then(Data::as_text).unwrap_or_default().to_string();
                let record_type = self.answered_as.unwrap_or("Note");
                let answered = self.off.iter().find(|(e, id, _)| *e == edge && *id == from).map_or_else(|| self.answers.of(&edge), |(_, _, titles)| titles.as_slice());
                AdapterReply::ok(Data::List(
                    answered
                        .iter()
                        .enumerate()
                        .map(|(i, title)| {
                            let data = note_data(title, i + 1, &self.gaps);
                            Data::map([(
                                "position",
                                Data::map([("recordType", Data::text(record_type)), ("identity", Data::map([("kind", Data::text("stable")), ("recordId", Data::text(format!("note-{title}"))), ("data", data)]))]),
                            )])
                        })
                        .collect(),
                ))
            }
            "getFieldValue" => {
                let field = call.args.get("fieldId").and_then(Data::as_text).unwrap_or_default().to_string();
                let data = call.args.get("position").and_then(|p| p.get("identity")).and_then(|i| i.get("data")).cloned();
                AdapterReply::ok(data.and_then(|d| d.get(&field).cloned()).unwrap_or(Data::Null))
            }
            // `Data` takes any value as it is; `Tags` holds many; `Labels`
            // says nothing of a count.
            "describe" => AdapterReply::ok(Data::map([(
                "fields",
                Data::List(vec![
                    Data::map([("displayName", Data::text("Data")), ("kind", Data::text("json"))]),
                    Data::map([("displayName", Data::text("Title")), ("kind", Data::text("text"))]),
                    Data::map([("displayName", Data::text("Tags")), ("kind", Data::text("text")), ("cardinality", Data::text("many"))]),
                    Data::map([("displayName", Data::text("Labels")), ("kind", Data::text("text"))]),
                ]),
            )])),
            "resolveEntity" => {
                let found = Data::to_json(&call.args).to_string().contains("match-me");
                let candidates = if found { vec![written_record("found", Data::map([("Title", Data::text("match-me"))]))] } else { Vec::new() };
                AdapterReply::ok(Data::map([("candidates", Data::List(candidates))]))
            }
            "createRecord" => AdapterReply::ok(written_record("n1", call.args.get("fields").cloned().unwrap_or(Data::Null))),
            "updateRecord" => {
                let id = call.args.get("externalId").and_then(Data::as_text).unwrap_or_default().to_string();
                AdapterReply::ok(written_record(&id, call.args.get("fields").cloned().unwrap_or(Data::Null)))
            }
            other => AdapterReply::error("adapter_error", format!("the world does not answer {other}")),
        }))
    }
}

fn input(source: &str, holds: bool) -> RunInput {
    let event = Event::new("world", Data::map([("Name", Data::text("Dragon"))])).of_type("monster").about("Monster", "m1");
    RunInput::new(source, event, "2026-12-10T12:00:00.000Z").function("m").catalog(Catalog::from_json(&catalog_json(holds)).unwrap())
}

/// What a run of `lines` writes as `Data`, as JSON, or the run's failure.
fn ran_with(lines: &str, answers: Answers, holds: bool) -> Result<Json, String> {
    Ok(written(&source(lines), answers, holds)?.get("Data").cloned().unwrap_or(Json::Null))
}

/// The fields a run of `source` writes last, or its failure.
fn written(source: &str, answers: Answers, holds: bool) -> Result<Json, String> {
    written_by(source, World::new(answers), holds)
}

fn written_by(source: &str, mut world: World, holds: bool) -> Result<Json, String> {
    match block_on(run(&mut Hosts::new().adapters(&mut world), &input(source, holds))).unwrap() {
        Outcome::Finished(_) => {}
        Outcome::Failed(failure) => return Err(failure.message),
        other => panic!("not finished: {other:?}\n{source}"),
    }
    let (_, args) = world.calls.iter().rev().find(|(method, _)| method == "createRecord").unwrap_or_else(|| panic!("nothing written: {:?}", world.calls));
    Ok(args.get("fields").map_or(Json::Null, Data::to_json))
}

/// The run's failure where `from-[:edge]->` answered `n` records off the
/// record `id`.
fn failed_off(from: &str, id: &str, edge: &str, n: usize) -> Result<Json, String> {
    Err(count_failure(from, id, edge, n))
}

fn count_failure(from: &str, id: &str, edge: &str, n: usize) -> String {
    let one = edge == "Den" || edge == "Site" || (from, edge) == ("Note", "Lair");
    let held = if one { "exactly one record" } else { "one record or none" };
    match n {
        0 => format!("'{from}-[:{edge}]->' answered no record for the {from} '{id}' in module 'world', and the module declares the edge holds {held}. The module declares the edge is never empty, so its declaration or its data is wrong."),
        n => format!("'{from}-[:{edge}]->' answered {n} records for the {from} '{id}' in module 'world', and the module declares the edge holds {held}. The module's declaration or its data is wrong: a walk over this edge cannot be read as many."),
    }
}

/// Off the event's monster.
fn failed(edge: &str, n: usize) -> Result<Json, String> {
    failed_off("Monster", "m1", edge, n)
}

fn ok(value: Json) -> Result<Json, String> {
    Ok(value)
}

/// What a row expects: the type of `v`, and the run's value for each world.
type Row = (&'static str, Option<&'static str>, Vec<(Answers, Result<Json, String>)>);

/// A row whose every edge answers no record, one and two.
fn row(lines: &'static str, ty: Option<&'static str>, values: [Result<Json, String>; 3]) -> Row {
    (lines, ty, values.into_iter().enumerate().map(|(n, value)| (Answers::all(n), value)).collect())
}

/// A row whose `edges` answer no record, one and two, and every other edge one.
fn varying(lines: &'static str, ty: Option<&'static str>, edges: &[&'static str], values: [Result<Json, String>; 3]) -> Row {
    (lines, ty, values.into_iter().enumerate().map(|(n, value)| (Answers::each(&edges.iter().map(|e| (*e, n)).collect::<Vec<_>>()), value)).collect())
}

fn refused(code: &str) -> [Result<Json, String>; 3] {
    std::array::from_fn(|_| Err(format!("refused {code}")))
}

fn rows() -> Vec<Row> {
    vec![
        // A walk read in place, over each count.
        row("  v = monster-[:Lair]->.Title\n", Some("text[]"), [ok(json!([])), ok(json!(["A"])), ok(json!(["A", "B"]))]),
        row("  v = monster-[:Home]->?.Title\n", Some("text | null"), [ok(Json::Null), ok(json!("A")), failed("Home", 2)]),
        row("  v = monster-[:Den]->.Title\n", Some("text"), [failed("Den", 0), ok(json!("A")), failed("Den", 2)]),
        // `?.` over many: the list (it is never absent).
        row("  v = monster-[:Lair]->?.Title\n", Some("text[]"), [ok(json!([])), ok(json!(["A"])), ok(json!(["A", "B"]))]),
        // Through a name bound to the walk.
        row("  s = monster-[:Lair]->\n  v = s.Title\n", Some("text[]"), [ok(json!([])), ok(json!(["A"])), ok(json!(["A", "B"]))]),
        row("  s = monster-[:Home]->\n  v = s?.Title\n", Some("text | null"), [ok(Json::Null), ok(json!("A")), failed("Home", 2)]),
        row("  s = monster-[:Den]->\n  v = s.Title\n", Some("text"), [failed("Den", 0), ok(json!("A")), failed("Den", 2)]),
        // A name bound to the read, and a second name for it.
        row("  t = monster-[:Lair]->.Title\n  v = t\n", Some("text[]"), [ok(json!([])), ok(json!(["A"])), ok(json!(["A", "B"]))]),
        // The records themselves, counted.
        row("  v = count(monster-[:Lair]->)\n", Some("number"), [ok(json!(0.0)), ok(json!(1.0)), ok(json!(2.0))]),
        row("  v = count(monster-[:Home]->)\n", Some("number"), [ok(json!(0.0)), ok(json!(1.0)), failed("Home", 2)]),
        row("  v = exists(monster-[:Home]->)\n", Some("boolean"), [ok(json!(false)), ok(json!(true)), failed("Home", 2)]),
        // A text part, where the check takes it.
        row("  v = \"${monster-[:Home]->?.Title}\"\n", Some("text"), [ok(json!("")), ok(json!("A")), failed("Home", 2)]),
        row("  v = \"${monster-[:Den]->.Title}\"\n", Some("text"), [failed("Den", 0), ok(json!("A")), failed("Den", 2)]),
        row("  v = \"${monster-[:Lair]->.Title}\"\n", Some("text"), refused("MOV_TEXT_PART_LIST")),
        // An argument.
        row("  v = count(monster-[:Lair]->.Title)\n", Some("number"), [ok(json!(0.0)), ok(json!(1.0)), ok(json!(2.0))]),
        row("  v = List.includes(monster-[:Lair]->.Title, \"A\")\n", Some("boolean"), [ok(json!(false)), ok(json!(true)), ok(json!(true))]),
        row("  v = Text.join(monster-[n:Lair ORDER BY n.Title]->.Title, \",\")\n", Some("text"), [ok(json!("")), ok(json!("A")), ok(json!("A,B"))]),
        row("  v = map(monster-[n:Lair ORDER BY n.Title]->.Title, (x) => Text.upper(x))\n", Some("text[]"), [ok(json!([])), ok(json!(["A"])), ok(json!(["A", "B"]))]),
        row("  v = Text.upper(monster-[:Den]->.Title)\n", Some("text"), [failed("Den", 0), ok(json!("A")), failed("Den", 2)]),
        row("  v = Text.upper(monster-[:Lair]->.Title)\n", Some("text"), refused("MOV_BUILTIN_ARG_TYPE")),
        // A comparison.
        row("  v = monster-[:Den]->.Title == \"A\"\n", Some("boolean"), [failed("Den", 0), ok(json!(true)), failed("Den", 2)]),
        row("  v = monster-[:Home]->?.Title == \"A\"\n", Some("boolean"), [ok(json!(false)), ok(json!(true)), failed("Home", 2)]),
        row("  v = monster-[:Lair]->.Title == \"A\"\n", Some("boolean"), refused("MOV_COMPARE_TYPE_MISMATCH")),
        // Refused: a list is never absent. (Before: false, false, false.)
        row("  v = monster-[:Lair]->.Title == null\n", Some("boolean"), refused("MOV_LIST_NEVER_ABSENT")),
        row("  v = count(monster-[:Lair]->.Title) == 0\n", Some("boolean"), [ok(json!(true)), ok(json!(false)), ok(json!(false))]),
        // Two lists are compared member by member.
        row("  v = monster-[:Lair]->.Title == monster-[:Lair]->.Title\n", Some("boolean"), [ok(json!(true)), ok(json!(true)), ok(json!(true))]),
        // A fallback after a list is never taken (a list is never absent): refused.
        // (Before: the list, [], ["A"], ["A", "B"].)
        row("  v = coalesce(monster-[:Lair]->.Title, \"unknown\")\n", None, refused("MOV_LIST_NEVER_ABSENT")),
        row("  v = monster-[:Lair]->.Title ?? \"x\"\n", None, refused("MOV_LIST_NEVER_ABSENT")),
        row("  v = coalesce(monster-[:Home]->?.Title, \"unknown\")\n", Some("text"), [ok(json!("unknown")), ok(json!("A")), failed("Home", 2)]),
        row("  v = monster-[:Home]->?.Title ?? \"x\"\n", Some("text"), [ok(json!("x")), ok(json!("A")), failed("Home", 2)]),
        // A value that may be absent or a list (`flag ? walk : null`, the flag
        // true): the check keeps its fallback and its null test, and the
        // run's list arm is the list, even empty: the fallback is never taken
        // and the test is false, for no record too (under 0.16 the read was
        // absent for none: the fallback, and true).
        row("  c = monster.Name != \"\" ? monster-[:Lair]->.Title : null\n  v = coalesce(c, [\"none\"])\n", Some("text[]"), [ok(json!([])), ok(json!(["A"])), ok(json!(["A", "B"]))]),
        row("  c = monster.Name != \"\" ? monster-[:Lair]->.Title : null\n  v = c ?? [\"none\"]\n", Some("text[]"), [ok(json!([])), ok(json!(["A"])), ok(json!(["A", "B"]))]),
        row("  c = monster.Name != \"\" ? monster-[:Lair]->.Title : null\n  v = c == null\n", Some("boolean"), [ok(json!(false)), ok(json!(false)), ok(json!(false))]),
        row("  c = monster.Name != \"\" ? monster-[:Lair]->.Title : null\n  v = c != null\n", Some("boolean"), [ok(json!(true)), ok(json!(true)), ok(json!(true))]),
        // A condition's arm.
        row("  v = monster-[:Den]->.Title == \"A\" ? \"yes\" : \"no\"\n", Some("text"), [failed("Den", 0), ok(json!("yes")), failed("Den", 2)]),
        // A block's head, bound: once per record.
        row("  v = monster-[n:Lair]-> { return n.Title }\n", Some("text[]"), [ok(json!([])), ok(json!(["A"])), ok(json!(["A", "B"]))]),
        row("  v = monster-[n:Home]-> { return n.Title }\n", Some("text[]"), [ok(json!([])), ok(json!(["A"])), failed("Home", 2)]),
        row("  v = monster-[n:Den]-> { return n.Title }\n", Some("text[]"), [failed("Den", 0), ok(json!(["A"])), failed("Den", 2)]),
        // Two hops: one then many is many, in the second hop's order; one
        // then one is one.
        row("  v = monster-[:Den]->-[:Team]->.Title\n", Some("text[]"), [failed("Den", 0), ok(json!(["A"])), failed("Den", 2)]),
        row("  v = monster-[:Den]->-[:Site]->.Title\n", Some("text"), [failed("Den", 0), ok(json!("A")), failed("Den", 2)]),
        // On from an edge that may hold none, in place: many (no home has no
        // team).
        row("  v = monster-[:Home]->-[:Team]->.Title\n", Some("text[]"), [ok(json!([])), ok(json!(["A"])), failed("Home", 2)]),
        // `Site` off each of two lair notes answers two records: the first
        // start record already fails.
        row("  v = monster-[:Lair]->-[:Site]->.Title\n", Some("text[]"), [ok(json!([])), ok(json!(["A"])), failed_off("Note", "note-A", "Site", 2)]),
        // The forms the checker's fixes print, unasked: each member written
        // as text over the read off one record, over one that may be absent
        // (an empty list for none), and over the records of many.
        row("  v = Text.join(map(monster-[h:Den]->.Counts, (x) => Number.toText(x)), \",\")\n", Some("text"), [failed("Den", 0), ok(json!("1,10")), failed("Den", 2)]),
        row("  v = Text.join(map(monster-[h:Home]->?.Counts ?? [], (x) => Number.toText(x)), \",\")\n", Some("text"), [ok(json!("")), ok(json!("1,10")), failed("Home", 2)]),
        row("  v = Text.join(map(monster-[h:Lair ORDER BY h.Title]->, (h) => Number.toText(h.Rank)), \",\")\n", Some("text"), [ok(json!("")), ok(json!("1")), ok(json!("1,2"))]),
        row("  ranks = monster-[h:Lair ORDER BY h.Title]->.Rank\n  v = Text.join(map(ranks, (x) => Number.toText(x)), \",\")\n", Some("text"), [ok(json!("")), ok(json!("1")), ok(json!("1,2"))]),
        // A WHERE on an edge that holds exactly one: one or none, and none
        // kept is no failure.
        row("  v = monster-[n:Den WHERE n.Title == \"B\"]->?.Title\n", Some("text | null"), [ok(Json::Null), ok(Json::Null), failed("Den", 2)]),
    ]
}

/// A field of a record held in a field (`Extra.Owner`), read off a walk:
/// what the walk is, of the inner field.
fn deep_rows() -> Vec<Row> {
    vec![
        row("  v = monster-[:Lair]->.Extra.Owner\n", Some("text[]"), [ok(json!([])), ok(json!(["a"])), ok(json!(["a", "b"]))]),
        row("  v = monster-[:Den]->.Extra.Owner\n", Some("text"), [failed("Den", 0), ok(json!("a")), failed("Den", 2)]),
        row("  v = monster-[:Home]->.Extra.Owner\n", Some("text"), refused("MOV_ABSENT_REQUIRED")),
        // `?.` before a deep read does not parse; the name tested first is
        // the form the checker takes.
        row("  v = monster-[:Home]->?.Extra.Owner\n", None, refused("MOV_EXPR_PARSE")),
        row("  s = monster-[:Home]->\n  if (s == null) { fail(\"no home\") }\n  v = s.Extra.Owner\n", Some("text"), [Err("no home".into()), ok(json!("a")), failed("Home", 2)]),
        row("  v = monster-[:Den]->-[:Site]->.Extra.Owner\n", Some("text"), [failed("Den", 0), ok(json!("a")), failed("Den", 2)]),
        row("  s = monster-[:Lair]->\n  v = s.Extra.Owner\n", Some("text[]"), [ok(json!([])), ok(json!(["a"])), ok(json!(["a", "b"]))]),
        row("  v = monster-[n:Lair]-> { return n.Extra.Owner }\n", Some("text[]"), [ok(json!([])), ok(json!(["a"])), ok(json!(["a", "b"]))]),
        row("  v = monster-[:Lair]->-[:Team]->.Extra.Owner\n", Some("text[]"), [ok(json!([])), ok(json!(["a"])), ok(json!(["a", "b", "a", "b"]))]),
    ]
}

/// Walks whose edges answer different counts: each cell names what each
/// edge answers (an edge not named answers one note).
fn mixed_rows() -> Vec<Row> {
    let each = |counts: &[(&'static str, usize)]| Answers::each(counts);
    vec![
        // One or none, then exactly one: one or none.
        (
            "  v = monster-[:Home]->-[:Site]->?.Title\n",
            Some("text | null"),
            vec![
                (each(&[("Home", 0), ("Site", 2)]), ok(Json::Null)),
                (each(&[("Home", 1), ("Site", 0)]), failed_off("Note", "note-A", "Site", 0)),
                (each(&[("Home", 1), ("Site", 1)]), ok(json!("A"))),
                (each(&[("Home", 1), ("Site", 2)]), failed_off("Note", "note-A", "Site", 2)),
                (each(&[("Home", 2), ("Site", 1)]), failed("Home", 2)),
            ],
        ),
        // Exactly one, then many: many, in the second hop's order.
        (
            "  v = monster-[:Den]->-[:Team]->.Title\n",
            Some("text[]"),
            vec![(each(&[("Den", 1), ("Team", 0)]), ok(json!([]))), (each(&[("Den", 1), ("Team", 2)]), ok(json!(["A", "B"]))), (each(&[("Den", 0), ("Team", 2)]), failed("Den", 0))],
        ),
        // Many, then exactly one: many start records, each held to the
        // count; the walk is still many.
        (
            "  v = monster-[:Lair]->-[:Site]->.Title\n",
            Some("text[]"),
            vec![
                (each(&[("Lair", 0), ("Site", 2)]), ok(json!([]))),
                (each(&[("Lair", 2), ("Site", 1)]), ok(json!(["A", "A"]))),
                (each(&[("Lair", 2), ("Site", 0)]), failed_off("Note", "note-A", "Site", 0)),
                (each(&[("Lair", 2), ("Site", 2)]), failed_off("Note", "note-A", "Site", 2)),
            ],
        ),
        // Many, then one or none: none off each is no failure.
        (
            "  v = monster-[:Lair]->-[:Spot]->.Title\n",
            Some("text[]"),
            vec![(each(&[("Lair", 2), ("Spot", 0)]), ok(json!([]))), (each(&[("Lair", 2), ("Spot", 1)]), ok(json!(["A", "A"]))), (each(&[("Lair", 2), ("Spot", 2)]), failed_off("Note", "note-A", "Spot", 2))],
        ),
        // On in place from an edge that may hold none: no home is an empty
        // list, not absent.
        (
            "  v = monster-[:Home]->-[:Team]->.Title\n",
            Some("text[]"),
            vec![(each(&[("Home", 0), ("Team", 2)]), ok(json!([]))), (each(&[("Home", 1), ("Team", 2)]), ok(json!(["A", "B"])))],
        ),
        // A LIMIT in the brackets of an edge that holds exactly one (it
        // takes an ORDER BY): one or none, and none answered is no failure;
        // two answered still fail (this module does not honour the pushed
        // limit, so it answers both).
        (
            "  v = monster-[n:Den ORDER BY n.Title LIMIT 1]->?.Title\n",
            Some("text | null"),
            vec![(each(&[("Den", 0)]), ok(Json::Null)), (each(&[("Den", 1)]), ok(json!("A"))), (each(&[("Den", 2)]), failed("Den", 2))],
        ),
        // A WHERE there: the same.
        (
            "  v = monster-[n:Den WHERE n.Title == \"A\"]->?.Title\n",
            Some("text | null"),
            vec![(each(&[("Den", 0)]), ok(Json::Null)), (each(&[("Den", 1)]), ok(json!("A"))), (each(&[("Den", 2)]), failed("Den", 2))],
        ),
        // A polymorphic edge declares no count the checker reads: many, and
        // two answered are no failure.
        (
            "  d = monster-[:Den]->\n  v = d-[:Any]->.Title\n",
            Some("text[]"),
            vec![(each(&[("Any", 0)]), ok(json!([]))), (each(&[("Any", 1)]), ok(json!(["A"]))), (each(&[("Any", 2)]), ok(json!(["A", "B"])))],
        ),
        // A walk in a closure's body, off each record the closure is handed.
        (
            "  v = map(monster-[n:Lair ORDER BY n.Title]->, (x) => x-[:Site]->.Title)\n",
            Some("text[]"),
            vec![(each(&[("Lair", 2), ("Site", 1)]), ok(json!(["A", "A"]))), (each(&[("Lair", 2), ("Site", 0)]), failed_off("Note", "note-A", "Site", 0)), (each(&[("Lair", 2), ("Site", 2)]), failed_off("Note", "note-A", "Site", 2))],
        ),
        (
            "  xs = monster-[n:Lair ORDER BY n.Title]->\n  v = map(xs, (x) => x-[:Spot]->?.Title)\n",
            Some("(text | null)[]"),
            vec![(each(&[("Lair", 2), ("Spot", 0)]), ok(json!([null, null]))), (each(&[("Lair", 2), ("Spot", 1)]), ok(json!(["A", "A"]))), (each(&[("Lair", 1), ("Spot", 2)]), failed_off("Note", "note-A", "Spot", 2))],
        ),
        // A walk off a hop's alias, read in the hop's brackets.
        (
            "  v = monster-[n:Lair WHERE n-[:Site]->.Title == \"A\"]->.Title\n",
            Some("text[]"),
            vec![(each(&[("Lair", 2), ("Site", 1)]), ok(json!(["A", "B"]))), (each(&[("Lair", 2), ("Site", 0)]), failed_off("Note", "note-A", "Site", 0)), (each(&[("Lair", 2), ("Site", 2)]), failed_off("Note", "note-A", "Site", 2))],
        ),
        // One note answered twice on an edge that holds one counts as two.
        ("  v = monster-[:Den]->.Title\n", Some("text"), vec![(Answers::twice("Den"), failed("Den", 2))]),
        ("  v = monster-[:Home]->?.Title\n", Some("text | null"), vec![(Answers::twice("Home"), failed("Home", 2))]),
    ]
}

/// The record before a write (`-[:@old]->`) holds one record or none, as an
/// edge declared so does: none after a create, the record as it stood after
/// an update. Each row: what it reads after a create, then after an update.
fn old_rows() -> Vec<Row> {
    let created = "  h = write game-[:notes]-> { Title: \"x\" }\n";
    let updated = "  h0 = write game-[:notes]-> { Title: \"x\" }\n  h = write h0 { Title: \"y\" }\n";
    let both = |read: &'static str, ty: Option<&'static str>, after_create: Result<Json, String>, after_update: Result<Json, String>| -> [Row; 2] {
        let lines = |pre: &str| -> &'static str { Box::leak(format!("{pre}{read}").into_boxed_str()) };
        [(lines(created), ty, vec![(Answers::all(1), after_create)]), (lines(updated), ty, vec![(Answers::all(1), after_update)])]
    };
    let refused = |code: &str| Err(format!("refused {code}"));
    [
        both("  v = h-[:@old]->?.Title\n", Some("text | null"), ok(Json::Null), ok(json!("x"))),
        both("  v = h-[:@old]->.Title\n", Some("text"), refused("MOV_ABSENT_REQUIRED"), refused("MOV_ABSENT_REQUIRED")),
        both("  v = h-[:@old]->?.Title ?? \"none\"\n", Some("text"), ok(json!("none")), ok(json!("x"))),
        both("  v = \"${h-[:@old]->?.Title}\"\n", Some("text"), ok(json!("")), ok(json!("x"))),
        both("  v = h-[:@old]->?.Title == \"x\"\n", Some("boolean"), ok(json!(false)), ok(json!(true))),
        both("  s = h-[:@old]->\n  v = s?.Title\n", Some("text | null"), ok(Json::Null), ok(json!("x"))),
        both("  s = h-[:@old]->\n  v = s.Title\n", Some("text"), refused("MOV_ABSENT_REQUIRED"), refused("MOV_ABSENT_REQUIRED")),
        both("  s = h-[:@old]->\n  if (s == null) { fail(\"created\") }\n  v = s.Title\n", Some("text"), Err("created".into()), ok(json!("x"))),
        both("  v = count(h-[:@old]->)\n", Some("number"), ok(json!(0.0)), ok(json!(1.0))),
        both("  v = exists(h-[:@old]->)\n", Some("boolean"), ok(json!(false)), ok(json!(true))),
        // Picked, as over an edge declared to hold one or none: the record
        // itself, so each answers as the walk does.
        both("  v = only(h-[:@old]->)?.Title\n", Some("text | null"), ok(Json::Null), ok(json!("x"))),
        both("  v = first(h-[:@old]->)?.Title\n", Some("text | null"), ok(Json::Null), ok(json!("x"))),
        both("  v = List.last(h-[:@old]->)?.Title\n", Some("text | null"), ok(Json::Null), ok(json!("x"))),
        // A WHERE in its brackets keeps it one or none.
        both("  v = h-[n:@old WHERE n.Title == \"x\"]->?.Title\n", Some("text | null"), ok(Json::Null), ok(json!("x"))),
        both("  v = h-[n:@old WHERE n.Title == \"z\"]->?.Title\n", Some("text | null"), ok(Json::Null), ok(Json::Null)),
        // A block over it runs once or not at all.
        both("  v = h-[n:@old]-> { return n.Title }\n", Some("text[]"), ok(json!([])), ok(json!(["x"]))),
        // A list's treatments refuse it as one value.
        both("  v = map(h-[:@old]->, (n) => n.Title)\n", None, refused("MOV_COLLECTION_OP_NOT_A_COLLECTION"), refused("MOV_COLLECTION_OP_NOT_A_COLLECTION")),
        both("  v = [...h-[:@old]->?.Title]\n", Some("[...?[]]"), refused("MOV_ABSENT_REQUIRED"), refused("MOV_ABSENT_REQUIRED")),
        // A pick by position off it has no position to pick: refused.
        both("  s = h-[:@old]->\n  v = s[0]\n", Some("Note | null"), refused("MOV_AT_RECORD_KEY"), refused("MOV_AT_RECORD_KEY")),
        // On past it, the walk is counted by the edges after it: `Site`
        // holds exactly one, so one or none in all; `Team` many.
        both("  v = h-[:@old]->-[:Site]->?.Title\n", Some("text | null"), ok(Json::Null), ok(json!("A"))),
        both("  v = h-[:@old]->-[:Team]->.Title\n", Some("text[]"), ok(json!([])), ok(json!(["A"]))),
        // The handbook's forms: tested, then read; compared with the handle.
        both("  was = h-[:@old]->\n  v = was != null && was.Title != h.Title\n", Some("boolean"), ok(json!(false)), ok(json!(true))),
        both("  v = h-[:@old]-> == h\n", Some("boolean"), ok(json!(false)), ok(json!(false))),
    ]
    .into_iter()
    .flatten()
    .chain([(
        // Two updates: the record before the first of them, a chain of two.
        "  h0 = write game-[:notes]-> { Title: \"x\" }\n  h1 = write h0 { Title: \"y\" }\n  h = write h1 { Title: \"z\" }\n  v = [h-[:@old]->?.Title, h-[:@old]->-[:@old]->?.Title]\n",
        Some("[text | null, text | null]"),
        vec![(Answers::all(1), ok(json!(["y", "x"])))],
    )])
    .collect()
}

/// `-[:@old]->` read as the checker types it: one record or none.
#[test]
fn the_record_before_a_write_is_read_as_the_checker_types_it() {
    let wrong = disagreements(old_rows());
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

/// A field that holds a list, read off a walk over many: a list of the
/// lists, one per record, so `count` counts records (0.16 flattened them:
/// two for one lair).
fn list_field_rows() -> Vec<Row> {
    vec![
        row("  v = monster-[:Lair]->.Counts\n", Some("number[][]"), [ok(json!([])), ok(json!([[1.0, 10.0]])), ok(json!([[1.0, 10.0], [2.0, 10.0]]))]),
        row("  v = count(monster-[:Lair]->.Counts)\n", Some("number"), [ok(json!(0.0)), ok(json!(1.0)), ok(json!(2.0))]),
        row("  v = monster-[:Den]->.Counts\n", Some("number[]"), [failed("Den", 0), ok(json!([1.0, 10.0])), failed("Den", 2)]),
        row("  v = count(monster-[:Den]->.Counts)\n", Some("number"), [failed("Den", 0), ok(json!(2.0)), failed("Den", 2)]),
    ]
}

/// A walk read spread into a list (`[...walk.F]`): the one place the run
/// still reads the `many` mark a name bound to a walk read carries.
fn spread_rows() -> Vec<Row> {
    vec![
        row("  v = [...monster-[:Lair]->.Title]\n", Some("text[]"), [ok(json!([])), ok(json!(["A"])), ok(json!(["A", "B"]))]),
        row("  t = monster-[:Lair]->.Title\n  v = [...t]\n", Some("text[]"), [ok(json!([])), ok(json!(["A"])), ok(json!(["A", "B"]))]),
        row("  v = [...monster-[:Den]->.Counts]\n", Some("number[]"), [failed("Den", 0), ok(json!([1.0, 10.0])), failed("Den", 2)]),
        // The mark a name bound to a walk read carries, carried on by a
        // second name, never changes what the list holds: none, one or two
        // members, a list field's lists kept whole (never flattened), and
        // beside a member written out.
        row("  t = monster-[:Lair]->.Title\n  u = t\n  v = [...u]\n", Some("text[]"), [ok(json!([])), ok(json!(["A"])), ok(json!(["A", "B"]))]),
        row("  t = monster-[:Lair]->.Title\n  v = [...t, ...t]\n", Some("text[]"), [ok(json!([])), ok(json!(["A", "A"])), ok(json!(["A", "B", "A", "B"]))]),
        row("  t = monster-[:Lair]->.Counts\n  v = [...t]\n", Some("number[][]"), [ok(json!([])), ok(json!([[1.0, 10.0]])), ok(json!([[1.0, 10.0], [2.0, 10.0]]))]),
        row("  t = monster-[:Den]->.Counts\n  v = [...t]\n", Some("[...number[]]"), [failed("Den", 0), ok(json!([1.0, 10.0])), failed("Den", 2)]),
        row("  t = monster-[:Lair]->.Title\n  v = [\"x\", ...t]\n", Some("text[]"), [ok(json!(["x"])), ok(json!(["x", "A"])), ok(json!(["x", "A", "B"]))]),
        // One value spread is refused by the check, so the mark (which
        // would read it as a list of one) never decides a checked value.
        row("  v = [...monster-[:Den]->.Title]\n", Some("[...?[]]"), refused("MOV_LIST_SPREAD_NOT_A_LIST")),
        row("  v = [...monster-[:Home]->?.Title]\n", Some("[...?[]]"), refused("MOV_ABSENT_REQUIRED")),
    ]
}

#[test]
fn a_walk_read_spread_into_a_list() {
    let wrong = disagreements(spread_rows());
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
    // A park saves the mark beside the value: the resumed spread holds the
    // same list.
    let titles = |t: &[&'static str]| Answers { rest: t.to_vec(), edges: Vec::new() };
    let spread = "  t = monster-[:Lair]->.Title\n  await sleep(1h)\n  v = [...t]\n";
    assert_eq!([&[][..], &["A"], &["A", "B"]].map(|before| parked_and_resumed(spread, titles(before), titles(&["X"]))), [ok(json!([])), ok(json!(["A"])), ok(json!(["A", "B"]))]);
}

/// A list field read off a walk over many is a list of lists.
#[test]
fn a_list_field_read_off_a_walk_over_many_is_a_list_of_lists() {
    let wrong = disagreements(list_field_rows());
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

/// Mixed counts, cell by cell.
#[test]
fn a_walk_over_edges_that_answer_different_counts() {
    let wrong = disagreements(mixed_rows());
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

/// A backwards hop holds many, whatever the edge declares: the checker
/// types it a list, and the engine neither counts nor holds the hop to the
/// count (this host's modules cannot walk an edge backwards, so the run
/// stops before the hop: the count is pinned on the engine's own reading).
#[test]
fn a_backwards_hop_over_a_counted_edge_is_many_and_not_held_to_the_count() {
    assert_eq!(typed("  v = monster<-[:Den]-.Title\n").as_deref(), Some("text[]"));
    let schema = movement_parser::catalog::types::InstanceSchema::clone(
        &CatalogSnapshot::load(&catalog_json(true)).unwrap().adapters.get("world").unwrap().schemas.get("").unwrap().clone(),
    );
    let crate::traverse::Probe::Walk(steps) = crate::traverse::head_probe("m", "<-[:Den]-", &[]).unwrap() else { panic!("a walk") };
    let movement_parser::lowering::expression::TraversalStep::Edge(step) = &steps[0] else { panic!("an edge") };
    assert_eq!(crate::edge_count::walk_holds(Some(&schema), Some("Monster"), &steps), crate::edge_count::WalkHolds::Many);
    // What `enforce` holds a hop to: nothing, for any number answered.
    assert_eq!(crate::edge_count::declared(Some(&schema), Some("Monster"), step), None);
}

/// An ordered hop, then a hop over an edge that holds one or none, picked
/// with `first` and `last`: the records in the ordered hop's order, a start
/// with no record at the second hop dropped and the rest kept in order.
/// The lair notes answer A, B, C (ranks 1 to 3), ordered by rank down: C,
/// B, A; off C `Spot` holds none, off B `Y`, off A `X`.
#[test]
fn an_ordered_hop_then_a_hop_that_holds_one_or_none_is_picked_in_its_order() {
    let off = |spots: [Vec<&'static str>; 3]| {
        let [a, b, c] = spots;
        World { off: vec![("Spot", "note-A", a), ("Spot", "note-B", b), ("Spot", "note-C", c)], ..World::new(Answers::each(&[("Lair", 3)])) }
    };
    let ran = |lines: &str, world: World| as_row(written_by(&source(lines), world, true).map(|f| f.get("Data").cloned().unwrap_or(Json::Null)));
    let walk = "monster-[a:Lair ORDER BY a.Rank DESC]->-[:Spot]->";
    let some = || off([vec!["X"], vec!["Y"], vec![]]);
    let none = || off([vec![], vec![], vec![]]);
    let rows: [(String, &str, Result<Json, String>, Result<Json, String>); 3] = [
        (format!("  v = {walk}.Title\n"), "text[]", ok(json!(["Y", "X"])), ok(json!([]))),
        (format!("  v = first({walk}.Title)\n"), "text | null", ok(json!("Y")), ok(Json::Null)),
        (format!("  v = List.last({walk}.Title)\n"), "text | null", ok(json!("X")), ok(Json::Null)),
    ];
    for (lines, ty, with_some, with_none) in rows {
        assert_eq!(typed(&lines).as_deref(), Some(ty), "{lines}");
        assert_eq!((ran(&lines, some()), ran(&lines, none())), (with_some, with_none), "{lines}");
    }
    // Two records off a start: the edge holds one or none, so the run fails.
    assert_eq!(ran(&format!("  v = first({walk}.Title)\n"), off([vec!["X"], vec!["Y", "Z"], vec![]])), failed_off("Note", "note-B", "Spot", 2));
}

/// A field of a record held in a field, read off a walk over each count.
#[test]
fn a_deep_read_off_a_walk_is_what_the_walk_is_of_the_inner_field() {
    let wrong = disagreements(deep_rows());
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

/// A row whose world answers `n` notes, each leaving out what `gaps` names.
type GapRow = (&'static str, Option<&'static str>, Vec<(usize, Vec<(&'static str, &'static str)>, Result<Json, String>)>);

/// A read whose member may be absent on some record, shallow and deep:
/// the deep read keeps a member absent where the shallow one does, and
/// both are typed so (`(text | null)[]` over many, `text | null` off one
/// record). A field that may be absent (`Nick`, `Extra.Pet`,
/// `Extra.Inner.Tag`), and a record held in a field that may be absent,
/// read on with `?.` (`Spare?.Owner`, `Extra.Hollow?.Name`), for none, one
/// and two records, the member missing on each.
fn gap_rows() -> Vec<GapRow> {
    let lair = |lines, ty, field: &'static str, a: Json, b: Json| -> GapRow {
        (
            lines,
            Some(ty),
            vec![
                (0, vec![], ok(json!([]))),
                (1, vec![], ok(json!([a.clone()]))),
                (1, vec![("A", field)], ok(json!([null]))),
                (2, vec![], ok(json!([a.clone(), b.clone()]))),
                (2, vec![("A", field)], ok(json!([null, b]))),
                (2, vec![("B", field)], ok(json!([a, null]))),
                (2, vec![("A", field), ("B", field)], ok(json!([null, null]))),
            ],
        )
    };
    let den = |lines, field: &'static str, a: Json| -> GapRow {
        (lines, Some("text | null"), vec![(0, vec![], failed("Den", 0)), (1, vec![], ok(a)), (1, vec![("A", field)], ok(Json::Null)), (2, vec![], failed("Den", 2))])
    };
    vec![
        // Shallow: the field may be absent.
        lair("  v = monster-[:Lair]->.Nick\n", "(text | null)[]", "Nick", json!("A!"), json!("B!")),
        lair("  v = monster-[n:Lair]-> { return n.Nick }\n", "(text | null)[]", "Nick", json!("A!"), json!("B!")),
        // Two levels: the inner field may be absent, or the held record.
        lair("  v = monster-[:Lair]->.Extra.Pet\n", "(text | null)[]", "Extra.Pet", json!("pa"), json!("pb")),
        lair("  v = monster-[:Lair]->.Spare?.Owner\n", "(text | null)[]", "Spare", json!("sa"), json!("sb")),
        lair("  s = monster-[:Lair]->\n  v = s.Spare?.Owner\n", "(text | null)[]", "Spare", json!("sa"), json!("sb")),
        lair("  v = monster-[n:Lair]-> { return n.Spare?.Owner }\n", "(text | null)[]", "Spare", json!("sa"), json!("sb")),
        // Three levels: absent at the last, or at the record between.
        lair("  v = monster-[:Lair]->.Extra.Inner.Tag\n", "(text | null)[]", "Extra.Inner.Tag", json!("ta"), json!("tb")),
        lair("  v = monster-[:Lair]->.Extra.Hollow?.Name\n", "(text | null)[]", "Extra.Hollow", json!("ha"), json!("hb")),
        // Off one record.
        den("  v = monster-[:Den]->.Nick\n", "Nick", json!("A!")),
        den("  v = monster-[:Den]->.Spare?.Owner\n", "Spare", json!("sa")),
        den("  v = monster-[:Den]->.Extra.Hollow?.Name\n", "Extra.Hollow", json!("ha")),
        den("  d = monster-[:Den]->\n  v = d.Spare?.Owner\n", "Spare", json!("sa")),
        // Through a record held that may be absent, `.` is refused.
        ("  v = monster-[:Lair]->.Spare.Owner\n", Some("text[]"), vec![(2, vec![], Err("refused MOV_ABSENT_REQUIRED".into()))]),
        ("  v = monster-[:Lair]->.Extra.Hollow.Name\n", Some("text[]"), vec![(2, vec![], Err("refused MOV_ABSENT_REQUIRED".into()))]),
        // Present on every record: the plain value, three levels deep.
        ("  v = monster-[:Lair]->.Extra.Inner.Name\n", Some("text[]"), vec![(0, vec![], ok(json!([]))), (1, vec![], ok(json!(["na"]))), (2, vec![], ok(json!(["na", "nb"])))]),
        ("  v = monster-[:Den]->.Extra.Inner.Name\n", Some("text"), vec![(1, vec![], ok(json!("na")))]),
    ]
}

/// A member absent on some record, read shallow and deep: the type and the
/// run's value agree.
#[test]
fn a_member_absent_on_a_record_is_read_deep_as_it_is_shallow() {
    let mut wrong = Vec::new();
    for (lines, ty, cells) in gap_rows() {
        let found_ty = typed(lines);
        let found: Vec<Result<Json, String>> = cells
            .iter()
            .map(|(n, gaps, _)| as_row(written_by(&source(lines), World { gaps: gaps.clone(), ..World::new(Answers::all(*n)) }, true).map(|f| f.get("Data").cloned().unwrap_or(Json::Null))))
            .collect();
        let wanted: Vec<Result<Json, String>> = cells.iter().map(|(_, _, value)| value.clone()).collect();
        if (found_ty.as_deref(), &found) != (ty, &wanted) {
            wrong.push(format!("{lines}  typed {found_ty:?} (wanted {ty:?})\n  ran {found:?}\n  wanted {wanted:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

/// A walk off each kind of record a name can hold one of, over an edge off
/// that record that holds exactly one (`Site`), one or none (`Spot`) and
/// many (`Team`). Only the walked edge's count varies; every other edge
/// answers one note. A record a walk reached, a pick, a block's variable, a
/// write's handle (a create, a find or create, an update in place) and a
/// match's are each one record, so the walk is counted by its edges.
fn start_rows() -> Vec<Row> {
    let handle_site = |lines| varying(lines, Some("text"), &["Site"], [failed_off("Note", "n1", "Site", 0), ok(json!("A")), failed_off("Note", "n1", "Site", 2)]);
    let handle_spot = |lines| varying(lines, Some("text | null"), &["Spot"], [ok(Json::Null), ok(json!("A")), failed_off("Note", "n1", "Spot", 2)]);
    let team = |lines| varying(lines, Some("text[]"), &["Team"], [ok(json!([])), ok(json!(["A"])), ok(json!(["A", "B"]))]);
    let landed = |id: &'static str, lines| varying(lines, Some("text"), &["Site"], [failed_off("Note", id, "Site", 0), ok(json!("A")), failed_off("Note", id, "Site", 2)]);
    let landed_spot = |id: &'static str, lines| varying(lines, Some("text | null"), &["Spot"], [ok(Json::Null), ok(json!("A")), failed_off("Note", id, "Spot", 2)]);
    vec![
        // A write's handle: a create.
        handle_site("  h = write game-[:notes]-> { Title: \"x\" }\n  v = h-[:Site]->.Title\n"),
        handle_spot("  h = write game-[:notes]-> { Title: \"x\" }\n  v = h-[:Spot]->?.Title\n"),
        team("  h = write game-[:notes]-> { Title: \"x\" }\n  v = h-[:Team]->.Title\n"),
        // A write that finds or creates (`unique by`): it creates here.
        handle_site("  h = write game-[:notes]-> { unique by (Title)\n Title: \"x\" }\n  v = h-[:Site]->.Title\n"),
        // An update of a handle in place, and of a record a walk landed on.
        handle_site("  h = write game-[:notes]-> { Title: \"x\" }\n  u = write h { Title: \"y\" }\n  v = u-[:Site]->.Title\n"),
        landed("note-A", "  d = monster-[:Den]->\n  u = write d { Title: \"y\" }\n  v = u-[:Site]->.Title\n"),
        // Picked off a handle, the one record the edge holds.
        varying("  h = write game-[:notes]-> { Title: \"x\" }\n  v = first(h-[:Site]->).Title\n", Some("text"), &["Site"], [failed_off("Note", "n1", "Site", 0), ok(json!("A")), failed_off("Note", "n1", "Site", 2)]),
        // A match that found its note, tested first.
        landed("found", "  f = match game-[:notes]-> { unique by (Title)\n Title: \"match-me\" }\n  if (f == null) { fail(\"no note\") }\n  v = f-[:Site]->.Title\n"),
        // A name bound to `only(…)` and to `first(…)`, tested first.
        landed("note-A", "  o = only(monster-[:Lair]->)\n  if (o == null) { fail(\"no lair\") }\n  v = o-[:Site]->.Title\n"),
        landed_spot("note-A", "  o = only(monster-[:Lair]->)\n  if (o == null) { fail(\"no lair\") }\n  v = o-[:Spot]->?.Title\n"),
        landed("note-A", "  o = first(monster-[n:Lair ORDER BY n.Title]->)\n  if (o == null) { fail(\"no lair\") }\n  v = o-[:Site]->.Title\n"),
        // A name bound to a walk that holds exactly one.
        landed("note-A", "  d = monster-[:Den]->\n  v = d-[:Site]->.Title\n"),
        team("  d = monster-[:Den]->\n  v = d-[:Team]->.Title\n"),
        // A block's variable: once per record, so the block's list of each.
        varying("  v = monster-[n:Den]-> { return n-[:Site]->.Title }\n", Some("text[]"), &["Site"], [failed_off("Note", "note-A", "Site", 0), ok(json!(["A"])), failed_off("Note", "note-A", "Site", 2)]),
        varying("  v = monster-[n:Lair]-> { return n-[:Spot]->?.Title }\n", Some("(text | null)[]"), &["Spot"], [ok(json!([null])), ok(json!(["A"])), failed_off("Note", "note-A", "Spot", 2)]),
    ]
}

/// A walk off a function's parameter typed as one record, and off a record
/// a function answered.
fn function_rows() -> Vec<(&'static str, &'static str, Option<&'static str>, [Result<Json, String>; 3])> {
    let site = [failed_off("Note", "note-A", "Site", 0), ok(json!("A")), failed_off("Note", "note-A", "Site", 2)];
    vec![
        ("function site(n: <game-[:notes]->>) {\n  return n-[:Site]->.Title\n}\n", "  v = site(monster-[:Den]->)\n", Some("text"), site.clone()),
        ("function den(x: <game-[:Monster]->>) {\n  return x-[:Den]->\n}\n", "  r = den(monster)\n  v = r-[:Site]->.Title\n", Some("text"), site),
    ]
}

/// A run's failure as the row writes it: the check's refusal by its code.
fn as_row(ran: Result<Json, String>) -> Result<Json, String> {
    ran.map_err(|message| match message.strip_prefix("the movement program failed checking:\n  ") {
        Some(checked) => format!("refused {}", checked.split(' ').next().unwrap_or_default()),
        None => message,
    })
}

/// Each row's type and run values beside what it expects, or nothing where
/// they agree.
fn disagreements(rows: Vec<Row>) -> Vec<String> {
    let mut wrong = Vec::new();
    for (lines, ty, cells) in rows {
        let found_ty = typed(lines);
        let found: Vec<Result<Json, String>> = cells.iter().map(|(answers, _)| as_row(ran_with(lines, answers.clone(), true))).collect();
        let wanted: Vec<Result<Json, String>> = cells.iter().map(|(_, value)| value.clone()).collect();
        if (found_ty.as_deref(), &found) != (ty, &wanted) {
            wrong.push(format!("{lines}  typed {found_ty:?} (wanted {ty:?})\n  ran {found:?}\n  wanted {wanted:?}"));
        }
    }
    wrong
}

/// The type and the run's value, side by side, for each count, record
/// number and place.
#[test]
fn a_walk_runs_as_the_checker_types_it() {
    let wrong = disagreements(rows());
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

/// A walk off any record a name holds one of is counted as the checker
/// counts it: a write's handle (created, found or created, updated), a
/// match, a pick, a block's variable.
#[test]
fn a_walk_off_one_record_is_counted_whatever_holds_the_record() {
    let wrong = disagreements(start_rows());
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

/// A function's parameter typed as one record, and a record a function
/// answered, start a counted walk.
#[test]
fn a_walk_off_a_functions_record_is_counted() {
    let mut wrong = Vec::new();
    for (prelude, lines, ty, values) in function_rows() {
        let source = program(prelude, lines, "Data: v");
        let found_ty = typed_at(&source, last_write_line(&source));
        let found: Vec<_> = (0..3).map(|n| as_row(written(&source, Answers::each(&[("Site", n)]), true).map(|f| f.get("Data").cloned().unwrap_or(Json::Null)))).collect();
        if (found_ty.as_deref(), &found[..]) != (ty, &values[..]) {
            wrong.push(format!("{prelude}{lines}  typed {found_ty:?} (wanted {ty:?})\n  ran {found:?}\n  wanted {values:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

/// A catalog that carries no counts (a host that does not send them, a
/// module that declares none): every edge holds many, so a walk read is its
/// list and no number of records answered fails a run, whatever the edge
/// is named.
#[test]
fn a_catalog_without_counts_runs_every_walk_as_many() {
    let over_countless = |lines: &str| [0, 1, 2].map(|n| as_row(ran_with(lines, Answers::all(n), false)));
    let lists = [ok(json!([])), ok(json!(["A"])), ok(json!(["A", "B"]))];
    for lines in ["  v = monster-[:Home]->.Title\n", "  v = monster-[n:Den]-> { return n.Title }\n"] {
        assert_eq!(over_countless(lines), lists.clone(), "{lines}");
    }
    // Two hops of two each.
    assert_eq!(over_countless("  v = monster-[:Den]->-[:Site]->.Title\n")[2], ok(json!(["A", "B", "A", "B"])));
    assert_eq!(over_countless("  v = count(monster-[:Den]->)\n"), [ok(json!(0.0)), ok(json!(1.0)), ok(json!(2.0))]);
    assert_eq!(over_countless("  v = exists(monster-[:Den]->)\n"), [ok(json!(false)), ok(json!(true)), ok(json!(true))]);
    // Read as one record, it is refused by the check as any list is.
    assert_eq!(over_countless("  v = \"${monster-[:Den]->.Title}\"\n"), std::array::from_fn(|_| Err("refused MOV_TEXT_PART_LIST".to_string())));
}

/// One value written into a field that holds a list (`Tags: "Customer"`):
/// a list of that one value, where the module describes the field as
/// holding many; the value as it is where its description says nothing of
/// a count (the catalog's list type is the checker's alone).
#[test]
fn one_value_written_into_a_list_field_is_a_list_of_it() {
    let tags = |source: &str| written(source, Answers::all(0), true).map(|fields| fields.get("Tags").cloned());
    assert_eq!(tags(&writing("", "Tags: \"Customer\"")), Ok(Some(json!(["Customer"]))));
    assert_eq!(tags(&writing("", "Tags: [\"Customer\"]")), Ok(Some(json!(["Customer"]))));
    assert_eq!(tags(&writing("", "Tags: monster-[:Lair]->.Title")), Ok(Some(json!([]))));
    let labels = written(&writing("", "Labels: \"Customer\""), Answers::all(0), true).map(|fields| fields.get("Labels").cloned());
    assert_eq!(labels, Ok(Some(json!("Customer"))));
}

/// A name bound to a walk read before a wait holds, after the run resumes,
/// what it held before: the list over an edge that holds many, the one
/// value or nothing over one that holds one or none, a record or nothing
/// for a name bound to the walk itself. The park saves each with the type
/// the checker gave it, and the resume's check reads it so.
#[test]
fn a_walk_read_bound_before_a_wait_holds_its_type_after_the_resume() {
    let titles = |t: &[&'static str]| Answers { rest: t.to_vec(), edges: Vec::new() };
    // The resumed run reads no edge again: every walk ran before the wait.
    let resumed = |lines: &str, before: &[&'static str]| parked_and_resumed(&format!("{lines}  await sleep(1h)\n"), titles(before), titles(&["X", "Y", "Z"]));
    let many = "  v = monster-[:Lair]->.Title\n";
    assert_eq!([&[][..], &["A"], &["A", "B"]].map(|before| resumed(many, before)), [ok(json!([])), ok(json!(["A"])), ok(json!(["A", "B"]))]);
    let maybe = "  v = monster-[:Home]->?.Title\n";
    assert_eq!([&[][..], &["A"]].map(|before| resumed(maybe, before)), [ok(Json::Null), ok(json!("A"))]);
    assert_eq!(resumed("  v = monster-[:Den]->.Title\n", &["A"]), ok(json!("A")));
    // The walk itself, bound: the record or nothing, read after the resume.
    let record = "  s = monster-[:Home]->\n  await sleep(1h)\n  v = s?.Title\n";
    assert_eq!([&[][..], &["A"]].map(|before| parked_and_resumed(record, titles(before), titles(before))), [ok(Json::Null), ok(json!("A"))]);
}

/// A record a name held before a wait, walked after the resume: one record,
/// so the walk is counted by its edges, as the checker types it.
#[test]
fn a_walk_off_a_record_held_across_a_wait_is_counted() {
    for (lines, ty) in [("  d = monster-[:Den]->\n  await sleep(1h)\n  v = d-[:Site]->.Title\n", "text"), ("  d = only(monster-[:Lair]->)\n  if (d == null) { fail(\"no lair\") }\n  await sleep(1h)\n  v = d-[:Site]->.Title\n", "text")] {
        assert_eq!(typed(lines).as_deref(), Some(ty), "{lines}");
        let values = [0, 1, 2].map(|n| parked_and_resumed(lines, Answers::all(1), Answers::each(&[("Site", n)])));
        assert_eq!(values, [failed_off("Note", "note-A", "Site", 0), ok(json!("A")), failed_off("Note", "note-A", "Site", 2)], "{lines}");
    }
    let spot = "  d = monster-[:Den]->\n  await sleep(1h)\n  v = d-[:Spot]->?.Title\n";
    assert_eq!(typed(spot).as_deref(), Some("text | null"));
    assert_eq!([0, 1].map(|n| parked_and_resumed(spot, Answers::all(1), Answers::each(&[("Spot", n)]))), [ok(Json::Null), ok(json!("A"))]);
}

/// A run of `lines` (which wait once) parked with the world answering
/// `before`, then resumed with it answering `after`: what it writes as
/// `Data`, or the resumed run's failure.
fn parked_and_resumed(lines: &str, before: Answers, after: Answers) -> Result<Json, String> {
    parked_and_resumed_in(lines, World::new(before), after)
}

/// `parked_and_resumed` in `world`, as it answers before the wait.
fn parked_and_resumed_in(lines: &str, world: World, after: Answers) -> Result<Json, String> {
    let source = source(lines);
    let input = input(&source, true);
    let (mut world, mut parks) = (world, super::end_to_end::Parks::default());
    match block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input)).unwrap() {
        Outcome::Parked(_) => {}
        other => panic!("not parked: {other:?}\n{source}"),
    }
    assert!(!world.calls.iter().any(|(method, _)| method == "createRecord"), "written before the wait");
    let timer = parks.timers.remove(0);
    world.answers = after;
    match block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input, &timer.state, Wake::Timer)).unwrap() {
        Outcome::Finished(_) => {}
        Outcome::Failed(failure) => return Err(failure.message),
        other => panic!("not finished: {other:?}\n{source}"),
    }
    let (_, args) = world.calls.iter().find(|(method, _)| method == "createRecord").unwrap_or_else(|| panic!("nothing written: {:?}", world.calls));
    Ok(args.get("fields").and_then(|f| f.get("Data")).map_or(Json::Null, Data::to_json))
}

/// A module that answers a record of a type other than its edge's target
/// (`Den` lands on a `Note`; this world says the note is a `Monster`): the
/// hop past it is held to `Site`'s count off a Note, the type the checker
/// reads the record as (a Monster declares no Site), and the walk is read as
/// one record. Two records answered fail the run at that hop (none is
/// dropped), and so does none (it is not read as absent where the type says
/// it is there). Before, the hop went uncounted and the walk as a whole
/// failed (`reached`), naming the stamp.
#[test]
fn a_walk_read_as_one_record_that_reaches_two_fails_the_run() {
    let lines = "  v = monster-[:Den]->-[:Site]->.Title\n";
    assert_eq!(typed(lines).as_deref(), Some("text"));
    let ran = |n: usize, lines: &str| {
        let world = World { answers: Answers::each(&[("Den", 1), ("Site", n)]), answered_as: Some("Monster"), ..World::new(Answers::each(&[("Den", 1), ("Site", n)])) };
        written_by(&source(lines), world, true).map(|f| f.get("Data").cloned().unwrap_or(Json::Null))
    };
    let off = |n: usize| failed_off("Note", "note-A", "Site", n);
    assert_eq!([0, 1, 2].map(|n| ran(n, lines)), [off(0), ok(json!("A")), off(2)]);
    // The records themselves, read as one record.
    let records = "  s = monster-[:Den]->-[:Site]->\n  v = s.Title\n";
    assert_eq!(typed(records).as_deref(), Some("text"));
    assert_eq!(ran(2, records), off(2));
    // A name bound to the record `Den` reached, walked on: counted by a
    // Note's `Site`, one record, whatever the module stamped the record.
    for bound in ["  d = monster-[:Den]->\n  v = d-[:Site]->.Title\n", "  d = monster-[:Den]->\n  await sleep(1h)\n  v = d-[:Site]->.Title\n"] {
        assert_eq!(typed(bound).as_deref(), Some("text"), "{bound}");
    }
    let bound = "  d = monster-[:Den]->\n  v = d-[:Site]->.Title\n";
    assert_eq!([0, 1, 2].map(|n| ran(n, bound)), [off(0), ok(json!("A")), off(2)]);
    // Held across a wait, the record keeps the type it is read as.
    let waited = "  d = monster-[:Den]->\n  await sleep(1h)\n  v = d-[:Site]->.Title\n";
    let resumed = |n: usize| parked_and_resumed_in(waited, World { answered_as: Some("Monster"), ..World::new(Answers::all(1)) }, Answers::each(&[("Site", n)]));
    assert_eq!([0, 1, 2].map(resumed), [off(0), ok(json!("A")), off(2)]);
}

/// A hop off a record a walk reached is held to the count of the edge its
/// LANDING type declares, as the checker types the hop, whatever type the
/// module stamped the record: a stamp that lacks the edge (a Monster has no
/// `Site`) no longer leaves the hop uncounted, and a stamp with an edge of
/// the same name (a Monster's `Lair` holds many, a Note's one) is not the
/// one consulted. The failure names the landing type.
#[test]
fn a_hop_off_a_walked_record_is_counted_by_its_landing_type_not_its_stamp() {
    let stamped = |edge: &'static str, n: usize| World { answered_as: Some("Monster"), ..World::new(Answers::each(&[("Den", 1), (edge, n)])) };
    let ran = |lines: &str, world: World| written_by(&source(lines), world, true).map(|f| f.get("Data").cloned().unwrap_or(Json::Null));
    for edge in ["Site", "Lair"] {
        for lines in [format!("  d = monster-[:Den]->\n  v = d-[:{edge}]->.Title\n"), format!("  v = monster-[:Den]->-[:{edge}]->.Title\n")] {
            assert_eq!(typed(&lines).as_deref(), Some("text"), "{lines}");
            assert_eq!([0, 1, 2].map(|n| ran(&lines, stamped(edge, n))), [failed_off("Note", "note-A", edge, 0), ok(json!("A")), failed_off("Note", "note-A", edge, 2)], "{lines}");
        }
    }
    // The records themselves, counted by the same edge.
    let counted = "  d = monster-[:Den]->\n  v = count(d-[:Lair]->)\n";
    assert_eq!(typed(counted).as_deref(), Some("number"));
    assert_eq!(ran(counted, stamped("Lair", 2)), failed_off("Note", "note-A", "Lair", 2));
}

/// A walk off a connection (`game-[:notes]->`, a collection root) reaches
/// records the checker types by the collection's target (a Note), whatever
/// type the module stamps them (here a Monster): a list the target declares
/// and the module leaves out is the empty list, and a hop off one of them is
/// held to the count of the edge the target declares. Before, the records
/// were read by their stamp: the list was absent and the hop uncounted.
#[test]
fn a_walk_off_a_collection_root_reads_its_records_as_the_collections_target() {
    let stamped = |answers: Answers, gaps: Vec<(&'static str, &'static str)>| World { answered_as: Some("Monster"), gaps, ..World::new(answers) };
    let ran = |lines: &str, world: World| written_by(&source(lines), world, true).map(|f| f.get("Data").cloned().unwrap_or(Json::Null));
    let counts = "  v = map(game-[:notes]->, (n) => n.Counts)\n";
    assert_eq!(typed(counts).as_deref(), Some("number[][]"));
    assert_eq!(ran(counts, stamped(Answers::all(1), vec![("A", "Counts")])), ok(json!([[]])));
    assert_eq!(ran(counts, stamped(Answers::all(1), Vec::new())), ok(json!([[1.0, 10.0]])));
    let site = "  v = map(game-[:notes]->, (n) => n-[:Site]->.Title)\n";
    assert_eq!(typed(site).as_deref(), Some("text[]"));
    let off = |n: usize| failed_off("Note", "note-A", "Site", n);
    assert_eq!([0, 1, 2].map(|n| ran(site, stamped(Answers::each(&[("Site", n)]), Vec::new()))), [off(0), ok(json!(["A"])), off(2)]);
}

/// A run parked under a pin of an older compatibility key is refused at the
/// resume, by name and with the remedy, before any statement runs: no walk
/// is read under rules the pin did not run under. The pin check runs for a
/// resume as for a run; the park state's own version is not what refuses it.
#[test]
fn a_run_parked_under_an_older_compatibility_key_is_refused_at_the_resume_before_any_walk() {
    let lines = "  await sleep(1h)\n  v = monster-[:Den]->-[:Site]->.Title\n";
    let source = source(lines);
    let mut input = input(&source, true);
    let (mut world, mut parks) = (World::new(Answers::all(1)), super::end_to_end::Parks::default());
    assert!(matches!(block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input)).unwrap(), Outcome::Parked(_)));
    let timer = parks.timers.remove(0);
    assert_eq!(crate::park::version_refusal(&timer.state.0), None, "the park state itself is one this engine reads");
    // A key older than this release's (under 0.x, the minor before it).
    let own = movement_parser::version::LANGUAGE_VERSION;
    let minor: u32 = own.split('.').nth(1).unwrap().parse().unwrap();
    let older = format!("0.{}.9", minor - 1);
    input.language_version = older.clone();
    world.calls.clear();
    let refused = match block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input, &timer.state, Wake::Timer)).unwrap() {
        Outcome::Failed(failure) => failure,
        other => panic!("not refused: {other:?}"),
    };
    let remedy = movement_parser::version::refusal(&older, own).unwrap();
    assert_eq!((refused.code.as_deref(), refused.message.as_str()), (Some("MOVENG_LANGUAGE_VERSION"), remedy.as_str()));
    assert!(world.calls.is_empty(), "the refused resume asked the module nothing: {:?}", world.calls);
    // The same rule refuses a 0.16 pin once this release is 0.17.
    let at_017 = movement_parser::version::refusal("0.16.5", "0.17.0").unwrap();
    assert!(at_017.contains("0.16.5") && at_017.contains("0.17"), "{at_017}");
}


/// A list field a module leaves out is filled by the type the checker read
/// the record as: its edge's landing (`Den` lands on a `Note`, whose
/// `Counts` is a list never absent), not the type the module stamped it
/// (a `Monster`, which declares no `Counts`). The stamp still decides where
/// a write of the record goes.
#[test]
fn a_list_field_left_out_is_filled_by_the_landing_type_not_the_stamp() {
    let stamped = |gaps: Vec<(&'static str, &'static str)>| World { answered_as: Some("Monster"), gaps, ..World::new(Answers::all(1)) };
    for lines in ["  d = monster-[:Den]->\n  v = d.Counts\n", "  v = monster-[:Den]->.Counts\n"] {
        assert_eq!(typed(lines).as_deref(), Some("number[]"), "{lines}");
        assert_eq!(written_by(&source(lines), stamped(vec![("A", "Counts")]), true).map(|f| f["Data"].clone()), ok(json!([])), "{lines}");
        assert_eq!(written_by(&source(lines), stamped(Vec::new()), true).map(|f| f["Data"].clone()), ok(json!([1.0, 10.0])), "{lines}");
    }
    let source = "import { world } from adapters\ngame = connect world\nfunction m(monster: <game-[:Monster]->>) {\n  d = monster-[:Den]->\n  write d { Title: \"t\" }\n}\nlisten to game-[:Monster]-> fire m\n";
    let mut world = stamped(Vec::new());
    assert!(matches!(block_on(run(&mut Hosts::new().adapters(&mut world), &input(source, true))).unwrap(), Outcome::Finished(_)));
    let (_, update) = world.calls.iter().find(|(method, _)| method == "updateRecord").unwrap_or_else(|| panic!("{:?}", world.calls));
    assert_eq!(update.get("recordType").and_then(Data::as_text), Some("Monster"), "{update:?}");
}

/// A list field never absent inside a held record (`Extra.Items`, and a
/// level deeper `Extra.Inner.Marks`), left out by the module: the checker
/// types it a list, never absent, so the run reads it as the empty list, at
/// each depth, read off the record or the held record taken whole. The
/// held record itself left out is its own absence, not filled.
#[test]
fn a_list_field_left_out_inside_a_held_record_is_the_empty_list_at_each_depth() {
    let world = |stamp: Option<&'static str>| World { answered_as: stamp, ..World::new(Answers::all(1)) };
    let rows = [
        ("  d = monster-[:Den]->\n  v = d.Extra.Items\n", "text[]", json!([])),
        ("  d = monster-[:Den]->\n  v = d.Extra.Inner.Marks\n", "text[]", json!([])),
        ("  v = monster-[:Den]->.Extra.Inner.Marks\n", "text[]", json!([])),
        ("  d = monster-[:Den]->\n  v = count(d.Extra.Items) + count(d.Extra.Inner.Marks)\n", "number", json!(0.0)),
        ("  d = monster-[:Den]->\n  v = d.Extra.Inner\n", "Depth", json!({ "Name": "na", "Tag": "ta", "Marks": [] })),
    ];
    for (lines, ty, want) in rows {
        assert_eq!(typed(lines).as_deref(), Some(ty), "{lines}");
        for stamp in [None, Some("Monster")] {
            assert_eq!(written_by(&source(lines), world(stamp), true).map(|f| f["Data"].clone()), ok(want.clone()), "{lines} stamped {stamp:?}");
        }
    }
    // The held record left out: absent, not a record of empty lists.
    let gone = "  d = monster-[:Den]->\n  v = d.Spare?.Owner\n";
    assert_eq!(written_by(&source(gone), World { gaps: vec![("A", "Spare")], ..world(None) }, true).map(|f| f["Data"].clone()), ok(Json::Null));
}

/// Every way a walk produces a record declares it the type its edge lands
/// on, whatever its module stamps (here `Monster`, where the catalog lands
/// a `Note`): a walk off the record over `Site` (exactly one Note) is
/// counted by the Note's edge, one record, as the checker types it. Each
/// producer: a block's alias, a hop's alias in its own WHERE and in an
/// EXISTS, a nested block's alias, a walk off a write's handle, a block over
/// records a name holds, a pick of a walk.
#[test]
fn every_producer_of_a_walked_record_reads_it_as_its_landing_type() {
    let rows: [(&str, &str, Json); 9] = [
        ("  r = monster-[n:Lair]-> { return n-[:Site]->.Title }\n  v = r\n", "text[]", json!(["A"])),
        ("  v = monster-[n:Lair WHERE n-[:Site]->.Title == \"A\"]->.Title\n", "text[]", json!(["A"])),
        ("  v = exists(monster-[n:Lair WHERE n-[:Site]->.Title == \"A\"]->)\n", "boolean", json!(true)),
        ("  r = monster-[n:Lair]-> {\n    q = n-[s:Team]-> { return s-[:Site]->.Title }\n    return q\n  }\n  v = r\n", "text[][]", json!([["A"]])),
        // A walk off a handle is counted by its edges, as off any record.
        ("  h = write game-[:notes]-> { Title: \"x\" }\n  s = h-[:Site]->\n  v = s-[:Site]->.Title\n", "text", json!("A")),
        ("  h = write game-[:notes]-> { Title: \"x\" }\n  r = h-[s:Site]-> { return s-[:Site]->.Title }\n  v = r\n", "text[]", json!(["A"])),
        ("  ds = monster-[:Lair]->\n  r = ds-[s:Site]-> { return s-[:Site]->.Title }\n  v = r\n", "text[]", json!(["A"])),
        ("  top = only(monster-[:Lair]->)\n  if (top == null) {\n    return 0\n  }\n  v = top-[:Site]->.Title\n", "text", json!("A")),
        ("  top = first(monster-[n:Lair ORDER BY n.Title]->)\n  if (top == null) {\n    return 0\n  }\n  v = top-[:Site]->.Title\n", "text", json!("A")),
    ];
    let mut wrong = Vec::new();
    for (lines, ty, want) in rows {
        let typed = typed(lines);
        if typed.as_deref() != Some(ty) {
            wrong.push(format!("{lines}: typed {typed:?}, want {ty}"));
        }
        let world = World { answered_as: Some("Monster"), ..World::new(Answers::all(1)) };
        let got = written_by(&source(lines), world, true).map(|f| f["Data"].clone());
        if got != ok(want.clone()) {
            wrong.push(format!("{lines}: ran {got:?}, want {want}"));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// `json` with every `declaredType` member a parked source position holds
/// taken out (the park state's wire form: `["o", [[key, value], …]]`).
fn without_declared_type(json: &mut Json) {
    match json {
        Json::Array(items) => {
            items.retain(|item| !matches!(item, Json::Array(pair) if pair.len() == 2 && pair[0] == "declaredType"));
            items.iter_mut().for_each(without_declared_type);
        }
        Json::Object(members) => members.values_mut().for_each(without_declared_type),
        _ => {}
    }
}

/// A state parked without `declaredType` (as an engine before it stored
/// one) resumes, and the record it holds is read by its module's stamp, as
/// before: a walk off it over an edge its stamp's type does not declare is
/// read as many. With it, by the landing type: one value.
#[test]
fn a_state_parked_without_declared_type_reads_the_record_by_its_stamp() {
    let lines = "  d = monster-[:Den]->\n  await sleep(1h)\n  v = d-[:Site]->.Title\n";
    let source = source(lines);
    let input = input(&source, true);
    let resumed = |strip: bool| {
        let mut world = World { answered_as: Some("Monster"), ..World::new(Answers::all(1)) };
        let mut parks = super::end_to_end::Parks::default();
        assert!(matches!(block_on(run(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input)).unwrap(), Outcome::Parked(_)));
        let mut timer = parks.timers.remove(0);
        assert!(timer.state.0.to_string().contains("declaredType"), "{}", timer.state.0);
        if strip {
            without_declared_type(&mut timer.state.0);
            assert!(!timer.state.0.to_string().contains("declaredType"));
        }
        match block_on(resume(&mut Hosts::new().adapters(&mut world).store(&mut parks), &input, &timer.state, Wake::Timer)).unwrap() {
            Outcome::Finished(_) => {}
            other => panic!("not finished: {other:?}"),
        }
        let (_, args) = world.calls.iter().find(|(method, _)| method == "createRecord").unwrap();
        args.get("fields").and_then(|f| f.get("Data")).map_or(Json::Null, Data::to_json)
    };
    assert_eq!(resumed(false), json!("A"));
    assert_eq!(resumed(true), json!(["A"]));
}
