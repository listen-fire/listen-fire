//! What the tool keeps between releases under a listen's name, read by this
//! release from state 0.18.1 wrote. A listen is named by a digest of its plan
//! (`Listen::pipeline`), and the plan names the type each hop lands on by its
//! key: its receipts, its paused state and its resolution are kept under that
//! name.

use std::path::PathBuf;
use std::process::Command;

/// The retired ceiling: a child process never inherits it, since a host that sets it refuses every run.
const RETIRED_CEILING: &str = "REMOTE_ADAPTER_MAX_CALLS_PER_RUN";

const MOVEMENT: &str = "function t(x: <cron-[:Ticks]->>) {\n  return 1\n}\n\nlisten to cron-[x:Ticks WHERE x.Schedule == \"0 11 24 12 *\"]-> fire t\n";

/// The name 0.18.1 keeps this file's listen under, and the receipt it kept
/// for the tick due at 11:00 on 24 December 2026, as 0.18.1 wrote them.
const LISTEN_0_18_1: &str = "listen:m:t:299db40a";
const TICK: &str = "Ticks::tick:0 11 24 12 *:UTC:2026-12-24T11:00:00.000Z:";

struct Project(PathBuf);

impl Project {
    fn new() -> Project {
        static MADE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let made = MADE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("lf-stored-keys-{}-{made}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        assert!(Command::new(env!("CARGO_BIN_EXE_listen-fire")).arg("init").arg(&root).output().unwrap().status.success());
        std::fs::remove_file(root.join("movements/hello.mvt")).unwrap();
        std::fs::write(root.join("movements/m.mvt"), MOVEMENT).unwrap();
        Project(root)
    }

    fn poll(&self) -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_listen-fire")).args(["run", "--poll", "t"]).current_dir(&self.0).env_remove(RETIRED_CEILING).output().unwrap();
        format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
    }

    fn db(&self) -> rusqlite::Connection {
        rusqlite::Connection::open(self.0.join(".lf/state.db")).unwrap()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

/// The name this release gives the same listen, its hop landing on the
/// schedule type's key `tick`.
const LISTEN_NOW: &str = "listen:m:t:f1cee162";

impl Project {
    fn listens(&self) -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_listen-fire")).arg("listens").current_dir(&self.0).env_remove(RETIRED_CEILING).output().unwrap();
        format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
    }

    /// The state file made by this release is made as 0.18.1 left it: the
    /// listen's state this release's first open writes under the name it
    /// gives the listen now, which 0.18.1 never wrote, is taken out.
    fn forget_this_release(&self) {
        self.db().execute("delete from listen_state where pipeline = ?1", [LISTEN_NOW]).unwrap();
    }

    fn rows(&self, sql: &str) -> Vec<String> {
        self.db().prepare(sql).unwrap().query_map([], |row| row.get(0)).unwrap().map(Result::unwrap).collect()
    }

    /// A listen's state as 0.18.1 kept it, under the name 0.18.1 gave it.
    fn kept_by_0_18_1(&self, state: &str) {
        if !self.0.join(".lf/state.db").exists() {
            self.listens();
            self.forget_this_release();
        }
        self.db().execute("insert into listen_state (pipeline, state) values (?1, ?2)", [LISTEN_0_18_1, state]).unwrap();
    }
}

/// 0.18.1 polled the schedule, ran the 11:00 tick and kept its receipt. An
/// upgrade in place then polls from the same cursor: the tick 0.18.1 ran is
/// not run again.
#[test]
fn a_tick_0_18_1_ran_is_not_run_again_after_an_upgrade() {
    let project = Project::new();
    assert!(project.poll().contains("armed"), "the first poll arms the listen");
    project.forget_this_release();
    let db = project.db();
    db.execute("update inbound_checkpoint set checkpoint = json_set(checkpoint, '$.cursor', '2026-12-24T10:00:30.000Z')", []).unwrap();
    db.execute("insert into event_receipt (team_id, listen, key, received_at) values ('local', ?1, ?2, '2026-12-24T11:00:01.000Z')", rusqlite::params![LISTEN_0_18_1, TICK]).unwrap();
    let polled = project.poll();
    let kept: Vec<String> = db.prepare("select listen from event_receipt where key = ?1").unwrap().query_map([TICK], |row| row.get(0)).unwrap().map(Result::unwrap).collect();
    assert_eq!(kept, [LISTEN_NOW], "the tick is received once, carried to the name the listen has now: {polled}");
}

/// A listen the loop guard paused on 0.18.1 is still paused after the upgrade.
#[test]
fn a_listen_0_18_1_paused_stays_paused_after_an_upgrade() {
    let project = Project::new();
    project.kept_by_0_18_1(r#"{"heads":[],"resolvedAt":null,"failure":null,"paused":"LISTEN_LOOP: a loop 0.18.1 saw","held":0}"#);
    let listed = project.listens();
    assert!(listed.contains("paused: LISTEN_LOOP: a loop 0.18.1 saw"), "{listed}");
}

/// The count of arrivals it held and what its walk resolved to are carried
/// as 0.18.1 kept them, and nothing is left under the old name.
#[test]
fn the_held_count_and_the_resolution_survive_an_upgrade() {
    let project = Project::new();
    let state = r#"{"heads":[{"recordId":"r1","recordType":"Tick","data":null}],"resolvedAt":"2026-12-24T10:00:00.000Z","failure":null,"paused":"LISTEN_LOOP: a loop","held":3}"#;
    project.kept_by_0_18_1(state);
    project.listens();
    assert_eq!(project.rows("select pipeline from listen_state"), [LISTEN_NOW]);
    assert_eq!(project.rows("select state from listen_state"), [state]);
}

/// After the carry there is one name: rows put under the old name again are
/// never read, since the listen keeps state under its own.
#[test]
fn the_carry_happens_once() {
    let project = Project::new();
    project.kept_by_0_18_1(r#"{"heads":[],"resolvedAt":null,"failure":null,"paused":"LISTEN_LOOP: a loop","held":1}"#);
    project.listens();
    project.kept_by_0_18_1(r#"{"heads":[],"resolvedAt":null,"failure":null,"paused":"LISTEN_LOOP: a stale one","held":9}"#);
    let listed = project.listens();
    assert!(listed.contains("paused: LISTEN_LOOP: a loop") && !listed.contains("a stale one"), "{listed}");
    assert_eq!(project.rows("select pipeline from listen_state order by pipeline"), [LISTEN_0_18_1, LISTEN_NOW]);
}
