//! Types keyed by the module's own id, through `listen-fire check`, against
//! modules answered by hand over the wire so each call can be counted per
//! connection. `crm` hands over two bases: `Pipeline` holds a `Deals` table
//! (`tblD1`), `Ops` a `Note` table (`tblN`). `money` holds a `Ledger`.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

/// The retired ceiling: a child process never inherits it, since a host that sets it refuses every run.
const RETIRED_CEILING: &str = "REMOTE_ADAPTER_MAX_CALLS_PER_RUN";

/// Each call a module was asked, by method, in the order asked.
type Calls = Arc<Mutex<Vec<String>>>;

/// A module on a loopback port of its own thread, answering each call with
/// `answer` (a `null` result where it has nothing); its port.
fn serve(calls: Calls, answer: fn(&str, &Value) -> Value) -> u16 {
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
            let method = request["method"].as_str().unwrap_or_default().to_string();
            calls.lock().unwrap().push(method.clone());
            let reply = json!({ "ok": true, "result": answer(&method, &request["params"]) }).to_string();
            let _ = write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}", reply.len());
        }
    });
    port
}

fn manifest(adapter_type: &str) -> Value {
    json!({
        "protocolVersion": 2,
        "adapterType": adapter_type,
        "supportedTriggers": [],
        "runtimeCapabilities": { "traversal": { "incoming": false, "edgeProperties": false }, "resources": false },
        "methods": ["manifest", "listEntryPoints", "describe", "edgesFrom", "getFieldValue", "getRelated"],
        "credentials": [],
    })
}

fn field(name: &str) -> Value {
    json!({ "fieldId": name, "displayName": name, "kind": "string", "writable": false, "required": false })
}

fn position(record_type: &str, record_id: &str, data: Value) -> Value {
    json!({ "adapterType": "crm", "recordType": record_type, "identity": { "kind": "stable", "recordId": record_id, "data": data } })
}

/// A table keyed by its own id, which differs from the name it shows.
fn table(type_id: &str, name: &str, shown_field: &str) -> Value {
    json!({ "typeId": type_id, "displayName": name, "fields": [field(shown_field)], "references": [] })
}

/// A base's hop: its one table, keyed by the table's id.
fn base(type_id: &str, table_id: &str, table_name: &str) -> Value {
    json!({
        "descriptor": { "typeId": type_id, "displayName": type_id, "fields": [field("Name")], "references": [{ "fieldId": table_id, "name": table_name, "targetTypeId": table_id, "cardinality": "many", "readable": true, "writable": false }] },
        "targetPositions": { table_id: position("Table", table_id, json!({ "Name": table_name })) },
    })
}

fn crm(method: &str, params: &Value) -> Value {
    let base_type = json!({ "typeId": "Base", "displayName": "Base", "fields": [field("Name")], "references": [] });
    match method {
        "manifest" => manifest("crm"),
        "listEntryPoints" => json!([{ "typeId": "Base", "displayName": "Base", "collectionName": "Bases", "readable": true, "writable": false }]),
        "describe" if params["typeId"] == "Base" => base_type,
        "edgesFrom" => {
            let at = &params["position"];
            match (at["recordType"].as_str(), at["identity"]["recordId"].as_str()) {
                (Some("meta"), _) => json!({
                    "descriptor": { "typeId": "meta", "displayName": "meta", "fields": [], "references": [{ "fieldId": "Bases", "name": "Bases", "targetTypeId": "Base", "cardinality": "many", "readable": true, "writable": false }] },
                    "targetPositions": { "b1": position("Base", "b1", json!({ "Name": "Pipeline" })), "b2": position("Base", "b2", json!({ "Name": "Ops" })) },
                }),
                (Some("Base"), Some("b1")) => base("Base — Pipeline", "tblD1", "Deals"),
                (Some("Base"), Some("b2")) => base("Base — Ops", "tblN", "Note"),
                (Some("Table"), Some("tblD1")) => json!({ "descriptor": table("tblD1", "Deals", "Stage") }),
                (Some("Table"), Some("tblN")) => json!({ "descriptor": table("tblN", "Note", "Text") }),
                _ => Value::Null,
            }
        }
        _ => Value::Null,
    }
}

fn money(method: &str, params: &Value) -> Value {
    match method {
        "manifest" => manifest("money"),
        "listEntryPoints" => json!([{ "typeId": "Ledger", "displayName": "Ledger", "collectionName": "Ledgers", "readable": true, "writable": false }]),
        "describe" if params["typeId"] == "Ledger" => json!({ "typeId": "Ledger", "displayName": "Ledger", "fields": [field("Total")], "references": [] }),
        _ => Value::Null,
    }
}

/// A module that lists two different types under the id `tblA`.
fn twice(method: &str, params: &Value) -> Value {
    match method {
        "manifest" => manifest("crm"),
        "listEntryPoints" => json!([
            { "typeId": "tblA", "displayName": "Deals", "collectionName": "Deals", "readable": true, "writable": false },
            { "typeId": "tblA", "displayName": "Leads", "collectionName": "Leads", "readable": true, "writable": false },
        ]),
        "describe" if params["typeId"] == "tblA" => table("tblA", "Deals", "Stage"),
        _ => Value::Null,
    }
}

/// `crm` as a module that gives each table the id that is its name: its
/// bases `Pipeline` and `Archive` each hold a `Deals` keyed `Deals`, the
/// pipeline's with `Stage`, the archive's with `archive_field`.
fn one_id_twice(method: &str, params: &Value, archive_field: &str) -> Value {
    let base = |table_id: &str| {
        json!({
            "descriptor": { "typeId": "Base", "displayName": "Base", "fields": [field("Name")], "references": [{ "fieldId": table_id, "name": "Deals", "targetTypeId": "Deals", "cardinality": "many", "readable": true, "writable": false }] },
            "targetPositions": { table_id: position("Table", table_id, json!({ "Name": "Deals" })) },
        })
    };
    match method {
        "edgesFrom" => {
            let at = &params["position"];
            match (at["recordType"].as_str(), at["identity"]["recordId"].as_str()) {
                (Some("meta"), _) => json!({
                    "descriptor": { "typeId": "meta", "displayName": "meta", "fields": [], "references": [{ "fieldId": "Bases", "name": "Bases", "targetTypeId": "Base", "cardinality": "many", "readable": true, "writable": false }] },
                    "targetPositions": { "b1": position("Base", "b1", json!({ "Name": "Pipeline" })), "b2": position("Base", "b2", json!({ "Name": "Archive" })) },
                }),
                (Some("Base"), Some("b1")) => base("tblP"),
                (Some("Base"), Some("b2")) => base("tblA"),
                (Some("Table"), Some("tblP")) => json!({ "descriptor": table("Deals", "Deals", "Stage") }),
                (Some("Table"), Some("tblA")) => json!({ "descriptor": table("Deals", "Deals", archive_field) }),
                _ => Value::Null,
            }
        }
        _ => crm(method, params),
    }
}

fn one_id_two_types(method: &str, params: &Value) -> Value {
    one_id_twice(method, params, "Amount")
}

fn one_id_one_type(method: &str, params: &Value) -> Value {
    one_id_twice(method, params, "Stage")
}

struct Project(PathBuf);

impl Project {
    fn new(label: &str, externals: &[(&str, u16)], movement: &str) -> Project {
        let root = std::env::temp_dir().join(format!("lf-type-ids-{label}-{}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        assert!(Command::new(env!("CARGO_BIN_EXE_listen-fire")).arg("init").arg(&root).output().unwrap().status.success());
        std::fs::remove_file(root.join("movements/hello.mvt")).unwrap();
        for (name, port) in externals {
            std::fs::create_dir_all(root.join(format!("externals/{name}"))).unwrap();
            std::fs::write(root.join(format!("externals/{name}/lf-external.yaml")), format!("name: {name}\nkind: adapter\nprotocol: 2\nurl: http://127.0.0.1:{port}/{name}\n")).unwrap();
        }
        std::fs::write(root.join("movements/m.mvt"), movement).unwrap();
        Project(root)
    }

    fn check(&self) -> (i32, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_listen-fire")).arg("check").current_dir(&self.0).env_remove(RETIRED_CEILING).output().unwrap();
        (out.status.code().unwrap_or(-1), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

fn counted(calls: &Calls) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for method in calls.lock().unwrap().drain(..) {
        *counts.entry(method).or_insert(0) += 1;
    }
    counts
}

#[test]
fn a_module_that_lists_two_types_under_one_id_is_refused_where_it_is_described() {
    let port = serve(Calls::default(), twice);
    let project = Project::new("twice", &[("crm", port)], "import { crm } from adapters\n\nc = connect crm\n\nfunction score(d: <c-[:Deals]->>) {\n  return d.Stage\n}\n");
    let (code, checked) = project.check();
    assert_ne!(code, 0, "{checked}");
    assert!(checked.contains("lists two different types under the id 'tblA' ('Deals' and 'Leads'): give each type its own id"), "{checked}");
}

/// The review's C1. On 0.18.1 two members landing on `Deals` grafted
/// neither, so the bare name was unknown and the checker refused it. Two
/// tables under one id with different fields are never one type: the
/// search among members refuses them as the catalog refuses two entries,
/// naming the type, both bases and the one id. A type written in an `is`
/// test alone starts no search, on 0.18.1 as now, so it stays unknown.
#[test]
fn two_tables_the_module_gives_one_id_with_different_fields_are_refused_by_name() {
    let port = serve(Calls::default(), one_id_two_types);
    let check = |label: &str, body: &str| {
        let (code, checked) = Project::new(&format!("one-id-{label}"), &[("crm", port)], &format!("import {{ crm }} from adapters\n\nc = connect crm\n\n{body}")).check();
        assert_ne!(code, 0, "{label}: {checked}");
        checked
    };
    let tested = check("is", "function tested(b: <c-[:Bases]->>) {\n  if (b is <c-[:Deals]->>) {\n    return 1\n  }\n  return 0\n}\n");
    assert!(tested.contains("MOV_UNKNOWN_POSITION 'c' has no position type 'Deals'"), "{tested}");
    for (label, body) in [("read", "function score(d: <c-[:Deals]->>) {\n  return d.Amount\n}\n"), ("both", &format!("{NAMED}\nfunction tested(b: <c-[:Bases]->>) {{\n  if (b is <c-[:Deals]->>) {{\n    return 1\n  }}\n  return 0\n}}\n"))] {
        let checked = check(label, body);
        assert!(checked.contains("Pipeline and Archive each hold a type 'Deals'") && checked.contains("under the id 'Deals'"), "{label}: {checked}");
    }
}

/// Two tables under one id with one description are one type.
#[test]
fn two_tables_the_module_gives_one_id_and_one_description_are_one_type() {
    let port = serve(Calls::default(), one_id_one_type);
    let (code, checked) = Project::new("one-id-alike", &[("crm", port)], &format!("import {{ crm }} from adapters\n\nc = connect crm\n\n{NAMED}")).check();
    assert_eq!(code, 0, "{checked}");
}

const HEADER: &str = "import { crm, money } from adapters\n\nc = connect crm\nm = connect money\n\nfunction total(g: <m-[:Ledgers]->>) {\n  return g.Total\n}\n\n";
const WALKED: &str = "function stages() {\n  pipeline = only(c-[x:Bases WHERE x.Name == \"Pipeline\"]->)\n  if (pipeline == null) { fail(\"none\") }\n  p = pipeline-[d:Deals]-> { return d.Stage }\n}\n\n";
const NAMED: &str = "function score(d: <c-[:Deals]->>) {\n  return d.Stage\n}\n";

/// A name only one connection's members hold is searched among that
/// connection's members alone: naming it after a walk to it asks more of
/// `crm` (its other base, and that base's table) and nothing more of `money`.
#[test]
fn a_type_only_members_hold_is_searched_in_its_own_connection_alone() {
    let (crm_calls, money_calls) = (Calls::default(), Calls::default());
    let externals = [("crm", serve(crm_calls.clone(), crm)), ("money", serve(money_calls.clone(), money))];
    let check = |label: &str, movement: String| {
        let (code, checked) = Project::new(label, &externals, &movement).check();
        assert_eq!(code, 0, "{checked}");
        (counted(&crm_calls), counted(&money_calls))
    };
    let (crm_walked, money_walked) = check("walked", format!("{HEADER}{WALKED}"));
    let (crm_named, money_named) = check("named", format!("{HEADER}{WALKED}{NAMED}"));
    assert_eq!(money_named, money_walked, "the other connection is asked nothing more");
    let walks = |counts: &BTreeMap<String, usize>| counts.get("edgesFrom").copied().unwrap_or(0);
    assert_eq!((walks(&crm_walked), walks(&crm_named)), (3, 5), "the root, the pipeline base and its table; then the ops base and its table: {crm_walked:?} {crm_named:?}");
    let without_walks = |counts: &BTreeMap<String, usize>| counts.iter().filter(|(method, _)| *method != "edgesFrom").map(|(m, n)| (m.clone(), *n)).collect::<BTreeMap<_, _>>();
    assert_eq!(without_walks(&crm_named), without_walks(&crm_walked), "the connection is described as before");
}
