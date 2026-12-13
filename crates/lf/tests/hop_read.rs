//! A walk from a system's root whose WHERE listen-fire runs itself, seen
//! through `listen-fire`: a crate module declares two root collections that
//! filter nothing, `Vendors` (which says no count) and `Small` (about 40
//! records), and holds as many vendors as the test says. `check` says what a
//! walk over each reads and where the run's limit on calls to modules stops
//! it, and `run` stops there: the limit is the child process's own
//! `REMOTE_ADAPTER_MAX_CALLS_PER_RUN`, never this test process's.
//!
//! The module may send the fields a walk names with each vendor: then the
//! walk's WHERE reads them with no call per vendor.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use module_kit::*;
use serde_json::Value;

const CEILING: &str = "REMOTE_ADAPTER_MAX_CALLS_PER_RUN";

/// The adapter: how many vendors `Vendors` holds, set by the test before a
/// run, and how many of the fields a fetch names it sends with each record
/// (none by default). It counts its fetches, says which fields it was asked
/// for one at a time, and keeps the notes written and a vendor's new name.
#[derive(Clone, Default)]
struct Shop {
    vendors: Arc<AtomicUsize>,
    sends: Arc<AtomicUsize>,
    fetches: Arc<AtomicUsize>,
    asked: Arc<Mutex<Vec<String>>>,
    notes: Arc<Mutex<Vec<String>>>,
    renamed: Arc<Mutex<Option<String>>>,
}

/// Every field a fetch names, sent with each record.
const ALL: usize = usize::MAX;

fn collection(name: &str) -> EntryPoint {
    EntryPoint { type_id: name.into(), display_name: name.into(), writable: false, readable: true, description: None, rest: Obj::new() }
}

impl Adapter for Shop {
    fn manifest(&self) -> AdapterManifest {
        AdapterManifest::new("shop").triggers(["webhook"])
    }

    async fn list_entry_points(&self, _: &Ctx) -> Answer<Vec<EntryPoint>> {
        Ok(vec![
            EntryPoint {
                type_id: "Ping".into(),
                display_name: "Ping".into(),
                writable: false,
                readable: false,
                description: None,
                rest: obj! { "listenable" => Js::Bool(true), "delivery" => Js::str("connection") },
            },
            collection("Vendors"),
            collection("Small").expected_records(40),
            EntryPoint { type_id: "Note".into(), display_name: "Note".into(), writable: true, readable: false, description: None, rest: Obj::new() },
        ])
    }

    async fn describe(&self, _: &Ctx, request: Describe) -> Answer<Option<TypeDescriptor>> {
        let descriptor = |type_id: &str, field: Field| TypeDescriptor {
            type_id: type_id.into(),
            display_name: type_id.into(),
            fields: vec![field],
            references: vec![],
            deletable: None,
            rest: Obj::new(),
        };
        Ok(match request.type_id.as_str() {
            name @ ("Ping" | "Small") => Some(descriptor(name, Field::new("Name", "string", false, false))),
            "Vendors" => Some(TypeDescriptor {
                fields: vec![
                    Field::new("Name", "string", true, false),
                    Field::new("Code", "string", false, false),
                    Field::new("Score", "number", false, false),
                    Field::new("Gone", "string", false, false),
                ],
                ..descriptor("Vendors", Field::new("Name", "string", true, false))
            }),
            "Note" => Some(TypeDescriptor {
                fields: vec![Field::new("Title", "string", true, false), Field::new("Score", "number", true, false), Field::new("Gone", "string", true, false)],
                ..descriptor("Note", Field::new("Title", "string", true, false))
            }),
            _ => None,
        })
    }

    async fn get_field_value(&self, _: &Ctx, request: GetFieldValue) -> Answer<Js> {
        self.asked.lock().unwrap().push(request.field_id.clone());
        if let (Some(renamed), "Name") = (self.renamed.lock().unwrap().clone(), request.field_id.as_str()) {
            return Ok(Js::Str(renamed));
        }
        Ok(request.position.field(&request.field_id).cloned().unwrap_or(Js::Null))
    }

    async fn get_related(&self, _: &Ctx, request: GetRelated) -> Answer<Vec<Related>> {
        self.fetches.fetch_add(1, Ordering::SeqCst);
        let held = match request.field_id.as_str() {
            "Vendors" => self.vendors.load(Ordering::SeqCst),
            "Small" => 40,
            _ => 0,
        };
        let sends = self.sends.load(Ordering::SeqCst);
        Ok((0..held)
            .map(|i| {
                let data = obj! { "Name" => Js::Str(format!("v{i}")), "Code" => Js::Str(format!("c{i}")), "Score" => Js::Num((i * 10).into()) };
                let mut related = request.related(Position::stable("shop", &request.field_id, format!("v{i}"), data));
                if let Some(fields) = &mut related.fields {
                    fields.truncate(sends);
                }
                if sends == 0 {
                    related.fields = None;
                }
                related
            })
            .collect())
    }

    async fn create_record(&self, _: &Ctx, request: CreateRecord) -> Answer<Written> {
        self.notes.lock().unwrap().push(Js::Obj(request.fields.clone()).to_json());
        Ok(Written { record: RecordRef { adapter_type: "shop".into(), external_id: "n1".into(), record_type: "Note".into(), data: request.fields, url: None }, events: None })
    }

    async fn update_record(&self, _: &Ctx, request: UpdateRecord) -> Answer<Option<Updated>> {
        if let Some(Js::Str(name)) = request.fields.get("Name") {
            *self.renamed.lock().unwrap() = Some(name.clone());
        }
        let record = RecordRef { adapter_type: "shop".into(), external_id: request.external_id, record_type: request.record_type, data: request.fields, url: None };
        Ok(Some(Updated { written: Written { record, events: None }, association: None }))
    }
}

/// The module host on a loopback port of its own thread; its port.
fn serve(shop: Shop) -> u16 {
    let (sent, port) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async move {
            let listener = module_kit::Listener::bind(&module_kit::Address::Tcp(([127, 0, 0, 1], 0).into())).await.unwrap();
            sent.send(listener.address().parse::<u16>().unwrap()).unwrap();
            Host::new().adapter(shop).serve(listener).await.unwrap();
        });
    });
    port.recv().unwrap()
}

const HEAD: &str = "import { shop } from adapters\nw = connect shop\n\nfunction m(ping: <w-[:Ping]->>) {\n";
const TAIL: &str = "}\n\nlisten to w-[:Ping]-> fire m\n";

/// A function that walks `Vendors` and `Small`, each filtered by a test no
/// module answers.
fn both_walks() -> String {
    format!(
        "{HEAD}  slow = exists(w-[v:Vendors WHERE v.Name == \"nobody\"]->)\n  small = exists(w-[s:Small WHERE s.Name == \"nobody\"]->)\n  write w-[:Note]-> {{ Title: slow ? ping.Name : \"none\" }}\n  write w-[:Note]-> {{ Title: small ? ping.Name : \"none\" }}\n{TAIL}"
    )
}

/// A function that walks `Vendors` alone.
fn vendors_walk() -> String {
    format!("{HEAD}  slow = exists(w-[v:Vendors WHERE v.Name == \"nobody\"]->)\n  write w-[:Note]-> {{ Title: slow ? ping.Name : \"none\" }}\n{TAIL}")
}

/// A function whose body is `body`.
fn function(body: &str) -> String {
    format!("{HEAD}{body}{TAIL}")
}

struct Project {
    root: PathBuf,
    /// The run's limit on module calls, given to each child process and to no other.
    ceiling: Option<&'static str>,
}

impl Project {
    fn new(port: u16, name: &str, movement: &str, ceiling: Option<&'static str>) -> Project {
        let root = std::env::temp_dir().join(format!("lf-hop-read-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        assert!(Command::new(env!("CARGO_BIN_EXE_listen-fire")).arg("init").arg(&root).output().unwrap().status.success());
        std::fs::remove_file(root.join("movements/hello.mvt")).unwrap();
        std::fs::create_dir_all(root.join("externals/shop")).unwrap();
        std::fs::write(root.join("externals/shop/lf-external.yaml"), format!("name: shop\nkind: adapter\nprotocol: 2\nurl: http://127.0.0.1:{port}/shop\n")).unwrap();
        std::fs::write(root.join("movements/m.mvt"), movement).unwrap();
        std::fs::create_dir_all(root.join("events")).unwrap();
        Project { root, ceiling }
    }

    fn lf(&self, args: &[&str]) -> (i32, String) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_listen-fire"));
        command.args(args).current_dir(&self.root).env_remove(CEILING);
        if let Some(ceiling) = self.ceiling {
            command.env(CEILING, ceiling);
        }
        let out = command.output().unwrap();
        (out.status.code().unwrap_or(-1), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    }

    fn json(&self, args: &[&str]) -> Value {
        let (_, out) = self.lf(&[args, &["--json"]].concat());
        serde_json::from_str(&out).unwrap_or_else(|e| panic!("listen-fire {args:?}: not JSON ({e}): {out}"))
    }

    /// The one line of `listen-fire check` that warns of a walk over `edge`.
    fn warning_of(&self, edge: &str) -> String {
        let (code, out) = self.lf(&["check"]);
        assert_eq!(code, 0, "a warning does not fail the check: {out}");
        let mut lines = out.lines().filter(|line| line.contains("MOV_HOP_FILTER_ENGINE") && line.contains(&format!("reads all of '{edge}'")));
        let line = lines.next().unwrap_or_else(|| panic!("no warning of a walk over '{edge}': {out}"));
        assert!(lines.next().is_none(), "one warning for the walk: {out}");
        line.to_string()
    }

    /// One run on the arrival of ping `id` (each its own, so none is a
    /// redelivery): its outcome.
    fn run(&self, id: &str) -> Value {
        std::fs::write(
            self.root.join(format!("events/{id}.json")),
            format!(
                r#"{{ "external": "shop", "event": {{ "arrivals": [{{ "edge": "Ping", "identity": "{id}",
                 "landing": {{ "recordId": "{id}", "recordType": "Ping", "fields": {{ "Name": "hi" }} }} }}] }} }}"#
            ),
        )
        .unwrap();
        let ran = self.json(&["run", "--event", &format!("events/{id}.json")]);
        ran["runs"][0].clone()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.root).ok();
    }
}

#[test]
fn check_says_what_a_walk_reads_and_where_the_run_stops() {
    let project = Project::new(serve(Shop::default()), "check", &both_walks(), None);

    // No count: the sentence names the size at which the default limit of 2,000 calls stops the run.
    let vendors = project.warning_of("Vendors");
    assert!(vendors.contains(" warning MOV_HOP_FILTER_ENGINE "), "{vendors}");
    assert!(vendors.contains("reads all of 'Vendors'"), "{vendors}");
    assert!(vendors.contains("Runs fail past about 2,000 records"), "{vendors}");

    // A stated count well under the stop size is information.
    let small = project.warning_of("Small");
    assert!(small.contains(" info MOV_HOP_FILTER_ENGINE "), "{small}");
    assert!(small.contains("(about 40 records)"), "{small}");
}

#[test]
fn check_reads_the_limit_the_child_is_given() {
    let project = Project::new(serve(Shop::default()), "limit", &both_walks(), Some("100"));
    let vendors = project.warning_of("Vendors");
    assert!(vendors.contains("Runs fail past about 100 records"), "{vendors}");
}

#[test]
fn check_json_carries_the_warning_and_stays_ok() {
    let project = Project::new(serve(Shop::default()), "json", &both_walks(), None);
    let doc = project.json(&["check"]);
    assert_eq!(doc["ok"], true, "{doc}");
    let found = doc["diagnostics"].as_array().unwrap().iter().find(|d| d["code"] == "MOV_HOP_FILTER_ENGINE" && d["message"].as_str().is_some_and(|m| m.contains("'Vendors'"))).unwrap_or_else(|| panic!("{doc}"));
    assert_eq!(found["severity"], "warning", "{found}");
}

#[test]
fn a_run_stops_at_the_limit_the_walk_reads_past_and_completes_under_it() {
    let shop = Shop::default();
    let project = Project::new(serve(shop.clone()), "run", &vendors_walk(), Some("100"));

    // Over the limit: one call to read each of 300 vendors' names.
    shop.vendors.store(300, Ordering::SeqCst);
    let run = project.run("over");
    assert_eq!(run["status"], "failed", "{run}");
    assert!(run["error"].as_str().is_some_and(|e| e.contains("call ceiling reached")), "{run}");

    // Well under it: the run completes.
    shop.vendors.store(20, Ordering::SeqCst);
    let run = project.run("under");
    assert_eq!(run["status"], "completed", "{run}");
}

#[test]
fn a_walk_completes_under_the_limit_when_the_module_sends_the_field_it_filters_on() {
    let shop = Shop::default();
    let project = Project::new(serve(shop.clone()), "sends", &vendors_walk(), Some("100"));
    shop.vendors.store(300, Ordering::SeqCst);
    shop.sends.store(ALL, Ordering::SeqCst);
    let run = project.run("sent");
    assert_eq!(run["status"], "completed", "{run}");
    assert_eq!(shop.fetches.load(Ordering::SeqCst), 1, "one list call");
    assert!(shop.asked.lock().unwrap().is_empty(), "no field read: {:?}", shop.asked.lock().unwrap());
}

#[test]
fn a_module_that_sends_one_of_two_named_fields_is_asked_for_the_other_only() {
    let shop = Shop::default();
    let walk = function("  slow = exists(w-[v:Vendors WHERE v.Name == \"nobody\" || v.Code == \"nobody\"]->)\n  write w-[:Note]-> { Title: slow ? ping.Name : \"none\" }\n");
    let project = Project::new(serve(shop.clone()), "partly", &walk, None);
    shop.vendors.store(5, Ordering::SeqCst);
    shop.sends.store(1, Ordering::SeqCst);
    let run = project.run("partly");
    assert_eq!(run["status"], "completed", "{run}");
    assert_eq!(*shop.asked.lock().unwrap(), ["Code"; 5], "Name came with each vendor, Code did not");
}

#[test]
fn a_program_answers_alike_whether_the_module_sends_the_fields_or_is_asked() {
    let walk = function("  w-[v:Vendors WHERE v.Code == \"c3\"]-> {\n    write w-[:Note]-> { Title: v.Name, Score: v.Score, Gone: v.Gone }\n  }\n");
    let notes = |sends: usize| {
        let shop = Shop::default();
        let project = Project::new(serve(shop.clone()), &format!("alike-{sends}"), &walk, None);
        shop.vendors.store(6, Ordering::SeqCst);
        shop.sends.store(sends, Ordering::SeqCst);
        let run = project.run("alike");
        assert_eq!(run["status"], "completed", "{run}");
        let asked = shop.asked.lock().unwrap().clone();
        (shop.notes.lock().unwrap().clone(), asked)
    };
    let (asked_notes, asked) = notes(0);
    let (sent_notes, none) = notes(ALL);
    assert_eq!(asked_notes.len(), 1, "{asked_notes:?}");
    assert!(asked_notes[0].contains(r#""Title":"v3""#), "{asked_notes:?}");
    assert_eq!(sent_notes, asked_notes);
    assert_eq!(asked.len(), 6 + 3, "Code of each vendor, then the three the note reads: {asked:?}");
    assert!(none.is_empty(), "{none:?}");
}

/// A walk of 300 vendors whose block reads a field each vendor came with and
/// then writes, under a limit on calls that the writes and the one list call
/// fit in with no room for a read of each vendor after the first: the run
/// completes only if no later vendor's read becomes a call.
fn reads_then_writes_each(name: &str, block: &str, ceiling: &'static str) -> Shop {
    let shop = Shop::default();
    let walk = function(&format!("  w-[v:Vendors]-> {{\n{block}  }}\n"));
    let project = Project::new(serve(shop.clone()), name, &walk, Some(ceiling));
    shop.vendors.store(300, Ordering::SeqCst);
    shop.sends.store(ALL, Ordering::SeqCst);
    let run = project.run(name);
    assert_eq!(run["status"], "completed", "{run}");
    assert_eq!(shop.fetches.load(Ordering::SeqCst), 1, "one list call");
    assert!(shop.asked.lock().unwrap().is_empty(), "no field read: {:?}", shop.asked.lock().unwrap());
    shop
}

#[test]
fn a_write_to_one_record_leaves_the_fields_other_records_came_with() {
    // An update is one call: 300 of them and the list call fit in 450.
    reads_then_writes_each("each-update", "    name = v.Name\n    write v { Name: \"${name}!\" }\n", "450");
}

#[test]
fn a_create_leaves_the_fields_the_walked_records_came_with() {
    // A create of a Note is two calls: 300 of them and the list call fit in 750.
    let shop = reads_then_writes_each("each-create", "    write w-[:Note]-> { Title: v.Name }\n", "750");
    let notes = shop.notes.lock().unwrap().clone();
    assert_eq!(notes.len(), 300, "one note a vendor");
    assert!(notes[299].contains(r#""Title":"v299""#), "{:?}", notes[299]);
}

#[test]
fn after_the_program_writes_to_a_record_its_fields_are_asked_for() {
    let shop = Shop::default();
    let walk = function("  w-[v:Vendors WHERE v.Code == \"c2\"]-> {\n    write v { Name: \"renamed\" }\n    write w-[:Note]-> { Title: v.Name }\n  }\n");
    let project = Project::new(serve(shop.clone()), "written", &walk, None);
    shop.vendors.store(4, Ordering::SeqCst);
    shop.sends.store(ALL, Ordering::SeqCst);
    let run = project.run("written");
    assert_eq!(run["status"], "completed", "{run}");
    let notes = shop.notes.lock().unwrap().clone();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].contains(r#""Title":"renamed""#), "the name read after the write is the module's, not the one the vendor came with: {notes:?}");
    assert!(shop.asked.lock().unwrap().iter().any(|field| field == "Name"), "{:?}", shop.asked.lock().unwrap());
}
