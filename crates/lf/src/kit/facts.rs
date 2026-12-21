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
    /// `lf.kit.deliveries`: the write programs a delivery starts, and the secret the kit's install is connected with.
    pub deliveries: Deliveries,
    /// `lf.kit.stateWrites`: the write programs whose write lands in the module's state, not at the vendor.
    pub state_writes: Vec<String>,
    /// `lf.kit.kindByBody`: what a request is, told by its JSON body, for a vendor whose every request is one POST to one path.
    pub kind_by_body: Vec<BodyMatch>,
    /// `lf.kit.where`: the record types the kit's read programs read only with a filter, for a read that answers only what its WHERE names.
    pub filters: Vec<ReadFilter>,
    /// `lf.kit.neverPages`: the record types of collections whose list the vendor never pages, which the kit does not judge for a second page.
    pub never_pages: Vec<String>,
    /// `lf.role`: the role the module fills, which the kit calls by the role's methods instead of running programs.
    pub role: Option<crate::core::Slot>,
    /// `lf.kit.models`: what the kit's models role answers a judge, in order, then the last again.
    // Read and checked with the block; the judge's own cases, which a later task builds, are what answer with it.
    #[allow(dead_code)]
    pub models: Vec<StandInAnswer>,
}

/// One entry of `lf.kit.models`: the text a models call answers, or the data a call that asked for a schema answers.
#[derive(Debug, Clone, PartialEq)]
pub enum StandInAnswer {
    Text(String),
    Data(Value),
}

/// The fields of `lf.kit` that a module filling a role has no use for, each with why: the kit calls a role's methods itself.
const NOT_FOR_A_ROLE: &[(&str, &str)] = &[
    ("credential", "a role module takes no credential; give its key in lf.kit.settings"),
    ("oauth", "a role module takes no credential to sign in with"),
    ("writes", "the kit runs no program against a role module; it calls the role's methods"),
    ("calls", "the kit runs no program against a role module; it calls the role's methods"),
    ("deliveries", "a role module receives no delivery"),
    ("stateWrites", "the kit runs no program against a role module, so none writes its state"),
    ("state", "the kit seeds no module state for a role module"),
    ("connectWith", "no program connects a role module"),
    ("where", "the kit reads no list from a role module"),
    ("neverPages", "the kit reads no list from a role module"),
];

/// Whether the kit starts a fake vendor for a module that fills `role`; None for a role the kit does not test.
pub fn role_reaches_a_vendor(role: crate::core::Slot) -> Option<bool> {
    use crate::core::Slot;
    match role {
        Slot::Models | Slot::Ocr | Slot::Files => Some(true),
        Slot::Judge | Slot::Limiter => Some(false),
        Slot::Store | Slot::Browser | Slot::Wake | Slot::Secrets | Slot::Movements => None,
    }
}

/// What a role module's block may declare, before anything is read from it.
fn role_block_checked(role: crate::core::Slot, kit: &Map<String, Value>) -> Result<(), String> {
    if let Some((key, why)) = NOT_FOR_A_ROLE.iter().find(|(key, _)| kit.contains_key(*key)) {
        return Err(format!("lf.kit.{key} has no meaning for a module that fills a role: {why}"));
    }
    let role_name = role.name();
    let declares_fake = kit.get("fake").is_some();
    match role_reaches_a_vendor(role) {
        None => Err(format!("the kit does not test a module that fills the {role_name} role")),
        Some(true) if !declares_fake => Err(format!("lf.kit.fake is required for a module that fills the {role_name} role: the command line that starts the fake vendor server its calls are sent to")),
        Some(false) if declares_fake => Err(format!("lf.kit.fake has no meaning for a module that fills the {role_name} role: {}", no_vendor_why(role))),
        Some(_) => Ok(()),
    }
}

fn no_vendor_why(role: crate::core::Slot) -> &'static str {
    match role {
        crate::core::Slot::Limiter => "a limiter reaches no vendor; it keeps its count in a database",
        _ => "a judge reaches no vendor; it asks the host's models role",
    }
}

/// `lf.kit.models`: `[{ "text": "…" } | { "data": … }]`, read only for a judge.
fn stand_in_answers(value: Option<&Value>, role: Option<crate::core::Slot>) -> Result<Vec<StandInAnswer>, String> {
    const SHAPE: &str = "lf.kit.models must be a list of answers, each { \"text\": \"…\" } or { \"data\": … }";
    let Some(value) = value else { return Ok(Vec::new()) };
    if role != Some(crate::core::Slot::Judge) {
        return Err("lf.kit.models is read only for a module that fills the judge role: it is what the kit's models role answers the judge".into());
    }
    let Value::Array(entries) = value else { return Err(SHAPE.into()) };
    entries
        .iter()
        .enumerate()
        .map(|(at, entry)| match entry.as_object().map(|entry| entry.iter().collect::<Vec<_>>()).as_deref() {
            Some([(key, Value::String(text))]) if key.as_str() == "text" => Ok(StandInAnswer::Text(text.clone())),
            Some([(key, data)]) if key.as_str() == "data" => Ok(StandInAnswer::Data((*data).clone())),
            _ => Err(format!("lf.kit.models[{at}] must be {{ \"text\": \"…\" }} or {{ \"data\": … }}")),
        })
        .collect()
}

/// One entry of `lf.kit.where`: a record type, and the fields and values every walk onto it is narrowed by.
#[derive(Debug, Clone, PartialEq)]
pub struct ReadFilter {
    pub type_name: String,
    pub fields: Vec<(String, Value)>,
}

/// What a request is to the kit's judges: a write, a read, or neither (a handshake, or a listing the run should not judge).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RequestKind {
    Write,
    Read,
    Neither,
}

/// One entry of `lf.kit.kindByBody`: members of a request's JSON body, each named by its path (`params.name`), and the value each must hold.
#[derive(Debug, Clone, PartialEq)]
pub struct BodyMatch {
    pub fields: Vec<(String, Value)>,
    pub kind: RequestKind,
}

/// The kind the first entry that takes `body` declares. A body that is not JSON is taken by none.
pub fn kind_by_body(matches: &[BodyMatch], body: &[u8]) -> Option<RequestKind> {
    if matches.is_empty() {
        return None;
    }
    let json: Value = serde_json::from_slice(body).ok()?;
    let holds = |path: &str, want: &Value| path.split('.').try_fold(&json, |at, member| at.get(member)) == Some(want);
    matches.iter().find(|entry| entry.fields.iter().all(|(path, want)| holds(path, want))).map(|entry| entry.kind)
}

#[derive(Debug, Default, PartialEq)]
pub struct Deliveries {
    /// What the kit's project connects the module with (`connect --webhook-secret`): the secret a declared signature is computed with.
    pub webhook_secret: Option<String>,
    pub programs: Vec<DeclaredDelivery>,
    /// `lf.kit.deliveries.refused`: deliveries the module is expected to refuse, each by its own name.
    pub refused: Vec<RefusedDelivery>,
}

impl Deliveries {
    pub fn of(&self, program: &str) -> Option<&DeclaredDelivery> {
        self.programs.iter().find(|delivery| delivery.program == program)
    }
}

/// A delivery as the vendor would send it, which starts one write program.
#[derive(Debug, PartialEq)]
pub struct DeclaredDelivery {
    pub program: String,
    pub content: Content,
    /// `doorReads`: the module's door reads the vendor before it takes the delivery (Resend's carries only an id), so it can answer a server error when the vendor fails.
    pub door_reads: bool,
}

/// What a delivery sends: committed in the module's folder, or made by the module's fake at the moment it is sent.
#[derive(Debug, PartialEq)]
pub enum Content {
    /// Its body, sent byte for byte, and its headers.
    Committed { body: PathBuf, headers: Vec<(String, String)> },
    /// `fakeMakes`: the name the fake makes it by (`POST /lf-kit/deliveries/<name>`), for a delivery that must carry the current time or the address the module is lent.
    FakeMakes(String),
}

/// A delivery the module must refuse: it starts no run, and nothing reaches the fake but what `may_reach` allows.
#[derive(Debug, PartialEq)]
pub struct RefusedDelivery {
    pub name: String,
    pub content: Content,
    pub may_reach: Vec<RequestPattern>,
    /// The code the door refuses it with (`run --webhook --json` prints it beside the status): another 4xx, such as a payload no listen takes, is not a refusal of the signature.
    pub expect: String,
}

/// What a refusal's code is unless the declaration names another.
pub const REFUSED_FOR_SIGNATURE: &str = "signature_invalid";

#[derive(Debug, PartialEq)]
pub struct CredentialFacts {
    pub answers: Vec<String>,
    pub declared: Option<String>,
}

/// Written at the start of a credential answer, it stands for the address the module is told its vendor is at: the kit's proxy, with the fake's path.
/// The kit calls that address `baseUrl` already (the delivery a fake makes is asked for with it), so the slot takes its name.
pub const BASE_URL_SLOT: &str = "{baseUrl}";

impl CredentialFacts {
    /// The answers as the kit types them, each `{baseUrl}` replaced with `base_url`.
    pub fn answers_at(&self, base_url: &str) -> Vec<String> {
        self.answers.iter().map(|answer| match answer.strip_prefix(BASE_URL_SLOT) {
            Some(path) => format!("{}{path}", base_url.trim_end_matches('/')),
            None => answer.clone(),
        }).collect()
    }

    /// The answers that hold `{baseUrl}`, by their index in the list.
    pub fn pointed_at_the_fake(&self) -> Vec<(usize, &str)> {
        self.answers.iter().enumerate().filter(|(_, answer)| answer.starts_with(BASE_URL_SLOT)).map(|(at, answer)| (at, answer.as_str())).collect()
    }
}

/// `{baseUrl}` begins an answer, and only a path may follow it: the slot is the whole address up to there.
fn base_url_slot_checked(answers: &[String], fake: bool) -> Result<(), String> {
    for (at, answer) in answers.iter().enumerate() {
        let Some(found) = answer.find(BASE_URL_SLOT) else { continue };
        let rest = &answer[found + BASE_URL_SLOT.len()..];
        if found != 0 || !(rest.is_empty() || rest.starts_with('/')) {
            return Err(format!("lf.kit.credential.answers[{at}] is \"{answer}\": {BASE_URL_SLOT} begins an answer, and only a path that starts with / may follow it"));
        }
        if !fake {
            return Err(format!("lf.kit.credential.answers[{at}] is \"{answer}\": {BASE_URL_SLOT} stands for the address of the fake the kit starts, and the module declares no fake (lf.kit.fake); declare one, or type the address"));
        }
    }
    Ok(())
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

const KIT_KEYS: &[&str] = &["fake", "credential", "oauth", "writes", "calls", "description", "repeatHeader", "onlyReads", "slowDown", "connectWith", "settings", "state", "deliveries", "stateWrites", "kindByBody", "where", "neverPages", "models"];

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
    let role = match lf.and_then(|lf| lf.get("role")) {
        None => None,
        Some(word) => Some(word.as_str().and_then(crate::core::Slot::of).ok_or_else(|| format!("lf.role is {word}, which is not a role"))?),
    };
    if let Some(role) = role {
        role_block_checked(role, kit)?;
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
    if fake.is_some() && credential.is_none() && role.is_none() {
        return Err("lf.kit.credential is required: { \"answers\": [...] }".into());
    }
    if let Some(credential) = &credential {
        base_url_slot_checked(&credential.answers, fake.is_some())?;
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
    let only_reads = patterns(kit.get("onlyReads"), "lf.kit.onlyReads")?;
    let kind_by_body = body_matches(kit.get("kindByBody"))?;
    let filters = read_filters(kit.get("where"))?;
    let never_pages = never_paging(kit.get("neverPages"))?;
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
    if role.is_some() && settings.iter().any(|(name, _)| name == crate::externals::BASE_URL_OVERRIDE_FIELD) {
        return Err(format!("lf.kit.settings gives {0}: the kit gives a module that fills a role the address of its fake in {0} itself; take it out", crate::externals::BASE_URL_OVERRIDE_FIELD));
    }
    let models = stand_in_answers(kit.get("models"), role)?;

    let state = match kit.get("state") {
        None => Vec::new(),
        Some(Value::Object(map)) => map.iter().map(|(key, value)| (key.clone(), value.clone())).collect(),
        Some(_) => return Err("lf.kit.state must be an object of keys and their JSON values".into()),
    };

    let writes = folder.join(inside_the_module("writes", text_of(kit.get("writes"), "lf.kit.writes")?.unwrap_or_else(|| "kit-writes".into()))?);
    let deliveries = deliveries_of(kit.get("deliveries"), &Places { folder, writes: &writes })?;
    let state_writes = strings(kit.get("stateWrites"), "lf.kit.stateWrites")?.unwrap_or_default();
    if let Some(missing) = state_writes.iter().find(|program| !writes.join(format!("{program}.mvt")).is_file()) {
        return Err(format!("lf.kit.stateWrites names {missing}, which is no program: there is no {missing}.mvt in {}", writes.display()));
    }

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
        deliveries,
        state_writes,
        kind_by_body,
        filters,
        never_pages,
        role,
        models,
    })
}

/// `lf.kit.neverPages`: `["<record type>"]`, keyed by type as `where` is. Held against the read plan once it is known.
fn never_paging(value: Option<&Value>) -> Result<Vec<String>, String> {
    const SHAPE: &str = "lf.kit.neverPages must be a list of record types, such as [\"Issue\"]: each the record type of a collection whose list the vendor never pages";
    match value {
        None => Ok(Vec::new()),
        Some(Value::Array(types)) => types.iter().map(|type_name| type_name.as_str().filter(|name| !name.is_empty()).map(String::from).ok_or(SHAPE.to_string())).collect(),
        Some(_) => Err(SHAPE.into()),
    }
}

/// `lf.kit.where`: `{ "<record type>": { "<field>": <text, number, true or false> } }`. Keyed by type, not written as WHERE text, because the
/// kit decides which walks its read programs take and puts the filter on every one that lands on the type.
fn read_filters(value: Option<&Value>) -> Result<Vec<ReadFilter>, String> {
    let types = match value {
        None => return Ok(Vec::new()),
        Some(Value::Object(types)) => types,
        Some(_) => return Err("lf.kit.where must be an object: { \"<record type>\": { \"<field>\": <value> } }".into()),
    };
    types
        .iter()
        .map(|(type_name, fields)| {
            let at = format!("lf.kit.where.{type_name}");
            let fields = match fields {
                Value::Object(fields) if !fields.is_empty() => fields,
                _ => return Err(format!("{at} must be an object naming at least one field and the value the read asks for, such as {{ \"Cell\": \"A1\" }}")),
            };
            let fields = fields
                .iter()
                .map(|(field, value)| match value {
                    Value::String(_) | Value::Number(_) | Value::Bool(_) => Ok((field.clone(), value.clone())),
                    _ => Err(format!("{at}.{field} must be text, a number, true or false: the read asks for records whose field equals it")),
                })
                .collect::<Result<_, String>>()?;
            Ok(ReadFilter { type_name: type_name.clone(), fields })
        })
        .collect()
}

/// `lf.kit.kindByBody`: `[{ "match": { "<member path>": <value> }, "kind": "write" | "read" | "neither" }]`, the first entry that takes a request deciding.
fn body_matches(value: Option<&Value>) -> Result<Vec<BodyMatch>, String> {
    let entries = match value {
        None => return Ok(Vec::new()),
        Some(Value::Array(entries)) => entries,
        Some(_) => return Err("lf.kit.kindByBody must be a list of { \"match\": { \"<member>\": <value> }, \"kind\": \"write\" | \"read\" | \"neither\" }".into()),
    };
    entries
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let at = format!("lf.kit.kindByBody[{index}]");
            let entry = entry.as_object().ok_or_else(|| format!("{at} is not an object: give {{ \"match\": {{ \"<member>\": <value> }}, \"kind\": \"write\" | \"read\" | \"neither\" }}"))?;
            if let Some(unknown) = entry.keys().find(|key| !["match", "kind"].contains(&key.as_str())) {
                return Err(format!("{at} has \"{unknown}\", which the kit does not read (it reads: match, kind)"));
            }
            let kind = match entry.get("kind").and_then(Value::as_str) {
                Some("write") => RequestKind::Write,
                Some("read") => RequestKind::Read,
                Some("neither") => RequestKind::Neither,
                _ => return Err(format!("{at}.kind must be \"write\", \"read\" or \"neither\"")),
            };
            let fields = match entry.get("match") {
                Some(Value::Object(fields)) if !fields.is_empty() => fields,
                _ => return Err(format!("{at}.match must be an object naming at least one member of the request's JSON body, such as {{ \"method\": \"tools/call\" }}")),
            };
            let fields = fields
                .iter()
                .map(|(path, want)| {
                    if path.split('.').any(str::is_empty) {
                        return Err(format!("{at}.match has \"{path}\", which is no member's path: name members joined by ., such as params.name"));
                    }
                    if want.is_object() || want.is_array() {
                        return Err(format!("{at}.match.{path} must be text, a number, true, false or null: a member is matched by its value"));
                    }
                    Ok((path.clone(), want.clone()))
                })
                .collect::<Result<_, String>>()?;
            Ok(BodyMatch { fields, kind })
        })
        .collect()
}

/// `[{ "method": ..., "path": ... }]`, as `lf.kit.onlyReads` and a refused delivery's `mayReach` list requests.
fn patterns(value: Option<&Value>, at: &str) -> Result<Vec<RequestPattern>, String> {
    match value {
        None => Ok(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| {
                let item = item.as_object().ok_or_else(|| format!("{at} must list {{ method, path }} objects"))?;
                let pattern = RequestPattern { method: required_text(item, "method", at)?, path: required_text(item, "path", at)? };
                // A pattern matches by the path's ending, so one with no fixed word would match every request of its method.
                if !pattern.path.split('/').any(|segment| !segment.is_empty() && !(segment.starts_with('{') && segment.ends_with('}'))) {
                    return Err(format!("{at} has the path \"{}\", which names no fixed word, so it would match every {} request; name at least one word of the path", pattern.path, pattern.method.to_uppercase()));
                }
                Ok(pattern)
            })
            .collect(),
        Some(_) => Err(format!("{at} must be a list")),
    }
}

/// The module's folder and its write programs' folder, which a declared delivery's files are read from.
struct Places<'a> {
    folder: &'a Path,
    writes: &'a Path,
}

/// `lf.kit.deliveries`: `{ "webhookSecret": "...", "programs": { "<program>": <content> }, "refused": { "<name>": <content and "mayReach"> } }`,
/// where a content is `{ "body": "<file>", "headers": { "<name>": "<value>" } }` or `{ "fakeMakes": "<name>" }`.
fn deliveries_of(value: Option<&Value>, places: &Places<'_>) -> Result<Deliveries, String> {
    let Some(deliveries) = object(value, "lf.kit.deliveries")? else { return Ok(Deliveries::default()) };
    if let Some(unknown) = deliveries.keys().find(|key| !["webhookSecret", "programs", "refused"].contains(&key.as_str())) {
        return Err(format!("lf.kit.deliveries has \"{unknown}\", which the kit does not read (it reads: webhookSecret, programs, refused)"));
    }
    let programs = object(deliveries.get("programs"), "lf.kit.deliveries.programs")?;
    let refused = object(deliveries.get("refused"), "lf.kit.deliveries.refused")?;
    if programs.is_none() && refused.is_none() {
        return Err("lf.kit.deliveries.programs is required: { \"<program>\": { \"body\": \"<file>\", \"headers\": { \"<name>\": \"<value>\" } } }, or { \"<program>\": { \"fakeMakes\": \"<name>\" } }".into());
    }
    let programs = programs.into_iter().flatten().map(|(program, delivery)| delivery_of(program, delivery, places)).collect::<Result<Vec<_>, String>>()?;
    let refused = refused.into_iter().flatten().map(|(name, delivery)| refused_of(name, delivery, places)).collect::<Result<Vec<_>, String>>()?;
    // Without it `connect` makes a random secret, which no committed signature could match.
    let webhook_secret = text_of(deliveries.get("webhookSecret"), "lf.kit.deliveries.webhookSecret")?
        .ok_or("lf.kit.deliveries.webhookSecret is required: the secret the kit connects the module with, which each declared signature is computed with")?;
    Ok(Deliveries { webhook_secret: Some(webhook_secret), programs, refused })
}

fn delivery_of(program: &str, value: &Value, places: &Places<'_>) -> Result<DeclaredDelivery, String> {
    let at = format!("lf.kit.deliveries.programs.{program}");
    let delivery = value.as_object().ok_or_else(|| format!("{at} must be an object"))?;
    if !places.writes.join(format!("{program}.mvt")).is_file() {
        return Err(format!("{at} names no program: there is no {program}.mvt in {}", places.writes.display()));
    }
    if let Some(unknown) = delivery.keys().find(|key| !["body", "headers", "fakeMakes", "doorReads"].contains(&key.as_str())) {
        return Err(format!("{at} has \"{unknown}\", which the kit does not read (it reads: body, headers, fakeMakes, doorReads)"));
    }
    let door_reads = match delivery.get("doorReads") {
        None => false,
        Some(Value::Bool(reads)) => *reads,
        Some(_) => return Err(format!("{at}.doorReads must be true or false")),
    };
    Ok(DeclaredDelivery { program: program.to_string(), content: content_of(delivery, &at, places)?, door_reads })
}

fn refused_of(name: &str, value: &Value, places: &Places<'_>) -> Result<RefusedDelivery, String> {
    let at = format!("lf.kit.deliveries.refused.{name}");
    let delivery = value.as_object().ok_or_else(|| format!("{at} must be an object"))?;
    if let Some(unknown) = delivery.keys().find(|key| !["body", "headers", "fakeMakes", "mayReach", "expect"].contains(&key.as_str())) {
        return Err(format!("{at} has \"{unknown}\", which the kit does not read (it reads: body, headers, fakeMakes, mayReach, expect)"));
    }
    let expect = text_of(delivery.get("expect"), &format!("{at}.expect"))?.unwrap_or_else(|| REFUSED_FOR_SIGNATURE.to_string());
    Ok(RefusedDelivery { name: name.to_string(), content: content_of(delivery, &at, places)?, may_reach: patterns(delivery.get("mayReach"), &format!("{at}.mayReach"))?, expect })
}

/// A committed body and its headers, or the name the fake makes the delivery by: one or the other.
fn content_of(delivery: &Map<String, Value>, at: &str, places: &Places<'_>) -> Result<Content, String> {
    if let Some(name) = text_of(delivery.get("fakeMakes"), &format!("{at}.fakeMakes"))? {
        if delivery.contains_key("body") || delivery.contains_key("headers") {
            return Err(format!("{at} has fakeMakes and a body or headers: the fake makes the whole delivery, so give one or the other"));
        }
        // The name goes into the path the kit asks the fake on.
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
            return Err(format!("{at}.fakeMakes is \"{name}\"; name it with letters, digits, _ and - only"));
        }
        return Ok(Content::FakeMakes(name));
    }
    let body = inside_the_module(&format!("{}.body", at.trim_start_matches("lf.kit.")), required_text(delivery, "body", at)?)?;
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
    Ok(Content::Committed { body: path, headers })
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

    /// A module that fills `role`, its `lf.kit` the object `kit`.
    fn role_module(role: &str, kit: &str) -> Folder {
        folder_with(&format!(r#"{{ "name": "@acme/echo", "lf": {{ "name": "@acme/echo", "role": "{role}", "component": "echo.wasm", "kit": {kit} }} }}"#))
    }

    const ROLE_FAKE: &str = r#""fake": ["node", "fake.js"]"#;

    #[test]
    fn a_role_module_s_block_refuses_a_credential_by_name() {
        let dir = role_module("models", &format!(r#"{{ {ROLE_FAKE}, "credential": {{ "answers": ["k"] }} }}"#));
        assert_eq!(facts_in("@acme/echo", &dir).err().unwrap(), "lf.kit.credential has no meaning for a module that fills a role: a role module takes no credential; give its key in lf.kit.settings");
        for (key, value) in [("oauth", "{}"), ("writes", "\"kit-writes\""), ("calls", "\"kit-calls\""), ("deliveries", "{}"), ("stateWrites", "[]"), ("state", "{}"), ("connectWith", "\"x\""), ("where", "{}"), ("neverPages", "[]")] {
            let dir = role_module("models", &format!(r#"{{ {ROLE_FAKE}, "{key}": {value} }}"#));
            let refused = facts_in("@acme/echo", &dir).err().unwrap();
            assert!(refused.starts_with(&format!("lf.kit.{key} has no meaning for a module that fills a role: ")), "{refused}");
        }
        let taken = role_module("models", &format!(r#"{{ {ROLE_FAKE}, "settings": {{ "api_key": "kit-test-key-not-real" }}, "onlyReads": [{{ "method": "POST", "path": "/v1/messages" }}] }}"#));
        let facts = facts_in("@acme/echo", &taken).unwrap();
        assert_eq!(facts.role, Some(crate::core::Slot::Models));
        assert_eq!(facts.credential, None);
        assert_eq!(facts.settings, vec![("api_key".to_string(), "kit-test-key-not-real".to_string())]);
    }

    #[test]
    fn a_role_module_s_block_refuses_base_url_override_by_name() {
        let dir = role_module("models", &format!(r#"{{ {ROLE_FAKE}, "settings": {{ "api_key": "k", "base_url_override": "http://127.0.0.1:1/v1" }} }}"#));
        assert_eq!(
            facts_in("@acme/echo", &dir).err().unwrap(),
            "lf.kit.settings gives base_url_override: the kit gives a module that fills a role the address of its fake in base_url_override itself; take it out"
        );
    }

    #[test]
    fn a_role_module_s_fake_is_required_where_it_reaches_a_vendor_and_refused_where_it_does_not() {
        for role in ["models", "ocr", "files"] {
            assert_eq!(
                facts_in("@acme/echo", &role_module(role, "{}")).err().unwrap(),
                format!("lf.kit.fake is required for a module that fills the {role} role: the command line that starts the fake vendor server its calls are sent to")
            );
        }
        assert_eq!(facts_in("@acme/echo", &role_module("judge", &format!("{{ {ROLE_FAKE} }}"))).err().unwrap(), "lf.kit.fake has no meaning for a module that fills the judge role: a judge reaches no vendor; it asks the host's models role");
        assert_eq!(facts_in("@acme/echo", &role_module("limiter", &format!("{{ {ROLE_FAKE} }}"))).err().unwrap(), "lf.kit.fake has no meaning for a module that fills the limiter role: a limiter reaches no vendor; it keeps its count in a database");
        let limiter = facts_in("@acme/echo", &role_module("limiter", "{}")).unwrap();
        assert_eq!((limiter.role, limiter.fake), (Some(crate::core::Slot::Limiter), None));
    }

    #[test]
    fn lf_kit_models_is_read_for_a_judge_only() {
        let judge = role_module("judge", r#"{ "models": [{ "text": "{\"match_index\": 1}" }, { "data": { "index": 0 } }] }"#);
        assert_eq!(facts_in("@acme/echo", &judge).unwrap().models, vec![StandInAnswer::Text("{\"match_index\": 1}".into()), StandInAnswer::Data(serde_json::json!({ "index": 0 }))]);
        let models = role_module("models", &format!(r#"{{ {ROLE_FAKE}, "models": [] }}"#));
        assert_eq!(facts_in("@acme/echo", &models).err().unwrap(), "lf.kit.models is read only for a module that fills the judge role: it is what the kit's models role answers the judge");
        let adapter = folder_with(r#"{ "lf": { "kit": { "fake": ["true"], "credential": { "answers": [] }, "models": [] } } }"#);
        assert_eq!(facts_in("@acme/x", &adapter).err().unwrap(), "lf.kit.models is read only for a module that fills the judge role: it is what the kit's models role answers the judge");
        let both = role_module("judge", r#"{ "models": [{ "text": "a", "data": 1 }] }"#);
        assert_eq!(facts_in("@acme/echo", &both).err().unwrap(), "lf.kit.models[0] must be { \"text\": \"…\" } or { \"data\": … }");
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

    #[test]
    fn kit_files_is_refused_by_name_like_any_fact_the_kit_does_not_read() {
        let dir = folder_with(r#"{ "name": "@lf/k", "lf": { "kit": { "files": { "report": { "path": "fixtures/report.txt", "contentType": "text/plain" } } } } }"#);
        let said = facts_in("@lf/k", &dir).err().unwrap();
        assert!(said.starts_with("lf.kit has \"files\", which the kit does not read (it reads: "), "{said}");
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
                programs: vec![DeclaredDelivery { program: "reply".into(), content: Content::Committed { body: dir.join("kit-deliveries/reply.json"), headers: vec![("x-signature".into(), "sha256=ab".into())] }, door_reads: false }],
                refused: vec![],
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
    fn a_delivery_the_fake_makes_is_read_by_its_name_and_never_beside_a_body() {
        let dir = delivering(r#"{ "webhookSecret": "kit-secret", "programs": { "reply": { "fakeMakes": "signed_reply" } } }"#);
        assert_eq!(facts_in("@lf/x", &dir).unwrap().deliveries.programs, vec![DeclaredDelivery { program: "reply".into(), content: Content::FakeMakes("signed_reply".into()), door_reads: false }]);
        let dir = delivering(r#"{ "webhookSecret": "kit-secret", "programs": { "reply": { "fakeMakes": "signed_reply", "doorReads": true } } }"#);
        assert!(facts_in("@lf/x", &dir).unwrap().deliveries.programs[0].door_reads);
        let dir = delivering(r#"{ "webhookSecret": "kit-secret", "programs": { "reply": { "fakeMakes": "signed_reply", "doorReads": "yes" } } }"#);
        assert_eq!(facts_in("@lf/x", &dir).err().unwrap(), "lf.kit.deliveries.programs.reply.doorReads must be true or false");
        let dir = delivering(r#"{ "webhookSecret": "kit-secret", "programs": { "reply": { "fakeMakes": "signed_reply", "body": "kit-deliveries/reply.json" } } }"#);
        assert_eq!(facts_in("@lf/x", &dir).err().unwrap(), "lf.kit.deliveries.programs.reply has fakeMakes and a body or headers: the fake makes the whole delivery, so give one or the other");
        let dir = delivering(r#"{ "webhookSecret": "kit-secret", "programs": { "reply": { "fakeMakes": "../admin" } } }"#);
        assert_eq!(facts_in("@lf/x", &dir).err().unwrap(), "lf.kit.deliveries.programs.reply.fakeMakes is \"../admin\"; name it with letters, digits, _ and - only");
        let dir = delivering(r#"{ "webhookSecret": "kit-secret", "programs": { "reply": { "fakeMake": "x" } } }"#);
        assert_eq!(facts_in("@lf/x", &dir).err().unwrap(), "lf.kit.deliveries.programs.reply has \"fakeMake\", which the kit does not read (it reads: body, headers, fakeMakes, doorReads)");
    }

    #[test]
    fn a_delivery_the_module_must_refuse_is_read_by_its_own_name_with_what_may_reach_the_fake() {
        let dir = delivering(r#"{ "webhookSecret": "kit-secret", "refused": { "bad_signature": { "fakeMakes": "bad_signature", "mayReach": [{ "method": "GET", "path": "/emails/{id}" }] }, "stale": { "body": "kit-deliveries/reply.json", "expect": "stale_delivery" } } }"#);
        let deliveries = facts_in("@lf/x", &dir).unwrap().deliveries;
        assert_eq!(deliveries.programs, vec![]);
        assert_eq!(
            deliveries.refused,
            vec![
                RefusedDelivery { name: "bad_signature".into(), content: Content::FakeMakes("bad_signature".into()), may_reach: vec![RequestPattern { method: "GET".into(), path: "/emails/{id}".into() }], expect: "signature_invalid".into() },
                RefusedDelivery { name: "stale".into(), content: Content::Committed { body: dir.join("kit-deliveries/reply.json"), headers: vec![] }, may_reach: vec![], expect: "stale_delivery".into() },
            ]
        );
        let dir = delivering(r#"{ "webhookSecret": "kit-secret", "refused": { "bad": { "fakeMakes": "bad", "mayReach": [{ "method": "GET", "path": "/{id}" }] } } }"#);
        assert!(facts_in("@lf/x", &dir).err().unwrap().starts_with("lf.kit.deliveries.refused.bad.mayReach has the path \"/{id}\", which names no fixed word"));
        let dir = delivering(r#"{ "webhookSecret": "kit-secret", "refuse": {} }"#);
        assert_eq!(facts_in("@lf/x", &dir).err().unwrap(), "lf.kit.deliveries has \"refuse\", which the kit does not read (it reads: webhookSecret, programs, refused)");
    }

    #[test]
    fn a_state_write_names_a_write_program_or_is_refused_by_name() {
        let dir = delivering(r#"{ "webhookSecret": "s", "programs": {} }"#);
        let with = |state_writes: &str| {
            let manifest = std::fs::read_to_string(dir.join("package.json")).unwrap().replace(r#""deliveries":"#, &format!(r#""stateWrites": {state_writes}, "deliveries":"#));
            std::fs::write(dir.join("package.json"), manifest).unwrap();
            facts_in("@lf/x", &dir)
        };
        assert_eq!(with(r#"["reply"]"#).unwrap().state_writes, vec!["reply".to_string()]);
        let dir2 = delivering(r#"{ "webhookSecret": "s", "programs": {} }"#);
        let manifest = std::fs::read_to_string(dir2.join("package.json")).unwrap().replace(r#""deliveries":"#, r#""stateWrites": ["grant"], "deliveries":"#);
        std::fs::write(dir2.join("package.json"), manifest).unwrap();
        assert_eq!(facts_in("@lf/x", &dir2).err().unwrap(), format!("lf.kit.stateWrites names grant, which is no program: there is no grant.mvt in {}", dir2.join("kit-writes").display()));
    }

    const RPC_KINDS: &str = r#"[
        { "match": { "method": "initialize" }, "kind": "neither" },
        { "match": { "method": "tools/call", "params.name": "create_issue" }, "kind": "write" },
        { "match": { "method": "tools/call" }, "kind": "read" }
    ]"#;

    fn with_kinds(kinds: &str) -> Folder {
        folder_with(&format!(r#"{{ "name": "@lf/x", "lf": {{ "kit": {{ "fake": ["true"], "credential": {{ "answers": [] }}, "kindByBody": {kinds} }} }} }}"#))
    }

    #[test]
    fn a_request_is_told_by_the_first_entry_its_json_body_matches_and_a_body_that_is_not_json_by_none() {
        let dir = with_kinds(RPC_KINDS);
        let kinds = facts_in("@lf/x", &dir).unwrap().kind_by_body;
        let told = |body: &str| kind_by_body(&kinds, body.as_bytes());
        assert_eq!(told(r#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#), Some(RequestKind::Neither));
        assert_eq!(told(r#"{"id":2,"method":"tools/call","params":{"name":"create_issue","arguments":{}}}"#), Some(RequestKind::Write));
        assert_eq!(told(r#"{"id":3,"method":"tools/call","params":{"name":"list_issues"}}"#), Some(RequestKind::Read));
        assert_eq!(told(r#"{"id":4,"method":"tools/list"}"#), None, "no entry takes it, so its method and path tell it");
        assert_eq!(told(r#"{"method":"tools/call","params":"create_issue"}"#), Some(RequestKind::Read), "params.name is no member of a text");
        assert_eq!(told("method=initialize"), None);
        assert_eq!(told(""), None);
        let numbers = with_kinds(r#"[{ "match": { "op": 7, "dry": true }, "kind": "read" }]"#);
        let kinds = facts_in("@lf/x", &numbers).unwrap().kind_by_body;
        assert_eq!(kind_by_body(&kinds, br#"{"op":7,"dry":true}"#), Some(RequestKind::Read));
        assert_eq!(kind_by_body(&kinds, br#"{"op":"7","dry":true}"#), None, "a value is matched as it is, text never as a number");
        assert!(facts_in("@lf/x", &folder_with(r#"{ "name": "@lf/x", "lf": { "kit": { "fake": ["true"], "credential": { "answers": [] } } } }"#)).unwrap().kind_by_body.is_empty());
    }

    #[test]
    fn never_pages_is_a_list_of_record_types_and_anything_else_is_refused_by_name() {
        let with = |types: &str| folder_with(&format!(r#"{{ "name": "@lf/x", "lf": {{ "kit": {{ "fake": ["true"], "credential": {{ "answers": [] }}, "neverPages": {types} }} }} }}"#));
        assert_eq!(facts_in("@lf/x", &with(r#"["Issue", "Label"]"#)).unwrap().never_pages, vec!["Issue".to_string(), "Label".to_string()]);
        let shape = r#"lf.kit.neverPages must be a list of record types, such as ["Issue"]: each the record type of a collection whose list the vendor never pages"#;
        for wrong in [r#""Issue""#, r#"[""]"#, r#"[3]"#, r#"{ "Issue": true }"#] {
            assert_eq!(facts_in("@lf/x", &with(wrong)).err().unwrap(), shape, "{wrong}");
        }
        assert!(facts_in("@lf/x", &folder_with(r#"{ "name": "@lf/x", "lf": { "kit": { "fake": ["true"], "credential": { "answers": [] } } } }"#)).unwrap().never_pages.is_empty());
    }

    #[test]
    fn a_kind_by_body_entry_that_is_not_an_object_or_matches_nothing_is_refused_by_name() {
        let refused = |kinds: &str| facts_in("@lf/x", &with_kinds(kinds)).err().unwrap();
        assert_eq!(refused(r#"{ "method": "initialize" }"#), r#"lf.kit.kindByBody must be a list of { "match": { "<member>": <value> }, "kind": "write" | "read" | "neither" }"#);
        assert_eq!(refused(r#"["initialize"]"#), r#"lf.kit.kindByBody[0] is not an object: give { "match": { "<member>": <value> }, "kind": "write" | "read" | "neither" }"#);
        assert_eq!(refused(r#"[{ "match": { "method": "x" }, "kind": "write" }, { "match": {}, "kind": "read" }]"#), r#"lf.kit.kindByBody[1].match must be an object naming at least one member of the request's JSON body, such as { "method": "tools/call" }"#);
        assert_eq!(refused(r#"[{ "match": "tools/call", "kind": "read" }]"#), r#"lf.kit.kindByBody[0].match must be an object naming at least one member of the request's JSON body, such as { "method": "tools/call" }"#);
        assert_eq!(refused(r#"[{ "match": { "method": "x" }, "kind": "writes" }]"#), r#"lf.kit.kindByBody[0].kind must be "write", "read" or "neither""#);
        assert_eq!(refused(r#"[{ "match": { "params": { "name": "x" } }, "kind": "write" }]"#), r#"lf.kit.kindByBody[0].match.params must be text, a number, true, false or null: a member is matched by its value"#);
        assert_eq!(refused(r#"[{ "match": { "params..name": "x" }, "kind": "write" }]"#), r#"lf.kit.kindByBody[0].match has "params..name", which is no member's path: name members joined by ., such as params.name"#);
        assert_eq!(refused(r#"[{ "match": { "method": "x" }, "kind": "write", "path": "/rpc" }]"#), r#"lf.kit.kindByBody[0] has "path", which the kit does not read (it reads: match, kind)"#);
    }

    #[test]
    fn a_filter_is_read_by_record_type_with_its_fields_and_values() {
        let dir = folder_with(r#"{ "name": "@lf/x", "lf": { "kit": { "fake": ["true"], "credential": { "answers": [] }, "where": { "Cell": { "Cell": "A1" }, "Label": { "Code": "red", "Rank": 2, "Open": false } } } } }"#);
        let filters = facts_in("@lf/x", &dir).unwrap().filters;
        assert_eq!(
            filters,
            vec![
                ReadFilter { type_name: "Cell".into(), fields: vec![("Cell".into(), serde_json::json!("A1"))] },
                ReadFilter { type_name: "Label".into(), fields: vec![("Code".into(), serde_json::json!("red")), ("Open".into(), serde_json::json!(false)), ("Rank".into(), serde_json::json!(2))] },
            ]
        );
    }

    #[test]
    fn a_filter_that_is_not_an_object_of_fields_and_plain_values_is_refused_by_name() {
        let refused = |filters: &str| facts_in("@lf/x", &folder_with(&format!(r#"{{ "name": "@lf/x", "lf": {{ "kit": {{ "fake": ["true"], "credential": {{ "answers": [] }}, "where": {filters} }} }} }}"#))).err().unwrap();
        assert_eq!(refused(r#"["Cell"]"#), r#"lf.kit.where must be an object: { "<record type>": { "<field>": <value> } }"#);
        assert_eq!(refused(r#"{ "Cell": "A1" }"#), r#"lf.kit.where.Cell must be an object naming at least one field and the value the read asks for, such as { "Cell": "A1" }"#);
        assert_eq!(refused(r#"{ "Cell": {} }"#), r#"lf.kit.where.Cell must be an object naming at least one field and the value the read asks for, such as { "Cell": "A1" }"#);
        for value in ["null", "[\"A1\"]", "{ \"a\": 1 }"] {
            assert_eq!(refused(&format!(r#"{{ "Cell": {{ "Cell": {value} }} }}"#)), "lf.kit.where.Cell.Cell must be text, a number, true or false: the read asks for records whose field equals it");
        }
    }

    #[test]
    fn a_credential_answer_may_begin_with_the_fakes_address_and_a_path() {
        let dir = folder_with(r#"{ "name": "@lf/x", "lf": { "kit": { "fake": ["true"], "credential": { "answers": ["{baseUrl}/mcp", "token", "{baseUrl}"] } } } }"#);
        let credential = facts_in("@lf/x", &dir).unwrap().credential.unwrap();
        assert_eq!(credential.answers_at("http://127.0.0.1:4567/v1/"), vec!["http://127.0.0.1:4567/v1/mcp", "token", "http://127.0.0.1:4567/v1"]);
        assert_eq!(credential.pointed_at_the_fake(), vec![(0, "{baseUrl}/mcp"), (2, "{baseUrl}")]);
        let plain = CredentialFacts { answers: vec!["token".into()], declared: None };
        assert_eq!(plain.answers_at("http://127.0.0.1:1"), vec!["token"]);
        assert!(plain.pointed_at_the_fake().is_empty());
    }

    #[test]
    fn the_fakes_address_in_an_answer_with_no_fake_or_not_at_its_start_is_refused_by_name() {
        let dir = folder_with(r#"{ "name": "@acme/words", "lf": { "kit": { "credential": { "answers": ["{baseUrl}/mcp"] } } } }"#);
        assert_eq!(facts_in("@acme/words", &dir).err().unwrap(), "lf.kit.credential.answers[0] is \"{baseUrl}/mcp\": {baseUrl} stands for the address of the fake the kit starts, and the module declares no fake (lf.kit.fake); declare one, or type the address");
        for answer in ["https://x{baseUrl}", "{baseUrl}mcp", "{baseUrl}?a=1"] {
            let dir = folder_with(&format!(r#"{{ "name": "@lf/x", "lf": {{ "kit": {{ "fake": ["true"], "credential": {{ "answers": ["t", "{answer}"] }} }} }} }}"#));
            assert_eq!(facts_in("@lf/x", &dir).err().unwrap(), format!("lf.kit.credential.answers[1] is \"{answer}\": {{baseUrl}} begins an answer, and only a path that starts with / may follow it"));
        }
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
