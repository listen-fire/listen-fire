//! An edge's count over the wire: a crate module declares a monster's
//! `Lair` many, its `Home` one (one or none) and its `Den` one and never
//! empty, and answers each walk with as many notes as the test says.
//! `listen-fire check` types the reads by those counts and `listen-fire run`
//! runs them so: the one record's field, nothing for a home that is not
//! there, the list of lairs; and the run fails, by name, where the module
//! answers a number its edge does not hold.

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};

use module_kit::*;
use serde_json::Value;

/// The adapter: the titles each edge answers, set by the test before a run,
/// and what the runs wrote.
#[derive(Clone, Default)]
struct Lairs {
    answers: Arc<Mutex<HashMap<String, Vec<String>>>>,
    written: Arc<Mutex<Vec<Obj>>>,
}

impl Lairs {
    fn answer(&self, edge: &str, titles: &[&str]) {
        self.answers.lock().unwrap().insert(edge.into(), titles.iter().map(|t| t.to_string()).collect());
    }

    fn written(&self) -> Vec<Obj> {
        self.written.lock().unwrap().clone()
    }
}

fn reference(edge: &str, cardinality: &str) -> Reference {
    Reference { field_id: edge.into(), name: edge.into(), target_type_id: "Note".into(), cardinality: cardinality.into(), direction: "outgoing".into(), writable: false, rest: Obj::new() }
}

impl Adapter for Lairs {
    fn manifest(&self) -> AdapterManifest {
        AdapterManifest::new("lairs").triggers(["webhook"])
    }

    async fn list_entry_points(&self, _: &Ctx) -> Answer<Vec<EntryPoint>> {
        Ok(vec![
            EntryPoint {
                type_id: "Monster".into(),
                display_name: "Monster".into(),
                writable: false,
                readable: false,
                description: None,
                rest: obj! { "listenable" => Js::Bool(true), "delivery" => Js::str("connection") },
            },
            EntryPoint { type_id: "Note".into(), display_name: "Note".into(), writable: true, readable: false, description: None, rest: Obj::new() },
        ])
    }

    async fn describe(&self, _: &Ctx, request: Describe) -> Answer<Option<TypeDescriptor>> {
        let descriptor = |type_id: &str, fields: Vec<Field>, references: Vec<Reference>| TypeDescriptor {
            type_id: type_id.into(),
            display_name: type_id.into(),
            fields,
            references,
            deletable: None,
            rest: Obj::new(),
        };
        Ok(match request.type_id.as_str() {
            "Monster" => Some(descriptor(
                "Monster",
                vec![Field::new("Name", "string", false, false)],
                vec![reference("Lair", "many"), reference("Home", "one"), reference("Den", "one").never_empty()],
            )),
            "Note" => {
                let mut lairs = Field::new("Lairs", "string", true, false);
                lairs.cardinality = Some("many".into());
                Some(descriptor("Note", vec![Field::new("Title", "string", true, false), Field::new("Home", "string", true, false), lairs], vec![]))
            }
            _ => None,
        })
    }

    async fn get_related(&self, _: &Ctx, request: GetRelated) -> Answer<Vec<Related>> {
        let titles = self.answers.lock().unwrap().get(&request.field_id).cloned().unwrap_or_default();
        Ok(titles
            .into_iter()
            .enumerate()
            .map(|(i, title)| Related { position: Position::stable("lairs", "Note", format!("{}-{i}", request.field_id), obj! { "Title" => Js::Str(title) }) })
            .collect())
    }

    async fn create_record(&self, _: &Ctx, request: CreateRecord) -> Answer<Written> {
        self.written.lock().unwrap().push(request.fields.clone());
        Ok(Written { record: RecordRef { adapter_type: "lairs".into(), external_id: "n1".into(), record_type: "Note".into(), data: request.fields, url: None }, events: None })
    }
}

/// The module host on a loopback port of its own thread; its port.
fn serve(lairs: Lairs) -> u16 {
    let (sent, port) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async move {
            let listener = module_kit::Listener::bind(&module_kit::Address::Tcp(([127, 0, 0, 1], 0).into())).await.unwrap();
            sent.send(listener.address().parse::<u16>().unwrap()).unwrap();
            Host::new().adapter(lairs).serve(listener).await.unwrap();
        });
    });
    port.recv().unwrap()
}

const MOVEMENT: &str = "import { lairs } from adapters\nw = connect lairs\n\nfunction m(monster: <w-[:Monster]->>) {\n  write w-[:Note]-> { Title: monster-[:Den]->.Title, Home: monster-[:Home]->?.Title ?? \"none\", Lairs: monster-[:Lair]->.Title }\n}\n\nlisten to w-[:Monster]-> fire m\n";

struct Project(PathBuf);

impl Project {
    fn new(port: u16, name: &str, movement: &str) -> Project {
        let root = std::env::temp_dir().join(format!("lf-edge-count-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        assert!(Command::new(env!("CARGO_BIN_EXE_listen-fire")).arg("init").arg(&root).output().unwrap().status.success());
        std::fs::remove_file(root.join("movements/hello.mvt")).unwrap();
        std::fs::create_dir_all(root.join("externals/lairs")).unwrap();
        std::fs::write(root.join("externals/lairs/lf-external.yaml"), format!("name: lairs\nkind: adapter\nprotocol: 2\nurl: http://127.0.0.1:{port}/lairs\n")).unwrap();
        std::fs::write(root.join("movements/m.mvt"), movement).unwrap();
        std::fs::create_dir_all(root.join("events")).unwrap();
        Project(root)
    }

    fn lf(&self, args: &[&str]) -> (i32, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_listen-fire")).args(args).current_dir(&self.0).output().unwrap();
        (out.status.code().unwrap_or(-1), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    }

    fn json(&self, args: &[&str]) -> Value {
        let (_, out) = self.lf(&[args, &["--json"]].concat());
        serde_json::from_str(&out).unwrap_or_else(|e| panic!("listen-fire {args:?}: not JSON ({e}): {out}"))
    }

    /// One run on a dragon's arrival (each its own, so none is a
    /// redelivery): its outcome, and what `runs show` says of it.
    fn run(&self, dragon: &str) -> (Value, Value) {
        std::fs::write(
            self.0.join(format!("events/{dragon}.json")),
            format!(
                r#"{{ "external": "lairs", "event": {{ "arrivals": [{{ "edge": "Monster", "identity": "{dragon}",
                 "landing": {{ "recordId": "{dragon}", "recordType": "Monster", "fields": {{ "Name": "Dragon" }} }} }}] }} }}"#
            ),
        )
        .unwrap();
        let ran = self.json(&["run", "--event", &format!("events/{dragon}.json")]);
        let run = ran["runs"][0].clone();
        let shown = self.json(&["runs", "show", run["runId"].as_str().unwrap_or_else(|| panic!("no run: {ran}"))]);
        (run, shown["run"].clone())
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

#[test]
fn a_walk_is_checked_and_run_by_the_count_its_module_declares() {
    let lairs = Lairs::default();
    let project = Project::new(serve(lairs.clone()), "runs", MOVEMENT);
    let (code, out) = project.lf(&["check"]);
    assert_eq!(code, 0, "listen-fire check: {out}");

    // One den, no home, two lairs: the den's title, the fallback, the list.
    lairs.answer("Den", &["Cave"]);
    lairs.answer("Lair", &["North", "South"]);
    let (run, shown) = project.run("first");
    assert_eq!(run["status"], "completed", "{run}");
    assert_eq!(shown["status"], "completed", "{shown}");
    let written = lairs.written();
    assert_eq!(written.len(), 1, "{written:?}");
    let field = |name: &str| written[0].get(name).map(|v| serde_json::to_value(v).unwrap());
    assert_eq!((field("Title"), field("Home"), field("Lairs")), (Some("Cave".into()), Some("none".into()), Some(serde_json::json!(["North", "South"]))));

    // A home, and no lair: its title, and an empty list.
    lairs.answer("Home", &["Hut"]);
    lairs.answer("Lair", &[]);
    let (run, _) = project.run("second");
    assert_eq!(run["status"], "completed", "{run}");
    let written = lairs.written();
    let last = &written[1];
    assert_eq!(last.get("Home").map(|v| serde_json::to_value(v).unwrap()), Some("Hut".into()));
    assert_eq!(last.get("Lairs").map(|v| serde_json::to_value(v).unwrap()), Some(serde_json::json!([])));

    // Two homes: the edge holds one record or none, so the run fails.
    lairs.answer("Home", &["Hut", "Shed"]);
    let (run, shown) = project.run("third");
    let home = "'Monster-[:Home]->' answered 2 records for the Monster 'third' in module 'lairs', and the module declares the edge holds one record or none. The module's declaration or its data is wrong: a walk over this edge cannot be read as many.";
    let failed = |message: &str| Some(format!("MOVENG_RUNTIME: {message}"));
    assert_eq!((run["status"].as_str(), run["error"].as_str().map(String::from)), (Some("failed"), failed(home)), "{run}");
    assert_eq!((shown["status"].as_str(), shown["error"].as_str().map(String::from)), (Some("failed"), failed(home)), "{shown}");

    // No den: the edge holds exactly one, so the run fails.
    lairs.answer("Home", &[]);
    lairs.answer("Den", &[]);
    let (run, _) = project.run("fourth");
    let den = "'Monster-[:Den]->' answered no record for the Monster 'fourth' in module 'lairs', and the module declares the edge holds exactly one record. The module declares the edge is never empty, so its declaration or its data is wrong.";
    assert_eq!((run["status"].as_str(), run["error"].as_str().map(String::from)), (Some("failed"), failed(den)), "{run}");
    assert_eq!(lairs.written().len(), 2, "nothing written by a failed run");

    // What `runs show` prints for a failed run, as text.
    let id = run["runId"].as_str().unwrap();
    let (_, text) = project.lf(&["runs", "show", id]);
    assert!(text.contains("m:m failed\n") && text.contains(&format!("\nerror: MOVENG_RUNTIME: {den}\n")), "{text}");
}

/// A read off the home without `?.` is refused by the check: the edge may
/// hold none.
#[test]
fn a_read_off_an_edge_that_may_hold_none_is_refused_by_the_check() {
    let project = Project::new(serve(Lairs::default()), "check", &MOVEMENT.replace("monster-[:Home]->?.Title", "monster-[:Home]->.Title"));
    let (code, out) = project.lf(&["check"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("MOV_ABSENT_REQUIRED") && out.contains("may hold no record"), "{out}");
}
