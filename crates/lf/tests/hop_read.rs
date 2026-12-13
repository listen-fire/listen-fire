//! A walk from a system's root whose WHERE listen-fire runs itself, seen
//! through `listen-fire`: a crate module declares two root collections that
//! filter nothing, `Vendors` (which says no count) and `Small` (about 40
//! records), and holds as many vendors as the test says. `check` says what a
//! walk over each reads and where the run's limit on calls to modules stops
//! it, and `run` stops there: the limit is the child process's own
//! `REMOTE_ADAPTER_MAX_CALLS_PER_RUN`, never this test process's.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use module_kit::*;
use serde_json::Value;

const CEILING: &str = "REMOTE_ADAPTER_MAX_CALLS_PER_RUN";

/// The adapter: how many vendors `Vendors` holds, set by the test before a run.
#[derive(Clone, Default)]
struct Shop {
    vendors: Arc<AtomicUsize>,
}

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
            name @ ("Ping" | "Vendors" | "Small") => Some(descriptor(name, Field::new("Name", "string", false, false))),
            "Note" => Some(descriptor("Note", Field::new("Title", "string", true, false))),
            _ => None,
        })
    }

    async fn get_related(&self, _: &Ctx, request: GetRelated) -> Answer<Vec<Related>> {
        let held = match request.field_id.as_str() {
            "Vendors" => self.vendors.load(Ordering::SeqCst),
            "Small" => 40,
            _ => 0,
        };
        Ok((0..held)
            .map(|i| Related { position: Position::stable("shop", &request.field_id, format!("v{i}"), obj! { "Name" => Js::Str(format!("v{i}")) }) })
            .collect())
    }

    async fn create_record(&self, _: &Ctx, request: CreateRecord) -> Answer<Written> {
        Ok(Written { record: RecordRef { adapter_type: "shop".into(), external_id: "n1".into(), record_type: "Note".into(), data: request.fields, url: None }, events: None })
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
    assert!(vendors.contains("The system behind `w` does not answer this WHERE"), "{vendors}");
    assert!(vendors.contains("holds about 2,000 records"), "{vendors}");

    // A stated count well under the stop size is information.
    let small = project.warning_of("Small");
    assert!(small.contains(" info MOV_HOP_FILTER_ENGINE "), "{small}");
    assert!(small.contains("(about 40 records)"), "{small}");
}

#[test]
fn check_reads_the_limit_the_child_is_given() {
    let project = Project::new(serve(Shop::default()), "limit", &both_walks(), Some("100"));
    let vendors = project.warning_of("Vendors");
    assert!(vendors.contains("holds about 100 records"), "{vendors}");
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
