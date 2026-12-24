//! A type a program can only write to, keyed by its module's id and showing
//! another name: `Notes` is `tblNote` to the module. The catalog holds it as
//! a writable root with no position, so what says its name is the root
//! itself; a refused write must name `Notes`, never `tblNote`, and a write
//! that is accepted must land on `tblNote`.

use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};

use module_kit::*;
use serde_json::Value;

/// The `record_type` of each record created.
#[derive(Clone, Default)]
struct Crm {
    created: Arc<Mutex<Vec<String>>>,
}

impl Adapter for Crm {
    fn manifest(&self) -> AdapterManifest {
        AdapterManifest::new("crm")
    }

    async fn list_entry_points(&self, _: &Ctx) -> Answer<Vec<EntryPoint>> {
        Ok(vec![EntryPoint { type_id: "tblNote".into(), display_name: "Notes".into(), writable: true, readable: false, description: None, rest: Obj::new() }])
    }

    async fn describe(&self, _: &Ctx, request: Describe) -> Answer<Option<TypeDescriptor>> {
        Ok((request.type_id == "tblNote").then(|| TypeDescriptor {
            type_id: "tblNote".into(),
            display_name: "Notes".into(),
            fields: vec![Field::new("Title", "string", true, true)],
            references: vec![],
            deletable: None,
            rest: Obj::new(),
        }))
    }

    async fn create_record(&self, _: &Ctx, request: CreateRecord) -> Answer<Written> {
        self.created.lock().unwrap().push(request.record_type.clone());
        Ok(Written { record: RecordRef { adapter_type: "crm".into(), external_id: "n1".into(), record_type: request.record_type, data: request.fields, url: None }, events: None })
    }
}

/// The module host on a loopback port of its own thread; its port.
fn serve(crm: Crm) -> u16 {
    let (sent, port) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async move {
            let listener = module_kit::Listener::bind(&module_kit::Address::Tcp(([127, 0, 0, 1], 0).into())).await.unwrap();
            sent.send(listener.address().parse::<u16>().unwrap()).unwrap();
            Host::new().adapter(crm).serve(listener).await.unwrap();
        });
    });
    port.recv().unwrap()
}

struct Project(PathBuf);

impl Project {
    fn new(port: u16) -> Project {
        // Each test has a folder of its own: the two run side by side.
        let root = std::env::temp_dir().join(format!("lf-written-name-{}-{port}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        assert!(Command::new(env!("CARGO_BIN_EXE_listen-fire")).arg("init").arg(&root).output().unwrap().status.success());
        std::fs::remove_file(root.join("movements/hello.mvt")).unwrap();
        std::fs::create_dir_all(root.join("externals/crm")).unwrap();
        std::fs::write(root.join("externals/crm/lf-external.yaml"), format!("name: crm\nkind: adapter\nprotocol: 2\nurl: http://127.0.0.1:{port}/crm\n")).unwrap();
        Project(root)
    }

    /// The program: a manual listen that writes `fields` to a note.
    fn program(&self, fields: &str) {
        let source = format!("import {{ crm }} from adapters\n\nc = connect crm\n\nlisten to manual-[:Invocations]-> fire m\n\nfunction m(run: <manual-[:Invocations]->>) {{\n  write c-[:Notes]-> {{ {fields} }}\n}}\n");
        std::fs::write(self.0.join("movements/m.mvt"), source).unwrap();
    }

    fn lf(&self, args: &[&str]) -> (i32, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_listen-fire")).args(args).current_dir(&self.0).output().unwrap();
        (out.status.code().unwrap_or(-1), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    }

    /// Each error's code and message `check` gives the program.
    fn errors(&self) -> Vec<(String, String)> {
        let (_, out) = self.lf(&["check", "--json"]);
        let checked: Value = serde_json::from_str(&out).unwrap_or_else(|e| panic!("not JSON ({e}): {out}"));
        let text = |d: &Value, key: &str| d[key].as_str().unwrap_or_default().to_string();
        checked["diagnostics"].as_array().unwrap_or_else(|| panic!("no diagnostics: {checked}")).iter().filter(|d| d["severity"] == "error").map(|d| (text(d, "code"), text(d, "message"))).collect()
    }

    fn catalog(&self) -> Value {
        let (_, out) = self.lf(&["catalog", "--json"]);
        serde_json::from_str(&out).unwrap_or_else(|e| panic!("not JSON ({e}): {out}"))
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

#[test]
fn a_refused_write_to_a_type_only_written_to_names_it_by_the_name_it_shows() {
    let project = Project::new(serve(Crm::default()));
    for (written, code) in [("Title: \"x\", Bogus: \"x\"", "MOV_WRITE_UNKNOWN_FIELD"), ("Title: { x: 1 }","MOV_WRITE_FIELD_TYPE")] {
        project.program(written);
        let errors = project.errors();
        assert_eq!(errors.iter().map(|(code, _)| code.as_str()).collect::<Vec<_>>(), [code], "{written}: {errors:?}");
        let message = &errors[0].1;
        assert!(message.contains("Notes"), "{written}: the message names the type by the name it shows: {message}");
        assert!(!message.contains("tblNote"), "{written}: the message shows a key: {message}");
    }
}

#[test]
fn a_write_to_a_type_only_written_to_lands_on_the_key_a_position_of_it_would_have() {
    let crm = Crm::default();
    let project = Project::new(serve(crm.clone()));
    project.program("Title: \"hello\"");
    assert_eq!(project.errors(), Vec::new(), "{}", project.catalog());
    let roots = project.catalog()["adapters"]["crm"]["schemas"][""]["writableRoots"].clone();
    assert!(roots.get("tblNote").is_some(), "the root is keyed by the module's id: {roots}");
    let (code, out) = project.lf(&["run", "m"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(*crm.created.lock().unwrap(), ["tblNote"]);
}
