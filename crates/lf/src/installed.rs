//! The project's pinned modules, as data: a module's manifest and `lf.lock`
//! (docs/contracts/module-lock.md). Nothing here fetches or starts a module.

// Read by `add`, `install` and `check`, which land after this data layer.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

use serde_json::{Map, Value};

pub const LOCK_FILE: &str = "lf.lock";
pub const LOCK_PARTIAL_FILE: &str = "lf.lock.partial";
pub const MODULES_DIR: &str = "lf-modules";
pub const MANIFEST_FILE: &str = "lf-module.json";
pub const COMPONENT_FILE: &str = "module.wasm";
pub const LOCK_VERSION: u64 = 1;

/// A refusal with the stable name tests and `check` match on.
#[derive(Debug, Clone, PartialEq)]
pub struct Refusal {
    pub code: &'static str,
    pub message: String,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.message, self.code)
    }
}

impl From<Refusal> for String {
    fn from(r: Refusal) -> String {
        r.to_string()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModuleManifest {
    pub name: String,
    pub version: String,
    pub protocol: Option<u64>,
    pub protocol_minor: u64,
    pub runs: Runs,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Runs {
    Component { reaches: Vec<String> },
    Remote { url: String, reaches: Vec<String> },
    Mcp { url: String },
}

fn string_field(raw: &Map<String, Value>, key: &str) -> Result<String, String> {
    match raw.get(key) {
        Some(Value::String(s)) => Ok(s.clone()),
        Some(_) => Err(format!("the manifest's \"{key}\" must be a string")),
        None => Err(format!("the manifest has no \"{key}\"")),
    }
}

fn reaches_field(raw: &Map<String, Value>) -> Result<Vec<String>, String> {
    match raw.get("reaches") {
        None => Ok(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| match item {
                Value::String(s) => Ok(s.clone()),
                _ => Err("the manifest's \"reaches\" must list host names".to_string()),
            })
            .collect(),
        Some(_) => Err("the manifest's \"reaches\" must be a list of host names".to_string()),
    }
}

impl ModuleManifest {
    pub fn parse(raw: &Value) -> Result<ModuleManifest, String> {
        let raw = raw.as_object().ok_or("the manifest must be a JSON object")?;
        let name = string_field(raw, "name")?;
        let version = string_field(raw, "version")?;
        let protocol = match raw.get("protocol") {
            None => None,
            Some(v) => Some(
                v.as_u64()
                    .ok_or("the manifest's \"protocol\" must be a whole number")?,
            ),
        };
        let protocol_minor = match raw.get("protocolMinor") {
            None => 0,
            Some(v) => v
                .as_u64()
                .ok_or("the manifest's \"protocolMinor\" must be a whole number")?,
        };
        let runs = match string_field(raw, "runs")?.as_str() {
            "component" => Runs::Component { reaches: reaches_field(raw)? },
            "remote" => Runs::Remote {
                url: string_field(raw, "url")?,
                reaches: reaches_field(raw)?,
            },
            "mcp" => Runs::Mcp { url: string_field(raw, "url")? },
            other => {
                return Err(format!(
                    "the manifest says it runs as \"{other}\", which this listen-fire does not know (component, remote or mcp)"
                ));
            }
        };
        match (&runs, protocol) {
            (Runs::Component { .. } | Runs::Remote { .. }, None) => {
                return Err("the manifest has no \"protocol\", which a component or remote module needs".into());
            }
            _ => {}
        }
        Ok(ModuleManifest { name, version, protocol, protocol_minor, runs })
    }
}

/// `@scope/name`, each part lower case letters, digits, `-`, `_` and `.`.
/// A part of only dots is refused: the name becomes a folder.
pub fn is_module_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix('@') else {
        return false;
    };
    let Some((scope, short)) = rest.split_once('/') else {
        return false;
    };
    let part = |p: &str| {
        !p.is_empty()
            && !p.chars().all(|c| c == '.')
            && p.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | '.'))
    };
    part(scope) && part(short)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Locked {
    pub version: String,
    pub range: String,
    pub source: String,
    pub digest: String,
    pub checksum: Option<String>,
    /// Kept as the registry held it, so a field a later release adds survives a rewrite.
    pub manifest: Value,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Lock {
    pub modules: BTreeMap<String, Locked>,
}

fn unreadable(what: impl fmt::Display) -> Refusal {
    Refusal {
        code: "LOCK_UNREADABLE",
        message: format!(
            "{LOCK_FILE} cannot be read: {what}. Restore it from version control, or remove it and add the modules again."
        ),
    }
}

fn locked_string(entry: &Map<String, Value>, name: &str, key: &str) -> Result<String, Refusal> {
    match entry.get(key) {
        Some(Value::String(s)) => Ok(s.clone()),
        Some(_) => Err(unreadable(format!("{name} has a \"{key}\" that is not text"))),
        None => Err(unreadable(format!("{name} has no \"{key}\""))),
    }
}

impl Locked {
    fn parse(name: &str, raw: &Value) -> Result<Locked, Refusal> {
        let entry = raw
            .as_object()
            .ok_or_else(|| unreadable(format!("{name} is not an object")))?;
        let range = locked_string(entry, name, "range")?;
        if range.is_empty() {
            return Err(unreadable(format!("{name} has an empty \"range\"")));
        }
        let checksum = match entry.get("checksum") {
            None => None,
            Some(Value::String(s)) => Some(s.clone()),
            Some(_) => return Err(unreadable(format!("{name} has a \"checksum\" that is not text"))),
        };
        let manifest = match entry.get("manifest") {
            Some(m) if m.is_object() => m.clone(),
            Some(_) => return Err(unreadable(format!("{name} has a \"manifest\" that is not an object"))),
            None => return Err(unreadable(format!("{name} has no \"manifest\""))),
        };
        Ok(Locked {
            version: locked_string(entry, name, "version")?,
            range,
            source: locked_string(entry, name, "source")?,
            digest: locked_string(entry, name, "digest")?,
            checksum,
            manifest,
        })
    }

    fn to_value(&self) -> Value {
        let mut entry = Map::new();
        if let Some(checksum) = &self.checksum {
            entry.insert("checksum".into(), Value::String(checksum.clone()));
        }
        entry.insert("digest".into(), Value::String(self.digest.clone()));
        entry.insert("manifest".into(), self.manifest.clone());
        entry.insert("range".into(), Value::String(self.range.clone()));
        entry.insert("source".into(), Value::String(self.source.clone()));
        entry.insert("version".into(), Value::String(self.version.clone()));
        Value::Object(entry)
    }
}

impl Lock {
    pub fn read(root: &Path) -> Result<Option<Lock>, Refusal> {
        let path = root.join(LOCK_FILE);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(unreadable(e)),
        };
        Lock::parse(&text).map(Some)
    }

    fn parse(text: &str) -> Result<Lock, Refusal> {
        let raw: Value = serde_json::from_str(text).map_err(|e| unreadable(format!("it is not JSON ({e})")))?;
        let top = raw
            .as_object()
            .ok_or_else(|| unreadable("it is not a JSON object"))?;
        let format = top
            .get("lockVersion")
            .and_then(Value::as_u64)
            .ok_or_else(|| unreadable("it has no whole number \"lockVersion\""))?;
        if format != LOCK_VERSION {
            return Err(Refusal {
                code: "LOCK_FORMAT_UNKNOWN",
                message: format!(
                    "{LOCK_FILE} is lock format {format}, which this listen-fire cannot read (it reads format {LOCK_VERSION}). Upgrade listen-fire."
                ),
            });
        }
        let entries = top
            .get("modules")
            .and_then(Value::as_object)
            .ok_or_else(|| unreadable("it has no \"modules\" object"))?;
        let mut modules = BTreeMap::new();
        for (name, entry) in entries {
            if !is_module_name(name) {
                return Err(unreadable(format!("\"{name}\" is not a module name")));
            }
            modules.insert(name.clone(), Locked::parse(name, entry)?);
        }
        Ok(Lock { modules })
    }

    /// Keys sort because serde_json's maps do (its `preserve_order` is off).
    pub fn to_text(&self) -> String {
        let modules: Map<String, Value> = self
            .modules
            .iter()
            .map(|(name, locked)| (name.clone(), locked.to_value()))
            .collect();
        let mut top = Map::new();
        top.insert("lockVersion".into(), Value::from(LOCK_VERSION));
        top.insert("modules".into(), Value::Object(modules));
        let mut text = serde_json::to_string_pretty(&Value::Object(top)).unwrap_or_default();
        text.push('\n');
        text
    }

    /// A reader only ever sees a whole `lf.lock`: the text goes to a partial
    /// file beside it, which is renamed into place.
    pub fn write(&self, root: &Path) -> Result<(), String> {
        let partial = root.join(LOCK_PARTIAL_FILE);
        std::fs::write(&partial, self.to_text()).map_err(|e| format!("cannot write {}: {e}", partial.display()))?;
        let target = root.join(LOCK_FILE);
        std::fs::rename(&partial, &target).map_err(|e| format!("cannot write {}: {e}", target.display()))
    }

    /// Whether the file's bytes are what this program would write for it.
    /// A project with no lock file is not canonical.
    pub fn is_canonical(root: &Path) -> Result<bool, Refusal> {
        let Some(lock) = Lock::read(root)? else {
            return Ok(false);
        };
        let on_disk = std::fs::read_to_string(root.join(LOCK_FILE)).map_err(unreadable)?;
        Ok(on_disk == lock.to_text())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn temp_project() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("lf-installed-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn airtable() -> Locked {
        Locked {
            version: "0.14.0".into(),
            range: "0.14".into(),
            source: "ghcr.io/listen-fire/modules/airtable".into(),
            digest: "sha256:aa".into(),
            checksum: Some("sha256:bb".into()),
            manifest: json!({
                "name": "@lf/airtable", "version": "0.14.0", "protocol": 2,
                "protocolMinor": 0, "runs": "component", "reaches": ["api.airtable.com"]
            }),
        }
    }

    fn slack() -> Locked {
        Locked {
            version: "1.0.0".into(),
            range: "1".into(),
            source: "ghcr.io/listen-fire/modules/slack".into(),
            digest: "sha256:cc".into(),
            checksum: None,
            manifest: json!({"name": "@lf/slack", "version": "1.0.0", "runs": "mcp", "url": "https://x.example/mcp"}),
        }
    }

    fn two_modules() -> Lock {
        let mut lock = Lock { modules: Default::default() };
        lock.modules.insert("@lf/slack".into(), slack());
        lock.modules.insert("@lf/airtable".into(), airtable());
        lock
    }

    fn refused(root: &std::path::Path) -> Refusal {
        match Lock::read(root) {
            Err(r) => r,
            Ok(_) => panic!("expected a refusal"),
        }
    }

    #[test]
    fn the_lock_file_is_written_sorted_with_its_format_number() {
        let expected = r#"{
  "lockVersion": 1,
  "modules": {
    "@lf/airtable": {
      "checksum": "sha256:bb",
      "digest": "sha256:aa",
      "manifest": {
        "name": "@lf/airtable",
        "protocol": 2,
        "protocolMinor": 0,
        "reaches": [
          "api.airtable.com"
        ],
        "runs": "component",
        "version": "0.14.0"
      },
      "range": "0.14",
      "source": "ghcr.io/listen-fire/modules/airtable",
      "version": "0.14.0"
    },
    "@lf/slack": {
      "digest": "sha256:cc",
      "manifest": {
        "name": "@lf/slack",
        "runs": "mcp",
        "url": "https://x.example/mcp",
        "version": "1.0.0"
      },
      "range": "1",
      "source": "ghcr.io/listen-fire/modules/slack",
      "version": "1.0.0"
    }
  }
}
"#;
        assert_eq!(two_modules().to_text(), expected);
    }

    #[test]
    fn a_lock_file_reads_back_as_written() {
        let root = temp_project();
        let lock = two_modules();
        lock.write(&root).unwrap();
        assert_eq!(Lock::read(&root).unwrap(), Some(lock));
        assert!(Lock::is_canonical(&root).unwrap());
    }

    #[test]
    fn a_leftover_partial_lock_file_is_replaced_by_the_next_write() {
        let root = temp_project();
        std::fs::write(root.join(LOCK_PARTIAL_FILE), "junk").unwrap();
        two_modules().write(&root).unwrap();
        assert!(Lock::read(&root).unwrap().is_some());
        assert!(!root.join(LOCK_PARTIAL_FILE).exists());
    }

    #[test]
    fn an_unknown_lock_format_is_refused_by_name() {
        let root = temp_project();
        std::fs::write(root.join(LOCK_FILE), r#"{"lockVersion": 2, "modules": {}}"#).unwrap();
        let r = refused(&root);
        assert_eq!(r.code, "LOCK_FORMAT_UNKNOWN");
        assert!(r.message.contains("lock format 2"), "{}", r.message);
        assert!(r.message.contains("reads format 1"), "{}", r.message);
        assert_eq!(
            r.to_string(),
            "lf.lock is lock format 2, which this listen-fire cannot read (it reads format 1). Upgrade listen-fire. (LOCK_FORMAT_UNKNOWN)"
        );
    }

    #[test]
    fn a_lock_file_of_another_shape_is_unreadable() {
        let root = temp_project();
        let mut value: serde_json::Value = serde_json::from_str(&two_modules().to_text()).unwrap();
        value["modules"]["@lf/slack"].as_object_mut().unwrap().remove("digest");
        std::fs::write(root.join(LOCK_FILE), value.to_string()).unwrap();
        let r = refused(&root);
        assert_eq!(r.code, "LOCK_UNREADABLE");
        assert!(r.message.contains("digest"), "{}", r.message);
        assert!(r.message.starts_with("lf.lock cannot be read: "), "{}", r.message);

        std::fs::write(root.join(LOCK_FILE), "not json").unwrap();
        assert_eq!(refused(&root).code, "LOCK_UNREADABLE");
    }

    #[test]
    fn an_empty_range_is_unreadable() {
        let root = temp_project();
        let mut lock = two_modules();
        lock.modules.get_mut("@lf/slack").unwrap().range = String::new();
        std::fs::write(root.join(LOCK_FILE), lock.to_text()).unwrap();
        assert_eq!(refused(&root).code, "LOCK_UNREADABLE");
    }

    #[test]
    fn no_lock_file_reads_as_none() {
        let root = temp_project();
        assert_eq!(Lock::read(&root).unwrap(), None);
    }

    #[test]
    fn a_lock_file_in_another_spacing_is_not_canonical() {
        let root = temp_project();
        let lock = two_modules();
        let compact: serde_json::Value = serde_json::from_str(&lock.to_text()).unwrap();
        std::fs::write(root.join(LOCK_FILE), compact.to_string()).unwrap();
        assert_eq!(Lock::read(&root).unwrap(), Some(lock));
        assert!(!Lock::is_canonical(&root).unwrap());
    }

    #[test]
    fn a_manifest_of_each_kind_parses_and_unknown_fields_are_ignored() {
        let component = ModuleManifest::parse(&json!({
            "name": "@lf/airtable", "version": "0.14.0", "protocol": 2, "protocolMinor": 0,
            "runs": "component", "reaches": ["api.airtable.com"], "tested": true
        }))
        .unwrap();
        assert_eq!(component.name, "@lf/airtable");
        assert_eq!(component.version, "0.14.0");
        assert_eq!(component.protocol, Some(2));
        assert_eq!(component.runs, Runs::Component { reaches: vec!["api.airtable.com".into()] });

        let remote = ModuleManifest::parse(&json!({
            "name": "@acme/crm", "version": "1.2.0", "protocol": 2, "runs": "remote",
            "url": "https://modules.acme.example/crm", "auth": {"kind": "bearer"},
            "reaches": ["files.acme.example"], "tested": true
        }))
        .unwrap();
        assert_eq!(
            remote.runs,
            Runs::Remote {
                url: "https://modules.acme.example/crm".into(),
                reaches: vec!["files.acme.example".into()]
            }
        );

        let mcp = ModuleManifest::parse(&json!({
            "name": "@linear/mcp", "version": "1.0.0", "runs": "mcp",
            "url": "https://mcp.linear.app/mcp", "oauth": {"authorize": "a", "token": "t"}, "tested": true
        }))
        .unwrap();
        assert_eq!(mcp.protocol, None);
        assert_eq!(mcp.runs, Runs::Mcp { url: "https://mcp.linear.app/mcp".into() });
    }

    fn component(extra: serde_json::Value) -> serde_json::Value {
        let mut base = json!({
            "name": "@lf/airtable", "version": "0.14.0", "protocol": 2,
            "runs": "component", "reaches": []
        });
        for (k, v) in extra.as_object().unwrap() {
            base[k] = v.clone();
        }
        base
    }

    #[test]
    fn a_manifest_without_a_minor_reads_as_minor_0() {
        assert_eq!(ModuleManifest::parse(&component(json!({}))).unwrap().protocol_minor, 0);
        assert_eq!(
            ModuleManifest::parse(&component(json!({"protocolMinor": 3}))).unwrap().protocol_minor,
            3
        );
        let err = ModuleManifest::parse(&component(json!({"protocolMinor": 1.5}))).unwrap_err();
        assert!(err.contains("protocolMinor"), "{err}");
    }

    #[test]
    fn a_manifest_of_an_unknown_kind_names_it() {
        let err = ModuleManifest::parse(&component(json!({"runs": "process"}))).unwrap_err();
        assert!(err.contains("process"), "{err}");
    }

    #[test]
    fn a_component_manifest_without_a_protocol_is_refused() {
        let mut raw = component(json!({}));
        raw.as_object_mut().unwrap().remove("protocol");
        let err = ModuleManifest::parse(&raw).unwrap_err();
        assert!(err.contains("protocol"), "{err}");
    }

    #[test]
    fn module_names_are_scoped_and_lower_case() {
        for yes in ["@lf/airtable", "@acme/crm-2", "@a.b/c_d"] {
            assert!(is_module_name(yes), "{yes}");
        }
        for no in ["airtable", "@LF/x", "@lf/", "@/x", "@lf/a/b", "@lf/..", "@../x"] {
            assert!(!is_module_name(no), "{no}");
        }
    }
}
