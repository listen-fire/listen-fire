//! A write that takes one of several shapes, through `listen-fire check`,
//! against a module answered by hand over the wire. `crm` writes a `Deal` by
//! its `Kind`: kind `A` is the type `Deal A` (keyed `dla`), kind `B` the type
//! `Deal B` (keyed `dlb`). The contract names each variant's type by the name
//! it shows, so the tool builds each variant from the type that name stands
//! for, though its key is not that name.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Command;

use serde_json::{Value, json};

/// The retired ceiling: a child process never inherits it, since a host that sets it refuses every run.
const RETIRED_CEILING: &str = "REMOTE_ADAPTER_MAX_CALLS_PER_RUN";

/// A module on a loopback port of its own thread, answering each call with
/// `answer` (a `null` result where it has nothing); its port.
fn serve(answer: fn(&str, &Value) -> Value) -> u16 {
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
            let reply = json!({ "ok": true, "result": answer(&method, &request["params"]) }).to_string();
            let _ = write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}", reply.len());
        }
    });
    port
}

fn field(name: &str, required: bool) -> Value {
    json!({ "fieldId": name, "displayName": name, "kind": "string", "writable": true, "required": required })
}

fn crm(method: &str, params: &Value) -> Value {
    match method {
        "manifest" => json!({
            "protocolVersion": 2,
            "adapterType": "crm",
            "supportedTriggers": [],
            "runtimeCapabilities": { "traversal": { "incoming": false, "edgeProperties": false }, "resources": false },
            "methods": ["manifest", "listEntryPoints", "describe"],
            "credentials": [],
        }),
        "listEntryPoints" => json!([
            { "typeId": "dl", "displayName": "Deal", "collectionName": "Deals", "readable": true, "writable": true },
            { "typeId": "dla", "displayName": "Deal A", "readable": false, "writable": false },
            { "typeId": "dlb", "displayName": "Deal B", "readable": false, "writable": false },
        ]),
        "describe" => match params["typeId"].as_str() {
            Some("dl") => json!({
                "typeId": "dl",
                "displayName": "Deal",
                "fields": [field("Kind", true), field("Amount", false)],
                "references": [],
                "discriminatedWrite": { "discriminant": "Kind", "variantTypes": { "A": "Deal A", "B": "Deal B" } },
            }),
            Some("dla") => json!({ "typeId": "dla", "displayName": "Deal A", "fields": [field("Extra", true)], "references": [] }),
            Some("dlb") => json!({ "typeId": "dlb", "displayName": "Deal B", "fields": [field("Other", true)], "references": [] }),
            _ => Value::Null,
        },
        _ => Value::Null,
    }
}

struct Project(PathBuf);

impl Project {
    fn new(port: u16) -> Project {
        let root = std::env::temp_dir().join(format!("lf-write-variants-{}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        assert!(Command::new(env!("CARGO_BIN_EXE_listen-fire")).arg("init").arg(&root).output().unwrap().status.success());
        std::fs::remove_file(root.join("movements/hello.mvt")).unwrap();
        std::fs::create_dir_all(root.join("externals/crm")).unwrap();
        std::fs::write(root.join("externals/crm/lf-external.yaml"), format!("name: crm\nkind: adapter\nprotocol: 2\nurl: http://127.0.0.1:{port}/crm\n")).unwrap();
        Project(root)
    }

    /// The error codes `listen-fire check` gives a write of `fields`.
    fn refused(&self, fields: &str) -> Vec<String> {
        let movement = format!("import {{ crm }} from adapters\nc = connect crm\n\nfunction m() {{\n  write c-[:Deals]-> {{ {fields} }}\n}}\n");
        std::fs::write(self.0.join("movements/m.mvt"), movement).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_listen-fire")).args(["check", "--json"]).current_dir(&self.0).env_remove(RETIRED_CEILING).output().unwrap();
        let out = String::from_utf8_lossy(&out.stdout);
        let checked: Value = serde_json::from_str(&out).unwrap_or_else(|e| panic!("not JSON ({e}): {out}"));
        let diagnostics = checked["diagnostics"].as_array().unwrap_or_else(|| panic!("no diagnostics: {checked}"));
        diagnostics.iter().filter(|d| d["severity"] == "error").map(|d| format!("{} {}", d["code"].as_str().unwrap_or_default(), d["message"].as_str().unwrap_or_default())).collect()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

#[test]
fn each_variant_named_by_its_types_name_is_built_and_written() {
    let project = Project::new(serve(crm));
    assert_eq!(project.refused("Kind: \"A\", Extra: \"x\""), Vec::<String>::new(), "variant A takes Deal A's fields");
    assert_eq!(project.refused("Kind: \"B\", Other: \"y\""), Vec::<String>::new(), "variant B takes Deal B's fields");
    assert_ne!(project.refused("Kind: \"A\", Other: \"y\""), Vec::<String>::new(), "variant A does not take Deal B's fields");
}
