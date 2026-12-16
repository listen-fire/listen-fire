//! What a module declares for its test kit: `lf.kit` in its package.json.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

pub struct Facts {
    pub module: String,
    pub folder: PathBuf,
    pub reaches: Vec<String>,
    /// A command line, run in `folder`. None for a module that calls no
    /// vendor, which only a module that offers functions may be.
    pub fake: Option<Vec<String>>,
    /// None only for a module with no fake.
    pub credential: Option<CredentialFacts>,
    pub oauth: Option<OauthFacts>,
    pub writes: PathBuf,
    /// The programs that call a module's functions.
    pub calls: PathBuf,
    pub description: Option<DescriptionFacts>,
    pub repeat_header: Option<String>,
    pub only_reads: Vec<RequestPattern>,
    pub slow_down: Option<SlowDownAnswer>,
    /// Written after `using kit_test` in the generated program.
    pub connect_with: Option<String>,
    pub settings: Vec<(String, String)>,
    /// Module state the test credential's state already holds when the tests start; keys in sorted order (the parser keeps no insertion order).
    pub state: Vec<(String, Value)>,
    /// `lf.kit.files`: fixture files, each already checked to be a file inside the module's folder and within the limit for one file.
    pub files: Vec<FixtureFile>,
    /// `lf.kit.deliveries`: the write programs a delivery starts, and the secret the kit's install is connected with.
    pub deliveries: Deliveries,
}

/// A file the module's folder holds for the tests to store, under the name `lf.kit.files` gives it.
#[derive(Debug, Clone, PartialEq)]
pub struct FixtureFile {
    pub name: String,
    pub path: PathBuf,
    pub content_type: String,
}

#[derive(Debug, Default, PartialEq)]
pub struct Deliveries {
    /// What the kit's project connects the module with (`connect --webhook-secret`): the secret a declared signature is computed with.
    pub webhook_secret: Option<String>,
    pub programs: Vec<DeclaredDelivery>,
}

impl Deliveries {
    pub fn of(&self, program: &str) -> Option<&DeclaredDelivery> {
        self.programs.iter().find(|delivery| delivery.program == program)
    }
}

/// A delivery as the vendor would send it, which starts one write program: its body, sent byte for byte, and its headers.
#[derive(Debug, PartialEq)]
pub struct DeclaredDelivery {
    pub program: String,
    pub body: PathBuf,
    pub headers: Vec<(String, String)>,
}

#[derive(Debug, PartialEq)]
pub struct CredentialFacts {
    pub answers: Vec<String>,
    pub declared: Option<String>,
}

#[derive(Debug, PartialEq)]
pub struct OauthFacts {
    pub authorize_path: String,
    pub token_path: String,
    pub client_id: String,
    pub client_secret: String,
}

#[derive(Debug, PartialEq)]
pub struct DescriptionFacts {
    pub url: String,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RequestPattern {
    pub method: String,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SlowDownAnswer {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
    pub wait_seconds: Option<f64>,
}

impl RequestPattern {
    /// Same method (any case), and a path that ends with the pattern's segments, `{name}` standing for any one segment.
    /// The ending is what lets one pattern serve both the kit, which sees the fake's path prefix, and the retry helper, which sees the vendor's whole URL.
    pub fn matches(&self, method: &str, path: &str) -> bool {
        if !self.method.eq_ignore_ascii_case(method) {
            return false;
        }
        let wanted: Vec<&str> = self.path.split('/').filter(|s| !s.is_empty()).collect();
        let actual: Vec<&str> = path.split('?').next().unwrap_or("").split('/').filter(|s| !s.is_empty()).collect();
        if actual.len() < wanted.len() {
            return false;
        }
        let tail = &actual[actual.len() - wanted.len()..];
        wanted.iter().zip(tail).all(|(want, got)| (want.starts_with('{') && want.ends_with('}')) || want == got)
    }
}

/// The longest wait a slow down answer may name: a run waits it out in every pass.
const MOST_WAIT_SECONDS: f64 = 300.0;

/// The kit reads programs from this folder (`lf.kit.<key>`) and copies them into a project, so it must be the module's own.
fn inside_the_module(key: &str, folder: String) -> Result<String, String> {
    let path = std::path::Path::new(&folder);
    if path.is_absolute() || path.components().any(|part| matches!(part, std::path::Component::ParentDir | std::path::Component::Prefix(_))) {
        return Err(format!("lf.kit.{key} is \"{folder}\"; name a folder inside the module's own, with no \"..\""));
    }
    Ok(folder)
}

const KIT_KEYS: &[&str] = &["fake", "credential", "oauth", "writes", "calls", "description", "repeatHeader", "onlyReads", "slowDown", "connectWith", "settings", "state", "files", "deliveries"];

/// Why a module with no fake cannot be tested as an adapter.
pub const FAKE_REQUIRED: &str = "lf.kit.fake is required: the command line that starts the module's fake vendor server";

pub fn facts_in(module: &str, folder: &Path) -> Result<Facts, String> {
    let manifest_path = folder.join("package.json");
    let text = std::fs::read_to_string(&manifest_path).map_err(|e| format!("cannot read {}: {e}", manifest_path.display()))?;
    let package: Value = serde_json::from_str(&text).map_err(|e| format!("{} is not JSON: {e}", manifest_path.display()))?;
    facts_of(Declared { module, folder, package: &package })
}

/// A module's `package.json`, already read, and the folder it is in.
pub struct Declared<'a> {
    pub module: &'a str,
    pub folder: &'a Path,
    pub package: &'a Value,
}

pub fn facts_of(declared: Declared<'_>) -> Result<Facts, String> {
    let Declared { module, folder, package: manifest } = declared;
    let manifest_path = folder.join("package.json");
    let lf = manifest.get("lf").and_then(Value::as_object);
    let kit = lf.and_then(|lf| lf.get("kit")).ok_or_else(|| format!("{module} declares no test kit facts (lf.kit in {})", manifest_path.display()))?;
    let kit = kit.as_object().ok_or("lf.kit must be an object")?;
    if let Some(unknown) = kit.keys().find(|key| !KIT_KEYS.contains(&key.as_str())) {
        return Err(format!("lf.kit has \"{unknown}\", which the kit does not read (it reads: {})", KIT_KEYS.join(", ")));
    }

    // A module with no fake calls no vendor; whether it may is known once it says what it is (crate::kit::functions).
    let fake = strings(kit.get("fake"), "lf.kit.fake")?.filter(|command| !command.is_empty());
    let credential = object(kit.get("credential"), "lf.kit.credential")?
        .map(|credential| -> Result<CredentialFacts, String> {
            Ok(CredentialFacts {
                answers: strings(credential.get("answers"), "lf.kit.credential.answers")?.ok_or("lf.kit.credential.answers is required")?,
                declared: text_of(credential.get("declared"), "lf.kit.credential.declared")?,
            })
        })
        .transpose()?;
    if fake.is_some() && credential.is_none() {
        return Err("lf.kit.credential is required: { \"answers\": [...] }".into());
    }
    let oauth = object(kit.get("oauth"), "lf.kit.oauth")?
        .map(|o| -> Result<OauthFacts, String> {
            Ok(OauthFacts {
                authorize_path: required_text(o, "authorizePath", "lf.kit.oauth")?,
                token_path: required_text(o, "tokenPath", "lf.kit.oauth")?,
                client_id: required_text(o, "clientId", "lf.kit.oauth")?,
                client_secret: required_text(o, "clientSecret", "lf.kit.oauth")?,
            })
        })
        .transpose()?;
    let description = object(kit.get("description"), "lf.kit.description")?
        .map(|d| -> Result<DescriptionFacts, String> {
            let sha256 = required_text(d, "sha256", "lf.kit.description")?;
            if sha256.len() != 64 || !sha256.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err(format!("lf.kit.description.sha256 must be 64 hex characters, not \"{sha256}\""));
            }
            Ok(DescriptionFacts { url: required_text(d, "url", "lf.kit.description")?, sha256 })
        })
        .transpose()?;
    let only_reads = match kit.get("onlyReads") {
        None => Vec::new(),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| {
                let item = item.as_object().ok_or("lf.kit.onlyReads must list { method, path } objects")?;
                let pattern = RequestPattern { method: required_text(item, "method", "lf.kit.onlyReads")?, path: required_text(item, "path", "lf.kit.onlyReads")? };
                // A pattern matches by the path's ending, so one with no fixed word would match every request of its method and switch off every rule on writes.
                if !pattern.path.split('/').any(|segment| !segment.is_empty() && !(segment.starts_with('{') && segment.ends_with('}'))) {
                    return Err(format!("lf.kit.onlyReads has the path \"{}\", which names no fixed word, so it would match every {} request; name at least one word of the path", pattern.path, pattern.method.to_uppercase()));
                }
                Ok(pattern)
            })
            .collect::<Result<_, String>>()?,
        Some(_) => return Err("lf.kit.onlyReads must be a list".into()),
    };
    let slow_down = object(kit.get("slowDown"), "lf.kit.slowDown")?
        .map(|s| -> Result<SlowDownAnswer, String> {
            let status = s.get("status").and_then(Value::as_u64).and_then(|n| u16::try_from(n).ok()).ok_or("lf.kit.slowDown.status must be an HTTP status number")?;
            let headers = match s.get("headers") {
                None => Vec::new(),
                Some(Value::Object(map)) => map.iter().map(|(name, value)| value.as_str().map(|v| (name.clone(), v.to_string())).ok_or_else(|| format!("lf.kit.slowDown.headers.{name} must be text"))).collect::<Result<_, String>>()?,
                Some(_) => return Err("lf.kit.slowDown.headers must be an object".into()),
            };
            if !(400..=599).contains(&status) {
                return Err(format!("lf.kit.slowDown.status is {status}; a slow down answer is a refusal, 400 to 599"));
            }
            // The proxy sends the answer with a number in place of {seconds}, so that is the value to check.
            for (name, value) in &headers {
                let sent = value.replace("{seconds}", "1");
                if hyper::header::HeaderName::from_bytes(name.as_bytes()).is_err() || hyper::header::HeaderValue::from_str(&sent).is_err() {
                    return Err(format!("lf.kit.slowDown.headers.{name} is not a valid HTTP header (name \"{name}\", value \"{value}\")"));
                }
            }
            let wait_seconds = s.get("waitSeconds").map(|w| w.as_f64().ok_or("lf.kit.slowDown.waitSeconds must be a number")).transpose()?;
            if let Some(wait) = wait_seconds.filter(|wait| !(0.0..=MOST_WAIT_SECONDS).contains(wait)) {
                return Err(format!("lf.kit.slowDown.waitSeconds is {wait}; it must be a number of seconds from 0 to {MOST_WAIT_SECONDS}"));
            }
            Ok(SlowDownAnswer { status, headers, body: text_of(s.get("body"), "lf.kit.slowDown.body")?.unwrap_or_default(), wait_seconds })
        })
        .transpose()?;
    let settings = match kit.get("settings") {
        None => Vec::new(),
        Some(Value::Object(map)) => map.iter().map(|(name, value)| value.as_str().map(|v| (name.clone(), v.to_string())).ok_or_else(|| format!("lf.kit.settings.{name} must be text"))).collect::<Result<_, String>>()?,
        Some(_) => return Err("lf.kit.settings must be an object".into()),
    };

    let state = match kit.get("state") {
        None => Vec::new(),
        Some(Value::Object(map)) => map.iter().map(|(key, value)| (key.clone(), value.clone())).collect(),
        Some(_) => return Err("lf.kit.state must be an object of keys and their JSON values".into()),
    };

    let files = fixture_files_of(kit.get("files"), folder)?;
    let writes = folder.join(inside_the_module("writes", text_of(kit.get("writes"), "lf.kit.writes")?.unwrap_or_else(|| "kit-writes".into()))?);
    let deliveries = deliveries_of(kit.get("deliveries"), &Places { folder, writes: &writes })?;

    Ok(Facts {
        module: module.to_string(),
        folder: folder.to_path_buf(),
        reaches: strings(lf.and_then(|lf| lf.get("reaches")), "lf.reaches")?.unwrap_or_default(),
        fake,
        credential,
        oauth,
        writes,
        calls: folder.join(inside_the_module("calls", text_of(kit.get("calls"), "lf.kit.calls")?.unwrap_or_else(|| "kit-calls".into()))?),
        description,
        repeat_header: text_of(kit.get("repeatHeader"), "lf.kit.repeatHeader")?,
        only_reads,
        slow_down,
        connect_with: text_of(kit.get("connectWith"), "lf.kit.connectWith")?,
        settings,
        state,
        files,
        deliveries,
    })
}

/// `lf.kit.files`: `{ "<name>": { "path": "<file>", "contentType": "<type>" } }`. Each file is checked here, so a fixture that cannot be stored fails the test by name before any program runs.
fn fixture_files_of(value: Option<&Value>, folder: &Path) -> Result<Vec<FixtureFile>, String> {
    let Some(files) = (match value {
        None => None,
        Some(Value::Object(map)) => Some(map),
        Some(_) => return Err("lf.kit.files must be an object of names and their files".into()),
    }) else {
        return Ok(Vec::new());
    };
    files
        .iter()
        .map(|(name, file)| {
            // A name or path is the author's text: escaped, so a newline in it cannot break the line.
            let at = format!("lf.kit.files.{}", name.escape_debug());
            let file = file.as_object().ok_or_else(|| format!("{at} must be an object: {{ \"path\": \"<file>\", \"contentType\": \"<type>\" }}"))?;
            let given = required_text(file, "path", &at)?;
            let content_type = required_text(file, "contentType", &at)?;
            let shown = given.escape_debug().to_string();
            let relative = Path::new(&given);
            if relative.is_absolute() || relative.components().any(|part| matches!(part, std::path::Component::ParentDir | std::path::Component::Prefix(_))) {
                return Err(format!("{at}.path is \"{shown}\"; name a file inside the module's own folder, with no \"..\""));
            }
            let path = folder.join(relative);
            if !path.is_file() {
                return Err(format!("{at}.path is \"{shown}\", which is no file in the module's folder"));
            }
            // A link is followed by `is_file` and by the read, so where it ends is what has to be inside.
            let leaves = match (path.canonicalize(), folder.canonicalize()) {
                (Ok(real), Ok(home)) => !real.starts_with(home),
                _ => true,
            };
            if leaves {
                return Err(format!("{at}.path is \"{shown}\", a link that leaves the module's folder"));
            }
            let size = std::fs::metadata(&path).map_err(|e| format!("{at}.path is \"{shown}\": {e}"))?.len();
            if size > module_component::FILE_BYTES {
                return Err(format!("{at}.path is \"{shown}\", {size} bytes, over the limit of {} bytes for one file", module_component::FILE_BYTES));
            }
            Ok(FixtureFile { name: name.clone(), path, content_type })
        })
        .collect()
}

/// The module's folder and its write programs' folder, which a declared delivery's files are read from.
struct Places<'a> {
    folder: &'a Path,
    writes: &'a Path,
}

/// `lf.kit.deliveries`: `{ "webhookSecret": "...", "programs": { "<program>": { "body": "<file>", "headers": { "<name>": "<value>" } } } }`.
fn deliveries_of(value: Option<&Value>, places: &Places<'_>) -> Result<Deliveries, String> {
    let Some(deliveries) = object(value, "lf.kit.deliveries")? else { return Ok(Deliveries::default()) };
    let programs = object(deliveries.get("programs"), "lf.kit.deliveries.programs")?.ok_or("lf.kit.deliveries.programs is required: { \"<program>\": { \"body\": \"<file>\", \"headers\": { \"<name>\": \"<value>\" } } }")?;
    let programs = programs.iter().map(|(program, delivery)| delivery_of(program, delivery, places)).collect::<Result<Vec<_>, String>>()?;
    // Without it `connect` makes a random secret, which no committed signature could match.
    let webhook_secret = text_of(deliveries.get("webhookSecret"), "lf.kit.deliveries.webhookSecret")?
        .ok_or("lf.kit.deliveries.webhookSecret is required: the secret the kit connects the module with, which each declared signature is computed with")?;
    Ok(Deliveries { webhook_secret: Some(webhook_secret), programs })
}

fn delivery_of(program: &str, value: &Value, places: &Places<'_>) -> Result<DeclaredDelivery, String> {
    let at = format!("lf.kit.deliveries.programs.{program}");
    let delivery = value.as_object().ok_or_else(|| format!("{at} must be an object"))?;
    if !places.writes.join(format!("{program}.mvt")).is_file() {
        return Err(format!("{at} names no program: there is no {program}.mvt in {}", places.writes.display()));
    }
    let body = inside_the_module(&format!("deliveries.programs.{program}.body"), required_text(delivery, "body", &at)?)?;
    let path = places.folder.join(&body);
    if !path.is_file() {
        return Err(format!("{at}.body is \"{body}\", which is no file in the module's folder"));
    }
    let headers = match delivery.get("headers") {
        None => Vec::new(),
        Some(Value::Object(map)) => map
            .iter()
            .map(|(name, value)| {
                let value = value.as_str().ok_or_else(|| format!("{at}.headers.{name} must be text"))?;
                if hyper::header::HeaderName::from_bytes(name.as_bytes()).is_err() || hyper::header::HeaderValue::from_str(value).is_err() {
                    return Err(format!("{at}.headers has \"{name}\", which is not a valid HTTP header"));
                }
                Ok((name.clone(), value.to_string()))
            })
            .collect::<Result<_, String>>()?,
        Some(_) => return Err(format!("{at}.headers must be an object")),
    };
    Ok(DeclaredDelivery { program: program.to_string(), body: path, headers })
}

fn text_of(value: Option<&Value>, at: &str) -> Result<Option<String>, String> {
    match value {
        None => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err(format!("{at} must be text")),
    }
}

fn required_text(object: &Map<String, Value>, key: &str, at: &str) -> Result<String, String> {
    text_of(object.get(key), &format!("{at}.{key}"))?.ok_or_else(|| format!("{at}.{key} is required"))
}

fn object<'a>(value: Option<&'a Value>, at: &str) -> Result<Option<&'a Map<String, Value>>, String> {
    match value {
        None => Ok(None),
        Some(Value::Object(map)) => Ok(Some(map)),
        Some(_) => Err(format!("{at} must be an object")),
    }
}

fn strings(value: Option<&Value>, at: &str) -> Result<Option<Vec<String>>, String> {
    match value {
        None => Ok(None),
        Some(Value::Array(items)) => items.iter().map(|item| item.as_str().map(str::to_string).ok_or_else(|| format!("{at} must be a list of text"))).collect::<Result<_, _>>().map(Some),
        Some(_) => Err(format!("{at} must be a list of text")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A module folder that is removed when the test is done with it.
    struct Folder(PathBuf);

    impl std::ops::Deref for Folder {
        type Target = PathBuf;
        fn deref(&self) -> &PathBuf {
            &self.0
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn folder_with(manifest: &str) -> Folder {
        let dir = std::env::temp_dir().join(format!("lf-kit-facts-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("package.json"), manifest).unwrap();
        Folder(dir)
    }

    const FULL: &str = r#"{ "name": "@lf/kit-fixture", "lf": {
      "component": "dist/x.wasm", "reaches": ["api.example.com"],
      "kit": {
        "fake": ["node", "--require", "tsx/cjs", "__test__/serve_fake.ts"],
        "credential": { "answers": ["test-token"], "declared": "oauth_name" },
        "oauth": { "authorizePath": "/oauth/authorize", "tokenPath": "/oauth/token", "clientId": "id", "clientSecret": "secret" },
        "writes": "kit-writes",
        "calls": "kit-calls",
        "description": { "url": "https://example.com/openapi.yaml", "sha256": "0000000000000000000000000000000000000000000000000000000000000000" },
        "repeatHeader": "Idempotency-Key",
        "onlyReads": [{ "method": "POST", "path": "/v2/objects/{object}/records/query" }],
        "slowDown": { "status": 429, "headers": { "Retry-After": "{seconds}" }, "body": "", "waitSeconds": 30 },
        "connectWith": "{ base: \"Pipeline Tracker\" }",
        "settings": { "name": "value" }
      } } }"#;

    #[test]
    fn facts_are_read_from_lf_kit() {
        let dir = folder_with(FULL);
        let facts = facts_in("@lf/kit-fixture", &dir).unwrap();
        assert_eq!(facts.module, "@lf/kit-fixture");
        assert_eq!(facts.folder, *dir);
        assert_eq!(facts.reaches, vec!["api.example.com"]);
        assert_eq!(facts.fake, Some(vec!["node".to_string(), "--require".into(), "tsx/cjs".into(), "__test__/serve_fake.ts".into()]));
        assert_eq!(facts.credential, Some(CredentialFacts { answers: vec!["test-token".into()], declared: Some("oauth_name".into()) }));
        assert_eq!(facts.oauth, Some(OauthFacts { authorize_path: "/oauth/authorize".into(), token_path: "/oauth/token".into(), client_id: "id".into(), client_secret: "secret".into() }));
        assert_eq!(facts.writes, dir.join("kit-writes"));
        assert_eq!(facts.calls, dir.join("kit-calls"));
        assert_eq!(facts.description, Some(DescriptionFacts { url: "https://example.com/openapi.yaml".into(), sha256: "0".repeat(64) }));
        assert_eq!(facts.repeat_header.as_deref(), Some("Idempotency-Key"));
        assert_eq!(facts.only_reads, vec![RequestPattern { method: "POST".into(), path: "/v2/objects/{object}/records/query".into() }]);
        assert_eq!(facts.slow_down, Some(SlowDownAnswer { status: 429, headers: vec![("Retry-After".into(), "{seconds}".into())], body: String::new(), wait_seconds: Some(30.0) }));
        assert_eq!(facts.connect_with.as_deref(), Some("{ base: \"Pipeline Tracker\" }"));
        assert_eq!(facts.settings, vec![("name".to_string(), "value".to_string())]);
    }

    #[test]
    fn kit_state_is_an_object_of_keys_and_json_values() {
        let with = |state: &str| folder_with(&format!(r#"{{ "name": "@lf/k", "lf": {{ "kit": {{ "state": {state} }} }} }}"#));
        let dir = with(r#"{ "granted/a": { "name": "A" } }"#);
        let facts = facts_in("@lf/k", &dir).unwrap();
        assert_eq!(facts.state, vec![("granted/a".to_string(), serde_json::json!({ "name": "A" }))]);
        let dir = with("[]");
        assert_eq!(facts_in("@lf/k", &dir).err().unwrap(), "lf.kit.state must be an object of keys and their JSON values");
    }

    #[test]
    fn a_module_with_no_kit_facts_is_refused_by_name() {
        let dir = folder_with(r#"{ "name": "@lf/x", "lf": { "component": "x.wasm" } }"#);
        let error = facts_in("@lf/x", &dir).err().unwrap();
        assert!(error.contains("declares no test kit facts (lf.kit in"), "{error}");
        assert!(error.contains(&dir.join("package.json").display().to_string()), "{error}");
    }

    #[test]
    fn a_module_with_no_fake_may_leave_out_its_credential_and_one_with_a_fake_may_not() {
        let dir = folder_with(r#"{ "name": "@acme/words", "lf": { "kit": { "calls": "programs" } } }"#);
        let facts = facts_in("@acme/words", &dir).unwrap();
        assert_eq!((facts.fake, facts.credential, facts.calls), (None, None, dir.join("programs")));
        let dir = folder_with(r#"{ "name": "@acme/words", "lf": { "kit": { "fake": ["node", "fake.mjs"] } } }"#);
        assert_eq!(facts_in("@acme/words", &dir).err().unwrap(), "lf.kit.credential is required: { \"answers\": [...] }");
    }

    fn module_with_files(files: &str, make: impl FnOnce(&Path)) -> Folder {
        let dir = folder_with(&format!(r#"{{ "name": "@lf/k", "lf": {{ "kit": {{ "files": {files} }} }} }}"#));
        make(&dir);
        dir
    }

    #[test]
    fn kit_files_name_fixture_files_inside_the_module() {
        let dir = module_with_files(r#"{ "report": { "path": "fixtures/report.txt", "contentType": "text/plain" } }"#, |dir| {
            std::fs::create_dir_all(dir.join("fixtures")).unwrap();
            std::fs::write(dir.join("fixtures/report.txt"), "hello").unwrap();
        });
        let facts = facts_in("@lf/k", &dir).unwrap();
        assert_eq!(facts.files, vec![FixtureFile { name: "report".into(), path: dir.join("fixtures/report.txt"), content_type: "text/plain".into() }]);
    }

    #[test]
    fn a_refusal_prints_a_fixture_name_and_path_with_its_control_characters_escaped() {
        let refused = |files: &str| facts_in("@lf/k", &module_with_files(files, |_| ())).err().unwrap();
        let said = refused(r#"{ "a\nb": { "path": "no\nfile.txt", "contentType": "text/plain" } }"#);
        assert_eq!(said, r#"lf.kit.files.a\nb.path is "no\nfile.txt", which is no file in the module's folder"#);
        let said = refused(r#"{ "a\nb": { "path": "../x\ny.txt", "contentType": "text/plain" } }"#);
        assert!(said.starts_with(r#"lf.kit.files.a\nb.path is "../x\ny.txt"; name a file inside"#), "{said}");
        assert!(!said.contains('\n'));
    }

    #[test]
    fn a_fixture_file_that_is_missing_outside_the_module_or_too_large_is_refused_by_name() {
        let refused = |files: &str, make: fn(&Path)| facts_in("@lf/k", &module_with_files(files, make)).err().unwrap();
        assert_eq!(
            refused(r#"{ "report": { "path": "fixtures/report.txt", "contentType": "text/plain" } }"#, |_| ()),
            "lf.kit.files.report.path is \"fixtures/report.txt\", which is no file in the module's folder"
        );
        assert!(refused(r#"{ "report": { "path": "../report.txt", "contentType": "text/plain" } }"#, |_| ()).starts_with("lf.kit.files.report.path is \"../report.txt\"; name a file inside the module's own folder"));
        assert!(refused(r#"{ "report": { "path": "/etc/hosts", "contentType": "text/plain" } }"#, |_| ()).starts_with("lf.kit.files.report.path is \"/etc/hosts\"; name a file inside"));
        #[cfg(unix)]
        {
            let outside = std::env::temp_dir().join(format!("lf-kit-outside-{}", uuid::Uuid::new_v4()));
            std::fs::write(&outside, "x").unwrap();
            let link = outside.display().to_string();
            let dir = module_with_files(r#"{ "report": { "path": "link.txt", "contentType": "text/plain" } }"#, |dir| std::os::unix::fs::symlink(&link, dir.join("link.txt")).unwrap());
            let error = facts_in("@lf/k", &dir).err().unwrap();
            let _ = std::fs::remove_file(&outside);
            assert!(error.starts_with("lf.kit.files.report.path is \"link.txt\", a link that leaves the module's folder"), "{error}");
        }
        let error = refused(r#"{ "big": { "path": "big.bin", "contentType": "application/octet-stream" } }"#, |dir| {
            std::fs::File::create(dir.join("big.bin")).unwrap().set_len(module_component::FILE_BYTES + 1).unwrap();
        });
        assert_eq!(error, format!("lf.kit.files.big.path is \"big.bin\", {} bytes, over the limit of {} bytes for one file", module_component::FILE_BYTES + 1, module_component::FILE_BYTES));
        assert_eq!(refused("[]", |_| ()), "lf.kit.files must be an object of names and their files");
        assert_eq!(refused(r#"{ "a": { "path": "a.txt" } }"#, |_| ()), "lf.kit.files.a.contentType is required");
    }

    #[test]
    fn a_calls_folder_outside_the_module_is_refused_by_name() {
        let dir = folder_with(r#"{ "name": "@acme/words", "lf": { "kit": { "calls": "../elsewhere" } } }"#);
        assert!(facts_in("@acme/words", &dir).err().unwrap().starts_with("lf.kit.calls is \"../elsewhere\""));
    }

    #[test]
    fn an_unknown_kit_key_is_refused_by_name() {
        let dir = folder_with(r#"{ "name": "@lf/x", "lf": { "kit": { "fakes": [] } } }"#);
        let error = facts_in("@lf/x", &dir).err().unwrap();
        assert!(error.contains("lf.kit has \"fakes\", which the kit does not read"), "{error}");
    }

    #[test]
    fn a_checksum_that_is_not_64_hex_is_refused() {
        let dir = folder_with(&FULL.replace(&"0".repeat(64), "abc"));
        let error = facts_in("@lf/kit-fixture", &dir).err().unwrap();
        assert!(error.contains("description.sha256"), "{error}");
    }

    #[test]
    fn a_pattern_matches_by_method_and_path_ending() {
        let pattern = RequestPattern { method: "POST".into(), path: "/records/{id}/query".into() };
        assert!(pattern.matches("post", "/v2/records/7/query"));
        assert!(!pattern.matches("GET", "/v2/records/7/query"));
        assert!(!pattern.matches("POST", "/v2/records/7/query/more"));
    }

    #[test]
    fn an_only_reads_pattern_with_no_fixed_word_is_refused_by_name() {
        for path in ["/", "", "{x}", "/{a}/{b}/"] {
            let dir = folder_with(&FULL.replace("/v2/objects/{object}/records/query", path));
            let error = facts_in("@lf/kit-fixture", &dir).err().unwrap_or_else(|| panic!("the path {path:?} was taken"));
            assert!(error.contains(&format!("lf.kit.onlyReads has the path \"{path}\", which names no fixed word, so it would match every POST request")), "{error}");
        }
        let dir = folder_with(&FULL.replace("/v2/objects/{object}/records/query", "{object}/query"));
        assert!(facts_in("@lf/kit-fixture", &dir).is_ok());
    }

    #[test]
    fn a_slow_down_status_the_proxy_could_not_send_is_refused_by_name() {
        for status in ["99", "200", "399", "600", "1000"] {
            let dir = folder_with(&FULL.replace(r#""status": 429"#, &format!(r#""status": {status}"#)));
            let error = facts_in("@lf/kit-fixture", &dir).err().unwrap();
            assert!(error.contains("lf.kit.slowDown.status"), "{error}");
        }
    }

    #[test]
    fn a_writes_folder_outside_the_module_is_refused_by_name() {
        for folder in ["/etc", "../other-module/kit-writes", "kit/../../x"] {
            let dir = folder_with(&FULL.replace(r#""writes": "kit-writes""#, &format!(r#""writes": "{folder}""#)));
            let error = facts_in("@lf/kit-fixture", &dir).err().unwrap_or_else(|| panic!("{folder} was taken"));
            assert!(error.contains(&format!("lf.kit.writes is \"{folder}\"")), "{error}");
        }
        let dir = folder_with(&FULL.replace(r#""writes": "kit-writes""#, r#""writes": "kit/writes""#));
        assert_eq!(facts_in("@lf/kit-fixture", &dir).unwrap().writes, dir.join("kit/writes"));
    }

    #[test]
    fn a_slow_down_wait_the_proxy_could_not_keep_is_refused_by_name() {
        for wait in ["-1", "1e30", "300.5"] {
            let dir = folder_with(&FULL.replace(r#""waitSeconds": 30"#, &format!(r#""waitSeconds": {wait}"#)));
            let error = facts_in("@lf/kit-fixture", &dir).err().unwrap_or_else(|| panic!("the wait {wait} was taken"));
            assert!(error.contains("lf.kit.slowDown.waitSeconds is") && error.contains("from 0 to 300"), "{error}");
        }
        for wait in ["0", "300", "0.5"] {
            let dir = folder_with(&FULL.replace(r#""waitSeconds": 30"#, &format!(r#""waitSeconds": {wait}"#)));
            assert!(facts_in("@lf/kit-fixture", &dir).is_ok(), "the wait {wait} was refused");
        }
    }

    /// A module folder with `kit-writes/reply.mvt`, `kit-deliveries/reply.json`, and `deliveries` as its `lf.kit.deliveries`.
    fn delivering(deliveries: &str) -> Folder {
        let dir = folder_with(&format!(r#"{{ "name": "@lf/x", "lf": {{ "kit": {{ "fake": ["true"], "credential": {{ "answers": [] }}, "deliveries": {deliveries} }} }} }}"#));
        std::fs::create_dir_all(dir.join("kit-writes")).unwrap();
        std::fs::write(dir.join("kit-writes/reply.mvt"), "// reply\n").unwrap();
        std::fs::create_dir_all(dir.join("kit-deliveries")).unwrap();
        std::fs::write(dir.join("kit-deliveries/reply.json"), "{}").unwrap();
        dir
    }

    const REPLY: &str = r#"{ "webhookSecret": "kit-secret", "programs": { "reply": { "body": "kit-deliveries/reply.json", "headers": { "x-signature": "sha256=ab" } } } }"#;

    #[test]
    fn a_declared_delivery_is_read_with_its_body_file_and_headers() {
        let dir = delivering(REPLY);
        let facts = facts_in("@lf/x", &dir).unwrap();
        assert_eq!(
            facts.deliveries,
            Deliveries {
                webhook_secret: Some("kit-secret".into()),
                programs: vec![DeclaredDelivery { program: "reply".into(), body: dir.join("kit-deliveries/reply.json"), headers: vec![("x-signature".into(), "sha256=ab".into())] }],
            }
        );
        assert!(facts.deliveries.of("reply").is_some() && facts.deliveries.of("react").is_none());
        let none = folder_with(r#"{ "name": "@lf/x", "lf": { "kit": { "fake": ["true"], "credential": { "answers": [] } } } }"#);
        assert_eq!(facts_in("@lf/x", &none).unwrap().deliveries, Deliveries::default());
    }

    #[test]
    fn a_delivery_for_a_program_that_does_not_exist_is_refused_by_name() {
        let dir = delivering(&REPLY.replace(r#""reply": {"#, r#""rely": {"#));
        let error = facts_in("@lf/x", &dir).err().unwrap();
        assert_eq!(error, format!("lf.kit.deliveries.programs.rely names no program: there is no rely.mvt in {}", dir.join("kit-writes").display()));
    }

    #[test]
    fn a_delivery_whose_body_file_is_missing_is_refused_by_name() {
        let dir = delivering(&REPLY.replace("kit-deliveries/reply.json", "kit-deliveries/missing.json"));
        assert_eq!(facts_in("@lf/x", &dir).err().unwrap(), "lf.kit.deliveries.programs.reply.body is \"kit-deliveries/missing.json\", which is no file in the module's folder");
        let dir = delivering(&REPLY.replace("kit-deliveries/reply.json", "../reply.json"));
        assert!(facts_in("@lf/x", &dir).err().unwrap().starts_with("lf.kit.deliveries.programs.reply.body is \"../reply.json\""));
    }

    #[test]
    fn a_delivery_header_that_is_not_text_is_refused_by_name() {
        let dir = delivering(&REPLY.replace(r#""sha256=ab""#, "7"));
        assert_eq!(facts_in("@lf/x", &dir).err().unwrap(), "lf.kit.deliveries.programs.reply.headers.x-signature must be text");
        let dir = delivering(&REPLY.replace(r#""x-signature""#, r#""x signature""#));
        assert_eq!(facts_in("@lf/x", &dir).err().unwrap(), "lf.kit.deliveries.programs.reply.headers has \"x signature\", which is not a valid HTTP header");
    }

    #[test]
    fn a_delivery_without_the_secret_its_signature_is_computed_with_is_refused_by_name() {
        let dir = delivering(&REPLY.replace(r#""webhookSecret": "kit-secret", "#, ""));
        assert_eq!(facts_in("@lf/x", &dir).err().unwrap(), "lf.kit.deliveries.webhookSecret is required: the secret the kit connects the module with, which each declared signature is computed with");
    }

    #[test]
    fn a_slow_down_header_that_is_not_valid_http_is_refused_by_name() {
        let dir = folder_with(&FULL.replace(r#""Retry-After": "{seconds}""#, r#""Bad Header": "1""#));
        let error = facts_in("@lf/kit-fixture", &dir).err().unwrap();
        assert!(error.contains("lf.kit.slowDown.headers") && error.contains("Bad Header"), "{error}");
        let dir = folder_with(&FULL.replace(r#""Retry-After": "{seconds}""#, r#""Retry-After": "a\nb""#));
        let error = facts_in("@lf/kit-fixture", &dir).err().unwrap();
        assert!(error.contains("lf.kit.slowDown.headers") && error.contains("Retry-After"), "{error}");
    }
}
