//! Secrets, read in order: what the secrets slot's module holds (by default
//! secrets=@builtin/file, the file: `LF_SECRETS_FILE`, else
//! `<project>/.lf/secrets.yaml`, else `~/.config/lf/secrets.yaml`; a SOPS
//! file is read with `sops -d`; src/secrets_slot.rs), then the environment
//! field by field (`LF_SECRET__<CREDENTIAL>__<FIELD>`).
//!
//! Each credential remembers where its fields came from, so a refreshed token
//! is written back there (src/secret_stores.rs, through the secrets family of
//! src/secrets_family.rs).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;

use movement_parser::ast::{ConstructionCall, ImportSource, Loc, Program, Statement};

use crate::project::Project;
use crate::secrets_slot::SecretsStore;
use crate::sources::Parsed;

pub const ENV_PREFIX: &str = "LF_SECRET__";

/// The entry field holding the random id a module's state hangs off, so state
/// outlives a rename of the credential and a fresh sign-in can start it anew.
pub const STATE_ID_FIELD: &str = "lf_state_id";

/// The entry field naming a PEM file of the certificate authorities a role module's TLS
/// connections are checked against (crate::lent_connections). Never sent to the module.
pub const TLS_ROOTS_FIELD: &str = "lf_tls_roots";

pub fn new_state_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

#[derive(Debug, Clone)]
pub struct Credential {
    pub name: String,
    pub external: String,
    /// What the entry is for (secrets.ts `CredentialBinding`).
    pub binding: Binding,
    pub fields: BTreeMap<String, String>,
    pub origin: Origin,
}

impl Credential {
    /// The id this credential's module state hangs off; absent or empty is none.
    pub fn state_id(&self) -> Option<&str> {
        state_id_of(&self.fields)
    }
}

/// The state id among a credential's fields; absent or empty is none.
pub fn state_id_of(fields: &BTreeMap<String, String>) -> Option<&str> {
    fields.get(STATE_ID_FIELD).map(String::as_str).filter(|id| !id.is_empty())
}

/// secrets.ts `CredentialBinding`: a hand-written `external:` entry is an
/// install and a credential in one; `module:` alone is the install (its
/// server secret signs calls); `module:` + `credential:` is a user credential
/// for that declared credential.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Binding {
    Legacy,
    Install,
    Credential(String),
}

/// Where a credential's fields came from (secrets.ts `CredentialOrigin`).
#[derive(Debug, Clone, Default)]
pub struct Origin {
    /// The secrets slot's module's name for it; absent for one made wholly from the environment.
    pub slot_ref: Option<String>,
    /// The fields whose value the environment supplied.
    pub env_fields: BTreeSet<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretsFile {
    pub path: PathBuf,
    pub encrypted: bool,
}

/// The credentials, in the order the file and then the environment name them.
pub type Credentials = Vec<Credential>;

pub fn secrets_paths(project: &Project, env: &[(String, String)]) -> Vec<PathBuf> {
    if let Some(named) = env_var(env, "LF_SECRETS_FILE").filter(|v| !v.is_empty()) {
        return vec![PathBuf::from(named)];
    }
    let home = env_var(env, "HOME").unwrap_or_default();
    vec![project.lf_dir.join("secrets.yaml"), Path::new(&home).join(".config").join("lf").join("secrets.yaml")]
}

fn env_var<'a>(env: &'a [(String, String)], key: &str) -> Option<&'a str> {
    env.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

/// The project's secrets: its secrets slot's module, and the credentials it
/// held when they were read, the environment's over them.
pub struct Secrets {
    store: std::sync::Arc<dyn SecretsStore>,
    credentials: Credentials,
}

impl Secrets {
    /// Read them; the module is the one a loaded credential is then refreshed
    /// and written back through, and that whole entries are changed in.
    pub fn open(project: &Project, env: &[(String, String)]) -> Result<Secrets, String> {
        let store = crate::secrets_slot::of_project(project, env)?;
        let credentials = read_credentials(store.as_ref(), env)?;
        crate::secrets_slot::install(store.clone());
        Ok(Secrets { store, credentials })
    }

    /// The secrets file and the environment alone, whatever module fills the
    /// slot: where the secrets module's own settings are kept.
    /// A variable naming a credential the module holds is no part of these,
    /// and is left for the module's credentials.
    pub fn local(project: &Project, env: &[(String, String)]) -> Result<Secrets, String> {
        let store: std::sync::Arc<dyn SecretsStore> = std::sync::Arc::new(crate::secrets_slot::FileSecretsModule::of_project(project, env));
        let mut credentials = held_by(store.as_ref())?;
        overlay_environment(&mut credentials, env)?;
        credentials.retain(|c| !c.external.is_empty());
        Ok(Secrets { store, credentials })
    }

    pub fn credentials(&self) -> &Credentials {
        &self.credentials
    }

    pub fn into_credentials(self) -> Credentials {
        self.credentials
    }

    pub fn store(&self) -> &dyn SecretsStore {
        self.store.as_ref()
    }

    /// The store itself, to be held beyond these credentials (`listen-fire --contract-secrets-slot`).
    pub fn store_handle(&self) -> std::sync::Arc<dyn SecretsStore> {
        self.store.clone()
    }
}

/// What `store` holds, with the environment's fields over it.
pub fn read_credentials(store: &dyn SecretsStore, env: &[(String, String)]) -> Result<Credentials, String> {
    let mut credentials = held_by(store)?;
    apply_environment(&mut credentials, env)?;
    Ok(credentials)
}

fn held_by(store: &dyn SecretsStore) -> Result<Credentials, String> {
    Ok(store
        .entries()?
        .into_iter()
        .map(|stored| Credential {
            name: stored.reference.clone(),
            external: stored.external,
            binding: stored.binding,
            fields: stored.fields,
            origin: Origin { slot_ref: Some(stored.reference), env_fields: BTreeSet::new() },
        })
        .collect())
}

/// The keys of an entry that name what it belongs to, never fields.
pub const EXTERNAL_KEY: &str = "external";
pub const MODULE_KEY: &str = "module";
pub const CREDENTIAL_KEY: &str = "credential";

/// One entry: the external it belongs to (`module:`, written by `listen-fire connect` /
/// `listen-fire credential`, or a hand-written `external:`) and its fields. A user
/// credential's `credential:` names the declared credential it binds; it is
/// not a field.
pub fn parse_entry(raw: serde_yaml::Value) -> Result<(String, Binding, BTreeMap<String, String>), String> {
    let shape = || "needs `module` (or a hand-written `external`) and string fields".to_string();
    let serde_yaml::Value::Mapping(entry) = raw else { return Err(shape()) };
    let (mut external, mut module, mut credential) = (None, None, None);
    let mut fields = BTreeMap::new();
    for (key, value) in entry {
        let (serde_yaml::Value::String(key), serde_yaml::Value::String(value)) = (key, value) else { return Err(shape()) };
        match key.as_str() {
            EXTERNAL_KEY => external = Some(value),
            MODULE_KEY => module = Some(value),
            CREDENTIAL_KEY => credential = Some(value),
            _ => {
                fields.insert(key, value);
            }
        }
    }
    let (owner, binding) = match (external, module, credential) {
        (Some(_), Some(_), _) | (Some(_), None, Some(_)) => return Err("names both `external` and `module`/`credential`; keep one".into()),
        (Some(owner), None, None) => (owner, Binding::Legacy),
        (None, Some(owner), None) => (owner, Binding::Install),
        (None, Some(owner), Some(declared)) => (owner, Binding::Credential(declared)),
        (None, None, Some(_)) => return Err("names a `credential` but no `module`".into()),
        (None, None, None) => return Err(shape()),
    };
    if owner.is_empty() {
        return Err(shape());
    }
    Ok((owner, binding, fields))
}

/// Like ssh with a private key: a secrets file that group or world can read is
/// refused rather than used. Unix only.
#[cfg(unix)]
fn refuse_if_readable_by_others(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?.permissions().mode();
    if mode & 0o044 != 0 {
        return Err(format!(
            "{} is readable by other users (mode {:03o}); listen-fire refuses to read secrets that others can read. Fix: chmod 600 {}",
            path.display(),
            mode & 0o777,
            path.display()
        ));
    }
    Ok(())
}

#[cfg(not(unix))]
fn refuse_if_readable_by_others(_path: &Path) -> Result<(), String> {
    Ok(())
}

/// A secrets file's entries, decrypted with `sops -d` when it carries SOPS
/// metadata, and whether it did.
pub fn read_secrets_file(path: &Path) -> Result<(Vec<(String, serde_yaml::Value)>, bool), String> {
    refuse_if_readable_by_others(path)?;
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let parsed = mapping_of(&text).map_err(|_| format!("{}: expected a mapping of credential names", path.display()))?;
    if !parsed.iter().any(|(k, _)| k == "sops") {
        return Ok((parsed, false));
    }
    let decrypted = Command::new("sops").arg("-d").arg(path).output().map_err(|e| {
        format!("{} is encrypted with SOPS, and `sops` could not be run ({e}); install sops", path.display())
    })?;
    if !decrypted.status.success() {
        return Err(format!("sops -d {} failed: {}", path.display(), String::from_utf8_lossy(&decrypted.stderr).trim()));
    }
    let plain = mapping_of(&String::from_utf8_lossy(&decrypted.stdout)).map_err(|_| format!("{}: decrypted secrets are not a mapping", path.display()))?;
    Ok((plain, true))
}

/// A secrets file, and whether it carries SOPS metadata: read without decrypting it.
pub fn secrets_file_of(path: &Path) -> Result<SecretsFile, String> {
    refuse_if_readable_by_others(path)?;
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let parsed = mapping_of(&text).map_err(|_| format!("{}: expected a mapping of credential names", path.display()))?;
    Ok(SecretsFile { path: path.to_path_buf(), encrypted: parsed.iter().any(|(k, _)| k == "sops") })
}

/// A YAML document as a mapping keyed by strings; an empty one is empty.
fn mapping_of(text: &str) -> Result<Vec<(String, serde_yaml::Value)>, ()> {
    match serde_yaml::from_str::<serde_yaml::Value>(text).map_err(|_| ())? {
        serde_yaml::Value::Null => Ok(Vec::new()),
        serde_yaml::Value::Mapping(map) => map
            .into_iter()
            .map(|(k, v)| match k {
                serde_yaml::Value::String(k) => Ok((k, v)),
                _ => Err(()),
            })
            .collect(),
        _ => Err(()),
    }
}

pub fn apply_environment(credentials: &mut Credentials, env: &[(String, String)]) -> Result<(), String> {
    overlay_environment(credentials, env)?;
    for credential in credentials.iter() {
        if credential.external.is_empty() {
            return Err(format!(
                "credential \"{}\" comes from the environment but {ENV_PREFIX}{upper}__EXTERNAL is not set (or {ENV_PREFIX}{upper}__MODULE, for a module's install)",
                credential.name,
                upper = credential.name.to_uppercase()
            ));
        }
    }
    Ok(())
}

/// A name as the environment matches it to an entry or a field
/// (`LF_SECRET__<ENTRY>__<FIELD>`): whole, in lower case. Two names that fold
/// alike are one name to listen-fire.
pub fn folded(name: &str) -> String {
    name.to_lowercase()
}

/// Whether two entry or field names are one name to the environment (`folded`).
pub fn same_name(one: &str, other: &str) -> bool {
    folded(one) == folded(other)
}

/// Each `LF_SECRET__<CREDENTIAL>__<FIELD>` over the credentials, one made for
/// a name none has (its external still to be named). As in the file,
/// `__EXTERNAL` names the owner of a hand-written entry and `__MODULE` the
/// module whose install the entry is; neither is a field.
fn overlay_environment(credentials: &mut Credentials, env: &[(String, String)]) -> Result<(), String> {
    let mut owners_named: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
    for (key, value) in env {
        let Some(rest) = key.strip_prefix(ENV_PREFIX) else { continue };
        let lowered = folded(rest);
        let parts: Vec<&str> = lowered.split("__").collect();
        let [credential_name, field] = parts[..] else {
            return Err(format!("{key}: expected LF_SECRET__<CREDENTIAL>__<FIELD> (double underscores between the parts)"));
        };
        if credential_name.is_empty() || field.is_empty() {
            return Err(format!("{key}: expected LF_SECRET__<CREDENTIAL>__<FIELD> (double underscores between the parts)"));
        }
        let at = match credentials.iter().position(|c| folded(&c.name) == credential_name) {
            Some(at) => at,
            None => {
                credentials.push(Credential {
                    name: credential_name.into(),
                    external: String::new(),
                    binding: Binding::Legacy,
                    fields: BTreeMap::new(),
                    origin: Origin::default(),
                });
                credentials.len() - 1
            }
        };
        let credential = &mut credentials[at];
        if field == "external" || field == "module" {
            let named = owners_named.entry(credential_name.to_string()).or_default();
            named.insert(if field == "external" { "EXTERNAL" } else { "MODULE" });
            if named.len() > 1 {
                let upper = credential_name.to_uppercase();
                return Err(format!("{ENV_PREFIX}{upper}__EXTERNAL and {ENV_PREFIX}{upper}__MODULE are both set; keep one (`MODULE` makes the entry the module's install)"));
            }
            credential.external = value.clone();
            if field == "module" {
                credential.binding = Binding::Install;
            }
        } else {
            let existing = credential.fields.keys().find(|f| folded(f) == field).cloned().unwrap_or_else(|| field.into());
            credential.fields.insert(existing.clone(), value.clone());
            credential.origin.env_fields.insert(existing);
        }
    }
    Ok(())
}

/// The credential a connection that names none acts as (externals.ts
/// `credentialFor`): never the install, whose secret signs calls.
pub fn credential_for<'a>(credentials: &'a Credentials, external: &str) -> Option<&'a Credential> {
    credentials.iter().find(|c| c.external == external && c.binding != Binding::Install)
}

/// The entry whose secret signs a call made as `credential` (remote.ts): a
/// hand-written entry signs for itself; otherwise the install does.
pub fn signer_of<'a>(credentials: &'a Credentials, external: &str, credential: Option<&'a Credential>) -> Option<&'a Credential> {
    match credential {
        Some(c) if c.binding == Binding::Legacy => Some(c),
        _ => install_of(credentials, external).or(credential),
    }
}

/// The install of `external` (secrets.ts `installOf`): its `module:`-only
/// entry, else the first hand-written one. Never a user credential of the
/// module: its fields are that credential's, and its secret is no install's.
pub fn install_of<'a>(credentials: &'a [Credential], external: &str) -> Option<&'a Credential> {
    let of = |binding: Binding| credentials.iter().find(|c| c.external == external && c.binding == binding);
    of(Binding::Install).or_else(|| of(Binding::Legacy))
}

pub struct MissingCredential {
    pub file: PathBuf,
    pub line: usize,
    pub column: usize,
    pub message: String,
}

/// One construction a file writes that names arguments beyond its credential
/// (`connect airtable using acme { base: "CRM" }`): which module, under which
/// credential, with which arguments as their source text. Whether an argument
/// is a position arg is the module's to say (its manifest's `positionArgs`).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Construction {
    pub adapter: String,
    pub credential: Option<String>,
    pub args: Vec<(String, String)>,
}

/// What the files import and construct: the connections a check or a session
/// describes.
#[derive(Clone, Debug, Default)]
pub struct Imported {
    credentials: BTreeSet<String>,
    pub constructions: BTreeSet<Construction>,
    /// The hop chains the files walk from each construction
    /// (crate::refinements), whose WHEREs the connections' schemas narrow.
    pub chains: Vec<crate::refinements::InstanceChain>,
}

impl Imported {
    pub fn contains(&self, credential: &str) -> bool {
        self.credentials.contains(credential)
    }

    /// Every credential the project holds, named or not: what describing the
    /// whole project reads (`listen-fire catalog`), where a check reads only
    /// the credentials its files name.
    pub fn holding(mut self, credentials: &Credentials) -> Imported {
        self.credentials.extend(credentials.iter().map(|c| c.name.clone()));
        self
    }
}

/// The credentials the files name (after `using` in a `connect`, or in an
/// `import { … } from credentials`) and the constructions with arguments
/// beyond the credential.
pub fn imported_credentials(files: &[Rc<Parsed>]) -> Imported {
    let mut imported = Imported::default();
    for file in files {
        let Ok(program) = &file.program else { continue };
        let named = Named::of(program);
        imported.credentials.extend(named.credentials.iter().map(|(name, _)| name.clone()));
        for construct in &named.constructs {
            let construction = construction_of(construct, &named.originals);
            if !construction.args.is_empty() {
                imported.constructions.insert(construction);
            }
        }
        imported.chains.extend(crate::refinements::instance_chains(&program.statements, &named.originals));
    }
    imported
}

/// What one file names: its imports' aliases read back to the names they
/// import, every construction it writes, and each credential it names.
pub struct Named<'p> {
    pub originals: BTreeMap<String, String>,
    pub constructs: Vec<&'p ConstructionCall>,
    /// Each credential by its name, where the file first names it: an
    /// import, or the name after `using`, which needs none.
    pub credentials: Vec<(String, Loc)>,
}

impl<'p> Named<'p> {
    pub fn of(program: &'p Program) -> Named<'p> {
        let mut named = Named { originals: BTreeMap::new(), constructs: Vec::new(), credentials: Vec::new() };
        for statement in &program.statements {
            let Statement::Import(import) = statement else { continue };
            for name in &import.names {
                if let Some(alias) = &name.alias {
                    named.originals.insert(alias.clone(), name.name.clone());
                }
            }
            if matches!(&import.source, ImportSource::Builtin { namespace } if namespace == "credentials") {
                named.credentials.extend(import.names.iter().map(|n| (n.name.clone(), import.span.start)));
            }
        }
        collect_constructions(&program.statements, &mut named.constructs);
        for construct in &named.constructs {
            let Some(arg) = construct.args.iter().find(|a| a.name == "credentials") else { continue };
            let Some(written) = movement_parser::catalog::helpers::unwrap_credential_arg(&arg.value.raw) else { continue };
            let name = named.originals.get(&written).cloned().unwrap_or(written);
            if !named.credentials.iter().any(|(n, _)| *n == name) {
                named.credentials.push((name, arg.value.span.start));
            }
        }
        named
    }

    /// The adapters the file's constructions connect, an alias read back.
    pub fn adapters(&self) -> impl Iterator<Item = String> + '_ {
        self.constructs.iter().map(|c| self.originals.get(&c.callee).cloned().unwrap_or_else(|| c.callee.clone()))
    }
}

/// The construction a `connect` writes, its module and credential named as
/// imported (an alias read back to its original).
pub fn construction_of(construct: &movement_parser::ast::ConstructionCall, originals: &BTreeMap<String, String>) -> Construction {
    let original = |name: &str| originals.get(name).cloned().unwrap_or_else(|| name.to_string());
    let credential = construct.args.iter().find(|a| a.name == "credentials").and_then(|a| movement_parser::catalog::helpers::unwrap_credential_arg(&a.value.raw)).map(|c| original(&c));
    let mut args: Vec<(String, String)> = construct.args.iter().filter(|a| a.name != "credentials").map(|a| (a.name.clone(), a.value.raw.clone())).collect();
    args.sort();
    Construction { adapter: original(&construct.callee), credential, args }
}

fn collect_constructions<'p>(statements: &'p [Statement], out: &mut Vec<&'p ConstructionCall>) {
    for statement in statements {
        match statement {
            Statement::Assign(assign) => {
                if let movement_parser::ast::RValue::Construct { construct } = &assign.value {
                    out.push(construct);
                }
            }
            Statement::Listen(listen) => {
                if let Some(construct) = &listen.construct {
                    out.push(construct);
                }
            }
            Statement::Movement(movement) => collect_constructions(&movement.body, out),
            _ => {}
        }
    }
}

/// Every credential the project's programs name, that the secrets do not hold.
pub fn missing_credentials(files: &[Rc<Parsed>], secrets: &Secrets) -> Vec<MissingCredential> {
    let credentials = secrets.credentials();
    let mut missing = Vec::new();
    for file in files {
        // `listen-fire check` reports a file that does not parse.
        let Ok(program) = &file.program else { continue };
        for (name, at) in Named::of(program).credentials {
            if credentials.iter().any(|c| c.name == name) {
                continue;
            }
            let where_ = secrets.store().looked_in();
            let upper = name.to_uppercase();
            missing.push(MissingCredential {
                file: file.path.clone(),
                line: at.line,
                column: at.col,
                message: format!(
                    "credential \"{name}\" is named here but not configured. Looked in: {where_}; environment {ENV_PREFIX}{upper}__EXTERNAL and {ENV_PREFIX}{upper}__<FIELD>"
                ),
            });
        }
    }
    missing
}

#[cfg(test)]
mod tests {
    use super::{Binding, Construction, Credential, Credentials, Origin, STATE_ID_FIELD, apply_environment, imported_credentials, install_of, new_state_id, parse_entry};

    #[test]
    fn a_construction_with_arguments_beyond_its_credential_is_collected_with_its_alias_resolved() {
        let source = "import { `@lf/airtable` as air } from adapters\nimport { acme as a } from credentials\n\ncrm = connect air using a { base: \"CRM\" }\nplain = connect air using a\n";
        let file = crate::sources::MovementFile { name: "m".into(), path: "m.mvt".into(), source: source.into(), version: None };
        let imported = imported_credentials(&crate::sources::Parsed::each(&[file], &[]));
        assert!(imported.contains("acme"));
        let wanted = Construction { adapter: "airtable".into(), credential: Some("acme".into()), args: vec![("base".into(), "\"CRM\"".into())] };
        assert_eq!(imported.constructions.into_iter().collect::<Vec<_>>(), vec![wanted], "a construction with no argument beyond the credential pins nothing");
    }

    #[test]
    fn a_credential_named_after_using_needs_no_import_and_is_found_where_it_is_named() {
        let source = "import { acme as a } from credentials\n\ncrm = connect airtable using a { base: \"CRM\" }\nfunction m() {\n  gh = connect `@lf/github` using my_github\n}\n";
        let file = crate::sources::MovementFile { name: "m".into(), path: "m.mvt".into(), source: source.into(), version: None };
        let parsed = crate::sources::Parsed::each(&[file], &[]);
        let Ok(program) = parsed[0].program.as_ref() else { panic!("parses") };
        let named = super::Named::of(program);
        let at = |(name, loc): &(String, movement_parser::ast::Loc)| (name.clone(), loc.line, loc.col);
        assert_eq!(named.credentials.iter().map(at).collect::<Vec<_>>(), [("acme".to_string(), 1, 1), ("my_github".to_string(), 5, 35)]);
        assert_eq!(named.adapters().collect::<Vec<_>>(), ["airtable", "@lf/github"], "a package name is kept whole, for the externals to answer to");
        let wanted = Construction { adapter: "airtable".into(), credential: Some("acme".into()), args: vec![("base".into(), "\"CRM\"".into())] };
        assert_eq!(imported_credentials(&parsed).constructions.into_iter().collect::<Vec<_>>(), vec![wanted]);
        assert!(imported_credentials(&parsed).contains("my_github"));
    }

    #[cfg(unix)]
    #[test]
    fn a_secrets_file_others_can_read_is_refused_and_one_only_the_owner_reads_is_not() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("lf-secrets-mode-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("secrets.yaml");
        std::fs::write(&path, "acme:\n  external: acme_crm\n  token: t\n").unwrap();
        for (mode, readable) in [(0o644, false), (0o640, false), (0o604, false), (0o600, true), (0o400, true)] {
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
            let read = super::read_secrets_file(&path);
            if readable {
                assert!(read.is_ok(), "{mode:o}: {read:?}");
            } else {
                let refused = read.unwrap_err();
                assert!(refused.contains(&path.display().to_string()) && refused.contains(&format!("chmod 600 {}", path.display())), "{refused}");
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    type Entry = (String, Binding, Vec<(String, String)>);

    fn entry(yaml: &str) -> Result<Entry, String> {
        parse_entry(serde_yaml::from_str(yaml).unwrap()).map(|(owner, binding, fields)| (owner, binding, fields.into_iter().collect()))
    }

    #[test]
    fn entries_written_by_the_commands_and_by_hand_both_read() {
        let pair = |k: &str, v: &str| (k.to_string(), v.to_string());
        assert_eq!(entry("module: hubspot\nclient_id: app\n"), Ok(("hubspot".into(), Binding::Install, vec![pair("client_id", "app")])));
        assert_eq!(
            entry("module: hubspot\ncredential: oauth\naccess_token: t\n"),
            Ok(("hubspot".into(), Binding::Credential("oauth".into()), vec![pair("access_token", "t")]))
        );
        assert_eq!(entry("external: acme_crm\ntoken: x\n"), Ok(("acme_crm".into(), Binding::Legacy, vec![pair("token", "x")])));
        assert!(entry("external: a\nmodule: b\n").unwrap_err().contains("both"));
        assert!(entry("credential: c\ntoken: x\n").is_err());
    }

    fn env(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn the_environment_supplies_or_overrides_a_field_of_an_entry_by_name() {
        let mut credentials: Credentials = vec![Credential {
            name: "acme".into(),
            external: "acme_crm".into(),
            binding: Binding::Legacy,
            fields: [("Token".to_string(), "from-file".to_string())].into_iter().collect(),
            origin: Origin::default(),
        }];
        // Names are matched without regard to case; a field keeps the file's spelling.
        apply_environment(&mut credentials, &env(&[("LF_SECRET__ACME__TOKEN", "from-env"), ("LF_SECRET__ACME__WEBHOOK_SECRET", "s"), ("PATH", "/bin")])).unwrap();
        let acme = &credentials[0];
        assert_eq!(acme.fields.get("Token").map(String::as_str), Some("from-env"));
        assert_eq!(acme.fields.get("webhook_secret").map(String::as_str), Some("s"));
        assert_eq!(acme.origin.env_fields.iter().map(String::as_str).collect::<Vec<_>>(), ["Token", "webhook_secret"]);
    }

    #[test]
    fn an_entry_made_wholly_from_the_environment_names_its_external() {
        let mut credentials = Vec::new();
        apply_environment(&mut credentials, &env(&[("LF_SECRET__CRM__EXTERNAL", "acme_crm"), ("LF_SECRET__CRM__TOKEN", "t")])).unwrap();
        assert_eq!((credentials[0].name.as_str(), credentials[0].external.as_str()), ("crm", "acme_crm"));
        assert_eq!(credentials[0].fields.get("token").map(String::as_str), Some("t"));

        let missing = apply_environment(&mut Vec::new(), &env(&[("LF_SECRET__CRM__TOKEN", "t")])).unwrap_err();
        assert!(missing.contains("LF_SECRET__CRM__EXTERNAL is not set"), "{missing}");
        for malformed in ["LF_SECRET__CRM", "LF_SECRET__CRM__A__B", "LF_SECRET____TOKEN"] {
            let refused = apply_environment(&mut Vec::new(), &env(&[(malformed, "x")])).unwrap_err();
            assert!(refused.contains("expected LF_SECRET__<CREDENTIAL>__<FIELD>"), "{malformed}: {refused}");
        }
    }

    #[test]
    fn a_user_credential_of_a_module_is_never_its_install() {
        let entry = |name: &str, external: &str, binding: Binding| Credential {
            name: name.into(),
            external: external.into(),
            binding,
            fields: [("secret".to_string(), name.to_string())].into_iter().collect(),
            origin: Origin::default(),
        };
        let users = vec![entry("alice", "slack", Binding::Credential("workspace".into())), entry("other", "github", Binding::Install)];
        assert!(install_of(&users, "slack").is_none(), "alice's credential supplies no install's secret");
        let with_install = vec![users[0].clone(), entry("app", "slack", Binding::Install)];
        assert_eq!(install_of(&with_install, "slack").map(|c| c.name.as_str()), Some("app"));
        let with_legacy = vec![users[0].clone(), entry("hand", "slack", Binding::Legacy)];
        assert_eq!(install_of(&with_legacy, "slack").map(|c| c.name.as_str()), Some("hand"));
    }

    #[test]
    fn an_entry_whose_module_the_environment_names_is_that_modules_install() {
        let mut credentials = Vec::new();
        apply_environment(&mut credentials, &env(&[("LF_SECRET__SYS__MODULE", "system"), ("LF_SECRET__SYS__KEY", "k")])).unwrap();
        assert_eq!((credentials[0].external.as_str(), &credentials[0].binding), ("system", &Binding::Install));
        assert_eq!(credentials[0].fields.get("key").map(String::as_str), Some("k"));
        assert!(!credentials[0].fields.contains_key("module"), "`module` names the owner, as in the file; it is no field");

        let mut legacy = Vec::new();
        apply_environment(&mut legacy, &env(&[("LF_SECRET__SYS__EXTERNAL", "system"), ("LF_SECRET__SYS__KEY", "k")])).unwrap();
        assert_eq!(legacy[0].binding, Binding::Legacy, "`external` is still a hand-written entry");

        let both = apply_environment(&mut Vec::new(), &env(&[("LF_SECRET__SYS__EXTERNAL", "system"), ("LF_SECRET__SYS__MODULE", "system")])).unwrap_err();
        assert!(both.contains("LF_SECRET__SYS__EXTERNAL and LF_SECRET__SYS__MODULE") && both.contains("keep one"), "{both}");
    }

    #[test]
    fn a_credentials_state_id_is_its_entrys_field_or_the_environments_and_never_empty() {
        let pair = |k: &str, v: &str| (k.to_string(), v.to_string());
        let held = |fields: Vec<(String, String)>| Credential {
            name: "k1".into(),
            external: "keeper".into(),
            binding: Binding::Credential("token".into()),
            fields: fields.into_iter().collect(),
            origin: Origin::default(),
        };
        let with_id = held(vec![pair("token", "x"), pair(STATE_ID_FIELD, "9b1f0c2e-0000-4000-8000-000000000001")]);
        assert_eq!(with_id.state_id(), Some("9b1f0c2e-0000-4000-8000-000000000001"));

        let mut without = vec![held(vec![pair("token", "x")])];
        assert_eq!(without[0].state_id(), None);
        apply_environment(&mut without, &env(&[("LF_SECRET__K1__LF_STATE_ID", "abc")])).unwrap();
        assert_eq!(without[0].state_id(), Some("abc"));

        assert_eq!(held(vec![pair(STATE_ID_FIELD, "")]).state_id(), None);
    }

    #[test]
    fn a_new_state_id_is_a_lower_case_uuid() {
        let id = new_state_id();
        assert_eq!(id.len(), 36);
        assert!(id.chars().all(|c| c == '-' || c.is_ascii_digit() || ('a'..='f').contains(&c)), "{id}");
        assert_ne!(id, new_state_id());
    }
}
