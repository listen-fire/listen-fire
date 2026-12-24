//! What the tool keeps between releases under a listen's name, read by this
//! release from state 0.18.1 wrote. A listen is named by a digest of its walk
//! as the author wrote it (crate::listen_name), the name 0.18.1 gave it: its
//! receipts, its paused state and its resolution are read where 0.18.1 kept
//! them, and nothing is moved.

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

    fn listens(&self) -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_listen-fire")).arg("listens").current_dir(&self.0).env_remove(RETIRED_CEILING).output().unwrap();
        format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
    }

    fn rows(&self, sql: &str) -> Vec<String> {
        self.db().prepare(sql).unwrap().query_map([], |row| row.get(0)).unwrap().map(Result::unwrap).collect()
    }

    /// A listen's state as 0.18.1 kept it, under the name 0.18.1 gave it, in
    /// a state file this release made and has kept nothing in.
    fn kept_by_0_18_1(&self, state: &str) {
        if !self.0.join(".lf/state.db").exists() {
            self.listens();
        }
        assert_eq!(self.rows("select pipeline from listen_state"), Vec::<String>::new(), "this release kept nothing for the listen");
        self.db().execute("insert into listen_state (pipeline, state) values (?1, ?2)", [LISTEN_0_18_1, state]).unwrap();
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

/// 0.18.1 polled the schedule, ran the 11:00 tick and kept its receipt. An
/// upgrade in place then polls from the same cursor: the tick 0.18.1 ran is
/// not run again.
#[test]
fn a_tick_0_18_1_ran_is_not_run_again_after_an_upgrade() {
    let project = Project::new();
    assert!(project.poll().contains("armed"), "the first poll arms the listen");
    let db = project.db();
    db.execute("update inbound_checkpoint set checkpoint = json_set(checkpoint, '$.cursor', '2026-12-24T10:00:30.000Z')", []).unwrap();
    db.execute("insert into event_receipt (team_id, listen, key, received_at) values ('local', ?1, ?2, '2026-12-24T11:00:01.000Z')", rusqlite::params![LISTEN_0_18_1, TICK]).unwrap();
    let polled = project.poll();
    let kept: Vec<String> = db.prepare("select listen from event_receipt where key = ?1").unwrap().query_map([TICK], |row| row.get(0)).unwrap().map(Result::unwrap).collect();
    assert_eq!(kept, [LISTEN_0_18_1], "the tick is received once, under the name 0.18.1 gave the listen: {polled}");}

/// The poll 0.18.1 kept for the 11:00 tick, as it wrote it (`listen-fire
/// run --poll t` on this file's project, its cursor set before 11:00).
const TICK_POLLED: &str = r#"{"adapter":"cron","arrivals":[{"edge":"Ticks","identity":"tick:0 11 24 12 *:UTC:2026-12-24T11:00:00.000Z","landing":{"recordType":"Tick","fields":{"Fired at":"2026-12-24T11:00:00.000Z","Schedule":"0 11 24 12 *","Zone":"UTC"}},"takenApplied":true,"occurredAt":"2026-12-24T11:00:00.000Z"}]}"#;

/// 0.18.1 could not judge the 11:00 tick (a function its filter calls had no
/// answer), so it kept the arrival waiting under the listen's name and queued
/// the listen's `judge_waiting` row. After an upgrade in place that row finds
/// the listen by the same name and judges the tick: it runs once. (This
/// listen's filter asks no host, so its fact is cleared by no answer: the
/// rows stand for those of a listen whose filter does.)
#[test]
fn a_listen_0_18_1_left_judging_again_is_found_and_judges_after_an_upgrade() {
    let project = Project::new();
    project.listens();
    let db = project.db();
    db.execute(
        "insert into delivery (id, subscription_id, external_id, received_at, source, inline, replay_of, events, event_count, request) values ('d-1', 'edge-poll:6f8e5b1458a5becd', null, '2026-12-24T11:00:01.000Z', 'poll', 0, null, '[]', 0, ?1)",
        [TICK_POLLED],
    )
    .unwrap();
    db.execute(
        "insert into arrival_unjudged (pipeline, arrival, file, movement, delivery_id, edge, adapter, record_id, landing, reason, cause, noted_at, attempt, waiting, kept_order) values (?1, ?2, 'm', 't', 'd-1', 'Ticks', 'cron', null, ?3, 'a function its filter calls had no answer', null, '2026-12-24T11:00:01.000Z', 1, 1, 1)",
        rusqlite::params![LISTEN_0_18_1, TICK, r#"{"recordType":"Tick","fields":{"Fired at":"2026-12-24T11:00:00.000Z","Schedule":"0 11 24 12 *","Zone":"UTC"}}"#],
    )
    .unwrap();
    db.execute(
        "insert into work (kind, key, payload, due_at) values ('judge_waiting', ?1, ?2, '2000-01-01T00:00:00.000Z')",
        [format!("judge_waiting:{LISTEN_0_18_1}"), format!(r#"{{"pipeline":"{LISTEN_0_18_1}"}}"#)],
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_listen-fire")).args(["drain", "--until-idle", "--kinds", "judge_waiting"]).current_dir(&project.0).env_remove(RETIRED_CEILING).output().unwrap();
    let drained = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert_eq!(project.rows("select status from run"), ["completed"], "the tick is judged and runs: {drained}");
    assert_eq!(project.rows("select listen from event_receipt"), [LISTEN_0_18_1], "{drained}");
    assert_eq!(project.rows("select key from work where kind = 'judge_waiting'"), Vec::<String>::new(), "{drained}");
}

/// A listen the loop guard paused on 0.18.1 is still paused after the upgrade.
#[test]
fn a_listen_0_18_1_paused_stays_paused_after_an_upgrade() {
    let project = Project::new();
    project.kept_by_0_18_1(r#"{"heads":[],"resolvedAt":null,"failure":null,"paused":"LISTEN_LOOP: a loop 0.18.1 saw","held":0}"#);
    let listed = project.listens();
    assert!(listed.contains("paused: LISTEN_LOOP: a loop 0.18.1 saw"), "{listed}");
}

/// The count of arrivals it held and what its walk resolved to are read
/// where 0.18.1 kept them, as 0.18.1 kept them.
#[test]
fn the_held_count_and_the_resolution_survive_an_upgrade() {
    let project = Project::new();
    let state = r#"{"heads":[{"recordId":"r1","recordType":"Tick","data":null}],"resolvedAt":"2026-12-24T10:00:00.000Z","failure":null,"paused":"LISTEN_LOOP: a loop","held":3}"#;
    project.kept_by_0_18_1(state);
    project.listens();
    assert_eq!(project.rows("select pipeline from listen_state"), [LISTEN_0_18_1]);
    assert_eq!(project.rows("select state from listen_state"), [state]);
}
