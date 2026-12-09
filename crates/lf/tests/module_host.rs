//! Crate modules served by a module host (crates/module-kit), driven by the
//! real `listen-fire` as externals reached by url: one host, an adapter at `/notes`
//! and a plugin package at `/shout`. listen-fire checks a movement against them and
//! runs it on an arrival: the plugin's answer is written through the adapter.

use std::path::PathBuf;
use std::process::Command;

use rust_module_example::Notes;

/// The example host on a loopback port of its own thread; its port.
fn serve(notes: Notes) -> u16 {
    let (sent, port) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async move {
            let listener = module_kit::Listener::bind(&module_kit::Address::Tcp(([127, 0, 0, 1], 0).into())).await.unwrap();
            sent.send(listener.address().parse::<u16>().unwrap()).unwrap();
            rust_module_example::host(notes).serve(listener).await.unwrap();
        });
    });
    port.recv().unwrap()
}

struct Project(PathBuf);

impl Project {
    fn new(port: u16) -> Project {
        Project::with(port, "reply", "listen to n-[:Note]-> fire reply\n", &[("note", "hello")])
    }

    /// A project named `name` whose movement `reply` is fired by `listen`,
    /// with one event per `(file, title)`: a note of that title arriving.
    fn with(port: u16, name: &str, listen: &str, events: &[(&str, &str)]) -> Project {
        let root = std::env::temp_dir().join(format!("lf-module-host-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        assert!(Command::new(env!("CARGO_BIN_EXE_listen-fire")).arg("init").arg(&root).output().unwrap().status.success());
        std::fs::remove_file(root.join("movements/hello.mvt")).unwrap();
        for (name, kind) in [("notes", "adapter"), ("shout", "plugin")] {
            std::fs::create_dir_all(root.join("externals").join(name)).unwrap();
            std::fs::write(
                root.join("externals").join(name).join("lf-external.yaml"),
                format!("name: {name}\nkind: {kind}\nprotocol: 2\nurl: http://127.0.0.1:{port}/{name}\n"),
            )
            .unwrap();
        }
        std::fs::write(
            root.join("movements/reply.mvt"),
            format!(
                "import {{ notes }} from adapters\nimport {{ `@acme/shout` as shout }} from plugins\n\nn = connect notes\n\n\
                 function reply(note: <n-[:Note]->>) {{\n  write n-[:Note]-> {{ Title: shout.shoutOut(note.Title) }}\n}}\n\n{listen}"
            ),
        )
        .unwrap();
        std::fs::create_dir_all(root.join("events")).unwrap();
        for (file, title) in events {
            std::fs::write(
                root.join(format!("events/{file}.json")),
                format!(
                    r#"{{ "external": "notes", "event": {{ "arrivals": [{{ "edge": "Note", "identity": "{file}",
                 "landing": {{ "recordId": "{file}", "recordType": "Note", "fields": {{ "Title": "{title}" }} }} }}] }} }}"#
                ),
            )
            .unwrap();
        }
        Project(root)
    }

    fn lf(&self, args: &[&str]) -> (i32, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_listen-fire")).args(args).current_dir(&self.0).output().unwrap();
        (out.status.code().unwrap_or(-1), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

#[test]
fn lf_checks_and_runs_a_movement_against_crate_modules_in_one_host() {
    let notes = Notes::default();
    let project = Project::new(serve(notes.clone()));

    let (code, out) = project.lf(&["check"]);
    assert_eq!(code, 0, "listen-fire check: {out}");

    let (code, out) = project.lf(&["run", "--event", "events/note.json"]);
    assert_eq!(code, 0, "listen-fire run: {out}");
    let written = notes.notes();
    assert_eq!(written.len(), 1, "one note written: {written:?}\n{out}");
    assert_eq!(written[0].1.get("Title").and_then(module_kit::Js::as_str), Some("HELLO"));
}

/// A listen's filter may fold a value the arrival holds: the judge counts
/// the title's words as a run would, so a note of two words fires and one
/// of one word runs nothing.
#[test]
fn a_listen_judges_a_fold_over_what_arrives() {
    let notes = Notes::default();
    let project = Project::with(
        serve(notes.clone()),
        "fold",
        "listen to n-[x:Note WHERE count(Text.split(x.Title, \" \")) > 1]-> fire reply\n",
        &[("one", "hello"), ("two", "hello world")],
    );
    let (code, out) = project.lf(&["check"]);
    assert_eq!(code, 0, "listen-fire check: {out}");

    let (code, out) = project.lf(&["run", "--event", "events/one.json"]);
    assert_eq!(code, 0, "listen-fire run: {out}");
    assert_eq!(notes.notes().len(), 0, "one word runs nothing: {out}");
    assert!(!out.contains("cannot be judged"), "{out}");

    let (code, out) = project.lf(&["run", "--event", "events/two.json"]);
    assert_eq!(code, 0, "listen-fire run: {out}");
    let written = notes.notes();
    assert_eq!(written.len(), 1, "two words fire: {written:?}\n{out}");
    assert_eq!(written[0].1.get("Title").and_then(module_kit::Js::as_str), Some("HELLO WORLD"));
}
