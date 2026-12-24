//! State the released 0.18.1 tool wrote, read by this release after an
//! upgrade in place.
//!
//! `crm` is a module not yet released again: it gives each type an id that
//! is not the name it shows (`tblCo` shows `Company`) and stamps its records
//! with the NAME, as modules did before 0.18.2. So a run 0.18.1 parked holds
//! records stamped `Company`, where this release keys the type `tblCo`.
//!
//! Each test seeds the rows the 0.18.1 tool wrote for its project, as
//! printed by `LF_0181_BIN=<the 0.18.1 tool> cargo test --test
//! upgraded_state -- --nocapture`. With `LF_0181_BIN` set, the 0.18.1 tool
//! writes them afresh instead, and the same assertions run on them.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Command;

use serde_json::{Value, json};

/// The retired ceiling: a child process never inherits it, since a host that sets it refuses every run.
const RETIRED_CEILING: &str = "REMOTE_ADAPTER_MAX_CALLS_PER_RUN";

/// The module on a loopback port of its own thread; its port.
fn serve() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut length = 0;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                if let Some((name, value)) = line.split_once(':')
                    && name.eq_ignore_ascii_case("content-length")
                {
                    length = value.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0; length];
            if reader.read_exact(&mut body).is_err() {
                continue;
            }
            let request: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            let reply = json!({ "ok": true, "result": crm(request["method"].as_str().unwrap_or_default(), &request["params"]) }).to_string();
            let _ = write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}", reply.len());
        }
    });
    port
}

fn field(name: &str) -> Value {
    json!({ "fieldId": name, "displayName": name, "kind": "string", "writable": false, "required": false })
}

/// A record as a module not yet released again stamps it: by the name its type shows.
fn position(shown: &str, record_id: &str, data: Value) -> Value {
    json!({ "adapterType": "crm", "recordType": shown, "identity": { "kind": "stable", "recordId": record_id, "data": data } })
}

fn crm(method: &str, params: &Value) -> Value {
    let at = &params["position"];
    let related = |records: Vec<Value>| Value::Array(records.into_iter().map(|record| json!({ "position": record })).collect());
    match method {
        "manifest" => json!({
            "protocolVersion": 2,
            "adapterType": "crm",
            "supportedTriggers": [],
            "runtimeCapabilities": { "traversal": { "incoming": false, "edgeProperties": false }, "resources": false },
            "methods": ["manifest", "listEntryPoints", "describe", "getFieldValue", "getRelated"],
            "credentials": [],
        }),
        "listEntryPoints" => json!([
            { "typeId": "tblCo", "displayName": "Company", "collectionName": "Companies", "readable": true, "writable": false },
            { "typeId": "tblDeal", "displayName": "Deal", "collectionName": "Deals", "readable": true, "writable": false },
        ]),
        "describe" => match params["typeId"].as_str().unwrap_or_default() {
            "tblCo" | "Company" => json!({
                "typeId": "tblCo",
                "displayName": "Company",
                "fields": [field("Name")],
                "references": [{ "fieldId": "Deals", "name": "Deals", "targetTypeId": "tblDeal", "cardinality": "many", "readable": true, "writable": false }],
            }),
            "tblDeal" | "Deal" => json!({ "typeId": "tblDeal", "displayName": "Deal", "fields": [field("Name")], "references": [] }),
            _ => Value::Null,
        },
        "getRelated" => match (at["recordType"].as_str().unwrap_or_default(), params["fieldId"].as_str().unwrap_or_default()) {
            ("meta", "Companies") => related(vec![position("Company", "c1", json!({ "Name": "Acme" }))]),
            ("tblCo" | "Company", "Deals") => related(vec![position("Deal", "d1", json!({ "Name": "Acme renewal" }))]),
            _ => json!([]),
        },
        "getFieldValue" => at["identity"]["data"][params["fieldId"].as_str().unwrap_or_default()].clone(),
        _ => Value::Null,
    }
}

struct Project(PathBuf);

impl Project {
    fn new(label: &str, port: u16, movement: &str) -> Project {
        let root = std::env::temp_dir().join(format!("lf-upgraded-state-{label}-{}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        assert!(Command::new(branch()).arg("init").arg(&root).output().unwrap().status.success());
        std::fs::remove_file(root.join("movements/hello.mvt")).unwrap();
        std::fs::create_dir_all(root.join("externals/crm")).unwrap();
        std::fs::write(root.join("externals/crm/lf-external.yaml"), format!("name: crm\nkind: adapter\nprotocol: 2\nurl: http://127.0.0.1:{port}/crm\n")).unwrap();
        std::fs::write(root.join("movements/m.mvt"), movement).unwrap();
        Project(root)
    }

    fn with(&self, tool: &str, args: &[&str]) -> String {
        let out = Command::new(tool).args(args).current_dir(&self.0).env_remove(RETIRED_CEILING).env("LF_USER", "Pat").env("LF_USER_EMAIL", "pat").output().unwrap();
        format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
    }

    fn db(&self) -> rusqlite::Connection {
        rusqlite::Connection::open(self.0.join(".lf/state.db")).unwrap()
    }

    fn rows(&self, sql: &str) -> Vec<String> {
        self.db().prepare(sql).unwrap().query_map([], |row| row.get(0)).unwrap().map(Result::unwrap).collect()
    }

    /// Each row of `table`, as an object by column: what a seed is printed as.
    fn dump(&self, table: &str) -> Value {
        let db = self.db();
        let mut select = db.prepare(&format!("select * from {table}")).unwrap();
        let columns: Vec<String> = select.column_names().into_iter().map(str::to_string).collect();
        let rows = select
            .query_map([], |row| {
                let cell = |i: usize| match row.get_ref(i).unwrap() {
                    rusqlite::types::ValueRef::Null => Value::Null,
                    rusqlite::types::ValueRef::Integer(n) => json!(n),
                    rusqlite::types::ValueRef::Real(n) => json!(n),
                    rusqlite::types::ValueRef::Text(text) => json!(String::from_utf8_lossy(text)),
                    rusqlite::types::ValueRef::Blob(_) => panic!("{table} holds a blob"),
                };
                Ok(Value::Object(columns.iter().enumerate().map(|(i, column)| (column.clone(), cell(i))).collect()))
            })
            .unwrap();
        Value::Array(rows.map(Result::unwrap).collect())
    }

    /// The rows `dump` printed, written into a state file this release made.
    fn seed(&self, tables: &[(&str, &str)]) {
        if !self.0.join(".lf/state.db").exists() {
            self.with(branch(), &["listens"]);
        }
        let db = self.db();
        for (table, rows) in tables {
            let rows: Value = serde_json::from_str(rows).unwrap();
            for row in rows.as_array().unwrap() {
                let row = row.as_object().unwrap();
                let columns: Vec<&str> = row.keys().map(String::as_str).collect();
                let marks = vec!["?"; columns.len()].join(", ");
                let values: Vec<rusqlite::types::Value> = row
                    .values()
                    .map(|value| match value {
                        Value::Null => rusqlite::types::Value::Null,
                        Value::Number(n) => n.as_i64().map_or_else(|| rusqlite::types::Value::Real(n.as_f64().unwrap()), rusqlite::types::Value::Integer),
                        Value::String(text) => rusqlite::types::Value::Text(text.clone()),
                        other => panic!("{table}: {other}"),
                    })
                    .collect();
                db.execute(&format!("insert into {table} ({}) values ({marks})", columns.iter().map(|c| format!("\"{c}\"")).collect::<Vec<_>>().join(", ")), rusqlite::params_from_iter(values)).unwrap();
            }
        }
    }

    /// The rows of `tables` 0.18.1 writes when it runs `args`: written by
    /// it where `LF_0181_BIN` names it (and printed, to be pinned), else
    /// seeded from the rows it printed.
    fn written_by_0_18_1(&self, args: &[&str], tables: &[(&str, &str)]) {
        let Some(released) = released() else { return self.seed(tables) };
        eprintln!("{}", self.with(&released, args));
        for (table, _) in tables {
            eprintln!("{table}: {}", self.dump(table));
        }
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

/// This release's tool.
fn branch() -> &'static str {
    env!("CARGO_BIN_EXE_listen-fire")
}

/// The 0.18.1 tool, where `LF_0181_BIN` names one.
fn released() -> Option<String> {
    std::env::var("LF_0181_BIN").ok()
}

const PARKS: &str = "import { crm } from adapters\n\nc = connect crm\n\nfunction deals(run: <manual-[:Invocations]->>) {\n  co = only(c-[x:Companies WHERE x.Name == \"Acme\"]->)\n  if (co == null) { fail(\"no company\") }\n  await sleep(1s)\n  if (co is <c-[:Company]->>) {\n    names = co-[d:Deals]-> { return d.Name }\n    return names\n  }\n  return \"not a company\"\n}\n\nlisten to manual-[:Invocations]-> fire deals\n";

const PARKED_RUN: &str = r#"[{"attempt":1,"attempts":"[]","cancel_reason":null,"cancel_requested_at":null,"cost_cap_baseline_microdollars":0.0,"delivery_id":null,"file":"m","finished_at":null,"fired_by":null,"id":"467af872-5340-4137-bc86-148190a39a51","input":"{\"source\":\"import { crm } from adapters\\n\\nc = connect crm\\n\\nfunction deals(run: <manual-[:Invocations]->>) {\\n  co = only(c-[x:Companies WHERE x.Name == \\\"Acme\\\"]->)\\n  if (co == null) { fail(\\\"no company\\\") }\\n  await sleep(1s)\\n  if (co is <c-[:Company]->>) {\\n    names = co-[d:Deals]-> { return d.Name }\\n    return names\\n  }\\n  return \\\"not a company\\\"\\n}\\n\\nlisten to manual-[:Invocations]-> fire deals\\n\",\"languageVersion\":\"0.18.1\",\"event\":{\"pipelineInputId\":\"listen:m:deals:5883588e\",\"adapterType\":\"manual\",\"triggerType\":\"arrival\",\"arrival\":{\"adapterType\":\"manual\",\"edge\":\"Invocations\",\"landing\":{\"recordType\":\"Invocation\",\"fields\":{\"Fired at\":\"2026-12-24T23:25:31.125Z\",\"Run by (email)\":\"pat\",\"Run by (name)\":\"Pat\"}}},\"occurredAt\":\"2026-12-24T23:25:31.129Z\"},\"movementName\":\"deals\",\"firedAt\":\"2026-12-24T23:25:31.129Z\"}","lease_mark":0,"lease_token":null,"lease_until":null,"movement":"deals","outcome":"{\"writes\":0,\"writeRecords\":[]}","requests_made":2,"spent_microdollars":0.0,"started_at":"2026-12-24T23:25:31.129Z","status":"parked","team_id":"local"}]"#;
const PARKED_LEAF: &str = r#"[{"address":"s2","reason":"timer","run_id":"467af872-5340-4137-bc86-148190a39a51","state":"{\"version\":4,\"address\":\"s2\",\"bindingName\":null,\"scopeChain\":[{\"bindings\":{\"deals\":{\"kind\":\"movement\",\"name\":\"deals\"},\"cron\":{\"kind\":\"instance\",\"instance\":{\"name\":\"cron\",\"adapterSlug\":\"cron\"}},\"manual\":{\"kind\":\"instance\",\"instance\":{\"name\":\"manual\",\"adapterSlug\":\"manual\"}},\"system\":{\"kind\":\"instance\",\"instance\":{\"name\":\"system\",\"adapterSlug\":\"system\"}},\"crm\":{\"kind\":\"opaque\",\"what\":\"import\",\"name\":\"crm\"},\"c\":{\"kind\":\"instance\",\"instance\":{\"name\":\"c\",\"adapterSlug\":\"crm\"}}}},{\"bindings\":{\"run\":{\"kind\":\"sourcePosition\",\"position\":{\"adapterType\":\"manual\",\"recordType\":\"Invocation\",\"identity\":{\"kind\":\"unstable\",\"data\":{\"Fired at\":\"2026-12-24T23:25:31.125Z\",\"Run by (email)\":\"pat\",\"Run by (name)\":\"Pat\"}}},\"read\":{\"instanceName\":\"manual\",\"instance\":{\"name\":\"manual\",\"adapterSlug\":\"manual\"}},\"declared\":{\"at\":[5,16],\"type\":{\"live\":true}}},\"co\":{\"kind\":\"sourcePosition\",\"position\":{\"adapterType\":\"crm\",\"recordType\":\"Company\",\"identity\":{\"kind\":\"stable\",\"recordId\":\"c1\",\"data\":{\"Name\":\"Acme\"}}},\"declaredType\":\"Company\",\"read\":{\"instanceName\":\"c\",\"instance\":{\"name\":\"c\",\"adapterSlug\":\"crm\"}},\"declared\":{\"at\":[6,3],\"type\":{\"live\":true}}}}}],\"heldTypes\":1}","status":"parked","wake_at":"2026-12-24T23:25:32.146Z"}]"#;
const PARKED_WORK: &str = r#"[{"attempts":0,"dead_at":null,"dead_reason":null,"due_at":"2026-12-24T23:25:32.146Z","id":1,"key":"resume_timer:467af872-5340-4137-bc86-148190a39a51","kind":"resume_timer","lease_token":null,"lease_until":null,"payload":"{\"runId\":\"467af872-5340-4137-bc86-148190a39a51\"}","version":1}]"#;

/// 0.18.1 parked a run on a timer holding a company stamped `Company`. This
/// release resumes it, finds the company is a `Company` and walks on from
/// it: the `is` reads the stamp as the type that shows the name (the
/// engine's rule for names, kept for runs parked before the change). With
/// the stamp swapped for `Deal` the run returns "not a company".
#[test]
fn a_run_0_18_1_parked_holding_a_record_stamped_by_name_walks_on_after_an_upgrade() {
    let project = Project::new("parked", serve(), PARKS);
    project.written_by_0_18_1(&["run", "deals"], &[("run", PARKED_RUN), ("leaf", PARKED_LEAF), ("work", PARKED_WORK)]);
    let held = project.rows("select state from leaf");
    assert!(held.len() == 1 && held[0].contains(r#""recordType":"Company""#), "0.18.1 holds the company stamped by its name: {held:?}");
    project.db().execute_batch("update leaf set wake_at = '2000-01-01T00:00:00.000Z'; update work set due_at = '2000-01-01T00:00:00.000Z';").unwrap();    let resumed = project.with(branch(), &["drain", "--until-idle"]);
    assert_eq!(project.rows("select status from run"), ["completed"], "{resumed}");
    let outcome = project.rows("select outcome from run");
    assert!(outcome[0].contains("Acme renewal"), "{outcome:?}");
}
