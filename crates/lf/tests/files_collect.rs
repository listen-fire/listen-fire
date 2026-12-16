//! `listen-fire files collect` through the binary: a project's own store and a file the store holds. The
//! tool keeps the machine's own time: a clock value in its environment does not age a file.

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
fn a_clock_value_in_the_environment_does_not_age_a_young_file() {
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

    let a_hundred_days = 100 * 24 * 60 * 60 * 1000;
    for args in [&["files", "collect", "--dry-run"][..], &["files", "collect"][..]] {
        let (code, out) = project.lf(args, Some(a_hundred_days));
        assert_eq!(code, 0, "{out}");
        assert!(out.contains("0 kept, 0 condemned, 0 failed") && !out.contains(&key), "{out}");
    }
    assert!(path.exists());
}

#[test]
fn files_collect_without_its_word_says_how_to_use_it() {
    let project = Project::new();
    let (code, out) = project.lf(&["files"], None);
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("usage: listen-fire files collect [--dry-run]"), "{out}");
}
