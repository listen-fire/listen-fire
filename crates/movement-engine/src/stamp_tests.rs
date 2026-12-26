//! 0.18.2: a type's key is its module's own id, and the name a program
//! writes is only the name the type shows. A record's stamp is read as a key
//! first; a stamp that is the name one type shows (a run parked before the
//! change, a module not yet released again) finds that type; a name two
//! types show stops the run. Each run here is an arrival on `crm0`'s
//! `Deals` firing `sync(c)`, against a scripted host whose catalog the test
//! builds by hand, since no tool on this branch yet keys a type by an id
//! that differs from its name. The checker's word is not asked (the host
//! answers the check with no findings).

use std::cell::RefCell;

use serde_json::{Value as Json, json};

use crate::executor::{PendingRequest, Step};
use crate::js::Js;

/// A `Deals` table keyed `key`, showing `shown`, with a list of tags and an
/// edge to the notes keyed `note`, which no wait listens on.
pub(super) fn deals(key: &str, shown: Option<&str>) -> (String, Json) {
    let tags = json!({ "kind": "list", "of": "text" });
    let mut position = json!({ "properties": { "id": "text", "Name": "text", "Tags": tags }, "edges": { "Notes": { "target": "note", "writable": true, "listenable": false } } });
    if let Some(shown) = shown {
        position["displayName"] = json!(shown);
    }
    (key.to_string(), position)
}

/// `crm0`'s catalog: each of `tables`, the notes type (keyed `note`, shown
/// `Note`), and the root collection `Deals` landing on `root`.
pub(super) fn catalog(tables: &[(String, Json)], root: &str) -> Json {
    let mut positions = serde_json::Map::new();
    let mut writable = serde_json::Map::new();
    for (key, position) in tables {
        positions.insert(key.clone(), position.clone());
        writable.insert(key.clone(), json!({ "fields": { "Name": "text" }, "requiredFields": [], "resultShape": { "Name": "text" } }));
    }
    positions.insert("note".into(), json!({ "properties": { "id": "text", "Text": "text" }, "edges": {}, "displayName": "Note" }));
    writable.insert("note".into(), json!({ "fields": { "Text": "text" }, "requiredFields": [], "resultShape": { "Text": "text" } }));
    json!({ "adapters": { "crm": { "constructionArgs": [], "schemas": { "": {
        "positions": positions,
        "collections": { "Deals": { "target": root }, "Notes": { "target": "note" } },
        "supportsInPlaceUpdate": true,
        "writableRoots": writable,
    } } } }, "credentials": {}, "plugins": {} })
}

pub(super) struct Ran {
    pub(super) done: Json,
    calls: Vec<(String, Json)>,
    parked: Option<Json>,
    /// What each `trace.append` was asked to append.
    traced: Vec<Json>,
    /// The name of each lock the run asked for, in order.
    pub(super) locks: Vec<String>,
}

impl Ran {
    pub(super) fn failure(&self) -> String {
        self.done.get("failed").map(|failed| failed["error"]["message"].as_str().unwrap_or_default().to_string()).unwrap_or_default()
    }

    pub(super) fn completed(&self) -> bool {
        self.done.get("failed").is_none() && self.done.get("result").is_some()
    }

    pub(super) fn sent(&self, method: &str) -> Vec<&Json> {
        self.calls.iter().filter(|(called, _)| called == method).map(|(_, args)| args).collect()
    }

    /// The rows the run's result holds, one per write, link and delete.
    pub(super) fn writes(&self) -> Vec<Json> {
        let result = self.done.get("result").or_else(|| self.done.get("failed").and_then(|failed| failed.get("result")));
        let Some(writes) = result.and_then(|result| result.get("writes")) else { return Vec::new() };
        match crate::env::json_of_js(&crate::env::decode(writes).unwrap()) {
            Json::Array(rows) => rows,
            other => panic!("the writes are a list: {other}"),
        }
    }

    pub(super) fn parked(&self) -> Option<&Json> {
        self.parked.as_ref()
    }

    /// The `Name` each update set: what an `IS` branch wrote.
    pub(super) fn names_written(&self) -> Vec<Json> {
        self.sent("updateRecord").iter().map(|args| args["fields"]["Name"].clone()).collect()
    }
}

/// `body` as `sync(c)`'s, on an arrival whose record the module stamped
/// `stamp`, against `catalog`; resumed from `state` when given.
fn run(catalog: &Json, stamp: &str, body: &str, state: Option<&Json>) -> Ran {
    run_given(catalog, stamp, body, Given { resume: state, ..Given::default() })
}

/// What a run is given beyond its catalog, its arrival's stamp and its body.
#[derive(Default)]
pub(super) struct Given<'a> {
    /// The fields the module could not read of the arrival.
    pub(super) unread: &'a [&'a str],
    /// Declarations written after the connection, before the function.
    pub(super) prelude: &'a str,
    pub(super) resume: Option<&'a Json>,
    /// The check's stamps, by the paths of the program `run` writes.
    pub(super) stamps: Vec<Json>,
    /// What the host serves beyond the timer park.
    pub(super) serves: &'a [&'a str],
    pub(super) recording: Option<&'a str>,
    /// The arrival's `Name`, where it is not "Osprey".
    pub(super) named: Option<&'a str>,
    /// What a walk over each edge (by the field id it is asked for) finds:
    /// the records' positions, each `{adapterType, recordType, identity}`.
    pub(super) related: &'a [(&'a str, Json)],
    /// A rehearsal: every write is captured by the host and none is made.
    pub(super) dry_run: bool,
}

/// The program `run_given` runs, so a test can put the same text to the
/// check that the run is given.
pub(super) fn program_source(prelude: &str, body: &str) -> String {
    format!("import {{ crm }} from adapters\n\ncrm0 = connect crm\n\n{prelude}function sync(c: <crm0-[:Deals]->>) {{\n{body}}}\n\nlisten to crm0-[:Deals]-> fire sync\n")
}

pub(super) fn run_given(catalog: &Json, stamp: &str, body: &str, given: Given) -> Ran {
    let source = program_source(given.prelude, body);
    let name = given.named.unwrap_or("Osprey");
    let carried: Vec<(&str, Js)> = [("id", "deal-1"), ("Name", name)].into_iter().filter(|(field, _)| !given.unread.contains(field)).map(|(field, value)| (field, Js::str(value))).collect();
    let mut landing = vec![("recordId", Js::str("deal-1")), ("recordType", Js::str(stamp)), ("fields", crate::env::object_of(carried))];
    if !given.unread.is_empty() {
        landing.push(("unknown", Js::array(given.unread.iter().map(|field| Js::str(*field)).collect())));
    }
    let landing = crate::env::object_of(landing);
    let arrival = crate::env::object_of(vec![("adapterType", Js::str("crm")), ("edge", Js::str("Deals")), ("landing", landing)]);
    let event = crate::env::object_of(vec![("pipelineInputId", Js::str("p")), ("adapterType", Js::str("crm")), ("triggerType", Js::str("arrival")), ("arrival", arrival)]);
    let serves: Vec<&str> = ["park.sink.commitTimerPark"].into_iter().chain(given.serves.iter().copied()).collect();
    let mut input = json!({
        "entry": "segment", "source": source, "languageVersion": movement_parser::version::LANGUAGE_VERSION, "segmentId": "g1",
        "serves": serves, "now": "2026-12-24T12:00:00.000Z", "movementName": "sync",
        "event": crate::env::encode_plain(&event), "catalog": catalog,
    });
    if let Some(state) = given.resume {
        input["resume"] = json!({ "state": state });
    }
    if let Some(level) = given.recording {
        input["recording"] = json!({ "level": level });
    }
    if given.dry_run {
        input["dryRun"] = json!(true);
    }
    let mut methods = json!(["describe", "resolveEntity", "createRecord", "updateRecord", "linkRecords", "unlinkRecords", "getFieldValue"]);
    if !given.related.is_empty() {
        methods.as_array_mut().unwrap().push(json!("getRelated"));
    }
    let calls: RefCell<Vec<(String, Json)>> = RefCell::default();
    let parked: RefCell<Option<Json>> = RefCell::default();
    let traced: RefCell<Vec<Json>> = RefCell::default();
    let locks: RefCell<Vec<String>> = RefCell::default();
    let serve = |request: &PendingRequest| match (request.family, request.method.as_str()) {
        ("check", "program") => json!({ "value": { "diagnostics": [], "stamps": given.stamps } }),
        // The checker's own answer, as the JavaScript host forwards it.
        ("check", "compatible") => json!({ "value": movement_checker::compatible::compatible_json(&request.args.to_string()) }),
        ("adapters", "resolve") => json!({ "value": { "instance": "i1", "adapterType": "crm", "methods": methods } }),
        ("control.cancel", _) => json!({ "value": false }),
        ("locks", "acquire") => {
            fn texts(of: &Json, into: &mut Vec<String>) {
                match of {
                    Json::String(text) => into.push(text.clone()),
                    Json::Array(items) => items.iter().for_each(|item| texts(item, into)),
                    Json::Object(entries) => entries.values().for_each(|value| texts(value, into)),
                    _ => {}
                }
            }
            texts(&request.args, &mut locks.borrow_mut());
            json!({ "value": { "token": "k1" } })
        }
        ("locks", "release") => json!({}),
        ("trace", "append") => {
            traced.borrow_mut().push(request.args.clone());
            json!({})
        }
        ("park.waits", "mark") => json!({ "value": { "mark": 0 } }),
        ("clock", "now") => json!({ "value": { "nowIso": "2026-12-24T12:00:00.000Z" } }),
        ("park.sink", "commitTimerPark") => {
            *parked.borrow_mut() = Some(request.args["state"].clone());
            json!({})
        }
        ("adapters", "call") => {
            let method = request.args["method"].as_str().unwrap().to_string();
            let args = match crate::env::decode(&request.args["args"]) {
                Ok(args) => crate::env::json_of_js(&args),
                Err(e) => panic!("{method}'s arguments: {e}"),
            };
            calls.borrow_mut().push((method.clone(), args.clone()));
            let field = |name: &str| json!({ "fieldId": name, "displayName": name, "kind": "string", "writable": true, "required": false });
            let result = match method.as_str() {
                "describe" => json!({ "typeId": args["recordType"], "displayName": args["recordType"], "fields": [field("Name"), field("Text")], "references": [] }),
                "resolveEntity" => json!({ "candidates": [] }),
                "createRecord" => json!({ "adapterType": "crm", "externalId": "made-1", "recordType": args["recordType"], "data": {} }),
                "updateRecord" => json!({ "adapterType": "crm", "externalId": args["externalId"], "recordType": args["recordType"], "data": {} }),
                "linkRecords" => json!({ "created": true }),
                "unlinkRecords" => json!({ "removed": true }),
                "getRelated" => {
                    let field = args["fieldId"].as_str().unwrap_or_default();
                    let found = given.related.iter().find(|(edge, _)| *edge == field).map(|(_, positions)| positions.clone());
                    let found = found.unwrap_or_else(|| panic!("a walk over '{field}', which the test does not answer: {args}"));
                    Json::Array(found.as_array().unwrap().iter().map(|position| json!({ "position": position })).collect())
                }
                // The arrival's own cells; any other the module leaves out,
                // as Airtable leaves out an empty one.
                "getFieldValue" => match args["fieldId"].as_str() {
                    Some("id") => json!("deal-1"),
                    Some("Name") => json!(name),
                    _ => Json::Null,
                },
                other => panic!("unexpected adapter method {other}"),
            };
            json!({ "value": { "result": crate::env::encode_plain(&crate::env::js_of_json(&result)) } })
        }
        other => panic!("unexpected {other:?}"),
    };
    let mut segment = crate::begin(&input.to_string()).unwrap();
    let mut step = segment.start().unwrap();
    let mut outstanding = std::collections::VecDeque::new();
    let done = loop {
        match step {
            Step::Done(done) => break done,
            Step::Pending(pending) => {
                outstanding.extend(pending);
                let request = outstanding.pop_front().expect("a request to answer");
                let answer = crate::read_answer(&serve(&request).to_string()).unwrap();
                step = segment.answer(request.id, answer).unwrap();
            }
        }
    };
    Ran { done, calls: calls.into_inner(), parked: parked.into_inner(), traced: traced.into_inner(), locks: locks.into_inner() }
}

/// A note written off the arrival: the type it creates is read off the
/// record's own type, found by its stamp.
const NOTE_OFF_THE_ARRIVAL: &str = "  write c-[:Notes]-> { Text: \"x\" }\n";

/// The note's create, and the parent it was sent under: the stamp as the
/// module gave it, whatever the engine read it as.
fn note_created(ran: &Ran) -> (Json, Json) {
    let created = ran.sent("createRecord");
    assert_eq!(created.len(), 1, "one note created: {}", ran.done);
    (created[0]["recordType"].clone(), created[0]["parentLinks"][0]["recordType"].clone())
}

#[test]
fn a_stamp_that_is_a_key_finds_its_position() {
    let ran = run(&catalog(&[deals("tblA", Some("Deals"))], "tblA"), "tblA", NOTE_OFF_THE_ARRIVAL, None);
    assert!(ran.completed(), "{}", ran.done);
    assert_eq!(note_created(&ran), (json!("note"), json!("tblA")));
}

#[test]
fn a_stamp_that_is_one_types_name_finds_it() {
    let ran = run(&catalog(&[deals("tblA", Some("Deals"))], "tblA"), "Deals", NOTE_OFF_THE_ARRIVAL, None);
    assert!(ran.completed(), "{}", ran.done);
    assert_eq!(note_created(&ran), (json!("note"), json!("Deals")), "the module is sent its own stamp back");
}

#[test]
fn a_stamp_two_types_show_stops_the_run_naming_both() {
    let ran = run(&catalog(&[deals("tblA", Some("Deals")), deals("tblB", Some("Deals"))], "tblA"), "Deals", NOTE_OFF_THE_ARRIVAL, None);
    let failure = ran.failure();
    assert!(failure.contains("'Deals'") && failure.contains("'tblA'") && failure.contains("'tblB'"), "{}", ran.done);
    assert!(ran.sent("createRecord").is_empty(), "nothing is written: {}", ran.done);
}

/// What `IS <crm0-[:written]->>` decides of the arrival, written to it.
fn is_test(catalog: &Json, stamp: &str, written: &str) -> Vec<Json> {
    let body = format!("  if (c IS <crm0-[:{written}]->>) {{\n    write c {{ Name: \"yes\" }}\n  }} else {{\n    write c {{ Name: \"no\" }}\n  }}\n");
    let ran = run(catalog, stamp, &body, None);
    assert!(ran.completed(), "{}", ran.done);
    ran.names_written()
}

#[test]
fn a_record_stamped_with_an_id_is_the_type_whose_name_is_written() {
    let catalog = catalog(&[deals("tblA", Some("Deals"))], "tblA");
    assert_eq!(is_test(&catalog, "tblA", "Deals"), [json!("yes")]);
    assert_eq!(is_test(&catalog, "tblA", "Note"), [json!("no")], "another type's name");
}

#[test]
fn a_record_an_older_module_stamped_with_a_name_is_the_type_that_shows_it() {
    let catalog = catalog(&[deals("tblA", Some("Deals"))], "tblA");
    assert_eq!(is_test(&catalog, "Deals", "Deals"), [json!("yes")]);
    assert_eq!(is_test(&catalog, "Deals", "Note"), [json!("no")], "another type's name");
}

/// The coordinator's ruling: the written name is program text, read by the
/// name a type shows and never as a key; only the stamp is read key first.
#[test]
fn a_written_name_is_the_type_that_shows_it_not_the_type_keyed_by_it() {
    let catalog = catalog(&[deals("Deals", Some("Old Deals")), deals("tblB", Some("Deals"))], "tblB");
    assert_eq!(is_test(&catalog, "tblB", "Deals"), [json!("yes")], "the type that shows the name");
    assert_eq!(is_test(&catalog, "Deals", "Deals"), [json!("no")], "the type keyed by the name, which shows another");
}

/// A run parked before 0.18.2 holds a written record's type by its name.
/// Resumed after the change, where the catalog keys that type by its id and
/// shows it by that name, the run finds its type: a note is written off the
/// handle and the handle is the type its name is written as.
#[test]
fn a_run_parked_with_a_deals_handle_resumes_and_finds_its_type() {
    let body = "  d = write crm0-[:Deals]-> { Name: \"new\" }\n  await sleep(1h)\n  write d-[:Notes]-> { Text: \"x\" }\n  if (d IS <crm0-[:Deals]->>) {\n    write d { Name: \"yes\" }\n  } else {\n    write d { Name: \"no\" }\n  }\n";
    let before = catalog(&[deals("Deals", None)], "Deals");
    let parked = run(&before, "Deals", body, None);
    let state = parked.parked.unwrap_or_else(|| panic!("no timer park committed: {}", parked.done));
    assert!(state.to_string().contains(r#"["targetType","Deals"]"#), "the park holds the handle's type by its name: {state}");
    let after = catalog(&[deals("tblA", Some("Deals"))], "tblA");
    let resumed = run(&after, "tblA", body, Some(&state));
    assert!(resumed.completed(), "{}", resumed.done);
    assert_eq!(note_created(&resumed), (json!("note"), json!("Deals")), "the module is sent the held stamp back");
    assert_eq!(resumed.names_written(), [json!("yes")]);
}

/// `crm0` where two types, `tblA` and `tblB`, show `Deals`.
pub(super) fn two_deals() -> Json {
    catalog(&[deals("tblA", Some("Deals")), deals("tblB", Some("Deals"))], "tblA")
}

/// The run stopped with the stamp function's one message, naming the name
/// and both types, and wrote nothing.
pub(super) fn stopped_naming_both(ran: &Ran) {
    let failure = ran.failure();
    assert!(failure.contains("a record's type is 'Deals'") && failure.contains("'tblA'") && failure.contains("'tblB'"), "{}", ran.done);
    assert!(ran.sent("createRecord").is_empty(), "nothing is written: {}", ran.done);
}

/// A field read off the arrival: which type declares it a list depends on
/// which type the record is, and a stamp two types show cannot say. Read
/// as no type, the list would be absent rather than empty.
#[test]
fn a_field_read_off_a_record_whose_stamp_two_types_show_stops_the_run() {
    stopped_naming_both(&run(&two_deals(), "Deals", "  t = c.Tags\n  write crm0-[:Notes]-> { Text: \"x\" }\n", None));
}

/// The waits a fired function's trigger opens: whether the record's type
/// listens on the edge depends on which type the record is. Read as no
/// type, the record would be taken at its word, and a wait opened on an
/// edge neither type listens on.
#[test]
fn a_wait_off_a_record_whose_stamp_two_types_show_stops_the_run() {
    let given = Given { stamps: vec![json!({ "path": "/statements/2/params/0", "opensWaits": ["Notes"] })], serves: &["park.waits.open"], ..Given::default() };
    stopped_naming_both(&run_given(&two_deals(), "Deals", "  write crm0-[:Notes]-> { Text: \"x\" }\n", given));
}

/// A run's recording of a record as plain data reads the fields its type
/// declares. A recording only observes: what it records of a record whose
/// stamp two types show is the one message, and the run ends as it ends
/// with no recording.
#[test]
fn a_recording_of_a_record_whose_stamp_two_types_show_says_why() {
    let body = "  v = c\n  write crm0-[:Notes]-> { Text: \"x\" }\n";
    let recorded = run_given(&two_deals(), "Deals", body, Given { recording: Some("values"), ..Given::default() });
    let unrecorded = run_given(&two_deals(), "Deals", body, Given { recording: Some("none"), ..Given::default() });
    assert_eq!(recorded.completed(), unrecorded.completed(), "{} / {}", recorded.done, unrecorded.done);
    let traced = Json::Array(recorded.traced).to_string();
    assert!(traced.contains("a record's type is 'Deals'") && traced.contains("'tblA'") && traced.contains("'tblB'"), "{traced}");
}

/// The resume above, its held handle tested against a declared node: the
/// checker compares the type the handle's stamp names, so the `Deals` the
/// park holds is the `tblA` that shows it.
#[test]
fn a_held_handle_resumed_fits_a_declared_node_by_the_type_its_stamp_names() {
    let given = |state| Given { prelude: "node DealShape {\n  Name: <text>\n}\n\n", resume: state, ..Given::default() };
    let body = "  d = write crm0-[:Deals]-> { Name: \"new\" }\n  await sleep(1h)\n  if (d IS <DealShape>) {\n    write d { Name: \"yes\" }\n  } else {\n    write d { Name: \"no\" }\n  }\n";
    let parked = run_given(&catalog(&[deals("Deals", None)], "Deals"), "Deals", body, given(None));
    let state = parked.parked.unwrap_or_else(|| panic!("no timer park committed: {}", parked.done));
    let resumed = run_given(&catalog(&[deals("tblA", Some("Deals"))], "tblA"), "tblA", body, given(Some(&state)));
    assert!(resumed.completed(), "{}", resumed.done);
    assert_eq!(resumed.names_written(), [json!("yes")]);
}

/// A write's explicit type is program text: it is read by the name a type
/// shows, among the types the edge lands on, as the checker reads it, and
/// the module is handed the key. The notes type is keyed `note` and shows
/// `Note`.
#[test]
fn a_writes_explicit_type_is_sent_to_the_module_as_the_key_it_stands_for() {
    let ran = run(&catalog(&[deals("tblA", Some("Deals"))], "tblA"), "tblA", "  write c-[:Notes]-><Note> { Text: \"x\" }\n", None);
    assert!(ran.completed(), "{}", ran.done);
    assert_eq!(note_created(&ran), (json!("note"), json!("tblA")));
}

/// A root collection's name is the address of the type it lands on, and the
/// name a type shows is read last: the collection `Deals` lands on `tblB`
/// (shown `Ops Deals`), while `tblA`, which has no notes, shows `Deals`. A
/// record written to the collection is a `tblB`, and a note is written off
/// it.
#[test]
fn a_collection_names_its_target_before_a_type_that_shows_its_name() {
    let (_, mut shown) = deals("tblA", Some("Deals"));
    shown["edges"] = json!({});
    let catalog = catalog(&[("tblA".to_string(), shown), deals("tblB", Some("Ops Deals"))], "tblB");
    let ran = run(&catalog, "tblB", "  d = write crm0-[:Deals]-> { Name: \"new\" }\n  write d-[:Notes]-> { Text: \"x\" }\n", None);
    assert!(ran.completed(), "{}", ran.done);
    let created: Vec<&Json> = ran.sent("createRecord").iter().map(|args| &args["recordType"]).collect();
    assert_eq!(created, [&json!("tblB"), &json!("note")], "{}", ran.done);
}

/// The real checker's stamps on `source` against `catalog`, handed to a run
/// as its host's check.
pub(super) fn checked_stamps(catalog: &Json, source: &str) -> Vec<Json> {
    let program = crate::program::parse(source).unwrap().program;
    let snapshot = serde_json::from_value(catalog.clone()).unwrap();
    let options = movement_checker::CheckOptions { upgrading_from: None, limiting_function: None, zones: &crate::env_services::EnvZones };
    movement_checker::answer::check_answer(&program, &snapshot, options).stamps
}

/// A field's type borrowed by its path names the type by the name it shows,
/// as the check reads it: `<crm0-[:Deals]->.Stage>` is `tblA`'s `Stage`,
/// since `tblA` shows `Deals`, and the run lists the members the check
/// typed it with.
#[test]
fn a_field_type_borrowed_by_path_is_found_by_the_name_its_type_shows() {
    let (key, mut position) = deals("tblA", Some("Deals"));
    position["properties"]["Stage"] = json!({ "kind": "enum", "options": ["Seed", "Series A"] });
    let catalog = catalog(&[(key, position)], "tblA");
    let body = "  stages = members(<crm0-[:Deals]->.Stage>)\n  write c-[:Notes]-> { Text: Text.join(stages, \", \") }\n";
    let stamps = checked_stamps(&catalog, &program_source("", body));
    let ran = run_given(&catalog, "tblA", body, Given { stamps, ..Given::default() });
    assert!(ran.completed(), "{}", ran.done);
    assert_eq!(ran.sent("createRecord")[0]["fields"]["Text"], json!("Seed, Series A"), "{}", ran.done);
}

/// A field's type borrowed off a declared node (`<Ops.Kind>`) is the type the
/// node's field resolved to where the node is written: here itself borrowed
/// off the connection, so the run lists the connection's members, not text.
#[test]
fn a_field_type_borrowed_off_a_declared_node_is_the_type_its_field_resolved_to() {
    let (key, mut position) = deals("tblA", Some("Deals"));
    position["properties"]["Stage"] = json!({ "kind": "enum", "options": ["Seed", "Series A"] });
    let catalog = catalog(&[(key, position)], "tblA");
    let prelude = "node Ops {\n  Kind: <crm0-[:Deals]->.Stage>\n}\n\n";
    let body = "  stages = members(<Ops.Kind>)\n  write c-[:Notes]-> { Text: Text.join(stages, \", \") }\n";
    let source = program_source(prelude, body);
    let stamps = checked_stamps(&catalog, &source);
    let ran = run_given(&catalog, "tblA", body, Given { stamps, prelude, ..Given::default() });
    assert!(ran.completed(), "{}", ran.done);
    assert_eq!(ran.sent("createRecord")[0]["fields"]["Text"], json!("Seed, Series A"), "{}", ran.done);
}

/// A root write's explicit type is read as the checker reads it, among the
/// types the collection lands on, and the module is handed the key: the
/// notes type is keyed `note` and shows `Note`.
#[test]
fn a_root_writes_explicit_type_is_sent_to_the_module_as_the_key_it_stands_for() {
    let ran = run(&catalog(&[deals("tblA", Some("Deals"))], "tblA"), "tblA", "  write crm0-[:Notes]-><Note> { Text: \"x\" }\n", None);
    assert!(ran.completed(), "{}", ran.done);
    let created: Vec<&Json> = ran.sent("createRecord").iter().map(|args| &args["recordType"]).collect();
    assert_eq!(created, [&json!("note")], "{}", ran.done);
}
