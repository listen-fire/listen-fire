//! A type test with a WHERE, through `listen-fire`: the investigation's
//! programs (0.18.1 answered no to each test with a hop) against a crate
//! module whose types are keyed by ids and show other names (`is_where.rs`
//! is the same project with keys equal to names). `Boards` holds
//! the Board "Osprey" (b1) and the Board "Heron" (b2); `Notes` reaches a
//! program only through a listen; each arm writes a `Log` saying what the
//! test answered. From 0.18.2 `x is <f-[a:T WHERE …]->>` holds of a record
//! the same hop lands on, its WHERE satisfied, and `check` warns of each
//! such test (MOV_IS_WHERE_MATCHES).

use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};

use module_kit::*;
use serde_json::Value;

/// The retired ceiling: a child process never inherits it, since a host that sets it refuses every run.
const RETIRED_CEILING: &str = "REMOTE_ADAPTER_MAX_CALLS_PER_RUN";

/// The feed, which keeps the title of each log written.
#[derive(Clone, Default)]
struct Feed {
    logs: Arc<Mutex<Vec<String>>>,
}

fn entry(type_id: &str, display_name: &str, collection: &str, readable: bool, writable: bool) -> EntryPoint {
    let mut rest = obj! { "collectionName" => Js::str(collection) };
    if collection == "Notes" {
        rest.insert("listenable".into(), Js::Bool(true));
        rest.insert("delivery".into(), Js::str("connection"));
    }
    EntryPoint { type_id: type_id.into(), display_name: display_name.into(), writable, readable, description: None, rest }
}

impl Adapter for Feed {
    fn manifest(&self) -> AdapterManifest {
        AdapterManifest::new("feed").triggers(["webhook"])
    }

    async fn list_entry_points(&self, _: &Ctx) -> Answer<Vec<EntryPoint>> {
        Ok(vec![entry("tblBoard", "Board", "Boards", true, false), entry("tblNote", "Note", "Notes", false, false), entry("tblLog", "Log", "Logs", false, true)])
    }

    async fn describe(&self, _: &Ctx, request: Describe) -> Answer<Option<TypeDescriptor>> {
        let descriptor = |type_id: &str, display_name: &str, field: &str| TypeDescriptor {
            type_id: type_id.into(),
            display_name: display_name.into(),
            fields: vec![Field::new(field, "string", type_id == "tblLog", true)],
            references: vec![],
            deletable: None,
            rest: Obj::new(),
        };
        Ok(match request.type_id.as_str() {
            "tblBoard" => Some(descriptor("tblBoard", "Board", "Name")),
            "tblNote" => Some(descriptor("tblNote", "Note", "Title")),
            "tblLog" => Some(descriptor("tblLog", "Log", "Title")),
            _ => None,
        })
    }

    async fn get_field_value(&self, _: &Ctx, request: GetFieldValue) -> Answer<Js> {
        Ok(request.position.field(&request.field_id).cloned().unwrap_or(Js::Null))
    }

    async fn get_related(&self, _: &Ctx, request: GetRelated) -> Answer<Vec<Related>> {
        if request.field_id != "Boards" {
            return Ok(Vec::new());
        }
        Ok([("b1", "Osprey"), ("b2", "Heron")]
            .into_iter()
            .map(|(id, name)| {
                let mut related = request.related(Position::stable("feed", "tblBoard", id.to_string(), obj! { "Name" => Js::str(name) }));
                related.fields = None;
                related
            })
            .collect())
    }

    async fn create_record(&self, _: &Ctx, request: CreateRecord) -> Answer<Written> {
        if let Some(Js::Str(title)) = request.fields.get("Title") {
            self.logs.lock().unwrap().push(title.clone());
        }
        Ok(Written { record: RecordRef { adapter_type: "feed".into(), external_id: "l1".into(), record_type: "tblLog".into(), data: request.fields, url: None }, events: None })
    }

    async fn update_record(&self, _: &Ctx, _: UpdateRecord) -> Answer<Option<Updated>> {
        Ok(None)
    }
}

/// The module host on a loopback port of its own thread; its port.
fn serve(feed: Feed) -> u16 {
    let (sent, port) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async move {
            let listener = module_kit::Listener::bind(&module_kit::Address::Tcp(([127, 0, 0, 1], 0).into())).await.unwrap();
            sent.send(listener.address().parse::<u16>().unwrap()).unwrap();
            Host::new().adapter(feed).serve(listener).await.unwrap();
        });
    });
    port.recv().unwrap()
}

/// Each arm logs `<label> yes` or `<label> no`.
fn logged(label: &str, subject: &str, tested: &str) -> String {
    format!("  if ({subject} is <f-[{tested}]->>) {{\n    write f-[:Logs]-> {{ Title: \"{label} yes\" }}\n  }} else {{\n    write f-[:Logs]-> {{ Title: \"{label} no\" }}\n  }}\n")
}

/// The investigation's two files: a record a walk landed on, tested on the
/// arrival of the note titled "walk"; and a note a listen delivered.
fn movements() -> (String, String) {
    let walked = [
        logged("w1 Osprey Boards Osprey", "o", "x:Boards WHERE x.Name == \"Osprey\""),
        logged("w2 Heron Boards Osprey", "h", "x:Boards WHERE x.Name == \"Osprey\""),
        logged("w3 Osprey Board Osprey", "o", "x:Board WHERE x.Name == \"Osprey\""),
        logged("w4 Osprey plain Board", "o", ":Board"),
        logged("w5 Osprey Board named", "o", "x:Board"),
    ]
    .concat();
    let walk = format!(
        "import {{ feed }} from adapters\n\nf = connect feed\n\n\
         function walked(n: <f-[:Note]->>) {{\n  o = only(f-[b:Boards WHERE b.Name == \"Osprey\"]->)\n  h = only(f-[b:Boards WHERE b.Name == \"Heron\"]->)\n  if (o == null || h == null) {{ fail(\"no boards\") }}\n{walked}}}\n\n\
         listen to f-[n:Notes WHERE n.Title == \"walk\"]-> fire walked\n"
    );
    let heard = format!(
        "import {{ feed }} from adapters\n\nf = connect feed\n\n\
         function heard(n: <f-[:Note]->>) {{\n{}}}\n\n\
         function heardAll(n: <f-[:Note]->>) {{\n{}}}\n\n\
         function heardPlain(n: <f-[:Note]->>) {{\n{}}}\n\n\
         listen to f-[n:Notes WHERE n.Title == \"Osprey\"]-> fire heard\n\
         listen to f-[n:Notes WHERE n.Title != \"walk\"]-> fire heardAll\n\
         listen to f-[n:Notes WHERE n.Title != \"walk\"]-> fire heardPlain\n",
        logged("heard ${n.Title} Notes Osprey", "n", "x:Notes WHERE x.Title == \"Osprey\""),
        logged("heardAll ${n.Title} Notes Osprey", "n", "x:Notes WHERE x.Title == \"Osprey\""),
        logged("heardPlain ${n.Title} plain Note", "n", ":Note"),
    );
    (walk, heard)
}

struct Project(PathBuf);

impl Project {
    fn new(port: u16) -> Project {
        let root = std::env::temp_dir().join(format!("lf-is-where-{}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        assert!(Command::new(env!("CARGO_BIN_EXE_listen-fire")).arg("init").arg(&root).output().unwrap().status.success());
        std::fs::remove_file(root.join("movements/hello.mvt")).unwrap();
        std::fs::create_dir_all(root.join("externals/feed")).unwrap();
        std::fs::write(root.join("externals/feed/lf-external.yaml"), format!("name: feed\nkind: adapter\nprotocol: 2\nurl: http://127.0.0.1:{port}/feed\n")).unwrap();
        let (walk, heard) = movements();
        std::fs::write(root.join("movements/walk.mvt"), walk).unwrap();
        std::fs::write(root.join("movements/heard.mvt"), heard).unwrap();
        std::fs::create_dir_all(root.join("events")).unwrap();
        Project(root)
    }

    fn lf(&self, args: &[&str]) -> (i32, String) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_listen-fire"));
        command.args(args).current_dir(&self.0).env_remove(RETIRED_CEILING);
        let out = command.output().unwrap();
        (out.status.code().unwrap_or(-1), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    }

    fn json(&self, args: &[&str]) -> Value {
        let (_, out) = self.lf(&[args, &["--json"]].concat());
        serde_json::from_str(&out).unwrap_or_else(|e| panic!("listen-fire {args:?}: not JSON ({e}): {out}"))
    }

    /// The runs the arrival of the note `id` titled `title` fired.
    fn arrive(&self, id: &str, title: &str) -> Vec<Value> {
        std::fs::write(
            self.0.join(format!("events/{id}.json")),
            format!(
                r#"{{ "external": "feed", "event": {{ "arrivals": [{{ "edge": "Notes", "identity": "{id}",
                 "landing": {{ "recordId": "{id}", "recordType": "tblNote", "fields": {{ "Title": "{title}" }} }} }}] }} }}"#
            ),
        )
        .unwrap();
        let ran = self.json(&["run", "--event", &format!("events/{id}.json")]);
        match ran["runs"].as_array() {
            Some(runs) if !runs.is_empty() => runs.clone(),
            _ => panic!("no runs: {ran}: {}", self.lf(&["run", "--event", &format!("events/{id}.json")]).1),
        }
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

#[test]
fn a_type_test_with_a_where_holds_of_the_records_the_same_walk_lands_on() {
    let feed = Feed::default();
    let project = Project::new(serve(feed.clone()));

    let (code, checked) = project.lf(&["check"]);
    assert_eq!(code, 0, "{checked}");
    assert!(checked.contains("2 file(s), 0 error(s)"), "{checked}");
    let warned = checked.lines().filter(|line| line.contains("MOV_IS_WHERE_MATCHES")).count();
    assert_eq!(warned, 6, "each test that walks a hop is warned of, the plain ones not: {checked}");

    let walked = project.arrive("n1", "walk");
    assert_eq!(walked.len(), 1, "{walked:?}");
    assert_eq!(walked[0]["status"], "completed", "{walked:?}");
    let run_id = walked[0]["runId"].as_str().unwrap().to_string();
    assert_eq!(
        feed.logs.lock().unwrap().drain(..).collect::<Vec<_>>(),
        ["w1 Osprey Boards Osprey yes", "w2 Heron Boards Osprey no", "w3 Osprey Board Osprey yes", "w4 Osprey plain Board yes", "w5 Osprey Board named yes"]
    );
    let (_, shown) = project.lf(&["runs", "show", &run_id]);
    assert!(shown.contains("walk:walked completed"), "{shown}");

    for (id, title) in [("n3", "Osprey"), ("n4", "Heron")] {
        let heard = project.arrive(id, title);
        assert!(heard.iter().all(|run| run["status"] == "completed"), "{heard:?}");
    }
    let mut logs = feed.logs.lock().unwrap().clone();
    logs.sort();
    assert_eq!(
        logs,
        [
            "heard Osprey Notes Osprey yes",
            "heardAll Heron Notes Osprey no",
            "heardAll Osprey Notes Osprey yes",
            "heardPlain Heron plain Note yes",
            "heardPlain Osprey plain Note yes",
        ]
    );
}
