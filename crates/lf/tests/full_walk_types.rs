//! A type written by its full walk, through `listen-fire check`, against a
//! module answered by hand over the wire so each hop asked can be read.
//! `crm` is connected at no base and hands over two bases, `Pipeline
//! Tracker` (b1) and `Ops` (b2); each holds a table `Deals` keyed by its own
//! id, the tracker's (`tblP`) with `Stage`, the ops base's (`tblO`) with
//! `Amount`.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

/// The retired ceiling: a child process never inherits it, since a host that sets it refuses every run.
const RETIRED_CEILING: &str = "REMOTE_ADAPTER_MAX_CALLS_PER_RUN";

/// Each place a walk was asked to hand over, as `recordType:recordId`.
type Asked = Arc<Mutex<Vec<String>>>;

fn field(name: &str) -> Value {
    json!({ "fieldId": name, "displayName": name, "kind": "string", "writable": false, "required": false })
}

fn position(record_type: &str, record_id: &str, data: Value) -> Value {
    json!({ "adapterType": "crm", "recordType": record_type, "identity": { "kind": "stable", "recordId": record_id, "data": data } })
}

fn base(type_id: &str, table_id: &str) -> Value {
    json!({
        "descriptor": { "typeId": type_id, "displayName": type_id, "fields": [field("Name")], "references": [{ "fieldId": table_id, "name": "Deals", "targetTypeId": table_id, "cardinality": "many", "readable": true, "writable": false }] },
        "targetPositions": { table_id: position("Table", table_id, json!({ "Name": "Deals" })) },
    })
}

fn table(type_id: &str, shown_field: &str) -> Value {
    json!({ "descriptor": { "typeId": type_id, "displayName": "Deals", "fields": [field(shown_field)], "references": [] } })
}

fn answer(method: &str, params: &Value) -> Value {
    match method {
        "manifest" => json!({
            "protocolVersion": 2,
            "adapterType": "crm",
            "supportedTriggers": [],
            "runtimeCapabilities": { "traversal": { "incoming": false, "edgeProperties": false }, "resources": false },
            "methods": ["manifest", "listEntryPoints", "describe", "edgesFrom", "getFieldValue", "getRelated"],
            "credentials": [],
        }),
        "listEntryPoints" => json!([{ "typeId": "Base", "displayName": "Base", "collectionName": "Bases", "readable": true, "writable": false }]),
        "describe" if params["typeId"] == "Base" => json!({ "typeId": "Base", "displayName": "Base", "fields": [field("Name")], "references": [] }),
        "edgesFrom" => {
            let at = &params["position"];
            match (at["recordType"].as_str(), at["identity"]["recordId"].as_str()) {
                (Some("meta"), _) => json!({
                    "descriptor": { "typeId": "meta", "displayName": "meta", "fields": [], "references": [{ "fieldId": "Bases", "name": "Bases", "targetTypeId": "Base", "cardinality": "many", "readable": true, "writable": false }] },
                    "targetPositions": { "b1": position("Base", "b1", json!({ "Name": "Pipeline Tracker" })), "b2": position("Base", "b2", json!({ "Name": "Ops" })) },
                }),
                (Some("Base"), Some("b1")) => base("Base — Pipeline Tracker", "tblP"),
                (Some("Base"), Some("b2")) => base("Base — Ops", "tblO"),
                (Some("Table"), Some("tblP")) => table("tblP", "Stage"),
                (Some("Table"), Some("tblO")) => table("tblO", "Amount"),
                _ => Value::Null,
            }
        }
        _ => Value::Null,
    }
}

/// The module on a loopback port of its own thread; its port.
fn serve(asked: Asked) -> u16 {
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
            let method = request["method"].as_str().unwrap_or_default();
            let params = &request["params"];
            if method == "edgesFrom" {
                let at = &params["position"];
                asked.lock().unwrap().push(format!("{}:{}", at["recordType"].as_str().unwrap_or_default(), at["identity"]["recordId"].as_str().unwrap_or_default()));
            }
            let reply = json!({ "ok": true, "result": answer(method, params) }).to_string();
            let _ = write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}", reply.len());
        }
    });
    port
}

struct Project(PathBuf);

impl Project {
    fn new(label: &str, port: u16, movement: &str) -> Project {
        let root = std::env::temp_dir().join(format!("lf-full-walk-{label}-{}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        assert!(Command::new(env!("CARGO_BIN_EXE_listen-fire")).arg("init").arg(&root).output().unwrap().status.success());
        std::fs::remove_file(root.join("movements/hello.mvt")).unwrap();
        std::fs::create_dir_all(root.join("externals/crm")).unwrap();
        std::fs::write(root.join("externals/crm/lf-external.yaml"), format!("name: crm\nkind: adapter\nprotocol: 2\nurl: http://127.0.0.1:{port}/crm\n")).unwrap();
        std::fs::write(root.join("movements/m.mvt"), movement).unwrap();
        Project(root)
    }

    fn check(&self) -> (i32, String) {
        self.lf(&["check"])
    }

    fn lf(&self, args: &[&str]) -> (i32, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_listen-fire")).args(args).current_dir(&self.0).env_remove(RETIRED_CEILING).output().unwrap();
        (out.status.code().unwrap_or(-1), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    }

    /// What the tool filed, by the program's walks, as `catalog --json` prints it.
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

const HEADER: &str = "import { crm } from adapters\n\nat = connect crm\n\n";
const OPS: &str = "at-[b:Bases WHERE b.Name == \"Ops\"]->-[:Deals]->";

/// What one check of `body` says, and each hop it asked the module for.
fn checked(label: &str, body: &str) -> (i32, String, Vec<String>) {
    let asked = Asked::default();
    let port = serve(asked.clone());
    let (code, out) = Project::new(label, port, &format!("{HEADER}{body}")).check();
    let hops = asked.lock().unwrap().clone();
    (code, out, hops)
}

/// The written type's WHERE is repeated by no body walk: the tool still
/// asks for the `Ops` base, and only for it, so the type reads that base's
/// own `Deals`.
#[test]
fn a_type_written_by_its_walk_checks_clean_with_no_body_walk_to_repeat_it() {
    let (code, out, asked) = checked("clean", &format!("function opsAmount(d: <{OPS}>) {{\n  return d.Amount\n}}\n"));
    assert_eq!(code, 0, "{out}");
    assert!(asked.iter().any(|hop| hop == "Base:b2"), "the Ops base is described: {asked:?}");
    assert!(!asked.iter().any(|hop| hop == "Base:b1" || hop == "Table:tblP"), "the tracker is not: {asked:?}");
}

/// A field's type borrowed off the walk to the `Ops` base's `Deals`: the
/// tool asks for that base alone, and the field is that table's own.
#[test]
fn a_field_s_type_borrowed_off_a_walk_is_the_walked_table_s_field() {
    let (code, out, asked) = checked("borrowed", &format!("s: <{OPS}.Amount> = \"1\"\n"));
    assert_eq!(code, 0, "{out}");
    assert!(asked.iter().any(|hop| hop == "Base:b2"), "the Ops base is described: {asked:?}");
    assert!(!asked.iter().any(|hop| hop == "Base:b1" || hop == "Table:tblP"), "the tracker is not: {asked:?}");
    let (code, out, _) = checked("borrowed-stage", &format!("s: <{OPS}.Stage> = \"1\"\n"));
    assert_ne!(code, 0, "{out}");
    assert!(out.contains("MOV_BORROW_UNKNOWN_FIELD") && out.contains("has no field 'Stage' — it has: Amount"), "{out}");
}

#[test]
fn a_field_the_walked_table_lacks_is_refused_by_name() {
    let (code, out, asked) = checked("nope", &format!("function opsAmount(d: <{OPS}>) {{\n  return d.Nope\n}}\n"));
    assert_ne!(code, 0, "{out}");
    assert!(out.contains("MOV_UNKNOWN_PROPERTY") && out.contains("Deals has no field 'Nope'"), "{out}");
    assert!(!asked.iter().any(|hop| hop == "Base:b1"), "{asked:?}");
}

/// The checker's own test of a return type whose WHERE no body walk
/// repeats (`full_walk_types.rs`) gives a checker no selection, so the
/// type stays on the base type, which has no `Deals`. Through the tool the
/// selection is filed: the type is the `Ops` base's `Deals`, so that
/// program's `return` of text is refused as no record, and a return of a
/// record checks clean.
#[test]
fn a_return_type_whose_where_no_body_walk_repeats_is_the_walked_table() {
    let (code, out, asked) = checked("return-text", &format!("function lookup(x: <text>) {{\n  return x\n}}\nfunction ops(x: <text>): <{OPS}> {{\n  return lookup(x)\n}}\n"));
    assert_ne!(code, 0, "{out}");
    assert!(out.contains("MOV_RETURN_TYPE") && !out.contains("has no edge 'Deals'"), "{out}");
    assert!(asked.iter().any(|hop| hop == "Base:b2"), "{asked:?}");
    let (code, out, _) = checked("return-record", &format!("function ops(d: <{OPS}>): <{OPS}> {{\n  return d\n}}\nfunction amount(d: <{OPS}>) {{\n  return ops(d).Amount\n}}\n"));
    assert_eq!(code, 0, "{out}");
}

const SHORT_FORM: &str = "function score(d: <at-[:Deals]->>) {\n  return 1\n}\n";

/// Each base the tool files for a name only bases hold says it is a member
/// of `Base`, and the field and value its label was read from.
#[test]
fn each_base_filed_for_a_name_carries_its_label() {
    let port = serve(Asked::default());
    let catalog = Project::new("filed", port, &format!("{HEADER}{SHORT_FORM}")).catalog();
    let adapters = catalog["adapters"].as_object().unwrap_or_else(|| panic!("{catalog}"));
    let mut members: Vec<Value> = adapters
        .values()
        .flat_map(|adapter| adapter["schemas"].as_object().into_iter().flat_map(|schemas| schemas.values()))
        .flat_map(|schema| schema["positions"].as_object().into_iter().flat_map(|positions| positions.values()))
        .filter_map(|position| position.get("member").cloned())
        .collect();
    members.sort_by_key(|member| member["value"].as_str().unwrap_or_default().to_string());
    assert_eq!(members, [json!({ "of": "Base", "field": "Name", "value": "Ops" }), json!({ "of": "Base", "field": "Name", "value": "Pipeline Tracker" })], "{catalog}");
}

/// The short form for a table both bases hold is refused with the walk to
/// each, and each walk printed checks when written in its place.
#[test]
fn the_refusal_through_the_tool_prints_a_walk_to_each_base_s_table_that_checks() {
    let (code, out, _) = checked("short", SHORT_FORM);
    assert_ne!(code, 0, "{out}");
    let expected = "'Deals' is the name of 2 types 'at' holds, one in 'Pipeline Tracker' and one in 'Ops'. Name the one you mean by its walk: `<at-[b:Bases WHERE b.Name == \"Pipeline Tracker\"]->-[:Deals]->>` or `<at-[b:Bases WHERE b.Name == \"Ops\"]->-[:Deals]->>`";
    assert!(out.contains("MOV_TYPE_NAME_AMBIGUOUS") && out.contains(expected), "{out}");
    for (n, walk) in expected.split('`').skip(1).step_by(2).enumerate() {
        let (code, out, _) = checked(&format!("pasted-{n}"), &SHORT_FORM.replace("<at-[:Deals]->>", walk));
        assert_eq!(code, 0, "{walk}: {out}");
    }
}
