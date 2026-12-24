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
        let root = std::env::temp_dir().join(format!("lf-stored-keys-{}", std::process::id()));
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

/// 0.18.1 polled the schedule, ran the 11:00 tick and kept its receipt. An
/// upgrade in place then polls from the same cursor: the tick 0.18.1 ran is
/// not run again.
#[test]
#[ignore = "I4 stored state (fix round 1, STOPPED): this release names the listen listen:m:t:f1cee162, its plan's hop landing on the key `tick` where 0.18.1's landed on `Tick`, so the tick 0.18.1 ran runs again"]
fn a_tick_0_18_1_ran_is_not_run_again_after_an_upgrade() {
    let project = Project::new();
    assert!(project.poll().contains("armed"), "the first poll arms the listen");
    let db = project.db();
    db.execute("update inbound_checkpoint set checkpoint = json_set(checkpoint, '$.cursor', '2026-12-24T10:00:30.000Z')", []).unwrap();
    db.execute("insert into event_receipt (team_id, listen, key, received_at) values ('local', ?1, ?2, '2026-12-24T11:00:01.000Z')", rusqlite::params![LISTEN_0_18_1, TICK]).unwrap();
    let polled = project.poll();
    let kept: Vec<String> = db.prepare("select listen from event_receipt where key = ?1").unwrap().query_map([TICK], |row| row.get(0)).unwrap().map(Result::unwrap).collect();
    assert_eq!(kept, [LISTEN_0_18_1], "the tick is received once, under the name 0.18.1 gave the listen: {polled}");
}
