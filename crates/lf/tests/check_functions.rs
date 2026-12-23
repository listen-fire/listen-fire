//! `listen-fire check --functions`: each function of a file with no error,
//! with what it may do and whether that is everything, as text and in
//! `--json`. A project of one adapter (a write) and one plugin that declares
//! no effects; the check without the flag prints neither list.

use std::path::PathBuf;
use std::process::Command;

use module_kit::*;
use serde_json::{Value, json};

struct Shouts;

impl Adapter for Shouts {
    fn manifest(&self) -> AdapterManifest {
        AdapterManifest::new("shouts").triggers(["webhook"])
    }

    async fn list_entry_points(&self, _: &Ctx) -> Answer<Vec<EntryPoint>> {
        Ok(vec![EntryPoint { type_id: "Note".into(), display_name: "Note".into(), writable: true, readable: false, description: None, rest: Obj::new() }])
    }

    async fn describe(&self, _: &Ctx, request: Describe) -> Answer<Option<TypeDescriptor>> {
        Ok((request.type_id == "Note").then(|| TypeDescriptor {
            type_id: "Note".into(),
            display_name: "Note".into(),
            fields: vec![Field::new("Title", "string", true, false)],
            references: Vec::new(),
            deletable: None,
            rest: Obj::new(),
        }))
    }
}

/// One plugin, `summarise`, whose spec says nothing of what it does.
struct Words;

impl Plugins for Words {
    fn package(&self) -> PluginPackage {
        let spec = Js::parse(json!({ "args": ["text"], "priced": false, "argTypes": { "text": "text" }, "requiredArgs": ["text"], "output": { "kind": "value", "type": "text" } }).to_string().as_bytes()).unwrap();
        PluginPackage { module: "words".into(), package: "@acme/words".into(), plugins: vec![PluginSpec { name: "summarise".into(), spec }], declarations: Obj::new() }
    }

    async fn invoke(&self, _: &Ctx, _: PluginCall) -> Answer<PluginAnswer> {
        Ok(PluginAnswer::default())
    }
}

fn serve() -> u16 {
    let (sent, port) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async move {
            let listener = module_kit::Listener::bind(&module_kit::Address::Tcp(([127, 0, 0, 1], 0).into())).await.unwrap();
            sent.send(listener.address().parse::<u16>().unwrap()).unwrap();
            Host::new().adapter(Shouts).plugins(Words).serve(listener).await.unwrap();
        });
    });
    port.recv().unwrap()
}

const MOVEMENT: &str = r#"import { shouts } from adapters
import { `@acme/words` as words } from plugins
w = connect shouts

export function check(): <boolean> {
  return true
}

function note(title: <text>) {
  write w-[:Note]-> { Title: title }
}

function wait_a_day() {
  await sleep(1d)
}

function brief(t: <text>): <text> {
  return words.summarise(t)
}
"#;

struct Project(PathBuf);

impl Project {
    fn new(name: &str, movement: &str) -> Project {
        let port = serve();
        let root = std::env::temp_dir().join(format!("lf-check-functions-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        assert!(Command::new(env!("CARGO_BIN_EXE_listen-fire")).arg("init").arg(&root).output().unwrap().status.success());
        std::fs::remove_file(root.join("movements/hello.mvt")).unwrap();
        for (name, kind) in [("shouts", "adapter"), ("words", "plugin")] {
            std::fs::create_dir_all(root.join("externals").join(name)).unwrap();
            std::fs::write(root.join("externals").join(name).join("lf-external.yaml"), format!("name: {name}\nkind: {kind}\nprotocol: 2\nurl: http://127.0.0.1:{port}/{name}\n")).unwrap();
        }
        std::fs::write(root.join("movements/m.mvt"), movement).unwrap();
        Project(root)
    }

    fn lf(&self, args: &[&str]) -> (i32, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_listen-fire")).args(args).current_dir(&self.0).output().unwrap();
        (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stdout).into_owned())
    }

    fn file(&self) -> String {
        self.0.canonicalize().unwrap().join("movements/m.mvt").display().to_string()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

#[test]
fn the_text_gives_one_line_per_function_and_leaves_the_diagnostics_as_they_are() {
    let project = Project::new("text", MOVEMENT);
    let (plain_code, plain) = project.lf(&["check"]);
    let (code, out) = project.lf(&["check", "--functions"]);
    assert_eq!((plain_code, code), (0, 0), "{plain}{out}");
    let file = project.file();
    let lines: Vec<&str> = out.lines().collect();
    let expected = [
        format!("{file}: check() -> boolean  exported  suspends: no  writes: -  links: -  reads: -  ai: no  now: no  fires: -  complete: yes"),
        format!("{file}: note(title: text)  suspends: no  writes: w  links: -  reads: -  ai: no  now: no  fires: -  complete: yes"),
        format!("{file}: wait_a_day()  suspends: yes  writes: -  links: -  reads: -  ai: no  now: no  fires: -  complete: yes"),
        format!("{file}: brief(t: text) -> text  suspends: no  writes: -  links: -  reads: -  ai: no  now: no  fires: -  complete: no"),
    ];
    for line in &expected {
        assert!(lines.contains(&line.as_str()), "missing {line}\nin {out}");
    }
    assert_eq!(lines.last().copied(), plain.lines().last(), "the count line stays last");
    assert!(!plain.contains("complete:"), "{plain}");
}

#[test]
fn the_json_has_a_functions_array_beside_the_diagnostics_and_only_when_asked() {
    let project = Project::new("json", MOVEMENT);
    let (code, out) = project.lf(&["check", "--functions", "--json"]);
    assert_eq!(code, 0, "{out}");
    let doc: Value = serde_json::from_str(&out).unwrap_or_else(|e| panic!("not JSON ({e}): {out}"));
    assert_eq!(doc["ok"], true);
    let file = project.file();
    assert_eq!(
        doc["functions"][1],
        json!({
            "file": file,
            "name": "note",
            "parameters": [{ "name": "title", "type": "text" }],
            "exported": false,
            "effects": { "suspends": false, "writes": ["w"], "links": [], "reads": [], "ai": false, "now": false, "fires": [], "complete": true },
        })
    );
    assert_eq!(doc["functions"].as_array().unwrap().len(), 4);
    assert_eq!(doc["functions"][3]["effects"]["complete"], false);

    assert_eq!(doc["unlistedFiles"], json!([]), "every file was listed");

    let (_, plain) = project.lf(&["check", "--json"]);
    let doc: Value = serde_json::from_str(&plain).unwrap();
    assert!(doc.get("functions").is_none(), "{doc}");
    assert!(doc.get("unlistedFiles").is_none(), "{doc}");
}

#[test]
fn a_file_with_an_error_says_its_functions_are_not_listed_and_the_exit_code_is_the_checks() {
    let project = Project::new("error", &format!("{MOVEMENT}\nfunction broken(): <number> {{\n  return \"text\"\n}}\n"));
    let file = project.file();
    let (code, out) = project.lf(&["check", "--functions"]);
    assert_eq!(code, 1, "{out}");
    assert!(!out.contains("complete:"), "{out}");
    assert!(out.lines().any(|l| l == format!("{file}: functions not listed: the file has errors")), "{out}");
    let (code, out) = project.lf(&["check", "--functions", "--json"]);
    let doc: Value = serde_json::from_str(&out).unwrap();
    assert_eq!((code, doc["functions"].clone(), doc["unlistedFiles"].clone()), (1, json!([]), json!([file])));
    let diagnostic_file = doc["diagnostics"].as_array().unwrap().iter().find(|d| d["severity"] == "error").expect("an error")["file"].clone();
    assert_eq!(diagnostic_file, json!(file), "a function's file is written as a diagnostic's file");
}

#[test]
fn a_file_that_does_not_parse_says_its_functions_are_not_listed() {
    let project = Project::new("parse", &format!("{MOVEMENT}\nfunction ( {{\n"));
    let file = project.file();
    let (code, out) = project.lf(&["check", "--functions"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.lines().any(|l| l == format!("{file}: functions not listed: the file has errors")), "{out}");
    let (_, out) = project.lf(&["check", "--functions", "--json"]);
    let doc: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(doc["unlistedFiles"], json!([file]));
}

#[test]
fn in_a_project_of_two_files_the_one_with_an_error_is_named_and_the_other_listed() {
    let project = Project::new("two", MOVEMENT);
    std::fs::write(project.0.join("movements/z.mvt"), "function broken(): <number> {\n  return \"text\"\n}\n").unwrap();
    let broken = project.0.canonicalize().unwrap().join("movements/z.mvt").display().to_string();
    let (code, out) = project.lf(&["check", "--functions"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.lines().any(|l| l == format!("{broken}: functions not listed: the file has errors")), "{out}");
    assert_eq!(out.lines().filter(|l| l.contains("complete:")).count(), 4, "{out}");
    let (_, out) = project.lf(&["check", "--functions", "--json"]);
    let doc: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(doc["unlistedFiles"], json!([broken]));
    assert_eq!(doc["functions"].as_array().unwrap().len(), 4);
    assert!(doc["functions"].as_array().unwrap().iter().all(|f| f["file"] == json!(project.file())), "{doc}");
}

#[test]
fn a_release_pin_the_tool_refuses_lists_nothing_and_says_why() {
    let project = Project::new("pin", MOVEMENT);
    let yaml = std::fs::read_to_string(project.0.join("lf.yaml")).unwrap();
    let pinned = yaml.lines().map(|l| if l.starts_with("engine:") { "engine: 99.0.0".to_string() } else { l.to_string() }).collect::<Vec<_>>().join("\n");
    std::fs::write(project.0.join("lf.yaml"), pinned).unwrap();
    let refusal = "lf.yaml pins engine 99.0.0, newer than this listen-fire";
    let out = Command::new(env!("CARGO_BIN_EXE_listen-fire")).args(["check", "--functions"]).current_dir(&project.0).output().unwrap();
    let (stdout, stderr) = (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert_ne!(out.status.code(), Some(0), "{stdout}{stderr}");
    assert!(stdout.is_empty() && stderr.contains(refusal), "{stdout}{stderr}");
    // With --json the refusal is the document, and it has no list.
    let (code, out) = project.lf(&["check", "--functions", "--json"]);
    let doc: Value = serde_json::from_str(&out).unwrap_or_else(|e| panic!("not JSON ({e}): {out}"));
    assert_ne!(code, 0, "{out}");
    assert!(doc["error"].as_str().is_some_and(|e| e.starts_with(refusal)), "{doc}");
    assert!(doc.get("functions").is_none() && doc.get("unlistedFiles").is_none(), "{doc}");
}

/// A file of the project imported by another: its connection is its own,
/// so the importer's function names it with the file it is in.
#[test]
fn a_call_into_an_imported_file_names_that_file_s_connection() {
    let library = "import { shouts } from adapters\nw = connect shouts\n\nexport function note(title: <text>) {\n  write w-[:Note]-> { Title: title }\n}\n";
    let project = Project::new("import", "import { note } from \"lib\"\n\nfunction go(t: <text>) {\n  note(t)\n}\n\nfunction s(t: <text>) {\n  fire note(t)\n}\n");
    std::fs::write(project.0.join("movements/lib.mvt"), library).unwrap();
    let file = project.file();
    let (code, out) = project.lf(&["check", "--functions"]);
    assert_eq!(code, 0, "{out}");
    let lines: Vec<&str> = out.lines().collect();
    for line in [
        format!("{file}: go(t: text)  suspends: no  writes: lib:w  links: -  reads: -  ai: no  now: no  fires: -  complete: yes"),
        format!("{file}: s(t: text)  suspends: no  writes: -  links: -  reads: -  ai: no  now: no  fires: lib:note  complete: yes"),
    ] {
        assert!(lines.contains(&line.as_str()), "missing {line}\nin {out}");
    }
    let (_, out) = project.lf(&["check", "--functions", "--json"]);
    let doc: Value = serde_json::from_str(&out).unwrap();
    let go = doc["functions"].as_array().unwrap().iter().find(|f| f["name"] == "go").expect("go").clone();
    assert_eq!(go["effects"]["writes"], json!(["lib:w"]), "{go}");
    let note = doc["functions"].as_array().unwrap().iter().find(|f| f["name"] == "note").expect("the library's own list").clone();
    assert_eq!(note["effects"]["writes"], json!(["w"]), "in its own file, a connection is named as that file connects it: {note}");
}
