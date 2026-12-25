//! The name a listen's state is kept under, for each kind of listen, pinned
//! to the name the released 0.18.1 gave it: a listen is named by its walk as
//! the author wrote it, so an upgrade in place reads what 0.18.1 kept.
//!
//! Each literal was printed by the released 0.18.1 tool (built from the
//! release's own tree), run on this file's own projects with `LF_BIN=<the
//! 0.18.1 tool> cargo test --test listen_names`: the failing assertion
//! printed the name its state file kept, and with the literals in place the
//! same command passes, but for the one test that says it is this crate's
//! own tool's alone. Without `LF_BIN` the test runs the tool this crate
//! builds. A narrowed member's listen is one listen whether or not its
//! members carry type ids of their own, so it has one name.
//!
//! `crm` is a module answered by hand over the wire. Each type's id is not
//! the name it shows (`tblDeal` shows `Deal`), so a name made of ids would
//! differ from 0.18.1's.

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Command;

use serde_json::{Value, json};

/// The retired ceiling: a child process never inherits it, since a host that sets it refuses every run.
const RETIRED_CEILING: &str = "REMOTE_ADAPTER_MAX_CALLS_PER_RUN";

/// How the root hands its spreadsheets over.
#[derive(Clone, Copy)]
enum Sheets {
    /// Under the field ids of a polymorphic edge, each labelled by its title.
    Labelled,
    /// Under an edge of their own each, so each has a type id beside its title.
    Named,
}

/// How many of the module's types show the name `Deal`.
#[derive(Clone, Copy)]
enum Deals {
    One,
    /// A second, `tblOldDeal`, listed as `Old Deals`.
    Two,
}

/// How the module stamps the records `Owners` lands on.
#[derive(Clone, Copy)]
enum Stamps {
    /// By the type's id, as a module released for 0.18.2 does.
    Ids,
    /// By the name the type shows, as a module not yet released again does.
    Names,
    /// `grpTeam` shows `Person` too, and both are stamped `Person`: a name
    /// neither member's alone.
    OneName,
}

/// What the module holds.
#[derive(Clone, Copy)]
struct Shape {
    sheets: Sheets,
    deals: Deals,
    stamps: Stamps,
}

/// The module on a loopback port of its own thread; its port.
fn serve(shape: Shape) -> u16 {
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
            let reply = json!({ "ok": true, "result": crm(request["method"].as_str().unwrap_or_default(), &request["params"], shape) }).to_string();
            let _ = write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}", reply.len());
        }
    });
    port
}

fn field(name: &str) -> Value {
    json!({ "fieldId": name, "displayName": name, "kind": "string", "writable": false, "required": false })
}

fn position(record_type: &str, record_id: &str, data: Value) -> Value {
    json!({ "adapterType": "crm", "recordType": record_type, "identity": { "kind": "stable", "recordId": record_id, "data": data } })
}

/// An edge whose arrivals are polled, each poll listing it whole.
fn polled(edge: Value) -> Value {
    let mut edge = edge;
    for (key, value) in [("listenable", json!(true)), ("delivery", json!("polled")), ("pollEverySeconds", json!(60)), ("cursor", json!(false)), ("identity", json!("id"))] {
        edge[key] = value;
    }
    edge
}

fn reference(name: &str, target: &str) -> Value {
    json!({ "fieldId": name, "name": name, "targetTypeId": target, "cardinality": "many", "readable": true, "writable": false })
}

fn described(type_id: &str, shown: &str, fields: &[&str], references: Vec<Value>) -> Value {
    json!({ "typeId": type_id, "displayName": shown, "fields": fields.iter().map(|f| field(f)).collect::<Vec<_>>(), "references": references })
}

fn company() -> Value {
    let parties = { let mut parties = reference("Parties", "tblPerson"); parties["targetTypeIds"] = json!(["tblPerson", "tblCo"]); parties };
    // Ids that sort otherwise than the names they show: `grpTeam` (`Team`)
    // before `tblPerson` (`Person`).
    let mut owners = reference("Owners", "tblPerson");
    owners["targetTypeIds"] = json!(["grpTeam", "tblPerson"]);
    owners["membersChange"] = json!({ "relistEverySeconds": 3600 });
    described("tblCo", "Company", &["id", "Name"], vec![polled(reference("Deals", "tblDeal")), polled(parties), owners])
}

fn sheet() -> Value {
    described("tblSheet", "Spreadsheet", &["Title"], vec![polled(reference("Rows", "tblRow"))])
}

fn crm(method: &str, params: &Value, Shape { sheets, deals, stamps }: Shape) -> Value {
    let (team_shows, person_stamp, team_stamp) = match stamps {
        Stamps::Ids => ("Team", "tblPerson", "grpTeam"),
        Stamps::Names => ("Team", "Person", "Team"),
        Stamps::OneName => ("Person", "Person", "Person"),
    };
    let at = &params["position"];
    let (kind, id) = (at["recordType"].as_str().unwrap_or_default(), at["identity"]["recordId"].as_str().unwrap_or_default());
    let sheet_positions = || json!({
        "sh1": position("tblSheet", "sh1", json!({ "Title": "Pipeline Sheet" })),
        "sh2": position("tblSheet", "sh2", json!({ "Title": "Other Sheet" })),
    });
    match method {
        "manifest" => json!({
            "protocolVersion": 2,
            "adapterType": "crm",
            "supportedTriggers": ["poll"],
            "runtimeCapabilities": { "traversal": { "incoming": false, "edgeProperties": false }, "resources": false },
            "methods": ["manifest", "listEntryPoints", "describe", "edgesFrom", "getFieldValue", "getRelated", "poll"],
            "poll": { "intervalSeconds": 60 },
            "credentials": [],
        }),
        "listEntryPoints" => {
            let mut entries = vec![
                polled(json!({ "typeId": "tblDeal", "displayName": "Deal", "collectionName": "Deals", "readable": true, "writable": false })),
                json!({ "typeId": "tblCo", "displayName": "Company", "collectionName": "Companies", "readable": true, "writable": false, "membersChange": { "relistEverySeconds": 3600 } }),
                json!({ "typeId": "tblPerson", "displayName": "Person", "collectionName": "People", "readable": true, "writable": false }),
                json!({ "typeId": "grpTeam", "displayName": team_shows, "collectionName": "Teams", "readable": true, "writable": false }),
                json!({ "typeId": "tblLead", "displayName": "Lead", "collectionName": "Leads", "readable": true, "writable": false }),
                json!({ "typeId": "tblPitch", "displayName": "Pitch", "collectionName": "Pitches", "readable": true, "writable": false }),
                json!({ "typeId": "tblSheet", "displayName": "Spreadsheet", "collectionName": "Spreadsheets", "readable": true, "writable": false, "membersChange": { "relistEverySeconds": 3600 } }),
            ];
            if let Deals::Two = deals {
                entries.push(json!({ "typeId": "tblOldDeal", "displayName": "Deal", "collectionName": "Old Deals", "readable": true, "writable": false }));
            }
            Value::Array(entries)
        }
        "describe" => match params["typeId"].as_str().unwrap_or_default() {
            "tblDeal" | "Deal" => described("tblDeal", "Deal", &["id", "Name"], vec![]),
            "tblOldDeal" => described("tblOldDeal", "Deal", &["id", "Stage"], vec![]),
            "tblCo" | "Company" => company(),
            "tblPerson" | "Person" => described("tblPerson", "Person", &["id", "Name"], vec![polled(reference("Deals", "tblLead"))]),
            "grpTeam" | "Team" => described("grpTeam", team_shows, &["id", "Name"], vec![polled(reference("Deals", "tblPitch"))]),
            "tblPitch" | "Pitch" => described("tblPitch", "Pitch", &["id", "Name"], vec![]),
            "tblLead" | "Lead" => described("tblLead", "Lead", &["id", "Name"], vec![]),
            "tblSheet" | "Spreadsheet" => sheet(),
            "tblRow" | "Row" => described("tblRow", "Row", &["id", "Name"], vec![]),
            _ => Value::Null,
        },
        "edgesFrom" => match (kind, id) {
            ("meta", _) => {
                let mut references = vec![reference("Spreadsheets", "tblSheet")];
                if let Sheets::Named = sheets {
                    references.extend([reference("sh1", "shtP"), reference("sh2", "shtO")]);
                }
                json!({ "descriptor": described("meta", "meta", &[], references), "targetPositions": sheet_positions() })
            }
            ("tblSheet", "sh1") => json!({ "descriptor": { "typeId": "shtP", "displayName": "Spreadsheet", "fields": [field("Title")], "references": [polled(reference("Rows", "tblRow"))] }, "targetPositions": {} }),
            ("tblSheet", "sh2") => json!({ "descriptor": { "typeId": "shtO", "displayName": "Spreadsheet", "fields": [field("Title")], "references": [polled(reference("Rows", "tblRow"))] }, "targetPositions": {} }),
            _ => Value::Null,
        },
        "getRelated" => {
            let related = |records: Vec<Value>| Value::Array(records.into_iter().map(|record| json!({ "position": record })).collect());
            match (kind, params["fieldId"].as_str().unwrap_or_default()) {
                ("meta", "Companies") => related(vec![position("tblCo", "c1", json!({ "id": "c1", "Name": "Acme" }))]),
                (_, "Owners") => related(vec![
                    position(person_stamp, "p1", json!({ "id": "p1", "Name": "Acme" })),
                    position(team_stamp, "g1", json!({ "id": "g1", "Name": "Acme" })),
                ]),
                ("meta", "Spreadsheets") => related(vec![
                    position("tblSheet", "sh1", json!({ "Title": "Pipeline Sheet" })),
                    position("tblSheet", "sh2", json!({ "Title": "Other Sheet" })),
                ]),
                _ => json!([]),
            }
        }
        "getFieldValue" => at["identity"]["data"][params["fieldId"].as_str().unwrap_or_default()].clone(),
        "poll" => json!({ "arrivals": [] }),
        _ => Value::Null,
    }
}

struct Project(PathBuf);

impl Project {
    /// A project of one listen, `listen to <listen> fire f`, whose `f` takes
    /// a `<landing>`.
    fn new(label: &str, port: Option<u16>, (listen, landing): (&str, &str)) -> Project {
        let root = std::env::temp_dir().join(format!("lf-listen-names-{label}-{}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        assert!(Command::new(tool()).arg("init").arg(&root).output().unwrap().status.success());
        std::fs::remove_file(root.join("movements/hello.mvt")).unwrap();
        let connection = match port {
            Some(port) => {
                std::fs::create_dir_all(root.join("externals/crm")).unwrap();
                std::fs::write(root.join("externals/crm/lf-external.yaml"), format!("name: crm\nkind: adapter\nprotocol: 2\nurl: http://127.0.0.1:{port}/crm\n")).unwrap();
                "import { crm } from adapters\n\nc = connect crm\n\nnode Named {\n  Name: <text>\n}\n\n"
            }
            None => "",
        };
        std::fs::write(root.join("movements/m.mvt"), format!("{connection}function f(x: <{landing}>) {{\n  return 1\n}}\n\nlisten to {listen} fire f\n")).unwrap();
        Project(root)
    }

    /// Every name a listen's state is kept under, once the project's polls
    /// have been armed.
    fn names(&self) -> Vec<String> {
        let poll = || {
            let out = Command::new(tool()).args(["run", "--poll", "f"]).current_dir(&self.0).env_remove(RETIRED_CEILING).output().unwrap();
            format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
        };
        let mut said = poll();
        let db = rusqlite::Connection::open(self.0.join(".lf/state.db")).unwrap_or_else(|e| panic!("{e}: {said}"));
        // The schedule keeps a receipt only for a tick it runs: the second
        // poll reads from before the 11:00 tick.
        db.execute("update inbound_checkpoint set checkpoint = json_set(checkpoint, '$.cursor', '2026-12-24T10:00:30.000Z') where json_extract(checkpoint, '$.cursor') is not null", []).unwrap();
        said.push_str(&poll());
        let rows = |sql: &str| -> Vec<String> { db.prepare(sql).unwrap().query_map([], |row| row.get(0)).unwrap().map(Result::unwrap).collect() };
        let mut names: BTreeSet<String> = rows("select pipeline from listen_state").into_iter().collect();
        names.extend(rows("select listen from event_receipt"));
        for checkpoint in rows("select checkpoint from inbound_checkpoint") {
            let checkpoint: Value = serde_json::from_str(&checkpoint).unwrap();
            names.extend(checkpoint["armedFor"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string));
        }
        assert!(!names.is_empty(), "nothing kept under a listen's name: {said}");
        names.into_iter().collect()
    }

    /// What each member of the listen's union watches, in the order its
    /// state keeps them.
    fn members(&self) -> Vec<String> {
        let db = rusqlite::Connection::open(self.0.join(".lf/state.db")).unwrap();
        db.prepare("select json_extract(state, '$.members') from listen_state").unwrap().query_map([], |row| row.get(0)).unwrap().map(Result::unwrap).collect()
    }

    /// Each listen's state, whole.
    fn states(&self) -> Vec<String> {
        let db = rusqlite::Connection::open(self.0.join(".lf/state.db")).unwrap();
        db.prepare("select state from listen_state").unwrap().query_map([], |row| row.get(0)).unwrap().map(Result::unwrap).collect()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

fn tool() -> String {
    std::env::var("LF_BIN").unwrap_or_else(|_| env!("CARGO_BIN_EXE_listen-fire").to_string())
}

fn kept_under(label: &str, sheets: Option<Sheets>, listen: (&str, &str)) -> Vec<String> {
    Project::new(label, sheets.map(|sheets| serve(Shape { sheets, deals: Deals::One, stamps: Stamps::Ids })), listen).names()
}

/// The plain listen through `Deals`, in a connection where a second type
/// shows `Deal` too: the walk as written is the same, so it is the same
/// listen, named as 0.18.1 named it.
#[test]
fn a_lone_listen_through_one_of_two_types_showing_one_name_keeps_the_name_0_18_1_gave_it() {
    let port = serve(Shape { sheets: Sheets::Labelled, deals: Deals::Two, stamps: Stamps::Ids });
    assert_eq!(Project::new("two-deals", Some(port), ("c-[d:Deals]->", "c-[:Deals]->")).names(), ["listen:m:f:9bf38e1f"]);
}

/// A listen over a union whose members' ids sort otherwise than the names
/// they show (`grpTeam` shows `Team`, `tblPerson` shows `Person`), off a hop
/// the host resolves.
const OWNERS: (&str, &str) = ("c-[x:Companies]->-[o:Owners WHERE o.Name == \"Acme\"]->-[d:Deals]->", "c-[:Leads]-> | c-[:Pitches]->");

#[test]
fn a_listen_over_a_union_whose_ids_sort_otherwise_than_its_names_keeps_the_name_0_18_1_gave_it() {
    assert_eq!(kept_under("owners", Some(Sheets::Labelled), OWNERS), ["listen:m:f:baab49bd"]);
}

/// Each member's heads are kept by the member's place in the union, and
/// read back by it: 0.18.1 placed the members by the names they show,
/// Person before Team, and kept `[{"heads":["p1"]},{"heads":["g1"]}]` (its
/// tool printed that for this listen with the module stamping each record
/// by the name it shows, the only stamp 0.18.1 matches to a member). This
/// module stamps by id, as one released for 0.18.2 does, which 0.18.1
/// matches to no member: this test is this crate's own tool's alone.
#[test]
fn a_listen_over_a_union_whose_ids_sort_otherwise_keeps_each_members_heads_in_0_18_1_s_place() {
    assert!(std::env::var("LF_BIN").is_err(), "0.18.1 matches no record this module stamps by id to a member");
    let project = Project::new("owners-order", Some(serve(Shape { sheets: Sheets::Labelled, deals: Deals::One, stamps: Stamps::Ids })), OWNERS);
    project.names();
    assert_eq!(project.members(), [r#"[{"heads":["p1"]},{"heads":["g1"]}]"#]);
}

/// The same listen, the module stamping each record by the name its type
/// shows, as one not yet released for 0.18.2 does: each member's record is
/// read as that member's by what its stamp means, as an arrival is, so both
/// members watch their heads, in the places 0.18.1 kept them (this test
/// passes with `LF_BIN` set to the 0.18.1 tool too).
#[test]
fn a_listen_over_a_union_whose_records_are_stamped_with_the_names_they_show_watches_each_members_heads() {
    let project = Project::new("owners-names", Some(serve(Shape { sheets: Sheets::Labelled, deals: Deals::One, stamps: Stamps::Names })), OWNERS);
    project.names();
    assert_eq!(project.members(), [r#"[{"heads":["p1"]},{"heads":["g1"]}]"#]);
}

/// A record stamped with a name both members show is neither member's: the
/// listen's resolution fails, naming the stamp and both types, and keeps no
/// heads in place of saying so.
#[test]
fn a_listen_over_a_union_whose_record_is_stamped_with_a_name_both_members_show_fails_naming_it() {
    assert!(std::env::var("LF_BIN").is_err(), "0.18.1 took the two members showing one name for one type");
    let project = Project::new("owners-one-name", Some(serve(Shape { sheets: Sheets::Labelled, deals: Deals::One, stamps: Stamps::OneName })), OWNERS);
    project.names();
    let states = project.states();
    let said = "could not list the Person or Person records it watches: MOVENG_RUNTIME: a record's type is 'Person', the name of 2 types its connection holds ('tblPerson' and 'grpTeam')";
    assert!(states.iter().any(|state| state.contains(said) && state.contains(r#""heads":[]"#)), "{states:?}");
}

#[test]
fn a_listen_on_a_plain_type_keeps_the_name_0_18_1_gave_it() {
    assert_eq!(kept_under("plain", Some(Sheets::Labelled), ("c-[d:Deals]->", "c-[:Deals]->")), ["listen:m:f:9bf38e1f"]);
}

#[test]
fn a_listen_on_the_schedule_keeps_the_name_0_18_1_gave_it() {
    assert_eq!(kept_under("schedule", None, ("cron-[x:Ticks WHERE x.Schedule == \"0 11 24 12 *\"]->", "cron-[:Ticks]->")), ["listen:m:f:dd74825c"]);
}

#[test]
fn a_listen_through_several_types_keeps_the_name_0_18_1_gave_it() {
    assert_eq!(kept_under("hops", Some(Sheets::Labelled), ("c-[x:Companies]->-[d:Deals]->", "c-[:Deals]->")), ["listen:m:f:7d557d71"]);
}

#[test]
fn a_listen_on_a_union_edge_keeps_the_name_0_18_1_gave_it() {
    assert_eq!(kept_under("union", Some(Sheets::Labelled), ("c-[x:Companies]->-[p:Parties]->-[d:Deals]->", "c-[:Deals]-> | c-[:Leads]->")), ["listen:m:f:221b2438"]);
}

#[test]
fn a_listen_off_a_narrowed_member_keeps_the_name_0_18_1_gave_it() {
    assert_eq!(kept_under("narrowed", Some(Sheets::Labelled), ("c-[x:Spreadsheets WHERE x.Title == \"Pipeline Sheet\"]->-[r:Rows]-><Named>", "Named")), ["listen:m:f:c3da3a6c"]);
}

/// The walk above, over members that carry a type id of their own beside
/// their label: the same program text, so the same listen, with one name on
/// both releases. Program text cannot name a member's type id (0.18.1
/// refuses `c-[x:sh1]->`: 'c' has no collection 'sh1'), so no walk tells
/// the two module shapes apart, and each project keeps its own state.
#[test]
fn the_narrowed_walk_over_members_with_type_ids_is_the_same_listen_and_keeps_its_name() {
    assert_eq!(kept_under("named", Some(Sheets::Named), ("c-[x:Spreadsheets WHERE x.Title == \"Pipeline Sheet\"]->-[r:Rows]-><Named>", "Named")), ["listen:m:f:c3da3a6c"]);
}
