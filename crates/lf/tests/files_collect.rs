//! `listen-fire files collect` through the binary: a project's own store, a file the store holds, and the
//! injected clock (`LF_CLOCK_AHEAD_MS`, the tool's way to move time on in a test: nothing sleeps).

use std::path::PathBuf;
use std::process::Command;

struct Project(PathBuf);

impl Project {
    fn new() -> Project {
        let root = std::env::temp_dir().join(format!("lf-files-collect-{}-{}", std::process::id(), uuid::Uuid::new_v4()));
        std::fs::remove_dir_all(&root).ok();
        assert!(Command::new(env!("CARGO_BIN_EXE_listen-fire")).arg("init").arg(&root).output().unwrap().status.success());
        Project(root)
    }

    fn lf(&self, args: &[&str], ahead_ms: Option<i64>) -> (i32, String) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_listen-fire"));
        command.args(args).current_dir(&self.0);
        if let Some(ahead) = ahead_ms {
            command.env("LF_CLOCK_AHEAD_MS", ahead.to_string());
        }
        let out = command.output().unwrap();
        (out.status.code().unwrap_or(-1), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

#[test]
fn a_file_nothing_uses_is_listed_by_a_dry_run_only_once_it_is_a_day_old_and_then_collected() {
    let project = Project::new();
    // A run opens the project's store, which makes the table of stored files.
    let (code, out) = project.lf(&["run", "hello"], None);
    assert_eq!(code, 0, "{out}");
    let key = format!("movement-files/local/{}/note.txt", uuid::Uuid::new_v4());
    let path = project.0.join(".lf/files").join(&key);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, b"hello").unwrap();
    let now_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
    let db = rusqlite::Connection::open(project.0.join(".lf/state.db")).unwrap();
    db.execute("insert into stored_file (team_id, file_id, stored_at, run, size, kind) values ('local', ?1, ?2, null, 5, 'stored')", rusqlite::params![key, now_ms]).unwrap();
    drop(db);

    let (code, out) = project.lf(&["files", "collect", "--dry-run"], None);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("would delete 0 stored file(s)"), "{out}");

    let day_and_an_hour = 25 * 60 * 60 * 1000;
    let (code, out) = project.lf(&["files", "collect", "--dry-run"], Some(day_and_an_hour));
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("would delete") && out.contains(&key) && out.contains("no run is recorded"), "{out}");
    assert!(path.exists(), "a dry run deletes nothing");

    let (code, out) = project.lf(&["files", "collect"], Some(day_and_an_hour));
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("deleted 1 stored file(s)"), "{out}");
    assert!(!path.exists());
    let (_, out) = project.lf(&["files", "collect"], Some(day_and_an_hour));
    assert!(out.contains("deleted 0 stored file(s)"), "a second collection finds nothing: {out}");
}

#[test]
fn files_collect_without_its_word_says_how_to_use_it() {
    let project = Project::new();
    let (code, out) = project.lf(&["files"], None);
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("usage: listen-fire files collect [--dry-run]"), "{out}");
}
