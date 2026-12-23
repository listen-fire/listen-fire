//! The secrets slot: where listen-fire's credentials are kept, a module like the other
//! slots' (crate::core). listen-fire asks it for the credentials it holds, reads and
//! writes one back by compare-and-swap (the secrets family's rules,
//! crate::secrets_family), holds one under a lease while a refresh spends its
//! token, and changes whole entries for `listen-fire connect`, `listen-fire credential` and a
//! webhook's registration. Token refresh stays in listen-fire; a module only stores.
//!
//! The default, `secrets=@builtin/file`, is listen-fire's secrets file (plain or SOPS) and
//! its lock file, in process (`FileSecretsModule`). A module listen-fire does not build
//! in is spoken to over adapter protocol 2 (`ProcessSecrets`):
//!
//!   secrets.resolve { ref }                            → { fields, version } | null
//!   secrets.writeBack { ref, fields, expectedVersion } → { kind: written | not_persisted | conflict | missing, … }
//!   secrets.list {}                                    → [{ ref, external, binding: "install" | "legacy" | { credential }, version }]
//!   secrets.lock { ref, ttlMs }                        → { token } | null (another holds it; listen-fire asks again)
//!   secrets.unlock { ref, token }
//!   secrets.assertWritable { ref }                     → null | { kind: "read_only", reason }
//!   secrets.create | secrets.replace { ref, external, binding, fields }
//!   secrets.delete { ref }
//!
//! The three entry methods answer null, or `{ kind: "read_only", reason }` from
//! a module that cannot persist; listen-fire then refuses by name (`EntryError`).
//! `assertWritable` answers the same, and `listen-fire credential add` and `update` ask
//! it before the provider's sign-in, so a person is not sent through one for
//! an entry that cannot be kept. A token refresh's write-back is not what it
//! answers for: a read-only module still takes that.
//!
//! Whichever module fills the slot, `LF_SECRET__<CREDENTIAL>__<FIELD>` lies
//! over what it holds (crate::secrets). The module's own settings cannot come
//! from itself: they are read from the environment and the secrets file only
//! (`module_settings`), and a project naming a module whose settings are in
//! neither is refused as it loads (`refuse_unbootstrapped`).

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::core::{CoreModule, Fills, ProcessModule};
use crate::json::{Js, Obj};
use crate::obj;
use crate::project::Project;
use crate::secret_stores::{Entry, EntryChange, FileSecrets, assert_sops_runs, change_entry, write_staged};
use crate::secrets::{Binding, Credentials, ENV_PREFIX, SecretsFile, install_of, parse_entry, read_secrets_file, secrets_file_of, secrets_paths};
use crate::secrets_family::{Fields, FileLock, Lease, LocalFuture, LockTiming, POLL_EVERY, Record, SecretsBackend, WriteBack, content_version};
use crate::slot_client::SlotClient;

/// How long one call to a secrets module may take, unless
/// `LF_SECRETS_CALL_TIMEOUT_MS` says otherwise. A call blocks the runner's one
/// thread, doors and drain and stopping included, and a runner on a shared
/// module makes them every few minutes, so one that never answers must end.
/// Every method is a store's read or write. `secrets.lock` answers at once
/// (the lock's wait, crate::secrets_family::LockTiming, is listen-fire asking
/// again, each time a call of its own). The longest a call can rightly take is a module's first, which may
/// spend slot_client's START_TIMEOUT of 30 s starting before it is asked, so
/// this leaves as long again for the answer. It is also the longest a stopped
/// runner waits for a module that has hung. After a timeout the module is not
/// asked for as long again, except `secrets.writeBack`: the provider has
/// already rotated the token by then, and a write back refused unasked loses
/// the only one it still takes, which costs a new sign in, not a wait.
/// (`secrets.replace` is not exempt: it writes back what it just read, never a
/// token the provider rotated since.)
const DEFAULT_SECRETS_CALL_TIMEOUT: Duration = Duration::from_secs(60);

/// `LF_SECRETS_CALL_TIMEOUT_MS`: how long one call to a secrets module may take.
fn secrets_call_timeout_of(raw: Option<&str>) -> Result<Duration, String> {
    match raw {
        None | Some("") => Ok(DEFAULT_SECRETS_CALL_TIMEOUT),
        Some(raw) => raw.trim().parse::<u64>().ok().filter(|ms| *ms > 0).map(Duration::from_millis).ok_or_else(|| format!("LF_SECRETS_CALL_TIMEOUT_MS is \"{raw}\": it must be a positive whole number of milliseconds")),
    }
}

/// The slot's methods (engine-contracts `slots/secrets.ts` `SECRETS_METHODS`).
pub const SECRETS_METHODS: &[&str] = &[
    "secrets.resolve",
    "secrets.writeBack",
    "secrets.list",
    "secrets.lock",
    "secrets.unlock",
    "secrets.assertWritable",
    "secrets.create",
    "secrets.replace",
    "secrets.delete",
];

/// One credential a store holds, as `secrets.list` names it.
#[derive(Debug, Clone, PartialEq)]
pub struct Listed {
    pub reference: String,
    pub external: String,
    pub binding: Binding,
    pub version: String,
}

/// One credential a store holds, with its fields.
pub struct Stored {
    pub reference: String,
    pub external: String,
    pub binding: Binding,
    pub fields: Fields,
}

/// Why a whole entry was not changed.
#[derive(Debug, Clone, PartialEq)]
pub enum EntryError {
    /// The module keeps its credentials where listen-fire cannot change them.
    ReadOnly { module: String, reason: String },
    Failed(String),
}

impl EntryError {
    /// The refusal `listen-fire connect`, `listen-fire credential` and webhook registration give.
    pub const REGISTER_WHERE_IT_LIVES: &'static str = "Register the webhook where the credentials live.";

    pub fn refusal(&self) -> String {
        match self {
            EntryError::ReadOnly { module, reason } => format!("{module} holds its credentials read-only: {reason}. Add it where it lives."),
            EntryError::Failed(message) => message.clone(),
        }
    }

    /// `refusal`, a webhook's registration saying where to register instead.
    pub fn refusal_for_webhook(&self) -> String {
        match self {
            EntryError::ReadOnly { .. } => format!("{} {}", self.refusal(), EntryError::REGISTER_WHERE_IT_LIVES),
            EntryError::Failed(message) => message.clone(),
        }
    }
}

impl From<String> for EntryError {
    fn from(message: String) -> EntryError {
        EntryError::Failed(message)
    }
}

impl From<EntryError> for String {
    fn from(error: EntryError) -> String {
        error.refusal()
    }
}

/// What fills the secrets slot: the family's store (resolve, write back by
/// version, lease, writable) plus what listen-fire reads the whole list by and
/// changes whole entries with.
pub trait SecretsStore: SecretsBackend + Send + Sync {
    /// Where its credentials are kept, as messages name it (a file's path).
    fn label(&self) -> String;
    /// Where a credential that is not there was looked for.
    fn looked_in(&self) -> String;
    /// Whether other listen-fire processes may share what it holds, so that a
    /// webhook kept here may have other holders (crate::subscriptions).
    fn shared(&self) -> bool {
        false
    }
    fn list(&self) -> Result<Vec<Listed>, String>;
    /// Every credential with its fields: `list`, then each resolved.
    fn entries(&self) -> Result<Vec<Stored>, String> {
        let mut entries = Vec::new();
        for listed in self.list()? {
            // Deleted between the two: not there.
            let Some(record) = self.resolve(&listed.reference)? else { continue };
            entries.push(Stored { reference: listed.reference, external: listed.external, binding: listed.binding, fields: record.fields });
        }
        Ok(entries)
    }
    /// Whether whole entries can be changed here, asked before a command
    /// sends a person through a provider's sign-in. A refusal to write them
    /// is `EntryError::ReadOnly`; a token refresh's write-back is not in
    /// question (a store may keep its entries fixed and still take that).
    fn entries_writable(&self, reference: &str) -> Result<(), EntryError> {
        Ok(self.assert_writable(reference)?)
    }
    /// A new entry; refused when it exists.
    fn create<'a>(&'a self, reference: &'a str, entry: Entry) -> LocalFuture<'a, Result<(), EntryError>>;
    /// The entry replaced by what `next` makes of it as stored now (None: there is none), under its lock.
    fn replace<'a>(&'a self, reference: &'a str, next: &'a dyn Fn(Option<Entry>) -> Result<Entry, String>) -> LocalFuture<'a, Result<(), EntryError>>;
    fn delete<'a>(&'a self, reference: &'a str) -> LocalFuture<'a, Result<(), EntryError>>;
}

// ── secrets=@builtin/file ──────────────────────────────────────────────────

/// listen-fire's secrets file as the slot's module: the first of `LF_SECRETS_FILE`,
/// `<project>/.lf/secrets.yaml`, `~/.config/lf/secrets.yaml` that exists
/// (SOPS read with `sops -d`, changed with `sops set`), held under its lock
/// file. The file is found again on each call, so one `listen-fire connect` creates
/// is read from then on.
pub struct FileSecretsModule {
    at: Where,
}

enum Where {
    /// One file (`listen-fire --contract-secrets <file>`).
    File(PathBuf),
    Project { paths: Vec<PathBuf>, named: Option<String>, created: PathBuf },
}

impl FileSecretsModule {
    pub fn of_project(project: &Project, env: &[(String, String)]) -> FileSecretsModule {
        let named = env.iter().find(|(k, v)| k == "LF_SECRETS_FILE" && !v.is_empty()).map(|(_, v)| v.clone());
        FileSecretsModule { at: Where::Project { paths: secrets_paths(project, env), named, created: project.lf_dir.join("secrets.yaml") } }
    }

    pub fn at(path: &Path) -> Result<FileSecretsModule, String> {
        read_secrets_file(path)?;
        Ok(FileSecretsModule { at: Where::File(path.to_path_buf()) })
    }

    fn found(&self) -> Option<PathBuf> {
        match &self.at {
            Where::File(path) => Some(path.clone()),
            Where::Project { paths, .. } => paths.iter().find(|p| p.exists()).cloned(),
        }
    }

    /// The file its credentials are read from, if there is one.
    fn file(&self) -> Result<Option<FileSecrets>, String> {
        self.found().map(|path| secrets_file_of(&path).map(|file| FileSecrets { file })).transpose()
    }

    /// The file new entries go to: the one secrets are read from, else the
    /// project's `.lf/secrets.yaml` (created, readable by its owner only).
    fn file_for_writes(&self) -> Result<SecretsFile, String> {
        let (paths, named, created) = match &self.at {
            Where::File(path) => return secrets_file_of(path),
            Where::Project { paths, named, created } => (paths, named, created),
        };
        if let Some(path) = paths.iter().find(|p| p.exists()) {
            return secrets_file_of(path);
        }
        if let Some(named) = named {
            return Err(format!("LF_SECRETS_FILE points at {named}, which does not exist"));
        }
        write_staged(created, "secrets", "# Written by `listen-fire connect` and `listen-fire credential`; not edited by hand.\n")?;
        Ok(SecretsFile { path: created.clone(), encrypted: false })
    }
}

impl SecretsBackend for FileSecretsModule {
    fn resolve(&self, reference: &str) -> Result<Option<Record>, String> {
        match self.file()? {
            Some(file) => file.resolve(reference),
            None => Ok(None),
        }
    }

    fn write_back(&self, reference: &str, fields: &Fields, expected: &str) -> Result<WriteBack, String> {
        match self.file()? {
            Some(file) => file.write_back(reference, fields, expected),
            None => Ok(WriteBack::Missing),
        }
    }

    /// The entry's own lock: a refresh and the entry's change take the same one. It ends with its holder, so it
    /// needs no lease's ttl.
    fn lock<'a>(&'a self, reference: &'a str, _ttl_ms: u64) -> LocalFuture<'a, Result<Lease, String>> {
        Box::pin(async move {
            match self.found() {
                Some(path) => Ok(Lease::of_file(FileLock::entry(&path, reference, LockTiming::now().wait).await?)),
                None => Ok(Lease::none()),
            }
        })
    }

    /// The file's lock: every write rewrites the whole file.
    fn lock_whole(&self) -> LocalFuture<'_, Result<Lease, String>> {
        Box::pin(async move {
            match self.found() {
                Some(path) => Ok(Lease::of_file(FileLock::whole(&path).await?)),
                None => Ok(Lease::none()),
            }
        })
    }

    fn assert_writable(&self, reference: &str) -> Result<(), String> {
        match self.file()? {
            Some(file) => assert_sops_runs(reference, &file.file),
            None => Ok(()),
        }
    }
}

impl SecretsStore for FileSecretsModule {
    fn label(&self) -> String {
        let path = match (&self.at, self.found()) {
            (_, Some(path)) => path,
            (Where::Project { named: Some(named), .. }, None) => PathBuf::from(named),
            (Where::Project { created, .. }, None) => created.clone(),
            (Where::File(path), None) => path.clone(),
        };
        path.display().to_string()
    }

    fn looked_in(&self) -> String {
        match &self.at {
            Where::File(path) => path.display().to_string(),
            Where::Project { paths, .. } => paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", "),
        }
    }

    fn list(&self) -> Result<Vec<Listed>, String> {
        Ok(self
            .entries()?
            .into_iter()
            .map(|s| Listed { version: content_version(&s.fields), reference: s.reference, external: s.external, binding: s.binding })
            .collect())
    }

    /// The file read once, every entry in its order.
    fn entries(&self) -> Result<Vec<Stored>, String> {
        let Some(path) = self.found() else {
            if let Where::Project { named: Some(named), .. } = &self.at {
                return Err(format!("LF_SECRETS_FILE points at {named}, which does not exist"));
            }
            return Ok(Vec::new());
        };
        let (content, _) = read_secrets_file(&path)?;
        let mut entries = Vec::new();
        for (name, raw) in content {
            if name == "sops" {
                continue;
            }
            let (external, binding, fields) = parse_entry(raw).map_err(|why| format!("{}: entry \"{name}\" {why}", path.display()))?;
            entries.push(Stored { reference: name, external, binding, fields });
        }
        Ok(entries)
    }

    fn create<'a>(&'a self, reference: &'a str, entry: Entry) -> LocalFuture<'a, Result<(), EntryError>> {
        Box::pin(async move { Ok(change_entry(&self.file_for_writes()?, reference, EntryChange::Create(entry)).await?) })
    }

    fn replace<'a>(&'a self, reference: &'a str, next: &'a dyn Fn(Option<Entry>) -> Result<Entry, String>) -> LocalFuture<'a, Result<(), EntryError>> {
        Box::pin(async move { Ok(change_entry(&self.file_for_writes()?, reference, EntryChange::Replace(next)).await?) })
    }

    fn delete<'a>(&'a self, reference: &'a str) -> LocalFuture<'a, Result<(), EntryError>> {
        Box::pin(async move {
            match self.file()? {
                Some(file) => Ok(change_entry(&file.file, reference, EntryChange::Delete).await?),
                None => Err(format!("{} has no entry \"{reference}\"", self.label()).into()),
            }
        })
    }
}

// ── A secrets module listen-fire does not build in ──────────────────────────────────

/// A secrets module spoken to over the slot's methods (crate::slot_client).
pub struct ProcessSecrets {
    name: String,
    client: SlotClient,
}

impl ProcessSecrets {
    pub fn start(name: &str, process: &ProcessModule, settings: &BTreeMap<String, String>) -> Result<ProcessSecrets, String> {
        let within = secrets_call_timeout_of(std::env::var("LF_SECRETS_CALL_TIMEOUT_MS").ok().as_deref())?;
        ProcessSecrets::start_within(name, process, settings, within)
    }

    fn start_within(name: &str, process: &ProcessModule, settings: &BTreeMap<String, String>, within: Duration) -> Result<ProcessSecrets, String> {
        let client = SlotClient::start("secrets", name, process, settings)?.answering_within(within).always_asking(&["secrets.writeBack"]);
        Ok(ProcessSecrets { name: name.to_string(), client })
    }

    fn call(&self, method: &str, params: Obj) -> Result<Js, String> {
        self.client.call_text(method, params)
    }

    fn unexpected(&self, method: &str, answer: &Js) -> String {
        format!("{}: {method} answered {}, not the slot's shape", self.client.label, shape_of(answer))
    }

    /// An entry method's (or `assertWritable`'s) answer: null when it is fine,
    /// `{ kind: "read_only", reason }` when the module keeps its credentials
    /// where listen-fire cannot change them.
    fn interpreted(&self, method: &str, answer: Js) -> Result<(), EntryError> {
        match (&answer, answer.get("kind").and_then(Js::as_str)) {
            (Js::Null, _) => Ok(()),
            (_, Some("read_only")) => {
                let reason = answer.get("reason").and_then(Js::as_str).ok_or_else(|| self.unexpected(method, &answer))?;
                Err(EntryError::ReadOnly { module: self.name.clone(), reason: reason.to_string() })
            }
            _ => Err(self.unexpected(method, &answer).into()),
        }
    }

    fn changed(&self, method: &str, params: Obj) -> Result<(), EntryError> {
        let answer = self.call(method, params)?;
        self.interpreted(method, answer)
    }

    /// The entry as stored now, its binding keys first (crate::connect::entry_content).
    fn current_entry(&self, reference: &str) -> Result<Option<Entry>, String> {
        let Some(listed) = self.list()?.into_iter().find(|l| l.reference == reference) else { return Ok(None) };
        let Some(record) = self.resolve(reference)? else { return Ok(None) };
        let fields: Vec<(String, String)> = record.fields.into_iter().collect();
        Ok(Some(crate::connect::entry_content(&listed.external, &listed.binding, &fields)))
    }
}

impl SecretsBackend for ProcessSecrets {
    fn resolve(&self, reference: &str) -> Result<Option<Record>, String> {
        let answer = self.call("secrets.resolve", obj! { "ref" => Js::str(reference) })?;
        match answer {
            Js::Null => Ok(None),
            answer => record_of(&answer).map(Some).ok_or_else(|| self.unexpected("secrets.resolve", &answer)),
        }
    }

    fn write_back(&self, reference: &str, fields: &Fields, expected: &str) -> Result<WriteBack, String> {
        let answer = self.call("secrets.writeBack", obj! { "ref" => Js::str(reference), "fields" => fields_js(fields), "expectedVersion" => Js::str(expected) })?;
        write_back_of(&answer).ok_or_else(|| self.unexpected("secrets.writeBack", &answer))
    }

    /// The module's lease: asked for again until it is free, as a lock file is waited for.
    fn lock<'a>(&'a self, reference: &'a str, ttl_ms: u64) -> LocalFuture<'a, Result<Lease, String>> {
        Box::pin(async move {
            let wait = LockTiming::now().wait;
            let started = Instant::now();
            loop {
                let answer = self.call("secrets.lock", obj! { "ref" => Js::str(reference), "ttlMs" => Js::Num(ttl_ms.into()) })?;
                if let Some(token) = answer.get("token").and_then(Js::as_str) {
                    return Ok(Lease::of_token(token.to_string()));
                }
                if answer != Js::Null {
                    return Err(self.unexpected("secrets.lock", &answer));
                }
                if started.elapsed() > wait {
                    return Err(format!("{} kept credential \"{reference}\" locked by another listen-fire for {}s", self.client.label, wait.as_secs()));
                }
                tokio::time::sleep(POLL_EVERY).await;
            }
        })
    }

    fn unlock(&self, reference: &str, lease: Lease) {
        if let Err(message) = self.call("secrets.unlock", obj! { "ref" => Js::str(reference), "token" => Js::str(&lease.token) }) {
            eprintln!("listen-fire: credential \"{reference}\" was not unlocked ({message}); its lease lapses on its own");
        }
    }

    fn assert_writable(&self, reference: &str) -> Result<(), String> {
        self.call("secrets.assertWritable", obj! { "ref" => Js::str(reference) }).map(drop)
    }
}

impl SecretsStore for ProcessSecrets {
    fn label(&self) -> String {
        self.client.label.clone()
    }

    fn looked_in(&self) -> String {
        self.client.label.clone()
    }

    fn shared(&self) -> bool {
        true
    }

    fn entries_writable(&self, reference: &str) -> Result<(), EntryError> {
        self.changed("secrets.assertWritable", obj! { "ref" => Js::str(reference) })
    }

    fn list(&self) -> Result<Vec<Listed>, String> {
        let answer = self.call("secrets.list", Obj::new())?;
        let listed = answer.as_array().ok_or_else(|| self.unexpected("secrets.list", &answer))?;
        listed.iter().map(|one| listed_of(one).ok_or_else(|| self.unexpected("secrets.list", &answer))).collect()
    }

    fn create<'a>(&'a self, reference: &'a str, entry: Entry) -> LocalFuture<'a, Result<(), EntryError>> {
        Box::pin(async move { self.changed("secrets.create", entry_params(reference, &entry)?) })
    }

    fn replace<'a>(&'a self, reference: &'a str, next: &'a dyn Fn(Option<Entry>) -> Result<Entry, String>) -> LocalFuture<'a, Result<(), EntryError>> {
        Box::pin(async move {
            let lease = self.lock(reference, LockTiming::now().lease_ttl_ms()).await?;
            let replaced = (|| {
                let entry = next(self.current_entry(reference)?)?;
                self.changed("secrets.replace", entry_params(reference, &entry)?)
            })();
            self.unlock(reference, lease);
            replaced
        })
    }

    fn delete<'a>(&'a self, reference: &'a str) -> LocalFuture<'a, Result<(), EntryError>> {
        Box::pin(async move { self.changed("secrets.delete", obj! { "ref" => Js::str(reference) }) })
    }
}

// ── The wire's shapes, both ways (crate::contract_secrets answers them) ─────

/// An answer named by its shape, never its values: a store's answer carries secrets.
pub(crate) fn shape_of(answer: &Js) -> String {
    match answer {
        Js::Null => "null".into(),
        Js::Bool(_) => "a boolean".into(),
        Js::Num(_) => "a number".into(),
        Js::Str(_) => "a string".into(),
        Js::Arr(_) => "a list".into(),
        Js::Obj(map) => format!("an object with {}", map.keys().cloned().collect::<Vec<_>>().join(", ")),
    }
}

pub fn fields_js(fields: &Fields) -> Js {
    Js::from(fields.iter().map(|(k, v)| (k.clone(), Js::str(v))).collect::<Obj>())
}

pub fn fields_of(js: &Js) -> Option<Fields> {
    match js {
        Js::Obj(map) => map.iter().map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_string()))).collect(),
        _ => None,
    }
}

pub fn record_js(record: &Record) -> Js {
    Js::from(obj! { "fields" => fields_js(&record.fields), "version" => Js::str(&record.version) })
}

pub fn record_of(js: &Js) -> Option<Record> {
    Some(Record { fields: fields_of(js.get("fields")?)?, version: js.get("version")?.as_str()?.to_string() })
}

pub fn write_back_js(outcome: &WriteBack) -> Js {
    Js::from(match outcome {
        WriteBack::Written(record) => obj! { "kind" => Js::str("written"), "record" => record_js(record) },
        WriteBack::NotPersisted { record, why } => obj! { "kind" => Js::str("not_persisted"), "record" => record_js(record), "why" => Js::str(why) },
        WriteBack::Conflict(current) => obj! { "kind" => Js::str("conflict"), "current" => record_js(current) },
        WriteBack::Missing => obj! { "kind" => Js::str("missing") },
    })
}

pub fn write_back_of(js: &Js) -> Option<WriteBack> {
    match js.get("kind")?.as_str()? {
        "written" => Some(WriteBack::Written(record_of(js.get("record")?)?)),
        "not_persisted" => Some(WriteBack::NotPersisted { record: record_of(js.get("record")?)?, why: js.get("why")?.as_str()?.to_string() }),
        "conflict" => Some(WriteBack::Conflict(record_of(js.get("current")?)?)),
        "missing" => Some(WriteBack::Missing),
        _ => None,
    }
}

pub fn binding_js(binding: &Binding) -> Js {
    match binding {
        Binding::Install => Js::str("install"),
        Binding::Legacy => Js::str("legacy"),
        Binding::Credential(declared) => Js::from(obj! { "credential" => Js::str(declared) }),
    }
}

pub fn binding_of(js: &Js) -> Option<Binding> {
    match js {
        Js::Str(s) if s == "install" => Some(Binding::Install),
        Js::Str(s) if s == "legacy" => Some(Binding::Legacy),
        Js::Obj(_) => Some(Binding::Credential(js.get("credential")?.as_str()?.to_string())),
        _ => None,
    }
}

pub fn listed_js(listed: &Listed) -> Js {
    Js::from(obj! {
        "ref" => Js::str(&listed.reference),
        "external" => Js::str(&listed.external),
        "binding" => binding_js(&listed.binding),
        "version" => Js::str(&listed.version),
    })
}

pub fn listed_of(js: &Js) -> Option<Listed> {
    Some(Listed {
        reference: js.get("ref")?.as_str()?.to_string(),
        external: js.get("external")?.as_str()?.to_string(),
        binding: binding_of(js.get("binding")?)?,
        version: js.get("version")?.as_str()?.to_string(),
    })
}

/// A whole entry (its binding keys, then its fields) as `secrets.create` /
/// `secrets.replace` carry it.
fn entry_params(reference: &str, entry: &Entry) -> Result<Obj, String> {
    let mapping: serde_yaml::Mapping = entry.iter().map(|(k, v)| (serde_yaml::Value::String(k.clone()), serde_yaml::Value::String(v.clone()))).collect();
    let (external, binding, fields) = parse_entry(serde_yaml::Value::Mapping(mapping)).map_err(|why| format!("entry \"{reference}\" {why}"))?;
    Ok(obj! { "ref" => Js::str(reference), "external" => Js::str(external), "binding" => binding_js(&binding), "fields" => fields_js(&fields) })
}

// ── The slot, for the project on this thread ───────────────────────────────

// Per thread, as the wake slot is (crate::wake): each test's session keeps its own.
thread_local! {
    /// The store the last opened secrets came from: what a loaded
    /// credential is refreshed and written back through.
    static SLOT: RefCell<Option<Arc<dyn SecretsStore>>> = const { RefCell::new(None) };
    /// A module listen-fire does not build in, reached once per project and module.
    static STARTED: RefCell<HashMap<(PathBuf, String), Arc<ProcessSecrets>>> = RefCell::new(HashMap::new());
}

pub fn install(store: Arc<dyn SecretsStore>) {
    SLOT.with(|slot| *slot.borrow_mut() = Some(store));
}

pub fn installed() -> Option<Arc<dyn SecretsStore>> {
    SLOT.with(|slot| slot.borrow().clone())
}

/// The module lf.yaml's `core: { secrets: … }` names, reached with its own settings.
pub fn of_project(project: &Project, env: &[(String, String)]) -> Result<Arc<dyn SecretsStore>, String> {
    let module = &project.core.secrets;
    let process = match &module.fills {
        Fills::Process(process) => process,
        Fills::BuiltIn => return Ok(Arc::new(FileSecretsModule::of_project(project, env))),
        Fills::Installed(role) => return Err(crate::module_name::role_not_supported(&role.module, crate::module_name::Doing::Run).to_string()),
    };
    let key = (project.root.clone(), module.name.to_string());
    if let Some(started) = STARTED.with(|started| started.borrow().get(&key).cloned()) {
        return Ok(started);
    }
    let started = Arc::new(ProcessSecrets::start(&module.name, process, &module_settings(project, env, module)?)?);
    STARTED.with(|s| s.borrow_mut().insert(key, started.clone()));
    Ok(started)
}

/// The bootstrap rule: a secrets module's own settings come from the
/// environment and the secrets file, never from the module.
pub fn module_settings(project: &Project, env: &[(String, String)], module: &CoreModule) -> Result<BTreeMap<String, String>, String> {
    crate::core::settings_of(&local_credentials(project, env)?, module)
}

fn local_credentials(project: &Project, env: &[(String, String)]) -> Result<Credentials, String> {
    Ok(crate::secrets::Secrets::local(project, env)?.into_credentials())
}

/// A project whose secrets module needs settings neither the environment
/// nor the secrets file holds is refused as it loads.
pub fn refuse_unbootstrapped(project: &Project, env: &[(String, String)]) -> Result<(), String> {
    refuse_unbootstrapped_module(project, env, &project.core.secrets, "the module")
}

/// The bootstrap rule for a slot whose module listen-fire needs before it can ask
/// the secrets slot (the secrets module itself, the movements module):
/// settings it requires that neither the environment nor the secrets file
/// holds refuse the project. `not_from` names where they cannot come from.
pub(crate) fn refuse_unbootstrapped_module(project: &Project, env: &[(String, String)], module: &CoreModule, not_from: &str) -> Result<(), String> {
    let process = match &module.fills {
        Fills::Process(process) => process,
        Fills::BuiltIn => return Ok(()),
        Fills::Installed(role) => return Err(crate::module_name::role_not_supported(&role.module, crate::module_name::Doing::Run).to_string()),
    };
    let needs = module.settings.iter().any(|s| !s.optional) || process.auth_field.is_some();
    if !needs || install_of(&local_credentials(project, env)?, &module.name).is_some() {
        return Ok(());
    }
    let entry = crate::connect::core_entry_name(module).to_uppercase();
    Err(format!(
        "core.{slot}: {name}: the {slot} module's own settings come from {ENV_PREFIX}… or the secrets file, not from {not_from}; neither holds {name}'s install (run `listen-fire connect {name}` before naming it in lf.yaml, or set {ENV_PREFIX}{entry}__EXTERNAL={name} and its settings as {ENV_PREFIX}{entry}__<SETTING>)",
        slot = module.slot.name(),
        name = module.name
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(future)
    }

    fn file_with(text: &str) -> (PathBuf, FileSecretsModule) {
        let dir = std::env::temp_dir().join(format!("lf-file-secrets-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("secrets.yaml");
        write_staged(&path, "secrets", text).unwrap();
        let module = FileSecretsModule::at(&path).unwrap();
        (path, module)
    }

    #[cfg(feature = "serve")]
    /// A secrets module at a url that never answers `secrets.resolve` and takes
    /// every write back, whose requests the test reads back.
    fn module_stalling_on_resolve() -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let methods = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = methods.clone();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let log = log.clone();
                std::thread::spawn(move || {
                    let mut received = Vec::new();
                    let mut chunk = [0u8; 4096];
                    let body = loop {
                        let n = stream.read(&mut chunk).unwrap();
                        received.extend_from_slice(&chunk[..n]);
                        let text = String::from_utf8_lossy(&received).to_string();
                        if let Some((head, rest)) = text.split_once("\r\n\r\n") {
                            let length = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap())).unwrap_or(0);
                            if rest.len() >= length {
                                break rest[..length].to_string();
                            }
                        }
                        if n == 0 {
                            return;
                        }
                    };
                    let request = Js::parse(body.as_bytes()).unwrap();
                    let method = request.get("method").and_then(Js::as_str).unwrap().to_string();
                    log.lock().unwrap().push(method.clone());
                    let result = match method.as_str() {
                        "manifest" => crate::slot_server::manifest("acme_vault", "secrets", SECRETS_METHODS),
                        "secrets.writeBack" => Js::Obj(obj! { "kind" => Js::str("written"), "record" => Js::Obj(obj! { "fields" => request.get("params").and_then(|p| p.get("fields")).cloned().unwrap(), "version" => Js::str("v2") }) }),
                        _ => loop {
                            std::thread::park();
                        },
                    };
                    let answer = Js::Obj(obj! { "ok" => Js::Bool(true), "result" => result }).to_json();
                    let _ = write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}", answer.len());
                });
            }
        });
        (url, methods)
    }

    #[cfg(feature = "serve")]
    /// The token was rotated at the provider while another call stalled: the
    /// write back that follows is the only copy of the new one.
    #[test]
    fn a_write_back_in_the_quiet_after_a_stalled_call_still_reaches_the_module() {
        let (url, methods) = module_stalling_on_resolve();
        let process = ProcessModule { dir: PathBuf::from("."), command: Vec::new(), env: Default::default(), url: Some(url), auth_field: None, node: None, declares_models: false };
        let module = ProcessSecrets::start_within("acme_vault", &process, &BTreeMap::new(), Duration::from_millis(150)).unwrap();
        assert!(module.resolve("acme").unwrap_err().contains("did not answer within"));
        let refused = module.resolve("acme").unwrap_err();
        assert!(refused.contains("so it was not asked"), "the quiet is on: {refused}");

        let rotated: Fields = [("refresh_token".to_string(), "r2".to_string())].into_iter().collect();
        let outcome = module.write_back("acme", &rotated, "v1").unwrap();
        let WriteBack::Written(kept) = outcome else { panic!("the module takes the write back") };
        assert_eq!(kept.fields["refresh_token"], "r2");
        assert_eq!(*methods.lock().unwrap(), ["manifest", "secrets.resolve", "secrets.writeBack"], "the second resolve was never sent, the write back was");
    }

    #[test]
    fn a_secrets_call_timeout_is_a_positive_number_of_milliseconds() {
        assert_eq!(secrets_call_timeout_of(None), Ok(DEFAULT_SECRETS_CALL_TIMEOUT));
        assert_eq!(secrets_call_timeout_of(Some("")), Ok(DEFAULT_SECRETS_CALL_TIMEOUT));
        assert_eq!(secrets_call_timeout_of(Some("1500")), Ok(Duration::from_millis(1500)));
        for raw in ["0", "-1", "soon"] {
            assert_eq!(secrets_call_timeout_of(Some(raw)), Err(format!("LF_SECRETS_CALL_TIMEOUT_MS is \"{raw}\": it must be a positive whole number of milliseconds")));
        }
    }

    #[test]
    fn the_file_module_lists_every_entry_with_its_binding_and_version() {
        let (_, module) = file_with("# head\nacme:\n  external: acme_crm\n  token: t\nhub:\n  module: hubspot\n  client_id: c\nada:\n  module: hubspot\n  credential: oauth\n  access_token: a\n");
        let listed = module.list().unwrap();
        let bindings: Vec<(&str, &str, &Binding)> = listed.iter().map(|l| (l.reference.as_str(), l.external.as_str(), &l.binding)).collect();
        assert_eq!(bindings, [("acme", "acme_crm", &Binding::Legacy), ("hub", "hubspot", &Binding::Install), ("ada", "hubspot", &Binding::Credential("oauth".into()))]);
        assert_eq!(listed[0].version, module.resolve("acme").unwrap().unwrap().version, "a listed version is the one resolve answers");
        for one in &listed {
            assert_eq!(listed_of(&listed_js(one)).as_ref(), Some(one), "the wire's shape reads back");
        }
    }

    #[test]
    fn a_read_only_refusal_names_the_module_and_its_reason_and_the_remedy_of_the_command() {
        let read_only = EntryError::ReadOnly { module: "acme_vault".into(), reason: "it is filled from the platform".into() };
        assert_eq!(String::from(read_only.clone()), "acme_vault holds its credentials read-only: it is filled from the platform. Add it where it lives.");
        assert_eq!(
            read_only.refusal_for_webhook(),
            "acme_vault holds its credentials read-only: it is filled from the platform. Add it where it lives. Register the webhook where the credentials live."
        );
        assert_eq!(EntryError::Failed("boom".into()).refusal_for_webhook(), "boom");
    }

    #[test]
    fn the_file_modules_entry_methods_keep_the_files_comments() {
        let (path, module) = file_with("# keep\nacme:\n  external: acme_crm\n  token: t\n");
        block_on(async {
            module.create("ada", vec![("module".into(), "hubspot".into()), ("credential".into(), "oauth".into()), ("access_token".into(), "a".into())]).await.unwrap();
            assert!(String::from(module.create("ada", Vec::new()).await.unwrap_err()).contains("already has an entry \"ada\""));
            module.replace("acme", &|stored| Ok(crate::connect::spread(stored.unwrap(), vec![("token".into(), "t2".into())]))).await.unwrap();
            module.delete("ada").await.unwrap();
            assert!(String::from(module.delete("ada").await.unwrap_err()).contains("has no entry \"ada\""));
        });
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "# keep\nacme:\n  external: acme_crm\n  token: t2\n");
    }

    /// A refresh holds its own entry for the length of its exchange, and the whole file only for the reread and
    /// the write: another entry of the same file is written back and changed whole while the exchange runs.
    #[test]
    fn an_exchange_holds_only_its_entry_so_another_entry_of_the_file_is_written_meanwhile() {
        use crate::secrets_family::{RefreshFailure, SecretsFamily};
        let (path, module) = file_with("acme:\n  external: acme_crm\n  token: t\nother:\n  external: other_crm\n  token: o\n");
        let exchanging = SecretsFamily::new(Box::new(module), Box::new(|_| {}));
        let beside = SecretsFamily::new(Box::new(FileSecretsModule::at(&path).unwrap()), Box::new(|_| {}));
        let meanwhile: RefCell<Vec<String>> = RefCell::default();
        block_on(async {
            let refresher = |_current: Record| -> LocalFuture<'_, Result<Fields, RefreshFailure>> {
                Box::pin(async {
                    let within = Duration::from_secs(2);
                    let other = beside.resolve("other").unwrap().version;
                    let written = tokio::time::timeout(within, beside.write_back("other", &Fields::from([("token".to_string(), "o2".to_string())]), &other)).await;
                    meanwhile.borrow_mut().push(format!("write back: {:?}", written.map(|outcome| outcome.map(drop))));
                    let file = secrets_file_of(&path).unwrap();
                    let created = tokio::time::timeout(within, change_entry(&file, "third", EntryChange::Create(vec![("external".to_string(), "third_crm".to_string())]))).await;
                    meanwhile.borrow_mut().push(format!("change: {created:?}"));
                    Ok(Fields::from([("token".to_string(), "t2".to_string())]))
                })
            };
            let seen = exchanging.resolve("acme").unwrap().version;
            exchanging.refresh("acme", &seen, &refresher).await.unwrap();
        });
        assert_eq!(*meanwhile.borrow(), ["write back: Ok(Ok(()))", "change: Ok(Ok(()))"]);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "acme:\n  external: acme_crm\n  token: t2\nother:\n  external: other_crm\n  token: o2\nthird:\n  external: third_crm\n");
    }

    /// Two writers of two entries of one file at once, each its own family on its own thread as two processes
    /// would be: the whole file is rewritten for each write, so each write is made under the file's lock and
    /// none loses the other's.
    #[test]
    fn writes_to_two_entries_at_once_from_two_threads_each_keep_the_others() {
        use crate::secrets_family::SecretsFamily;
        let (path, _) = file_with("a:\n  external: a_crm\n  n: \"0\"\nb:\n  external: b_crm\n  n: \"0\"\n");
        let writers: Vec<_> = ["a", "b"]
            .into_iter()
            .map(|entry| {
                let path = path.clone();
                std::thread::spawn(move || {
                    let family = SecretsFamily::new(Box::new(FileSecretsModule::at(&path).unwrap()), Box::new(|_| {}));
                    block_on(async {
                        for n in 1..=60 {
                            let at = family.resolve(entry).unwrap().version;
                            family.write_back(entry, &Fields::from([("n".to_string(), n.to_string())]), &at).await.unwrap();
                        }
                    });
                })
            })
            .collect();
        for writer in writers {
            writer.join().unwrap();
        }
        let read = FileSecretsModule::at(&path).unwrap();
        for entry in ["a", "b"] {
            assert_eq!(read.resolve(entry).unwrap().unwrap().fields["n"], "60", "{entry}");
        }
    }

    #[test]
    fn the_file_modules_lease_is_its_entrys_lock_file_and_another_entry_does_not_wait_for_it() {
        let (path, module) = file_with("acme:\n  external: acme_crm\n  token: t\nother:\n  external: other_crm\n  token: o\n");
        block_on(async {
            let lease = module.lock("acme", 60_000).await.unwrap();
            let lock_file = PathBuf::from(&lease.token);
            assert!(lock_file.exists());
            assert_eq!(lock_file.parent(), path.parent(), "the entry's lock file is beside the secrets file");
            let whole = tokio::time::timeout(Duration::from_secs(2), module.lock_whole()).await.expect("the whole file is not held").unwrap();
            drop(whole);
            let other = tokio::time::timeout(Duration::from_secs(2), module.lock("other", 60_000)).await.expect("another entry is held at once").unwrap();
            assert_ne!(other.token, lease.token);
            assert!(tokio::time::timeout(Duration::from_millis(200), module.lock("acme", 60_000)).await.is_err(), "the same entry waits");
            module.unlock("other", other);
            module.unlock("acme", lease);
        });
    }

    /// An entry's change (`credential update`) made while an exchange of the same entry runs waits for it, then
    /// changes the entry as the exchange left it.
    #[test]
    fn an_entrys_change_waits_for_its_running_exchange_then_changes_what_it_wrote() {
        let (path, module) = file_with("acme:\n  external: acme_crm\n  key: old\n  token: t\n");
        let file = secrets_file_of(&path).unwrap();
        let seen: RefCell<Option<Entry>> = RefCell::default();
        let next = |stored: Option<Entry>| -> Result<Entry, String> {
            *seen.borrow_mut() = stored.clone();
            let mut entry = stored.ok_or("gone")?;
            entry.iter_mut().filter(|(k, _)| k == "key").for_each(|(_, v)| *v = "new".to_string());
            Ok(entry)
        };
        block_on(async {
            let exchange = module.lock("acme", 60_000).await.unwrap();
            assert!(tokio::time::timeout(Duration::from_millis(300), change_entry(&file, "acme", EntryChange::Replace(&next))).await.is_err(), "the change waits");
            let version = module.resolve("acme").unwrap().unwrap().version;
            let whole = module.lock_whole().await.unwrap();
            module.write_back("acme", &Fields::from([("token".to_string(), "t2".to_string())]), &version).unwrap();
            drop(whole);
            module.unlock("acme", exchange);
            change_entry(&file, "acme", EntryChange::Replace(&next)).await.unwrap();
        });
        let pairs = |all: &[(&str, &str)]| all.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<Vec<_>>();
        assert_eq!(seen.into_inner(), Some(pairs(&[("external", "acme_crm"), ("key", "old"), ("token", "t2")])), "the change read the exchange's token");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "acme:\n  external: acme_crm\n  key: new\n  token: t2\n");
    }

    /// A store whose entry lock is waited for briefly, so a test sees the wait run out.
    struct Impatient {
        file: FileSecretsModule,
        path: PathBuf,
    }

    impl SecretsBackend for Impatient {
        fn resolve(&self, reference: &str) -> Result<Option<Record>, String> {
            self.file.resolve(reference)
        }
        fn write_back(&self, reference: &str, fields: &Fields, expected: &str) -> Result<WriteBack, String> {
            self.file.write_back(reference, fields, expected)
        }
        fn lock<'a>(&'a self, reference: &'a str, _ttl_ms: u64) -> LocalFuture<'a, Result<Lease, String>> {
            Box::pin(async move { Ok(Lease::of_file(FileLock::entry(&self.path, reference, Duration::from_millis(300)).await?)) })
        }
        fn lock_whole(&self) -> LocalFuture<'_, Result<Lease, String>> {
            self.file.lock_whole()
        }
    }

    /// A caller whose wait for an entry another holds runs out is refused by name and makes no exchange.
    #[test]
    fn a_caller_whose_wait_for_an_entry_runs_out_is_refused_by_name_and_makes_no_exchange() {
        use crate::secrets_family::{RefreshFailure, SecretError, SecretsFamily};
        let (path, module) = file_with("acme:\n  external: acme_crm\n  token: t\n");
        let family = SecretsFamily::new(Box::new(Impatient { file: FileSecretsModule::at(&path).unwrap(), path: path.clone() }), Box::new(|_| {}));
        let exchanges = std::cell::Cell::new(0);
        let refresher = |_current: Record| -> LocalFuture<'_, Result<Fields, RefreshFailure>> {
            exchanges.set(exchanges.get() + 1);
            Box::pin(async { Ok(Fields::from([("token".to_string(), "t2".to_string())])) })
        };
        block_on(async {
            let held = module.lock("acme", 60_000).await.unwrap();
            let seen = family.resolve("acme").unwrap().version;
            let refused = family.refresh("acme", &seen, &refresher).await.unwrap_err();
            let SecretError::Store(text) = refused else { panic!("{refused:?}") };
            assert!(text.starts_with(&format!("credential \"acme\" in {} stayed locked by another listen-fire for 0s (", path.display())), "{text}");
            module.unlock("acme", held);
        });
        assert_eq!(exchanges.get(), 0);
        assert_eq!(module.resolve("acme").unwrap().unwrap().fields["token"], "t");
    }

    /// The path of an entry's lock file, as its lease names it.
    fn entry_lock_file(module: &FileSecretsModule, reference: &str) -> PathBuf {
        block_on(async {
            let lease = module.lock(reference, 60_000).await.unwrap();
            let lock_file = PathBuf::from(&lease.token);
            module.unlock(reference, lease);
            lock_file
        })
    }

    /// The wall clock says the lock file is an hour old: a laptop that slept, or a waiter whose own setting is
    /// shorter than the holder's.
    fn age(lock_file: &Path) {
        let file = std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(lock_file).unwrap();
        file.set_modified(std::time::SystemTime::now() - Duration::from_secs(3600)).unwrap();
    }

    /// Two families of one file on two threads, as two processes would be: the second refreshes the entry while
    /// the first is inside its exchange and its lock file looks an hour old. It waits, then uses the first's token.
    #[test]
    fn a_caller_waits_for_an_exchange_however_old_its_lock_file_looks_and_uses_its_token() {
        use crate::secrets_family::{RefreshFailure, SecretsFamily};
        let (path, module) = file_with("acme:\n  external: acme_crm\n  token: t\n");
        let lock_file = entry_lock_file(&module, "acme");
        let seen = module.resolve("acme").unwrap().unwrap().version;
        let exchanges = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (inside, holding) = std::sync::mpsc::channel::<()>();
        let (aged, go_on) = std::sync::mpsc::channel::<()>();
        let first = {
            let (path, seen, exchanges) = (path.clone(), seen.clone(), exchanges.clone());
            std::thread::spawn(move || {
                let family = SecretsFamily::new(Box::new(FileSecretsModule::at(&path).unwrap()), Box::new(|_| {}));
                let refresher = |_current: Record| -> LocalFuture<'_, Result<Fields, RefreshFailure>> {
                    exchanges.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    inside.send(()).unwrap();
                    go_on.recv().unwrap();
                    Box::pin(async {
                        tokio::time::sleep(Duration::from_millis(500)).await;
                        Ok(Fields::from([("token".to_string(), "first".to_string())]))
                    })
                };
                block_on(family.refresh("acme", &seen, &refresher)).unwrap().fields["token"].clone()
            })
        };
        holding.recv().unwrap();
        age(&lock_file);
        aged.send(()).unwrap();
        let second = SecretsFamily::new(Box::new(FileSecretsModule::at(&path).unwrap()), Box::new(|_| {}));
        let refresher = |_current: Record| -> LocalFuture<'_, Result<Fields, RefreshFailure>> {
            exchanges.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Box::pin(async { Ok(Fields::from([("token".to_string(), "second".to_string())])) })
        };
        let got = block_on(second.refresh("acme", &seen, &refresher)).unwrap();
        assert_eq!(first.join().unwrap(), "first");
        assert_eq!(got.fields["token"], "first", "the second caller uses the first's token");
        assert_eq!(exchanges.load(std::sync::atomic::Ordering::SeqCst), 1, "one exchange for the entry");
    }

    /// A process that dies closes its handle: the lock it held is free at once, its lock file left in place.
    #[test]
    fn a_lock_whose_holder_closed_its_handle_without_releasing_is_taken_at_once() {
        let (_path, module) = file_with("acme:\n  external: acme_crm\n  token: t\n");
        let lock_file = entry_lock_file(&module, "acme");
        let handle = std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(&lock_file).unwrap();
        handle.try_lock().unwrap();
        drop(handle);
        block_on(async {
            let lease = tokio::time::timeout(Duration::from_secs(2), module.lock("acme", 60_000)).await.expect("taken at once").unwrap();
            module.unlock("acme", lease);
        });
    }

    /// A held lock whose file looks an hour old is not taken over; a caller that gave up waiting leaves it held
    /// and its file in place; release leaves the file, empty and private, for the next holder.
    #[test]
    fn a_held_lock_is_never_taken_over_and_one_that_never_held_it_frees_nothing() {
        let (_path, module) = file_with("acme:\n  external: acme_crm\n  token: t\n");
        let lock_file = entry_lock_file(&module, "acme");
        block_on(async {
            let held = module.lock("acme", 60_000).await.unwrap();
            age(&lock_file);
            assert!(tokio::time::timeout(Duration::from_millis(500), module.lock("acme", 1)).await.is_err(), "a held lock is not taken over");
            assert!(lock_file.exists(), "a caller that never held the lock deletes nothing");
            assert!(tokio::time::timeout(Duration::from_millis(300), module.lock("acme", 60_000)).await.is_err(), "nor frees it");
            module.unlock("acme", held);
            let next = tokio::time::timeout(Duration::from_secs(2), module.lock("acme", 60_000)).await.expect("free once released").unwrap();
            module.unlock("acme", next);
        });
        assert!(lock_file.exists(), "release leaves the lock file in place");
        assert_eq!(std::fs::metadata(&lock_file).unwrap().len(), 0);
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&lock_file).unwrap().permissions()) & 0o777, 0o600);
    }

    #[test]
    fn a_secrets_module_that_needs_settings_is_refused_unless_the_environment_or_file_holds_them() {
        let dir = std::env::temp_dir().join(format!("lf-secrets-boot-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("externals/vault")).unwrap();
        std::fs::write(dir.join("externals/vault/lf-external.yaml"), "name: vault\nkind: core\nslot: secrets\nurl: http://127.0.0.1:9/\nsettings:\n  - { name: project }\n").unwrap();
        std::fs::write(dir.join("lf.yaml"), &format!("engine: {}\ncore:\n  secrets: vault\n", movement_parser::version::LANGUAGE_VERSION)).unwrap();
        let project = crate::project::load_project_with(&dir, &[]).unwrap_err();
        assert!(project.contains("the secrets module's own settings come from LF_SECRET__… or the secrets file, not from the module"), "{project}");
        let env = [("LF_SECRET__VAULT__EXTERNAL".to_string(), "vault".to_string()), ("LF_SECRET__VAULT__PROJECT".to_string(), "p".to_string())];
        let project = crate::project::load_project_with(&dir, &env).unwrap();
        assert_eq!(module_settings(&project, &env, &project.core.secrets).unwrap().get("project").map(String::as_str), Some("p"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
