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
/// `Team` many and `Site` exactly one. `Data` takes any value, so what a run
/// holds is written as it is.
fn catalog_json(holds: bool) -> String {
    let counted = |count: &str| if holds { json!({ "target": "Note", "holds": count }) } else { json!({ "target": "Note" }) };
    json!({
        "adapters": { "world": { "constructionArgs": [], "canFire": true, "schemas": { "": {
            "positions": {
                "Monster": { "properties": { "Name": "text" }, "edges": { "Lair": { "target": "Note" }, "Home": counted("oneOrZero"), "Den": counted("one") } },
                "Note": { "properties": { "Title": "text", "Rank": "number", "Counts": { "kind": "list", "of": "number" } }, "edges": { "Team": { "target": "Note" }, "Site": counted("one") } }
            },
            "collections": { "notes": { "target": "Note" }, "Monster": { "target": "Monster", "readable": false, "listenable": true, "delivery": "connection" } },
            "writableRoots": { "Note": { "fields": { "Data": { "kind": "maybeAbsent", "of": "json" }, "Title": { "kind": "maybeAbsent", "of": "text" }, "Tags": { "kind": "list", "of": "text" } }, "resultShape": { "externalId": "text" } } }
        } } } },
        "credentials": {},
        "plugins": {}
    })
    .to_string()
}

fn source(lines: &str) -> String {
    format!("import {{ world }} from adapters\ngame = connect world\nfunction m(monster: <game-[:Monster]->>) {{\n{lines}  write game-[:notes]-> {{ Data: v }}\n}}\nlisten to game-[:Monster]-> fire m\n")
}

/// The type the checker gives `v`, bound in `lines`; `None` where it gives
/// none. Errors the check draws are `run`'s to report.
fn typed(lines: &str) -> Option<String> {
    let source = source(lines);
    let program = movement_parser::stmt::parse_program(&source, false).unwrap_or_else(|e| panic!("{source}: {e:?}"));
    let options = movement_checker::CheckOptions { upgrading_from: None, limiting_function: None, zones: &crate::env_services::EnvZones };
    let analysis = movement_checker::query::analyze(&program, &CatalogSnapshot::load(&catalog_json(true)).unwrap(), options);
    let id = analysis.resolve(Loc { line: lines.lines().count() + 4, col: 3 }, "v")?;
    analysis.type_text(id)
}

/// A world whose every edge answers `titles`, a note per title: its `Rank`
/// its place from one, its `Counts` that place and ten.
pub(super) struct World {
    pub(super) titles: Vec<&'static str>,
    pub(super) calls: Vec<(String, Data)>,
}

impl Adapters for World {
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
                        let data = Data::map([("Title", Data::text(*title)), ("Rank", Data::Number((i + 1) as f64)), ("Counts", Data::List(vec![Data::Number((i + 1) as f64), Data::Number(10.0)]))]);
                        Data::map([(
                            "position",
                            Data::map([("recordType", Data::text("Note")), ("identity", Data::map([("kind", Data::text("stable")), ("recordId", Data::text(format!("note-{i}"))), ("data", data)]))]),
                        )])
                    })
                    .collect(),
            )),
            "getFieldValue" => {
                let field = call.args.get("fieldId").and_then(Data::as_text).unwrap_or_default().to_string();
                let data = call.args.get("position").and_then(|p| p.get("identity")).and_then(|i| i.get("data")).cloned();
                AdapterReply::ok(data.and_then(|d| d.get(&field).cloned()).unwrap_or(Data::Null))
            }
            // `Data` takes any value as it is; `Tags` holds many.
            "describe" => AdapterReply::ok(Data::map([(
                "fields",
                Data::List(vec![
                    Data::map([("displayName", Data::text("Data")), ("kind", Data::text("json"))]),
                    Data::map([("displayName", Data::text("Title")), ("kind", Data::text("text"))]),
                    Data::map([("displayName", Data::text("Tags")), ("kind", Data::text("text")), ("cardinality", Data::text("many"))]),
                ]),
            )])),
            "resolveEntity" => AdapterReply::ok(Data::map([("candidates", Data::List(Vec::new()))])),
            "createRecord" => {
                let fields = call.args.get("fields").cloned().unwrap_or(Data::Null);
                AdapterReply::ok(Data::map([("adapterType", Data::text("world")), ("externalId", Data::text("n1")), ("recordType", Data::text("Note")), ("data", fields)]))
            }
            other => AdapterReply::error("adapter_error", format!("the world does not answer {other}")),
        }))
    }
}

/// What a run of `lines` writes as `Data` (each `getRelated` answering
/// `titles`), as JSON, or the run's failure.
fn ran_with(lines: &str, titles: &[&'static str], holds: bool) -> Result<Json, String> {
    let source = source(lines);
    let event = Event::new("world", Data::map([("Name", Data::text("Dragon"))])).of_type("monster").about("Monster", "m1");
    let input = RunInput::new(&source, event, "2026-12-10T12:00:00.000Z").function("m").catalog(Catalog::from_json(&catalog_json(holds)).unwrap());
    let mut world = World { titles: titles.to_vec(), calls: Vec::new() };
    match block_on(run(&mut Hosts::new().adapters(&mut world), &input)).unwrap() {
        Outcome::Finished(_) => {}
        Outcome::Failed(failure) => return Err(failure.message),
        other => panic!("not finished: {other:?}\n{source}"),
    }
    let (_, args) = world.calls.iter().find(|(method, _)| method == "createRecord").unwrap_or_else(|| panic!("nothing written: {:?}", world.calls));
    Ok(args.get("fields").and_then(|f| f.get("Data")).map_or(Json::Null, data_json))
}

fn data_json(data: &Data) -> Json {
    match data {
        Data::Null => Json::Null,
        Data::Bool(b) => json!(b),
        Data::Number(n) => json!(n),
        Data::Text(t) => json!(t),
        Data::List(items) => Json::Array(items.iter().map(data_json).collect()),
        other => json!(format!("{other:?}")),
    }
}

/// For no record, one and two, under the catalog that carries the counts.
fn over(lines: &str) -> [Result<Json, String>; 3] {
    [ran_with(lines, &[], true), ran_with(lines, &["A"], true), ran_with(lines, &["A", "B"], true)]
}

/// The run's failure where an edge that holds one answered `n` records.
fn failed(edge: &str, n: usize) -> Result<Json, String> {
    let held = if edge == "Den" || edge == "Site" { "exactly one record" } else { "one record or none" };
    Err(format!(
        "'Monster-[:{edge}]->' answered {n} records for one Monster, and the module declares the edge holds {held}. The module's declaration or its data is wrong: a walk over this edge cannot be read as many."
    ))
}

fn ok(value: Json) -> Result<Json, String> {
    Ok(value)
}

/// What a row expects: the type of `v` and the three run values.
type Row = (&'static str, Option<&'static str>, [Result<Json, String>; 3]);

fn rows() -> Vec<Row> {
    let refused = |code: &str| -> [Result<Json, String>; 3] { std::array::from_fn(|_| Err(format!("refused {code}"))) };
    vec![
        // A walk read in place, over each count.
        ("  v = monster-[:Lair]->.Title\n", Some("text[]"), [ok(json!([])), ok(json!(["A"])), ok(json!(["A", "B"]))]),
        ("  v = monster-[:Home]->?.Title\n", Some("text | null"), [ok(Json::Null), ok(json!("A")), failed("Home", 2)]),
        ("  v = monster-[:Den]->.Title\n", Some("text"), [failed("Den", 0), ok(json!("A")), failed("Den", 2)]),
        // `?.` over many: the list (it is never absent).
        ("  v = monster-[:Lair]->?.Title\n", Some("text[]"), [ok(json!([])), ok(json!(["A"])), ok(json!(["A", "B"]))]),
        // Through a name bound to the walk.
        ("  s = monster-[:Lair]->\n  v = s.Title\n", Some("text[]"), [ok(json!([])), ok(json!(["A"])), ok(json!(["A", "B"]))]),
        ("  s = monster-[:Home]->\n  v = s?.Title\n", Some("text | null"), [ok(Json::Null), ok(json!("A")), failed("Home", 2)]),
        ("  s = monster-[:Den]->\n  v = s.Title\n", Some("text"), [failed("Den", 0), ok(json!("A")), failed("Den", 2)]),
        // A name bound to the read, and a second name for it.
        ("  t = monster-[:Lair]->.Title\n  v = t\n", Some("text[]"), [ok(json!([])), ok(json!(["A"])), ok(json!(["A", "B"]))]),
        // The records themselves, counted.
        ("  v = count(monster-[:Lair]->)\n", Some("number"), [ok(json!(0.0)), ok(json!(1.0)), ok(json!(2.0))]),
        ("  v = count(monster-[:Home]->)\n", Some("number"), [ok(json!(0.0)), ok(json!(1.0)), failed("Home", 2)]),
        ("  v = exists(monster-[:Home]->)\n", Some("boolean"), [ok(json!(false)), ok(json!(true)), failed("Home", 2)]),
        // A text part, where the check takes it.
        ("  v = \"${monster-[:Home]->?.Title}\"\n", Some("text"), [ok(json!("")), ok(json!("A")), failed("Home", 2)]),
        ("  v = \"${monster-[:Den]->.Title}\"\n", Some("text"), [failed("Den", 0), ok(json!("A")), failed("Den", 2)]),
        ("  v = \"${monster-[:Lair]->.Title}\"\n", Some("text"), refused("MOV_TEXT_PART_LIST")),
        // An argument.
        ("  v = count(monster-[:Lair]->.Title)\n", Some("number"), [ok(json!(0.0)), ok(json!(1.0)), ok(json!(2.0))]),
        ("  v = List.includes(monster-[:Lair]->.Title, \"A\")\n", Some("boolean"), [ok(json!(false)), ok(json!(true)), ok(json!(true))]),
        ("  v = Text.join(monster-[n:Lair ORDER BY n.Title]->.Title, \",\")\n", Some("text"), [ok(json!("")), ok(json!("A")), ok(json!("A,B"))]),
        ("  v = map(monster-[n:Lair ORDER BY n.Title]->.Title, (x) => Text.upper(x))\n", Some("text[]"), [ok(json!([])), ok(json!(["A"])), ok(json!(["A", "B"]))]),
        ("  v = Text.upper(monster-[:Den]->.Title)\n", Some("text"), [failed("Den", 0), ok(json!("A")), failed("Den", 2)]),
        ("  v = Text.upper(monster-[:Lair]->.Title)\n", Some("text"), refused("MOV_BUILTIN_ARG_TYPE")),
        // A comparison.
        ("  v = monster-[:Den]->.Title == \"A\"\n", Some("boolean"), [failed("Den", 0), ok(json!(true)), failed("Den", 2)]),
        ("  v = monster-[:Home]->?.Title == \"A\"\n", Some("boolean"), [ok(json!(false)), ok(json!(true)), failed("Home", 2)]),
        ("  v = monster-[:Lair]->.Title == \"A\"\n", Some("boolean"), refused("MOV_COMPARE_TYPE_MISMATCH")),
        ("  v = monster-[:Lair]->.Title == null\n", Some("boolean"), [ok(json!(false)), ok(json!(false)), ok(json!(false))]),
        // Two lists are compared member by member.
        ("  v = monster-[:Lair]->.Title == monster-[:Lair]->.Title\n", Some("boolean"), [ok(json!(true)), ok(json!(true)), ok(json!(true))]),
        // A fallback: a list is never absent, so it is the list.
        ("  v = coalesce(monster-[:Lair]->.Title, \"unknown\")\n", Some("text[]"), [ok(json!([])), ok(json!(["A"])), ok(json!(["A", "B"]))]),
        ("  v = monster-[:Lair]->.Title ?? \"x\"\n", Some("text[]"), [ok(json!([])), ok(json!(["A"])), ok(json!(["A", "B"]))]),
        ("  v = coalesce(monster-[:Home]->?.Title, \"unknown\")\n", Some("text"), [ok(json!("unknown")), ok(json!("A")), failed("Home", 2)]),
        ("  v = monster-[:Home]->?.Title ?? \"x\"\n", Some("text"), [ok(json!("x")), ok(json!("A")), failed("Home", 2)]),
        // A condition's arm.
        ("  v = monster-[:Den]->.Title == \"A\" ? \"yes\" : \"no\"\n", Some("text"), [failed("Den", 0), ok(json!("yes")), failed("Den", 2)]),
        // A block's head, bound: once per record.
        ("  v = monster-[n:Lair]-> { return n.Title }\n", Some("text[]"), [ok(json!([])), ok(json!(["A"])), ok(json!(["A", "B"]))]),
        ("  v = monster-[n:Home]-> { return n.Title }\n", Some("text[]"), [ok(json!([])), ok(json!(["A"])), failed("Home", 2)]),
        ("  v = monster-[n:Den]-> { return n.Title }\n", Some("text[]"), [failed("Den", 0), ok(json!(["A"])), failed("Den", 2)]),
        // Two hops: one then many is many, in the second hop's order; one
        // then one is one.
        ("  v = monster-[:Den]->-[:Team]->.Title\n", Some("text[]"), [failed("Den", 0), ok(json!(["A"])), failed("Den", 2)]),
        ("  v = monster-[:Den]->-[:Site]->.Title\n", Some("text"), [failed("Den", 0), ok(json!("A")), failed("Den", 2)]),
        ("  v = monster-[:Lair]->-[:Site]->.Title\n", Some("text[]"), [ok(json!([])), ok(json!(["A"])), Err(failed_site_off_many())]),
        // A WHERE on an edge that holds exactly one: one or none, and none
        // kept is no failure.
        ("  v = monster-[n:Den WHERE n.Title == \"B\"]->?.Title\n", Some("text | null"), [ok(Json::Null), ok(Json::Null), failed("Den", 2)]),
    ]
}

/// `Site` off each of two lair notes answers two records: the first start
/// record already fails.
fn failed_site_off_many() -> String {
    "'Note-[:Site]->' answered 2 records for one Note, and the module declares the edge holds exactly one record. The module's declaration or its data is wrong: a walk over this edge cannot be read as many.".to_string()
}

/// A run's failure as the row writes it: the check's refusal by its code.
fn as_row(ran: Result<Json, String>) -> Result<Json, String> {
    ran.map_err(|message| match message.strip_prefix("the movement program failed checking:\n  ") {
        Some(checked) => format!("refused {}", checked.split(' ').next().unwrap_or_default()),
        None => message,
    })
}

/// The type and the run's value, side by side, for each count, record
/// number and place.
#[test]
fn a_walk_runs_as_the_checker_types_it() {
    let mut wrong = Vec::new();
    for (lines, ty, values) in rows() {
        let found = (typed(lines), over(lines).map(as_row));
        if (found.0.as_deref(), &found.1) != (ty, &values) {
            wrong.push(format!("{lines}  typed {:?} (wanted {ty:?})\n  ran {:?}\n  wanted {values:?}", found.0, found.1));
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
    let over_countless = |lines: &str| [ran_with(lines, &[], false), ran_with(lines, &["A"], false), ran_with(lines, &["A", "B"], false)].map(as_row);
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
