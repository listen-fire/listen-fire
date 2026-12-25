//! The run cannot walk a type: it has no selections. So the check hands it
//! the key each `IS` test's type resolved to, stamped on the test's
//! condition (`isKeys`), one entry per test, and the engine compares the
//! record's stamp with those keys. Two bases of one connection, each with a
//! table `Deals` (`tblA` in `Pipeline Tracker`, `tblB` in `Ops`), and a
//! `Deals` owner that is a `Person` or a `Company`, are the example.

use movement_checker::answer::check_answer;
use movement_checker::slots::expression_of_text;
use movement_checker::{CheckOptions, Diagnostic};
use movement_parser::catalog::helpers::refinement_key;
use movement_parser::catalog::types::CatalogSnapshot;
use movement_parser::lowering::expression::{Expression, TraversalStep};
use movement_parser::util::form::form_of_text;
use serde_json::{Value as Json, json};

const PRELUDE: &str = "import { pipeline as pipeline_module } from adapters\npipeline = connect pipeline_module\n\n";
const OPS: &str = "pipeline-[b:Bases WHERE b.Name == \"Ops\"]->-[:Deals]->";
const TRACKER: &str = "pipeline-[b:Bases WHERE b.Name == \"Pipeline Tracker\"]->-[:Deals]->";

const OPS_IN_EU: &str = "-[b:Bases WHERE b.Name == \"Ops\" && b.Region == \"EU\"]->";
const OPS_IN_US: &str = "-[b:Bases WHERE b.Name == \"Ops\" && b.Region == \"US\"]->";

/// The key a host files a `Bases` hop's selection under.
fn key_of(hop: &str) -> String {
    let Ok(Expression::Traverse { steps, .. }) = expression_of_text(&format!("__movement_path_root__{hop}.`__probe__`")) else { panic!("{hop}") };
    let [TraversalStep::Edge(edge)] = steps.as_slice() else { panic!("{hop}") };
    refinement_key("Base", &serde_json::to_value(edge.expression_filter.as_deref().unwrap()).unwrap())
}

fn catalog() -> CatalogSnapshot {
    loaded(schema())
}

fn loaded(schema: Json) -> CatalogSnapshot {
    let catalog = json!({ "adapters": { "pipeline": { "canFire": false, "constructionArgs": [], "schemas": { "": schema } } }, "credentials": {}, "plugins": {} });
    CatalogSnapshot::load(&catalog.to_string()).unwrap()
}

fn schema() -> Json {
    json!({
        "positions": {
            "Workspace": { "properties": { "Name": "text" }, "edges": { "Bases": { "target": "Base" }, "Entries": { "target": "Entry" } } },
            "Entry": { "properties": { "listName": { "kind": "enum", "options": ["A", "B"] } }, "edges": {} },
            "Entry A": { "properties": { "listName": { "kind": "enum", "options": ["A"] }, "Region": "text" }, "edges": { "Items": { "target": "tblA" } } },
            "Entry B": { "properties": { "listName": { "kind": "enum", "options": ["B"] }, "Region": "text" }, "edges": { "Items": { "target": "tblB" } } },
            "Base": { "properties": { "Name": "text", "Region": "text" }, "edges": {} },
            "Base \"Pipeline Tracker\"": { "properties": { "Name": "text" }, "edges": { "Deals": { "target": "tblA" } } },
            "Base \"Ops\"": { "properties": { "Name": "text", "Region": "text" }, "edges": { "Deals": { "target": "tblB" } } },
            "tblA": { "properties": { "Stage": "text" }, "edges": {}, "displayName": "Deals" },
            "tblB": { "properties": { "Amount": "text" }, "edges": { "Owner": { "target": "Party" } }, "displayName": "Deals" },
            "tblP": { "properties": { "Name": "text" }, "edges": {}, "displayName": "Person" },
            "tblC": { "properties": { "Name": "text" }, "edges": {}, "displayName": "Company" },
            "tblCo": { "properties": { "Name": "text", "Tier": "text" }, "edges": { "Deals": { "target": "tblA" } }, "displayName": "Companies" }
        },
        "unions": { "Party": ["tblP", "tblC"] },
        "collections": { "Workspaces": { "target": "Workspace" }, "Bases": { "target": "Base" }, "People": { "target": "tblP" }, "Companies": { "target": "tblCo" } },
        "refinements": {
            key_of("-[b:Bases WHERE b.Name == \"Ops\"]->"): "Base \"Ops\"",
            key_of("-[b:Bases WHERE b.Name == \"Pipeline Tracker\"]->"): "Base \"Pipeline Tracker\"",
            key_of(OPS_IN_EU): "Base \"Ops\"",
            key_of(OPS_IN_US): "Base \"Ops\""
        },
        // The parts of each WHERE the host's own data decided: a base's data
        // holds its Name but not a Region, so the Region is no selection.
        "selectedBy": {
            key_of("-[b:Bases WHERE b.Name == \"Ops\"]->"): [0],
            key_of("-[b:Bases WHERE b.Name == \"Pipeline Tracker\"]->"): [0],
            key_of(OPS_IN_EU): [0],
            key_of(OPS_IN_US): [0, 1]
        },
        "writableRoots": {},
        // Which entry a WHERE pins is the written value of `listName`: the
        // pin selects, and a Region beside it only filters.
        "createShapes": { "Entry": { "fields": { "listName": "text" }, "resultShape": { "externalId": "text" },
            "discriminated": { "discriminant": "listName", "variants": {
                "A": { "fields": { "listName": "text" }, "resultShape": { "externalId": "text" }, "position": "Entry A", "requiredFields": ["listName"] },
                "B": { "fields": { "listName": "text" }, "resultShape": { "externalId": "text" }, "position": "Entry B", "requiredFields": ["listName"] } } } } }
    })
}

/// The check of `body` (after the connection): its diagnostics, and each
/// `isKeys` stamp as `(path, entries)`. Every stamp must be placed.
fn checked(body: &str) -> (Vec<Diagnostic>, Vec<(String, Json)>) {
    checked_against(&catalog(), body)
}

fn checked_against(catalog: &CatalogSnapshot, body: &str) -> (Vec<Diagnostic>, Vec<(String, Json)>) {
    let source = format!("{PRELUDE}{body}");
    let program = movement_parser::stmt::parse_program(&form_of_text(&source), false).unwrap_or_else(|e| panic!("{source}: {}", e.message));
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    let answer = check_answer(&program, catalog, options);
    assert_eq!(answer.unplaced, Vec::<String>::new());
    let keyed = answer.stamps.iter().filter_map(|stamp| Some((stamp["path"].as_str()?.to_string(), stamp.get("isKeys")?.clone()))).collect();
    (answer.diagnostics, keyed)
}

fn errors(found: &[Diagnostic]) -> Vec<String> {
    found.iter().filter(|d| d.is_error()).map(|d| format!("{} {}", d.code, d.message)).collect()
}

fn walked(hops: &str) -> Json {
    json!({ "graph": "pipeline", "hopsRaw": hops })
}

#[test]
fn each_type_test_s_condition_carries_the_key_its_type_resolved_to() {
    let body = format!(
        "function go() {{\n  pipeline-[b:Bases WHERE b.Name == \"Ops\"]->-[d:Deals]-> {{\n    if (d is <{OPS}> && d is <{TRACKER}>) {{\n      x = 1\n    }}\n  }}\n  pipeline-[p:People]-> {{\n    if (p is <pipeline-[:Person]->>) {{\n      y = 1\n    }}\n    if (p is <pipeline-[x:People WHERE x.Name == \"A\"]->>) {{\n      z = 1\n    }}\n  }}\n}}\n"
    );
    let (found, keyed) = checked(&body);
    assert_eq!(errors(&found), Vec::<String>::new());
    assert!(keyed.iter().all(|(path, _)| path.ends_with("/condition")), "{keyed:#?}");
    let entries: Vec<&Json> = keyed.iter().map(|(_, entries)| entries).collect();
    let ops_hops = OPS.strip_prefix("pipeline").unwrap();
    let tracker_hops = TRACKER.strip_prefix("pipeline").unwrap();
    assert_eq!(
        entries,
        [
            &json!([{ "type": walked(ops_hops), "keys": ["tblB"] }, { "type": walked(tracker_hops), "keys": ["tblA"] }]),
            &json!([{ "type": { "graph": "pipeline", "position": "Person" }, "keys": ["tblP"] }]),
            &json!([{ "type": walked("-[x:People WHERE x.Name == \"A\"]->"), "keys": ["tblP"] }]),
        ],
        "a walk and one hop alike, each test of one condition its own entry"
    );
}

#[test]
fn a_walk_landing_on_an_edge_of_several_types_carries_each_and_is_warned_of_as_one_hop_is() {
    let walk = format!("{OPS}-[:Owner]->");
    let body = format!(
        "function go() {{\n  pipeline-[b:Bases WHERE b.Name == \"Ops\"]->-[d:Deals]->-[o:Owner]-> {{\n    if (o is <{walk}>) {{\n      x = 1\n    }}\n  }}\n}}\n"
    );
    let (found, keyed) = checked(&body);
    assert_eq!(errors(&found), Vec::<String>::new());
    let warned: Vec<&Diagnostic> = found.iter().filter(|d| d.code == "MOV_IS_UNION_MATCHES").collect();
    assert_eq!(warned.len(), 1, "{found:#?}");
    assert_eq!(
        warned[0].message,
        "Since 0.18.2 this test holds at run of a record of any member of Party (Person | Company); from 0.13.0 to 0.18.1 it held of none, so its arm never ran"
    );
    let hops = walk.strip_prefix("pipeline").unwrap();
    assert_eq!(keyed.len(), 1, "{keyed:#?}");
    assert_eq!(keyed[0].1, json!([{ "type": walked(hops), "keys": ["Party"] }]));
}

const OPS_ROWS: &str = "pipeline-[b:Bases WHERE b.Name == \"Ops\"]->-[d:Deals]->";
const TRACKER_ROWS_OF_COMPANIES: &str = "pipeline-[c:Companies]->-[d:Deals]->";

/// The one test of `walk` in an arm off the Deals `subject` walks to, and the
/// check's errors of it with the line each is reported at.
fn refused_test(subject: &str, walk: &str) -> (Vec<String>, Vec<usize>) {
    refused_test_against(&catalog(), subject, walk)
}

fn refused_test_against(catalog: &CatalogSnapshot, subject: &str, walk: &str) -> (Vec<String>, Vec<usize>) {
    let body = format!("function go() {{\n  {subject} {{\n    if (d is <{walk}>) {{\n      x = 1\n    }}\n  }}\n}}\n");
    let (found, _) = checked_against(catalog, &body);
    let lines = found.iter().filter(|d| d.is_error()).map(|d| d.span.start.line).collect();
    (errors(&found), lines)
}

#[test]
fn an_earlier_hop_s_where_that_selects_no_member_is_refused_since_the_run_cannot_apply_it() {
    let (refused, lines) = refused_test(TRACKER_ROWS_OF_COMPANIES, "pipeline-[c:Companies WHERE c.Tier == \"Gold\"]->-[:Deals]->");
    assert_eq!(refused.len(), 1, "{refused:#?}");
    assert!(refused[0].starts_with("MOV_IS_WALK_WHERE_UNDECIDED "), "{refused:#?}");
    assert!(refused[0].contains("'Companies'"), "the message names the hop whose WHERE it is: {refused:#?}");
    assert_eq!(lines.len(), 1, "{lines:?}");
    let (accepted, _) = refused_test(OPS_ROWS, "pipeline-[b:Bases WHERE b.Name == \"Ops\"]->-[:Deals]->");
    assert_eq!(accepted, Vec::<String>::new(), "an earlier WHERE that selects a base stays");
}

#[test]
fn a_last_hop_s_where_that_reads_an_earlier_hop_is_refused_since_the_record_alone_cannot_say() {
    let (refused, lines) = refused_test(OPS_ROWS, "pipeline-[b:Bases WHERE b.Name == \"Ops\"]->-[k:Deals WHERE k.Amount == b.Name]->");
    assert_eq!(refused.len(), 1, "{refused:#?}");
    assert!(refused[0].starts_with("MOV_IS_WALK_WHERE_UNDECIDED "), "{refused:#?}");
    assert!(refused[0].contains("'b'"), "the message names the earlier hop it reads: {refused:#?}");
    assert_eq!(lines.len(), 1, "{lines:?}");
    let (accepted, _) = refused_test(OPS_ROWS, "pipeline-[b:Bases WHERE b.Name == \"Ops\"]->-[k:Deals WHERE k.Amount == \"5\"]->");
    assert_eq!(accepted, Vec::<String>::new(), "a last hop's WHERE of its own record's fields stays");
}

const OPS_BASE: &str = "pipeline-[:Workspaces]->-[b:Bases WHERE b.Name == \"Ops\"]->";
const READ_DEALS: &str = "x-[d:Deals]-> {\n        y = 1\n      }";

fn base_test(inside: &str, outside: &str) -> String {
    format!(
        "function go() {{\n  pipeline-[:Workspaces]->-[x:Bases]-> {{\n    if (x is <{OPS_BASE}>) {{\n      {inside}\n    }}\n    {outside}\n  }}\n}}\n"
    )
}

#[test]
fn a_walk_whose_last_hop_selects_a_member_is_keyed_by_the_type_that_hop_s_records_carry() {
    let (found, keyed) = checked(&base_test("z = 1", ""));
    assert_eq!(errors(&found), Vec::<String>::new());
    assert_eq!(keyed.len(), 1, "{keyed:#?}");
    let hops = OPS_BASE.strip_prefix("pipeline").unwrap();
    assert_eq!(keyed[0].1, json!([{ "type": walked(hops), "keys": ["Base"] }]), "a base's record carries `Base`, not the selection's own position");
}

/// What the arm knows is not what the run is handed. A base `x` that is
/// tested is no narrower inside the arm than outside it, before and after
/// the key handed to the run changed: the selected base's own edge is not
/// there in either.
#[test]
fn the_arm_of_a_walk_whose_last_hop_selects_a_member_is_typed_as_it_was() {
    let (inside, _) = checked(&base_test(READ_DEALS, ""));
    let (outside, _) = checked(&base_test("z = 1", READ_DEALS));
    assert_eq!(errors(&inside), ["MOV_TRAVERSE_UNKNOWN_EDGE Base has no edge 'Deals'"]);
    assert_eq!(errors(&inside), errors(&outside));
}

/// An earlier hop's WHERE the host's selection of a base does not carry whole
/// (the Region is no part of what picked the base) filters bases too, which
/// the key cannot say: the test would hold of a Deal of an Ops base outside
/// the region.
#[test]
fn an_earlier_hop_s_where_that_says_more_than_it_selects_is_refused_since_the_key_drops_the_rest() {
    let (refused, lines) = refused_test(OPS_ROWS, &format!("pipeline{OPS_IN_EU}-[:Deals]->"));
    assert_eq!(refused.len(), 1, "{refused:#?}");
    assert!(refused[0].starts_with("MOV_IS_WALK_WHERE_UNDECIDED "), "{refused:#?}");
    assert!(refused[0].contains("'Bases'"), "the message names the hop whose WHERE it is: {refused:#?}");
    assert_eq!(lines.len(), 1, "{lines:?}");
}

#[test]
fn an_earlier_hop_s_where_that_selects_by_every_part_stays_since_the_key_carries_all_of_it() {
    let (accepted, _) = refused_test(OPS_ROWS, &format!("pipeline{OPS_IN_US}-[:Deals]->"));
    assert_eq!(accepted, Vec::<String>::new());
}

#[test]
fn an_earlier_hop_s_where_that_pins_a_member_and_says_more_is_refused_one_that_only_pins_stays() {
    let (refused, _) = refused_test(OPS_ROWS, "pipeline-[:Workspaces]->-[e:Entries WHERE e.listName == \"A\" && e.Region == \"EU\"]->-[:Items]->");
    assert_eq!(refused.len(), 1, "{refused:#?}");
    assert!(refused[0].starts_with("MOV_IS_WALK_WHERE_UNDECIDED "), "{refused:#?}");
    assert!(refused[0].contains("'Entries'"), "{refused:#?}");
    let (accepted, _) = refused_test(OPS_ROWS, "pipeline-[:Workspaces]->-[e:Entries WHERE e.listName == \"A\"]->-[:Items]->");
    assert_eq!(accepted, Vec::<String>::new());
}

/// `schema()` with each of `targets` (a position, its edge) landing on `tblA`,
/// the type a module gives one id wherever it is held.
fn sharing_tbl_a(targets: &[(&str, &str)]) -> CatalogSnapshot {
    let mut schema = schema();
    for (position, edge) in targets {
        schema["positions"][position]["edges"][edge]["target"] = json!("tblA");
    }
    loaded(schema)
}

const TRACKER_ROWS: &str = "pipeline-[b:Bases WHERE b.Name == \"Pipeline Tracker\"]->-[d:Deals]->";

/// The check's errors of the one test of `walk` in an arm off `subject`, and
/// the keys it hands the run.
fn keys_of_test_against(catalog: &CatalogSnapshot, subject: &str, walk: &str) -> (Vec<String>, Vec<Json>) {
    let body = format!("function go() {{\n  {subject} {{\n    if (d is <{walk}>) {{\n      x = 1\n    }}\n  }}\n}}\n");
    let (found, keyed) = checked_against(catalog, &body);
    let keys = keyed.iter().flat_map(|(_, entries)| entries.as_array().into_iter().flatten().map(|entry| entry["keys"].clone())).collect();
    (errors(&found), keys)
}

/// A type test tells types apart, not where a record came from. Two bases
/// whose `Deals` tables the module gives one id are one type: the test checks
/// clean and is keyed by that id, and holds of a record of either base. With
/// an id each, the same test is exact, with no change to the program.
#[test]
fn an_earlier_hop_s_selection_is_accepted_whether_another_member_shares_the_type_or_not() {
    let shared = sharing_tbl_a(&[("Base \"Ops\"", "Deals")]);
    let (errored, keys) = keys_of_test_against(&shared, TRACKER_ROWS, OPS);
    assert_eq!(errored, Vec::<String>::new());
    assert_eq!(keys, [json!(["tblA"])], "keyed by the id both bases' tables share");

    let (errored, keys) = keys_of_test_against(&catalog(), OPS_ROWS, OPS);
    assert_eq!(errored, Vec::<String>::new());
    assert_eq!(keys, [json!(["tblB"])], "keyed by the Ops base's own table");
}

/// The plain `Base` reaching `tblB` as the Ops base does: the selection names
/// nothing the plain type does not reach, and is accepted as it is where the
/// plain type reaches nothing.
#[test]
fn an_earlier_hop_s_selection_is_accepted_when_the_plain_type_reaches_the_same_type() {
    let mut schema = schema();
    schema["positions"]["Base"]["edges"] = json!({ "Deals": { "target": "tblB" } });
    let (errored, keys) = keys_of_test_against(&loaded(schema), OPS_ROWS, OPS);
    assert_eq!(errored, Vec::<String>::new());
    assert_eq!(keys, [json!(["tblB"])]);
}

/// A WHERE that picks no member filters records the run cannot see, whatever
/// the plain type reaches.
#[test]
fn an_earlier_hop_s_where_that_picks_no_member_is_refused_whatever_the_plain_type_reaches() {
    let mut schema = schema();
    schema["positions"]["Base"]["edges"] = json!({ "Deals": { "target": "tblB" } });
    let (refused, _) = refused_test_against(&loaded(schema), OPS_ROWS, "pipeline-[o:Bases WHERE o.Region == \"EU\"]->-[:Deals]->");
    assert_eq!(refused.len(), 1, "{refused:#?}");
    assert!(refused[0].starts_with("MOV_IS_WALK_WHERE_UNDECIDED ") && refused[0].contains("picks no member"), "{refused:#?}");
}

/// The key of a hop's selection at `position`.
fn key_at(position: &str, hop: &str) -> String {
    let Ok(Expression::Traverse { steps, .. }) = expression_of_text(&format!("__movement_path_root__{hop}.`__probe__`")) else { panic!("{hop}") };
    let [TraversalStep::Edge(edge)] = steps.as_slice() else { panic!("{hop}") };
    refinement_key(position, &serde_json::to_value(edge.expression_filter.as_deref().unwrap()).unwrap())
}

/// Bases are reached through a workspace the host filed a selection for, and
/// that workspace's bases are a type of their own, whose `Ops` base holds
/// `Deals`. Whether the program also writes the plain `Bases` selection, which
/// a host then files as well, changes nothing the test says.
fn catalog_of_a_workspace_s_bases(plain_selection_filed: bool) -> CatalogSnapshot {
    let w1 = "-[w:Workspaces WHERE w.Name == \"W1\"]->";
    let ops = "-[b:Bases WHERE b.Name == \"Ops\"]->";
    let mut schema = schema();
    schema["positions"]["Workspace \"W1\""] = json!({ "properties": { "Name": "text" }, "edges": { "Bases": { "target": "Base in W1" } } });
    schema["positions"]["Base in W1"] = json!({ "properties": { "Name": "text" }, "edges": {} });
    schema["positions"]["Base \"Ops\""]["edges"] = json!({ "Deals": { "target": "tblD" } });
    schema["positions"]["tblD"] = json!({ "properties": { "Amount": "text" }, "edges": {}, "displayName": "Deals" });
    schema["refinements"][key_at("Workspace", w1)] = json!("Workspace \"W1\"");
    schema["selectedBy"][key_at("Workspace", w1)] = json!([0]);
    schema["refinements"][key_at("Base in W1", ops)] = json!("Base \"Ops\"");
    schema["selectedBy"][key_at("Base in W1", ops)] = json!([0]);
    if !plain_selection_filed {
        for table in ["refinements", "selectedBy"] {
            schema[table].as_object_mut().unwrap().remove(&key_at("Base", ops));
        }
    }
    loaded(schema)
}

/// What a test says does not move with another line of the program: a type
/// is named by the selections its own walk writes.
#[test]
fn a_type_test_s_verdict_does_not_move_with_a_selection_another_line_of_the_program_files() {
    let walk = "pipeline-[w:Workspaces WHERE w.Name == \"W1\"]->-[b:Bases WHERE b.Name == \"Ops\"]->-[:Deals]->";
    let subject = "pipeline-[w:Workspaces WHERE w.Name == \"W1\"]->-[b:Bases WHERE b.Name == \"Ops\"]->-[d:Deals]->";
    for plain_selection_filed in [false, true] {
        let (errored, keys) = keys_of_test_against(&catalog_of_a_workspace_s_bases(plain_selection_filed), subject, walk);
        assert_eq!(errored, Vec::<String>::new(), "plain selection filed: {plain_selection_filed}");
        assert_eq!(keys, [json!(["tblD"])], "plain selection filed: {plain_selection_filed}");
    }
}

/// A host that files its selections and names no part as deciding: a WHERE
/// of one part is decided by it, and one of several parts may be filtering
/// the picked base by the rest, which the key cannot say.
#[test]
fn with_no_parts_filed_a_where_of_one_part_selects_and_one_of_several_is_refused() {
    let mut schema = schema();
    schema.as_object_mut().unwrap().remove("selectedBy");
    let unfiled = loaded(schema);
    let (refused, _) = refused_test_against(&unfiled, OPS_ROWS, &format!("pipeline{OPS_IN_EU}-[:Deals]->"));
    assert_eq!(refused.len(), 1, "{refused:#?}");
    assert!(refused[0].starts_with("MOV_IS_WALK_WHERE_UNDECIDED ") && refused[0].contains("'Bases'"), "{refused:#?}");
    let (accepted, _) = refused_test_against(&unfiled, OPS_ROWS, OPS);
    assert_eq!(accepted, Vec::<String>::new());
}

/// Every list's entries reaching one type: the pin of `listName` only
/// selects a list, so the test is of the type and checks clean.
#[test]
fn an_earlier_hop_s_pin_is_accepted_whether_another_value_shares_the_type_or_not() {
    let walk = "pipeline-[:Workspaces]->-[e:Entries WHERE e.listName == \"A\"]->-[:Items]->";
    let shared = sharing_tbl_a(&[("Entry B", "Items")]);
    let (errored, keys) = keys_of_test_against(&shared, TRACKER_ROWS, walk);
    assert_eq!(errored, Vec::<String>::new());
    assert_eq!(keys, [json!(["tblA"])]);

    let (errored, keys) = keys_of_test_against(&catalog(), TRACKER_ROWS, &walk.replace("\"A\"", "\"B\""));
    assert_eq!(errored, Vec::<String>::new());
    assert_eq!(keys, [json!(["tblB"])], "keyed by the pinned entry's own table");
}
