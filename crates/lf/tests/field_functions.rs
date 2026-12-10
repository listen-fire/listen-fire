//! A function a field offers, over the wire: a crate module describes a
//! note's `Title` offering `SHOUT` and answers `invokeFieldFunction`.
//! `listen-fire check` accepts `SHOUT(…)` as the title's value, `listen-fire
//! run` calls it and writes its answer; `check` refuses the same call as the
//! value of `Body`, which offers nothing.

use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};

use module_kit::*;
use serde_json::Value;

/// The adapter: what the runs wrote, and the field function calls it answered.
#[derive(Clone, Default)]
struct Shouts {
    written: Arc<Mutex<Vec<Obj>>>,
    called: Arc<Mutex<Vec<Js>>>,
}

impl Adapter for Shouts {
    fn manifest(&self) -> AdapterManifest {
        AdapterManifest::new("shouts").triggers(["webhook"]).optional(["invokeFieldFunction"])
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
        let descriptor = |type_id: &str, fields: Vec<Field>| TypeDescriptor {
            type_id: type_id.into(),
            display_name: type_id.into(),
            fields,
            references: Vec::new(),
            deletable: None,
            rest: Obj::new(),
        };
        Ok(match request.type_id.as_str() {
            "Monster" => Some(descriptor("Monster", vec![Field::new("Name", "string", false, false)])),
            "Note" => {
                let mut title = Field::new("Title", "string", true, false);
                let shout = obj! {
                    "name" => Js::str("SHOUT"),
                    "displayName" => Js::str("Shout"),
                    "summary" => Js::str("The brief and the data, upper cased."),
                    "params" => Js::Arr(vec![Js::Obj(obj! { "name" => Js::str("instructions"), "kind" => Js::str("string"), "doc" => Js::str("What to say.") })])
                };
                title.rest.insert("functions".into(), Js::Arr(vec![Js::Obj(shout)]));
                Some(descriptor("Note", vec![title, Field::new("Body", "string", true, false)]))
            }
            _ => None,
        })
    }

    async fn create_record(&self, _: &Ctx, request: CreateRecord) -> Answer<Written> {
        self.written.lock().unwrap().push(request.fields.clone());
        Ok(Written { record: RecordRef { adapter_type: "shouts".into(), external_id: "n1".into(), record_type: "Note".into(), data: request.fields, url: None }, events: None })
    }

    async fn optional(&self, _: &Ctx, method: &str, params: Js) -> Answer<Js> {
        assert_eq!(method, "invokeFieldFunction");
        self.called.lock().unwrap().push(params.clone());
        let args = params.get("args");
        let instructions = args.and_then(|a| a.get("instructions")).and_then(Js::as_str).unwrap_or_default().to_string();
        let data: Vec<String> = match args.and_then(|a| a.get("data")) {
            Some(Js::Arr(items)) => items.iter().map(|d| d.as_str().unwrap_or_default().to_string()).collect(),
            _ => Vec::new(),
        };
        Ok(Js::str(format!("{instructions} {}", data.join(" ")).to_uppercase()))
    }
}

/// The module host on a loopback port of its own thread; its port.
fn serve(shouts: Shouts) -> u16 {
    let (sent, port) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async move {
            let listener = module_kit::Listener::bind(&module_kit::Address::Tcp(([127, 0, 0, 1], 0).into())).await.unwrap();
            sent.send(listener.address().parse::<u16>().unwrap()).unwrap();
            Host::new().adapter(shouts).serve(listener).await.unwrap();
        });
    });
    port.recv().unwrap()
}

const MOVEMENT: &str = "import { shouts } from adapters\nw = connect shouts\n\nfunction m(monster: <w-[:Monster]->>) {\n  write w-[:Note]-> { Title: SHOUT(\"say hi to\", monster.Name), Body: \"b\" }\n}\n\nlisten to w-[:Monster]-> fire m\n";

struct Project(PathBuf);

impl Project {
    fn new(port: u16, name: &str, movement: &str) -> Project {
        let root = std::env::temp_dir().join(format!("lf-field-functions-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        assert!(Command::new(env!("CARGO_BIN_EXE_listen-fire")).arg("init").arg(&root).output().unwrap().status.success());
        std::fs::remove_file(root.join("movements/hello.mvt")).unwrap();
        std::fs::create_dir_all(root.join("externals/shouts")).unwrap();
        std::fs::write(root.join("externals/shouts/lf-external.yaml"), format!("name: shouts\nkind: adapter\nprotocol: 2\nurl: http://127.0.0.1:{port}/shouts\n")).unwrap();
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
}

impl Drop for Project {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

#[test]
fn a_function_the_field_offers_is_checked_clean_and_run_as_its_value() {
    let shouts = Shouts::default();
    let project = Project::new(serve(shouts.clone()), "runs", MOVEMENT);
    let (code, out) = project.lf(&["check"]);
    assert_eq!(code, 0, "listen-fire check: {out}");

    std::fs::write(
        project.0.join("events/first.json"),
        r#"{ "external": "shouts", "event": { "arrivals": [{ "edge": "Monster", "identity": "first",
             "landing": { "recordId": "first", "recordType": "Monster", "fields": { "Name": "Dragon" } } }] } }"#,
    )
    .unwrap();
    let ran = project.json(&["run", "--event", "events/first.json"]);
    let run = &ran["runs"][0];
    assert_eq!(run["status"], "completed", "{ran}");
    let written = shouts.written.lock().unwrap().clone();
    assert_eq!(written.len(), 1, "{written:?}");
    assert_eq!(written[0].get("Title").map(|v| serde_json::to_value(v).unwrap()), Some("SAY HI TO DRAGON".into()));
    let called = shouts.called.lock().unwrap().clone();
    assert_eq!(called.len(), 1, "{called:?}");
    assert_eq!(called[0].get("functionName").and_then(Js::as_str), Some("SHOUT"));
    assert_eq!(called[0].get("fieldId").and_then(Js::as_str), Some("Title"));
}

#[test]
fn the_same_call_on_a_field_that_does_not_offer_it_is_refused_by_the_check() {
    let project = Project::new(serve(Shouts::default()), "check", &MOVEMENT.replace("Title: SHOUT(\"say hi to\", monster.Name), Body: \"b\"", "Title: \"t\", Body: SHOUT(\"say hi to\", monster.Name)"));
    let (code, out) = project.lf(&["check"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("MOV_FUNCTION_UNKNOWN") && out.contains("'SHOUT' is no function of the language: it is offered by 'Title' of Note"), "{out}");
}
