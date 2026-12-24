//! A Board reached through a narrowed sheet, through `listen-fire`, against
//! a module answered by hand over the wire. `sheets` hands over two
//! spreadsheets, `Pipeline Sheet` (sh1) and `Other Sheet` (sh2); each holds
//! a polymorphic `Tables` member labelled `Board`, the pipeline's with
//! `Owner` (`brdP`), the other's with `Size` (`brdO`). Each record is
//! stamped with its own type's id.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Command;

use serde_json::{Value, json};

/// The retired ceiling: a child process never inherits it, since a host that sets it refuses every run.
const RETIRED_CEILING: &str = "REMOTE_ADAPTER_MAX_CALLS_PER_RUN";

/// How the module hands its Boards over.
#[derive(Clone, Copy, Default)]
struct Shape {
    /// Each Board's records are stamped with the kind the sheet's hop
    /// stamps its members with, `Table`, rather than the Board's own id.
    by_kind: bool,
    /// Each sheet hands its Board under the field id `t1`, as a module
    /// whose member ids start afresh in every parent does.
    one_field_id: bool,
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
            let reply = json!({ "ok": true, "result": sheets(request["method"].as_str().unwrap_or_default(), &request["params"], shape) }).to_string();
            let _ = write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}", reply.len());
        }
    });
    port
}

fn field(name: &str) -> Value {
    json!({ "fieldId": name, "displayName": name, "kind": "string", "writable": false, "required": false })
}

fn position(record_type: &str, record_id: &str, data: Value) -> Value {
    json!({ "adapterType": "sheets", "recordType": record_type, "identity": { "kind": "stable", "recordId": record_id, "data": data } })
}

/// A sheet's hop: its one `Tables` member, a Board.
fn sheet(type_id: &str, board: &str, shape: Shape) -> Value {
    let field_id = if shape.one_field_id { "t1" } else { board };
    json!({
        "descriptor": { "typeId": type_id, "displayName": "Spreadsheet", "fields": [field("Title")], "references": [{ "fieldId": "Tables", "name": "Tables", "targetTypeId": "Table", "cardinality": "many", "readable": true, "writable": false }] },
        "targetPositions": { field_id: position("Table", board, json!({ "Name": "Board" })) },
    })
}

fn sheets(method: &str, params: &Value, shape: Shape) -> Value {
    let by_kind = shape.by_kind;
    let at = &params["position"];
    let (kind, id) = (at["recordType"].as_str().unwrap_or_default(), at["identity"]["recordId"].as_str().unwrap_or_default());
    match method {
        "manifest" => json!({
            "protocolVersion": 2,
            "adapterType": "sheets",
            "supportedTriggers": [],
            "runtimeCapabilities": { "traversal": { "incoming": false, "edgeProperties": false }, "resources": false },
            "methods": ["manifest", "listEntryPoints", "describe", "edgesFrom", "getFieldValue", "getRelated"],
            "credentials": [],
        }),
        "listEntryPoints" => json!([{ "typeId": "Spreadsheet", "displayName": "Spreadsheet", "collectionName": "Spreadsheets", "readable": true, "writable": false }]),
        "describe" if params["typeId"] == "Spreadsheet" => json!({ "typeId": "Spreadsheet", "displayName": "Spreadsheet", "fields": [field("Title")], "references": [] }),
        "edgesFrom" => match (kind, id) {
            ("meta", _) => json!({
                "descriptor": { "typeId": "meta", "displayName": "meta", "fields": [], "references": [{ "fieldId": "Spreadsheets", "name": "Spreadsheets", "targetTypeId": "Spreadsheet", "cardinality": "many", "readable": true, "writable": false }] },
                "targetPositions": {
                    "sh1": position("Spreadsheet", "sh1", json!({ "Title": "Pipeline Sheet" })),
                    "sh2": position("Spreadsheet", "sh2", json!({ "Title": "Other Sheet" })),
                },
            }),
            ("Spreadsheet", "sh1") => sheet("shtP", "bP", shape),
            ("Spreadsheet", "sh2") => sheet("shtO", "bO", shape),
            ("Table", "bP") => json!({ "descriptor": { "typeId": "brdP", "displayName": "Board", "fields": [field("Name"), field("Owner")], "references": [] } }),
            ("Table", "bO") => json!({ "descriptor": { "typeId": "brdO", "displayName": "Board", "fields": [field("Name"), field("Size")], "references": [] } }),
            _ => Value::Null,
        },
        "getRelated" => {
            let related = |records: Vec<Value>| Value::Array(records.into_iter().map(|record| json!({ "position": record })).collect());
            match (kind, id, params["fieldId"].as_str().unwrap_or_default()) {
                ("meta", _, "Spreadsheets") => related(vec![
                    position("shtP", "sh1", json!({ "Title": "Pipeline Sheet" })),
                    position("shtO", "sh2", json!({ "Title": "Other Sheet" })),
                ]),
                (_, "sh1", "Tables") => related(vec![position(if by_kind { "Table" } else { "brdP" }, "bP", json!({ "Name": "Board", "Owner": "ops" }))]),
                (_, "sh2", "Tables") => related(vec![position(if by_kind { "Table" } else { "brdO" }, "bO", json!({ "Name": "Board", "Size": "large" }))]),
                _ => json!([]),
            }
        }
        "getFieldValue" => at["identity"]["data"][params["fieldId"].as_str().unwrap_or_default()].clone(),
        _ => Value::Null,
    }
}

struct Project(PathBuf);

impl Project {
    fn new(label: &str, port: u16, body: &str) -> Project {
        let root = std::env::temp_dir().join(format!("lf-two-sheets-{label}-{}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        assert!(Command::new(env!("CARGO_BIN_EXE_listen-fire")).arg("init").arg(&root).output().unwrap().status.success());
        std::fs::remove_file(root.join("movements/hello.mvt")).unwrap();
        std::fs::create_dir_all(root.join("externals/sheets")).unwrap();
        std::fs::write(root.join("externals/sheets/lf-external.yaml"), format!("name: sheets\nkind: adapter\nprotocol: 2\nurl: http://127.0.0.1:{port}/sheets\n")).unwrap();
        let movement = format!("import {{ sheets }} from adapters\n\ns = connect sheets\n\nlisten to manual-[:Invocations]-> fire m\n\nfunction m(run: <manual-[:Invocations]->>) {{\n{body}\n}}\n");
        std::fs::write(root.join("movements/m.mvt"), movement).unwrap();
        Project(root)
    }

    fn lf(&self, args: &[&str]) -> (i32, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_listen-fire")).args(args).current_dir(&self.0).env_remove(RETIRED_CEILING).output().unwrap();
        (out.status.code().unwrap_or(-1), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

const PIPELINE: &str = "s-[x:Spreadsheets WHERE x.Title == \"Pipeline Sheet\"]->-[t:Tables WHERE t.Name == \"Board\"]->";
const OTHER: &str = "s-[y:Spreadsheets WHERE y.Title == \"Other Sheet\"]->-[u:Tables WHERE u.Name == \"Board\"]->";

/// The review's I2: the pipeline sheet's Board has no `Size`, which only the
/// other sheet's Board has, so a read of it there is refused by name.
#[test]
fn a_field_only_the_other_sheets_board_has_is_refused() {
    refused_off_the_pipeline_sheet("refused", Shape::default());
}

fn refused_off_the_pipeline_sheet(label: &str, shape: Shape) {
    let project = Project::new(label, serve(shape), &format!("  o = {OTHER} {{ return u.Size }}\n  p = {PIPELINE} {{ return t.Size }}\n  return p"));
    let (code, checked) = project.lf(&["check"]);
    assert_ne!(code, 0, "{checked}");
    assert!(checked.contains("MOV_UNKNOWN_PROPERTY") && checked.contains("no field 'Size'"), "{checked}");
}

/// Each sheet's Board read by its own field checks clean, and the run lands
/// each hop on its own sheet's Board.
#[test]
fn each_sheets_board_read_by_its_own_field_checks_and_runs_on_its_own_records() {
    checks_and_runs_on_its_own_records("runs", Shape::default());
}

/// A module that stamps each Board's records with the kind its sheet's hop
/// stamps the Boards with: the hop on from a narrowed sheet keeps them.
#[test]
fn records_stamped_with_the_kind_the_sheets_hop_hands_over_are_kept() {
    checks_and_runs_on_its_own_records("by-kind", Shape { by_kind: true, ..Shape::default() });
}

/// The review's I-3: both sheets hand their Board under the field id `t1`,
/// and both sheets are walked before either Board is described. Each Board
/// is still described from its own sheet: the other sheet's field is
/// refused, and the run reads each sheet's own Board.
#[test]
fn boards_two_sheets_hand_under_one_field_id_are_each_described_from_their_own_sheet() {
    let both_sheets = "  a = s-[x:Spreadsheets WHERE x.Title == \"Pipeline Sheet\"]-> { return x.Title }\n  b = s-[y:Spreadsheets WHERE y.Title == \"Other Sheet\"]-> { return y.Title }\n";
    let project = Project::new("one-field-id-refused", serve(Shape { one_field_id: true, ..Shape::default() }), &format!("{both_sheets}  p = {PIPELINE} {{ return t.Size }}\n  return p"));
    let (code, checked) = project.lf(&["check"]);
    assert_ne!(code, 0, "{checked}");
    assert!(checked.contains("MOV_UNKNOWN_PROPERTY") && checked.contains("no field 'Size'"), "{checked}");
    let project = Project::new("one-field-id-runs", serve(Shape { one_field_id: true, ..Shape::default() }), &format!("{both_sheets}  p = {PIPELINE} {{ return t.Owner }}\n  o = {OTHER} {{ return u.Size }}\n  return [p, o]"));
    let (code, checked) = project.lf(&["check"]);
    assert_eq!(code, 0, "{checked}");
    let (code, ran) = project.lf(&["run", "m", "--json"]);
    assert_eq!(code, 0, "{ran}");
    let ran: Value = serde_json::from_str(&ran).unwrap_or_else(|e| panic!("not JSON ({e}): {ran}"));
    assert_eq!(ran["runs"][0]["returned"]["value"], json!([["ops"], ["large"]]), "{ran}");
}

fn checks_and_runs_on_its_own_records(label: &str, shape: Shape) {
    let project = Project::new(label, serve(shape), &format!("  p = {PIPELINE} {{ return t.Owner }}\n  o = {OTHER} {{ return u.Size }}\n  return [p, o]"));
    let (code, checked) = project.lf(&["check"]);
    assert_eq!(code, 0, "{checked}");
    let (code, ran) = project.lf(&["run", "m", "--json"]);
    assert_eq!(code, 0, "{ran}");
    let ran: Value = serde_json::from_str(&ran).unwrap_or_else(|e| panic!("not JSON ({e}): {ran}"));
    let run = &ran["runs"][0];
    assert_eq!(run["status"], "completed", "{ran}");
    assert_eq!(run["returned"]["value"], json!([["ops"], ["large"]]), "{ran}");
}
