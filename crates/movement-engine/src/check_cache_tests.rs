//! The check's answer as a cache (crate::check_cache), through the segment
//! wire: a stretch handed a kept answer whose key matches checks nothing
//! and searches no code ahead on a wake; any part of the key changed, it
//! checks as with nothing kept and hands the fresh answer back.

use serde_json::{Value as Json, json};

use crate::check_cache::{KeyBase, engine_build};
use crate::executor::{PendingRequest, Step};

/// Calls a plugin and a library's function, then sleeps an hour.
const SOURCE: &str = "import { fetchUrl } from plugins\nimport { helper } from \"lib/tools\"\n\nfunction Go() {\n  page = fetchUrl(\"stamp\")\n  a = helper(1)\n  await sleep(1h)\n  return a\n}\n";
const LIBRARY: &str = "export function helper(n: <number>): <number> {\n  return n + 1\n}\n";

fn catalog() -> Json {
    json!({
        "adapters": {}, "credentials": {},
        "plugins": { "fetch_url": { "args": ["url"], "requiredArgs": ["url"], "priced": false, "output": { "kind": "value", "type": "text" } } },
        "files": { "lib/tools": { "source": LIBRARY } },
        "models": ["model-a"],
    })
}

fn input(catalog: Json, cache: Option<Json>) -> Json {
    let mut input = json!({
        "entry": "segment", "source": SOURCE, "languageVersion": movement_parser::version::LANGUAGE_VERSION, "segmentId": "g1",
        "serves": ["park.sink.commitTimerPark"], "now": "2026-12-27T12:00:00.000Z", "event": null, "movementName": "Go", "args": [],
        "recordsReturned": true, "nativeCheck": true, "catalog": catalog,
    });
    if let Some(cache) = cache {
        input["checkCache"] = cache;
    }
    input
}

/// A segment of `input` driven to its end: its `done`, and the state a
/// timer park committed, if one did.
fn drive(input: &Json) -> (Json, Option<Json>) {
    let mut segment = crate::begin(&input.to_string()).unwrap();
    let mut step = segment.start().unwrap();
    let mut outstanding = std::collections::VecDeque::new();
    let mut parked = None;
    loop {
        match step {
            Step::Done(done) => return (done, parked),
            Step::Pending(pending) => {
                outstanding.extend(pending);
                let request: PendingRequest = outstanding.pop_front().expect("a request to answer");
                let answer = match (request.family, request.method.as_str()) {
                    ("control.cancel", _) => json!({ "value": false }),
                    ("llm.transforms", "invoke") => json!({ "value": crate::env::encode_plain(&crate::env::js_of_json(&json!({ "text": "page" }))) }),
                    ("clock", "now") => json!({ "value": { "nowIso": "2026-12-27T12:00:00.000Z" } }),
                    ("park.sink", "commitTimerPark") => {
                        parked = Some(request.args["state"].clone());
                        json!({})
                    }
                    ("check", "program") => panic!("the host's check was asked"),
                    _ => json!({}),
                };
                step = segment.answer(request.id, crate::read_answer(&answer.to_string()).unwrap()).unwrap();
            }
        }
    }
}

fn first_run() -> (Json, Json, Json) {
    let (done, parked) = drive(&input(catalog(), Some(json!({}))));
    assert_eq!(done["check"], json!("whole"), "{done}");
    let fresh = done["freshCheck"].clone();
    assert!(fresh["key"].is_string() && fresh["answer"].is_object(), "{done}");
    (done, fresh, parked.expect("the run parked"))
}

fn without_check_members(mut done: Json) -> Json {
    let object = done.as_object_mut().unwrap();
    object.remove("check");
    object.remove("freshCheck");
    done
}

#[test]
fn the_entry_made_without_a_run_is_the_one_a_run_hands_back() {
    let (_, fresh, _) = first_run();
    let request = json!({ "source": SOURCE, "languageVersion": movement_parser::version::LANGUAGE_VERSION, "catalog": catalog() });
    assert_eq!(crate::run::check_cache_entry(&request.to_string()), json!({ "freshCheck": fresh }));
    let mut refused = catalog();
    refused["plugins"] = json!({});
    let request = json!({ "source": SOURCE, "languageVersion": movement_parser::version::LANGUAGE_VERSION, "catalog": refused });
    assert_eq!(crate::run::check_cache_entry(&request.to_string()), json!({ "refused": true }));
}

/// Handed an entry kept for the text, the host's request is decided by the
/// engine's own key, as a stretch handed it is: a match makes no check, a
/// miss checks and hands back the fresh entry.
#[test]
fn an_entry_asked_for_with_a_kept_one_is_decided_by_the_key() {
    let (_, fresh, _) = first_run();
    let request = json!({ "source": SOURCE, "languageVersion": movement_parser::version::LANGUAGE_VERSION, "catalog": catalog(), "kept": fresh });
    assert_eq!(crate::run::check_cache_entry(&request.to_string()), json!({ "matches": true }));
    let mut other = fresh.clone();
    other["key"] = json!("another key");
    let request = json!({ "source": SOURCE, "languageVersion": movement_parser::version::LANGUAGE_VERSION, "catalog": catalog(), "kept": other });
    assert_eq!(crate::run::check_cache_entry(&request.to_string()), json!({ "freshCheck": fresh }));
}

#[test]
fn a_host_that_keeps_no_check_gets_no_check_members() {
    let (done, _) = drive(&input(catalog(), None));
    assert!(done.get("check").is_none() && done.get("freshCheck").is_none(), "{done}");
}

#[test]
fn a_second_run_handed_the_kept_answer_makes_no_check_and_ends_alike() {
    let (first, fresh, _) = first_run();
    let (second, _) = drive(&input(catalog(), Some(json!({ "kept": fresh }))));
    assert_eq!(second["check"], json!("cached"), "{second}");
    assert!(second.get("freshCheck").is_none());
    assert_eq!(without_check_members(first.clone()), without_check_members(second));
    // Today's run, with nothing kept, ends the same too.
    assert_eq!(drive(&input(catalog(), None)).0, without_check_members(first));
}

#[test]
fn a_wake_handed_the_kept_answer_makes_no_check_and_searches_no_code_ahead() {
    let (_, fresh, parked) = first_run();
    let mut wake = input(catalog(), Some(json!({ "kept": fresh })));
    wake["resume"] = json!({ "state": parked });
    let (cached, _) = drive(&wake);
    assert_eq!(cached["check"], json!("cached"), "{cached}");
    // The same wake with nothing kept checks only the code still ahead.
    wake["checkCache"] = json!({});
    let (checked, _) = drive(&wake);
    assert_eq!(checked["check"], json!("stillAhead"), "{checked}");
    assert!(checked.get("freshCheck").is_none(), "an answer that depends on the parked state is not kept");
    assert_eq!(without_check_members(cached), without_check_members(checked.clone()));
    wake.as_object_mut().unwrap().remove("checkCache");
    assert_eq!(drive(&wake).0, without_check_members(checked));
}

#[test]
fn a_wake_after_the_catalog_changed_checks_the_code_ahead_and_forgives_code_run() {
    let (_, fresh, parked) = first_run();
    // The plugin the run already called now needs a second argument: a
    // whole check refuses the call, the check of the code ahead forgives it.
    let mut changed = catalog();
    changed["plugins"]["fetch_url"]["args"] = json!(["url", "depth"]);
    changed["plugins"]["fetch_url"]["requiredArgs"] = json!(["url", "depth"]);
    assert_eq!(drive(&input(changed.clone(), None)).0["thrown"]["code"], json!("MOVENG_CHECK"));
    let mut wake = input(changed, Some(json!({ "kept": fresh })));
    wake["resume"] = json!({ "state": parked });
    let (done, _) = drive(&wake);
    assert_eq!(done["check"], json!("stillAhead"), "{done}");
    assert!(done.get("result").is_some(), "{done}");
    wake.as_object_mut().unwrap().remove("checkCache");
    assert_eq!(drive(&wake).0, without_check_members(done));
}

/// Each part of the key, changed: the stretch checks afresh and hands back
/// a fresh answer under another key.
#[test]
fn each_part_of_the_key_changed_checks_afresh() {
    let (_, fresh, _) = first_run();
    let kept = json!({ "kept": fresh.clone() });
    let fresh_key = |done: &Json| {
        assert_eq!(done["check"], json!("whole"), "{done}");
        assert_ne!(done["freshCheck"]["key"], fresh["key"]);
    };
    // A changed model list.
    let mut models = catalog();
    models["models"] = json!(["model-b"]);
    fresh_key(&drive(&input(models, Some(kept.clone()))).0);
    // An imported file changed.
    let mut file = catalog();
    file["files"]["lib/tools"]["source"] = json!(LIBRARY.replace("n + 1", "n + 2"));
    fresh_key(&drive(&input(file, Some(kept.clone()))).0);
    // A changed text.
    let mut text = input(catalog(), Some(kept.clone()));
    text["source"] = json!(format!("{SOURCE}\n"));
    fresh_key(&drive(&text).0);
    // A changed pin, held compatible with this release.
    let mut pin = input(catalog(), Some(kept.clone()));
    let own = movement_parser::version::LANGUAGE_VERSION;
    let compatible = format!("{}.0", own.rsplit_once('.').unwrap().0);
    assert_ne!(compatible, own, "the test needs another pin of this release's key");
    pin["languageVersion"] = json!(compatible);
    fresh_key(&drive(&pin).0);
    // An answer made by another engine build.
    let checked = movement_parser::catalog::types::CatalogSnapshot::load(&catalog().to_string()).unwrap();
    let systems = Some(&[][..]);
    let other = KeyBase::new("another build", SOURCE, own, &catalog().to_string(), &checked).key(systems, &Default::default());
    assert_ne!(KeyBase::new(engine_build(), SOURCE, own, &catalog().to_string(), &checked).key(systems, &Default::default()), other);
    let mut forged = fresh.clone();
    forged["key"] = json!(other);
    let (done, _) = drive(&input(catalog(), Some(json!({ "kept": forged }))));
    assert_eq!(done["check"], json!("whole"), "{done}");
    assert_eq!(done["freshCheck"]["key"], fresh["key"], "this build's own key");
}

/// Built from the registry, the parser's and the checker's sources are not
/// beside the engine, so only their versions tell one release's from another's.
#[test]
fn the_build_part_of_the_key_names_the_engine_parser_and_checker_versions() {
    let build = engine_build();
    for named in [
        format!("engine {}", env!("CARGO_PKG_VERSION")),
        format!("parser {}", movement_parser::version::LANGUAGE_VERSION),
        format!("checker {}", movement_checker::CHECKER_VERSION),
    ] {
        assert!(build.contains(&named), "{build} names {named}");
    }
}

/// Two systems of one module, `team` and `other`; the program connects
/// `team` only.
const ONE_SYSTEM: &str = "import { chat } from adapters\nimport { team } from credentials\n\nc = connect chat using team\n\nfunction Go() {\n  await sleep(1h)\n  return 1\n}\n\nfunction Named(company: <c-[:Company]->>) {\n  return company.Name\n}\n";

fn two_systems() -> Json {
    let schema = |field: &str| json!({ "positions": { "Company": { "properties": { field: "text" }, "edges": {} } }, "collections": { "Companies": { "target": "Company" } }, "writableRoots": {} });
    json!({
        "adapters": { "chat": { "constructionArgs": [{ "kind": "credential", "name": "credentials", "required": true }], "schemas": { "team": schema("Name"), "other": schema("Name") } } },
        "credentials": { "team": { "adapters": ["chat"] }, "other": { "adapters": ["chat"] } },
        "plugins": {},
    })
}

fn one_system_input(catalog: Json, cache: Json) -> Json {
    let mut input = input(catalog, Some(cache));
    input["source"] = json!(ONE_SYSTEM);
    input
}

#[test]
fn a_system_the_text_does_not_use_is_not_part_of_the_key() {
    let (first, _) = drive(&one_system_input(two_systems(), json!({})));
    assert_eq!(first["check"], json!("whole"), "{first}");
    let fresh = first["freshCheck"].clone();
    let connections: Vec<&Json> = fresh["systems"].as_array().expect("the systems the check read").iter().map(|read| &read["connection"]).collect();
    assert_eq!(connections, [&json!("team")], "{fresh}");
    // The system the program does not use, described again with a field added.
    let mut other_changed = two_systems();
    other_changed["adapters"]["chat"]["schemas"]["other"]["positions"]["Company"]["properties"]["Stage"] = json!("text");
    let (cached, _) = drive(&one_system_input(other_changed, json!({ "kept": fresh.clone() })));
    assert_eq!(cached["check"], json!("cached"), "{cached}");
    assert_eq!(without_check_members(cached), without_check_members(first));
    // The system it uses, changed: checked afresh.
    let mut team_changed = two_systems();
    team_changed["adapters"]["chat"]["schemas"]["team"]["positions"]["Company"]["properties"]["Stage"] = json!("text");
    let (checked, _) = drive(&one_system_input(team_changed, json!({ "kept": fresh.clone() })));
    assert_eq!(checked["check"], json!("whole"), "{checked}");
    assert_ne!(checked["freshCheck"]["key"], fresh["key"]);
}

#[test]
fn a_check_that_read_every_system_keys_them_all() {
    let own = movement_parser::version::LANGUAGE_VERSION;
    let key = |catalog: &Json, systems: Option<&[crate::check_cache::SystemRead]>| {
        let checked = movement_parser::catalog::types::CatalogSnapshot::load(&catalog.to_string()).unwrap();
        KeyBase::new(engine_build(), ONE_SYSTEM, own, &catalog.to_string(), &checked).key(systems, &Default::default())
    };
    let mut other_changed = two_systems();
    other_changed["adapters"]["chat"]["schemas"]["other"]["positions"]["Company"]["properties"]["Stage"] = json!("text");
    let team = [crate::check_cache::SystemRead { adapter: "chat".into(), connection: "team".into(), schema: "team".into() }];
    assert_eq!(key(&two_systems(), Some(&team)), key(&other_changed, Some(&team)));
    assert_ne!(key(&two_systems(), None), key(&other_changed, None));
    // A system the check looked for and did not find, described later: a miss.
    let mut gone = two_systems();
    gone["adapters"]["chat"]["schemas"].as_object_mut().unwrap().remove("team");
    assert_ne!(key(&gone, Some(&team)), key(&two_systems(), Some(&team)));
    let (_, reads) = movement_parser::catalog::snapshot::noting_schema_reads(movement_parser::catalog::snapshot::note_every_schema_read);
    assert!(reads.every, "work that reads every description says so");
}

/// The catalog as text, `team`'s and `other`'s fields in the orders given.
fn catalog_text(team_fields: &str, other_fields: &str) -> String {
    let schema = |fields: &str| format!(r#"{{"positions":{{"Company":{{"properties":{{{fields}}},"edges":{{}}}}}},"collections":{{"Companies":{{"target":"Company"}}}},"writableRoots":{{}}}}"#);
    format!(
        r#"{{"adapters":{{"chat":{{"constructionArgs":[{{"kind":"credential","name":"credentials","required":true}}],"schemas":{{"team":{},"other":{}}}}}}},"credentials":{{"team":{{"adapters":["chat"]}},"other":{{"adapters":["chat"]}}}},"plugins":{{}}}}"#,
        schema(team_fields),
        schema(other_fields)
    )
}

/// The check lists a position's fields in the order the catalog has them
/// ("it has: Name, Stage"), so a catalog served with a system's fields
/// reordered is another catalog to it: the key reads the text's order.
#[test]
fn a_system_described_with_its_fields_in_another_order_is_another_key() {
    let own = movement_parser::version::LANGUAGE_VERSION;
    let key = |text: &str, systems: Option<&[crate::check_cache::SystemRead]>| {
        let checked = movement_parser::catalog::types::CatalogSnapshot::load(text).unwrap();
        KeyBase::new(engine_build(), ONE_SYSTEM, own, text, &checked).key(systems, &Default::default())
    };
    let team = [crate::check_cache::SystemRead { adapter: "chat".into(), connection: "team".into(), schema: "team".into() }];
    let (name_first, stage_first) = (r#""Name":"text","Stage":"text""#, r#""Stage":"text","Name":"text""#);
    let base = catalog_text(name_first, name_first);
    assert_ne!(key(&base, Some(&team)), key(&catalog_text(stage_first, name_first), Some(&team)), "a system the check read, its fields reordered");
    assert_ne!(key(&base, None), key(&catalog_text(name_first, stage_first), None), "a check that read every system");
    assert_eq!(key(&base, Some(&team)), key(&catalog_text(name_first, stage_first), Some(&team)), "a system the check did not read stays out of the key, reordered or not");
    assert_eq!(key(&base, Some(&team)), key(&base, Some(&team)));
}

/// Reads the date in a time zone, so its check asks the zone database.
const READS_A_ZONE: &str = "function Go() {\n  today = Date.today(\"Europe/London\")\n  return 1\n}\n";

/// The zone database of a runtime that knows no zone.
struct NoZones;

impl movement_checker::host::ZoneLookup for NoZones {
    fn is_zone(&self, _zone: &str) -> bool {
        false
    }
}

#[test]
fn a_zone_whose_standing_changed_misses_the_key() {
    let mut first = input(catalog(), Some(json!({})));
    first["source"] = json!(READS_A_ZONE);
    let (done, _) = drive(&first);
    assert_eq!(done["check"], json!("whole"), "{done}");
    let fresh = done["freshCheck"].clone();
    assert_eq!(fresh["zones"], json!(["Europe/London"]), "the check asked the zone: {fresh}");
    let own = movement_parser::version::LANGUAGE_VERSION;
    let checked = movement_parser::catalog::types::CatalogSnapshot::load(&catalog().to_string()).unwrap();
    let base = KeyBase::new(engine_build(), READS_A_ZONE, own, &catalog().to_string(), &checked);
    let kept: crate::check_cache::KeptCheck = serde_json::from_value(fresh.clone()).unwrap();
    // Known when the entry was made, unknown now: a miss.
    assert!(base.matches(&kept, &crate::env_services::EnvZones));
    assert!(!base.matches(&kept, &NoZones));
    // Unknown when the entry was made, known now: the stretch checks afresh.
    let mut then_unknown = fresh.clone();
    then_unknown["key"] = json!(base.key(Some(&[]), &[("Europe/London".to_string(), false)].into_iter().collect()));
    let mut again = first.clone();
    again["checkCache"] = json!({ "kept": then_unknown });
    let (checked_again, _) = drive(&again);
    assert_eq!(checked_again["check"], json!("whole"), "{checked_again}");
    assert_eq!(checked_again["freshCheck"]["key"], fresh["key"]);
    // The zone's standing as it was: the kept answer serves.
    again["checkCache"] = json!({ "kept": fresh });
    assert_eq!(drive(&again).0["check"], json!("cached"));
}

/// The corpora's proof in small: each program of a fixed set run, and each
/// park woken, with nothing kept, with an empty cache, and handed the entry
/// the first stretch made; every `done` the same but for the cache's own two
/// members. The whole corpora are proved by a scratch run of the same kind.
#[test]
fn a_run_and_a_wake_handed_the_entry_end_as_one_that_checks() {
    let loops = "function Go() {\n  n = 2\n  label = n > 1 ? \"many\" : \"one\"\n  await sleep(1h)\n  return label\n}\n";
    let mut refused = catalog();
    refused["plugins"] = json!({});
    let cases = [(SOURCE, catalog()), (ONE_SYSTEM, two_systems()), (READS_A_ZONE, catalog()), (loops, catalog()), (SOURCE, refused)];
    let mut entries = 0;
    for (source, catalog) in cases {
        let mut today = input(catalog, None);
        today["source"] = json!(source);
        let (plain, _) = drive(&today);
        let mut empty = today.clone();
        empty["checkCache"] = json!({});
        let (whole, parked) = drive(&empty);
        assert_eq!(without_check_members(whole.clone()), plain, "{source}");
        let Some(fresh) = whole.get("freshCheck").cloned() else { continue };
        entries += 1;
        let mut handed = today.clone();
        handed["checkCache"] = json!({ "kept": fresh });
        let (cached, _) = drive(&handed);
        assert_eq!(cached["check"], json!("cached"), "{source}");
        assert_eq!(without_check_members(cached), plain, "{source}");
        if let Some(state) = parked {
            let woken = |cache: Option<Json>| {
                let mut wake = today.clone();
                wake["resume"] = json!({ "state": state.clone() });
                if let Some(cache) = cache {
                    wake["checkCache"] = cache;
                }
                drive(&wake).0
            };
            let wake = woken(None);
            assert_eq!(without_check_members(woken(Some(json!({})))), wake, "{source}");
            assert_eq!(without_check_members(woken(Some(handed["checkCache"].clone()))), wake, "{source}");
        }
    }
    assert_eq!(entries, 4, "every program but the refused one made an entry");
}

#[test]
fn a_field_the_program_reads_gone_from_the_catalog_is_refused_as_today() {
    let (_, fresh, _) = first_run();
    let mut changed = catalog();
    changed["plugins"] = json!({});
    let (cached, _) = drive(&input(changed.clone(), Some(json!({ "kept": fresh }))));
    let (today, _) = drive(&input(changed, None));
    assert_eq!(cached["thrown"]["code"], json!("MOVENG_CHECK"), "{cached}");
    assert_eq!(cached, today);
}
