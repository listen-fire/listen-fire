//! Externals: the project's installed modules (a folder each under the
//! externals folder, with an `lf-external.yaml`), read and started. An external is a process
//! speaking adapter protocol 2 over HTTP: started with `PORT=0`, it prints
//! `listening <port>`. A `module` external is served by `serve-module` (the
//! module kit's runner; `LF_SERVE_MODULE` names another command). A plugin
//! external serves a package of plugins instead of an adapter.
//!
//! Only the externals the movements import are started, all at once when a
//! project opens (crate::module_hosts keeps them up while used and stops
//! them idle, unless a worker keeps them up); a module from the release's own
//! folder, or one whose install says `trusted: true`, shares one
//! serve-module process with the others.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
#[cfg(feature = "wasm")]
use std::rc::Rc;

#[cfg(feature = "wasm")]
use module_component::ComponentModule;

use movement_parser::ast::{ImportSource, Program, Statement};
use serde::Deserialize;
use serde_json::json;

use crate::json::{Js, Obj};
use crate::module_hosts::{Launch, Lease, ModuleProcess, Mount};
use crate::project::Project;
use crate::sources::Parsed;
use crate::credential_calls::{CallOrigin, Sending, Target, send};
use crate::installed::{Installed, Refusal, installed_modules};
use crate::oauth2::{Declaration, DeclaredBy, Inputs, Reaching, declarations_of, refuse_declarations};
use crate::protocol::{Package, Speaker, shape_error};
use crate::secrets::{Credential, Credentials, credential_for, install_of, signer_of};

/// The install fields that point a module somewhere other than its
/// provider (a fake, a proxy), set by `listen-fire connect --base-url` and
/// `--oauth-authorize-url` / `--oauth-token-url`: the API root the module is
/// served with (serve-module's MODULE_BASE_URL_OVERRIDE, the module's
/// `ctx.config.baseUrlOverride`), and the OAuth endpoints its declared
/// credential signs in and refreshes at.
pub const BASE_URL_OVERRIDE_FIELD: &str = "base_url_override";
pub const AUTHORIZE_URL_OVERRIDE_FIELD: &str = "oauth_authorize_url";
pub const TOKEN_URL_OVERRIDE_FIELD: &str = "oauth_token_url";

/// Every field of a secrets entry the host reads as its user's
/// configuration. A component may not answer an update to any of them
/// (credential_calls): each would widen what it may reach, or redirect what
/// the host does on its behalf. Its own address field (`lf.addressField`) is
/// refused beside them.
#[cfg_attr(not(feature = "wasm"), allow(dead_code))]
pub const CONFIGURATION_FIELDS: [&str; 16] = [
    BASE_URL_OVERRIDE_FIELD,
    AUTHORIZE_URL_OVERRIDE_FIELD,
    TOKEN_URL_OVERRIDE_FIELD,
    crate::credential_calls::TOKEN_URL_FIELD,
    crate::connect::CLIENT_ID_FIELD,
    crate::connect::CLIENT_SECRET_FIELD,
    crate::connect::REDIRECT_PORT_FIELD,
    crate::secrets::EXTERNAL_KEY,
    crate::secrets::MODULE_KEY,
    crate::secrets::CREDENTIAL_KEY,
    crate::secrets::STATE_ID_FIELD,
    crate::oauth2::TOKEN_DECLARATION_FIELD,
    crate::oauth2::TOKEN_KEY_FIELD_FIELD,
    crate::oauth2::TOKEN_KEPT_FIELDS_FIELD,
    crate::oauth2::TOKEN_ATTEMPTED_AT_FIELD,
    crate::oauth2::TOKEN_LAST_FAILURE_FIELD,
];

/// Whether the host reads `field` as its user's configuration: a name in
/// `CONFIGURATION_FIELDS`, or an install's outgoing auth (what the host sends
/// on the module's behalf), compared as the environment matches field names.
pub fn is_configuration(field: &str) -> bool {
    CONFIGURATION_FIELDS.into_iter().chain(crate::outgoing_auth::OUTGOING_FIELDS).any(|name| crate::secrets::same_name(name, field))
}

fn install_field<'c>(install: Option<&'c Credential>, field: &str) -> Option<&'c str> {
    install.and_then(|i| i.fields.get(field)).map(String::as_str).filter(|v| !v.is_empty())
}

/// The declarations with the install's OAuth endpoints in place of the
/// manifest's, when it names any: a `jwtBearer` credential's whole token
/// address is replaced by the token one.
fn with_install_endpoints(module: &str, mut declarations: Vec<Declaration>, install: Option<&Credential>) -> Result<Vec<Declaration>, String> {
    let (authorize, token) = (install_field(install, AUTHORIZE_URL_OVERRIDE_FIELD), install_field(install, TOKEN_URL_OVERRIDE_FIELD));
    for declaration in &mut declarations {
        match &mut declaration.kind {
            crate::oauth2::DeclarationKind::OAuth2(oauth2) => {
                if let Some(url) = authorize {
                    oauth2.authorize_url = url.to_string();
                }
                if let Some(url) = token {
                    oauth2.token_url = url.to_string();
                }
            }
            crate::oauth2::DeclarationKind::JwtBearer(jwt) => {
                if let Some(url) = token {
                    crate::oauth2::token_address_override(module, jwt, url)?;
                }
            }
            crate::oauth2::DeclarationKind::Static => {}
        }
    }
    Ok(declarations)
}

pub const EXTERNAL_MANIFEST: &str = "lf-external.yaml";

/// The trigger types a manifest may name (`triggerTypeSchema`).
const TRIGGER_TYPES: &[&str] = &["snapshot", "poll", "changes-feed", "webhook", "mutation", "extraction"];

#[derive(Debug, Clone, Deserialize)]
pub struct ExternalManifest {
    pub name: String,
    #[serde(default = "adapter_kind")]
    pub kind: String,
    #[serde(default = "protocol_2")]
    pub protocol: u64,
    pub command: Option<Vec<String>>,
    pub url: Option<String>,
    /// A module (a path relative to the folder, or a package) served by
    /// `serve-module`.
    pub module: Option<String>,
    /// A built-in module (`@lf/airtable`) run in process as the WebAssembly
    /// component its package declares (`lf.component`).
    pub component: Option<String>,
    pub auth: Option<Auth>,
    /// How its webhooks are signed when its manifest declares no `inbound`.
    pub webhook: Option<WebhookBlock>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// A `core` module's slot (crate::core).
    pub slot: Option<String>,
    /// A `core` module's settings, prompted by `listen-fire connect` (an adapter's
    /// come from its manifest answer).
    #[serde(default)]
    pub settings: Vec<crate::core::Setting>,
    /// What it runs on (`node 24`): the program and its lowest major
    /// version, refused by name when this machine lacks it. A `module`
    /// external runs on serve-module's (MODULE_RUNTIME) unless it says.
    pub runtime: Option<String>,
    /// A `module` external its installer trusts: it may share the one
    /// Node host with the release's own modules. Anything not trusted and
    /// not from the release's folder gets a process of its own.
    #[serde(default)]
    pub trusted: bool,
    /// What it declares it keeps (`capabilities: [models]`), as a package's `lf.capabilities` does; a process
    /// module is answered at the host's models door only when it declares `models` (crate::host_tokens).
    #[serde(default)]
    pub capabilities: Vec<String>,
}

/// serve-module's runtime (module-kit's `engines`).
pub const MODULE_RUNTIME: &str = "node 24";

impl ExternalManifest {
    /// Whether `capabilities` names `models`; a name this listen-fire does not lend is no declaration of it.
    pub fn declares_models(&self) -> bool {
        crate::capabilities::declared_names(self.capabilities.iter().map(String::as_str)).is_ok_and(|declared| declared.contains(&crate::capabilities::Capability::Models))
    }

    /// A settings file of only `name:` and `component:`, every other field
    /// its serde default.
    pub fn of_component(name: &str, component: &str) -> ExternalManifest {
        let fields: serde_yaml::Mapping = [("name", name), ("component", component)].into_iter().map(|(k, v)| (k.into(), v.into())).collect();
        serde_yaml::from_value(serde_yaml::Value::Mapping(fields)).expect("a name and a component are a whole settings file")
    }

    /// Marked trusted in its install; a name grants nothing.
    pub fn marked_trusted(&self) -> bool {
        self.trusted
    }

    /// The module it runs, served (`module`) or as a component (`component`).
    pub fn module_name(&self) -> Option<&str> {
        self.module.as_deref().or(self.component.as_deref())
    }

    /// The runtime listen-fire checks before starting it: its declared one, else a
    /// served module's.
    pub fn runtime(&self) -> Option<&str> {
        self.runtime.as_deref().or_else(|| self.module.as_ref().filter(|_| std::env::var_os("LF_SERVE_MODULE").is_none()).map(|_| MODULE_RUNTIME))
    }
}

/// `webhook:` — the protocol's own scheme, keyed by one of the install's fields.
#[derive(Debug, Clone, Deserialize)]
pub struct WebhookBlock {
    pub signature: String,
    #[serde(default = "remote_signature_header")]
    pub header: String,
    #[serde(rename = "secretField")]
    pub secret_field: String,
    /// The header carrying the provider's id for each delivery: a
    /// redelivery under an id kept before is kept out at the door.
    #[serde(rename = "deliveryIdHeader")]
    pub delivery_id_header: Option<String>,
}

fn remote_signature_header() -> String {
    "x-listen-fire-signature".into()
}

#[derive(Debug, Clone, Deserialize)]
pub struct Auth {
    pub kind: String,
    pub field: String,
}

fn adapter_kind() -> String {
    "adapter".into()
}

fn protocol_2() -> u64 {
    2
}

#[derive(Debug, Clone)]
pub struct External {
    pub dir: PathBuf,
    pub manifest: ExternalManifest,
    /// The module `lf.lock` pins under `lf-modules/`, which it runs instead
    /// of a bundled component.
    pub installed: Option<Installed>,
}

impl External {
    /// An installed module no settings file points at.
    fn of_installed(installed: Installed) -> External {
        let mut manifest = ExternalManifest::of_component(&installed.external_name, &installed.name);
        // A Node adapter or plugin says in its install entry how the host calls it and what it declares, as a settings file does.
        if let Some(entry) = crate::node_start::install_entry_of(&installed) {
            if matches!(entry.kind.as_str(), "adapter" | "plugin") {
                manifest.kind = entry.kind;
            }
            manifest.auth = entry.auth;
            manifest.webhook = entry.webhook;
            manifest.capabilities = entry.capabilities;
        }
        External { dir: installed.dir.clone(), manifest, installed: Some(installed) }
    }

    /// How it runs, as `listen-fire connect` lists it.
    pub fn how(&self) -> String {
        if let Some(installed) = &self.installed {
            let kind = if crate::node_start::module_start(installed).is_some() { "Node module" } else { "component" };
            return format!("{kind} {} {}, installed in lf-modules", installed.name, installed.locked.version);
        }
        match (&self.manifest.module, &self.manifest.component, &self.manifest.url) {
            (Some(module), _, _) => format!("module {module}"),
            (None, Some(component), _) => format!("component {component}"),
            (None, None, Some(url)) => format!("at {url}"),
            (None, None, None) => "command".to_string(),
        }
    }

    /// Whether it offers functions (a plugin module) rather than an adapter,
    /// given whether its manifest answer declares plugins. A settings file
    /// says so (`kind: plugin`); a component is what it answers, since one
    /// installed from a registry has no settings file to say it.
    pub fn offers_plugins(&self, answer_declares_plugins: bool) -> bool {
        self.manifest.kind == "plugin" || (self.manifest.component.is_some() && answer_declares_plugins)
    }

    pub fn points_at(&self, module: &str) -> bool {
        self.manifest.component.as_deref() == Some(module)
    }

    /// Its folder's name under the externals folder.
    pub fn folder(&self) -> String {
        self.dir.file_name().map_or_else(String::new, |name| name.to_string_lossy().into_owned())
    }

    /// The package it is installed from (`module: "@lf/github"`), which a
    /// `connect` names it by. None for a module of the project's own (a
    /// `command:`, a `url:`, a local file `module: ./words.ts`), named by
    /// its name.
    pub fn package(&self) -> Option<&str> {
        self.manifest.module_name().filter(|module| !module.starts_with('.') && !module.starts_with('/'))
    }

    /// How a program's `connect` names it: its package's name
    /// (`` `@lf/github` ``), else `#` and its name (`#acme_crm`).
    pub fn connect_name(&self) -> String {
        match self.package() {
            Some(package) => format!("`{package}`"),
            None => format!("#{}", self.manifest.name),
        }
    }
}

/// The adapters and plugin packages the host starts and calls over the
/// protocol: every settings file but the core modules', then each module
/// `lf.lock` pins that no settings file points at. A settings file whose
/// `component:` names a pinned module runs the pinned file.
pub fn scan_externals(project: &Project) -> Result<Vec<External>, String> {
    let folders = scan_folders(&project.externals_dir)?;
    let mut found: Vec<External> = folders.iter().filter(|e| e.manifest.kind != CORE_KIND).cloned().collect();
    let mut entries = EntryNames::default();
    // A built in part with no settings never writes an entry (crate::connect::connect_core).
    for part in project.core.filled().into_iter().filter(|part| part.is_built_in() && !part.settings.is_empty()) {
        entries.take(&crate::connect::core_entry_name(part), part.written())?;
    }
    let mut unpointed = Vec::new();
    for installed in installed_modules(&project.root)? {
        // A module that fills a role is never an adapter or a plugin: no connection is made for it here,
        // but its entry name is its own.
        if installed.module.role.is_some() {
            entries.take(&installed.external_name, installed.name.clone())?;
            continue;
        }
        let names = ModuleNames { name: &installed.name, external_name: &installed.external_name };
        match settings_file_among(&found, names) {
            SettingsFile::Conflicts(refusal) => return Err(refusal.into()),
            // The settings file pointing at it takes the entry, under its own name.
            SettingsFile::PointsAt { .. } => {
                for external in found.iter_mut().filter(|e| e.points_at(&installed.name)) {
                    external.installed = Some(installed.clone());
                }
            }
            SettingsFile::Absent => {
                entries.take(&installed.external_name, installed.name.clone())?;
                unpointed.push(External::of_installed(installed));
            }
        }
    }
    for settings in &folders {
        entries.take(&settings.manifest.name, format!("externals/{}", settings.folder()))?;
    }
    found.extend(unpointed);
    Ok(found)
}

/// The secrets entry each module of the project reads its settings from, and which module took it
/// first: two modules on one entry would each read the other's fields.
#[derive(Default)]
struct EntryNames {
    taken: BTreeMap<String, String>,
}

impl EntryNames {
    fn take(&mut self, entry: &str, module: String) -> Result<(), Refusal> {
        match self.taken.get(entry) {
            Some(other) => Err(crate::installed::name_taken(crate::installed::NameClash { name: &module, external_name: entry, other })),
            None => {
                self.taken.insert(entry.to_string(), module);
                Ok(())
            }
        }
    }
}

fn settings_files(project: &Project) -> Result<Vec<External>, String> {
    Ok(scan_folders(&project.externals_dir)?.into_iter().filter(|e| e.manifest.kind != CORE_KIND).collect())
}

/// A module by its two names: as `lf.lock` names it, and as `connect` does.
#[derive(Debug, Clone, Copy)]
pub struct ModuleNames<'a> {
    pub name: &'a str,
    pub external_name: &'a str,
}

/// What the project's settings files say of one module.
#[derive(Debug, Clone, PartialEq)]
pub enum SettingsFile {
    Absent,
    /// A settings file's `component:` names it: `folder` under the externals folder.
    PointsAt { folder: String },
    /// A settings file runs it another way, or takes its external name.
    Conflicts(Refusal),
}

/// Which settings file points at the module `names`, or conflicts with it.
pub fn settings_file_for(project: &Project, names: ModuleNames<'_>) -> Result<SettingsFile, String> {
    Ok(settings_file_among(&settings_files(project)?, names))
}

fn settings_file_among(externals: &[External], names: ModuleNames<'_>) -> SettingsFile {
    let mut found = SettingsFile::Absent;
    for external in externals {
        if external.points_at(names.name) {
            if found == SettingsFile::Absent {
                found = SettingsFile::PointsAt { folder: external.folder() };
            }
        } else if external.manifest.module_name() == Some(names.name) || external.manifest.name == names.external_name {
            return SettingsFile::Conflicts(two_sources(names.name, external));
        }
    }
    found
}

fn two_sources(name: &str, external: &External) -> Refusal {
    let folder = external.folder();
    Refusal {
        code: "MODULE_TWO_SOURCES",
        message: format!(
            "{name} is installed in lf-modules/ and is also set up in externals/{folder}/{EXTERNAL_MANIFEST} as {}. Keep one: listen-fire remove {name}, or delete externals/{folder}.",
            external.how()
        ),
    }
}

/// The core modules run as processes (`kind: core`) installed in `dir`,
/// the project's externals folder.
pub fn core_modules_in(dir: &Path) -> Result<Vec<crate::core::CoreModule>, String> {
    Ok(scan_folders(dir)?
        .into_iter()
        .filter(|e| e.manifest.kind == CORE_KIND)
        .map(|e| crate::core::CoreModule {
            slot: e.manifest.slot.as_deref().and_then(crate::core::Slot::of).expect("a core manifest's slot is validated"),
            fills: crate::core::Fills::Process(crate::core::ProcessModule { declares_models: e.manifest.declares_models(), command: e.manifest.command.unwrap_or_default(), env: e.manifest.env, dir: e.dir, url: e.manifest.url, auth_field: e.manifest.auth.map(|a| a.field), node: None }),
            name: std::borrow::Cow::Owned(e.manifest.name),
            settings: std::borrow::Cow::Owned(e.manifest.settings),
        })
        .collect())
}

const CORE_KIND: &str = "core";

fn scan_folders(externals_dir: &Path) -> Result<Vec<External>, String> {
    if !externals_dir.exists() {
        return Ok(Vec::new());
    }
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(externals_dir)
        .map_err(|e| format!("{}: {e}", externals_dir.display()))?
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.file_type().is_ok_and(|t| t.is_dir()))
        .map(|entry| entry.path())
        .collect();
    // `readdirSync` lists in the file system's order; sorting is that order
    // on the file systems listen-fire runs on (APFS, ext4 list by name).
    dirs.sort();
    let mut found = Vec::new();
    for dir in dirs {
        let file = dir.join(EXTERNAL_MANIFEST);
        if !file.exists() {
            continue;
        }
        let manifest = read_settings_file(&file)?;
        found.push(External { dir, manifest, installed: None });
    }
    Ok(found)
}

/// A settings file read and checked as the externals folder's are: a hand written one, or the install entry an
/// installed Node module's package ships (crate::node_start).
pub(crate) fn read_settings_file(file: &Path) -> Result<ExternalManifest, String> {
    let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let manifest: ExternalManifest = serde_yaml::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?;
    validate(&manifest).map_err(|issue| format!("{}: {issue}", file.display()))?;
    let reaches = [manifest.command.is_some(), manifest.url.is_some(), manifest.module.is_some(), manifest.component.is_some()].iter().filter(|r| **r).count();
    if reaches != 1 {
        return Err(format!("{}: an external needs exactly one of `command`, `url`, `module` or `component`", file.display()));
    }
    Ok(manifest)
}

/// `field`'s value read as a module name, refused when it does not read as one or names a part built into listen-fire.
fn not_builtin(field: &str, value: &str) -> Result<(), String> {
    let name = crate::module_name::ModuleName::parse(value).map_err(|refusal| format!("{field}: {refusal}"))?;
    if name.is_builtin() {
        let refusal = Refusal { code: "MODULE_NAME_RESERVED", message: "@builtin/ is kept for the parts built into listen-fire".into() };
        return Err(format!("{field}: {refusal}"));
    }
    Ok(())
}

/// A name or module with white space at either end is refused, so a leading space cannot hide the reserved scope from the tests that follow.
fn no_white_space_at_the_edges(field: &str, value: &str) -> Result<(), String> {
    if value.trim() == value {
        return Ok(());
    }
    if value.trim().starts_with('@') {
        return Err(format!("{field}: {}", crate::module_name::invalid(value)));
    }
    Err(format!("{field}: \"{}\" has white space at its start or end", crate::installed::shown(value)))
}

fn validate(manifest: &ExternalManifest) -> Result<(), String> {
    if manifest.name.is_empty() {
        return Err("name: Too small: expected string to have >=1 characters".into());
    }
    no_white_space_at_the_edges("name", &manifest.name)?;
    if let Some(module) = manifest.module.as_deref() {
        no_white_space_at_the_edges("module", module)?;
    }
    if manifest.name.contains('|') {
        return Err(format!("name: \"{}\" holds \"|\", which may not be in a name, because the name begins every rate limit key and the bar separates the parts of a key: rename the external", crate::installed::shown(&manifest.name)));
    }
    if manifest.name.contains('=') {
        return Err(format!("name: \"{}\" holds \"=\", which only a module that fills a role is written with", crate::installed::shown(&manifest.name)));
    }
    // A name that reads as a scope is held to the module name grammar, so nothing near
    // `@builtin/` passes for a built in part; a full width `＠` stays a bare name.
    if manifest.name.starts_with('@') {
        not_builtin("name", &manifest.name)?;
    }
    for (field, value) in [("module", &manifest.module), ("component", &manifest.component)] {
        if let Some(value) = value.as_deref().filter(|value| crate::module_name::begins_in_builtin_scope(value)) {
            not_builtin(field, value)?;
        }
    }
    // A retired module (`connect` installed it before 0.18) would replace the unit that took its place.
    for (field, value) in [("module", &manifest.module), ("component", &manifest.component)] {
        if let Some(retired) = value.as_deref().and_then(crate::core::retired_module) {
            let refusal = retired.refusal();
            return Err(format!("{field}: {} Delete this external's folder too. ({})", refusal.message, refusal.code));
        }
    }
    let component = manifest.component.as_deref().and_then(|component| crate::module_name::ModuleName::parse(component).ok());
    if let Some((component, role)) = component.and_then(|component| component.role.map(|role| (component, role))) {
        return Err(format!("component: {} fills the {} role; a settings file under externals/ runs an adapter or a plugin", component.written(), role.name()));
    }
    if !["adapter", "plugin", CORE_KIND].contains(&manifest.kind.as_str()) {
        return Err(format!("kind: expected \"adapter\", \"plugin\" or \"core\", got \"{}\"", manifest.kind));
    }
    if manifest.kind == CORE_KIND {
        if manifest.slot.as_deref() == Some(crate::core::RETIRED_LOOP_GUARD) {
            return Err(format!("slot: loopGuard: {}", crate::core::loop_guard_retired()));
        }
        let slots: Vec<&str> = crate::core::Slot::ALL.iter().map(|s| s.name()).collect();
        if manifest.slot.as_deref().and_then(crate::core::Slot::of).is_none() {
            return Err(format!("slot: a core module names the slot it fills ({})", slots.join(", ")));
        }
        if manifest.command.is_none() && manifest.url.is_none() {
            return Err("command: a core module is started by its `command` and spoken to over adapter protocol 2's HTTP, or reached at its `url` (a remote module)".into());
        }
    } else if manifest.slot.is_some() || !manifest.settings.is_empty() {
        return Err("slot and settings are a core module's (`kind: core`); an adapter declares its settings in its manifest answer".into());
    }
    if manifest.protocol != 2 {
        return Err("protocol: expected 2".into());
    }
    if manifest.command.as_ref().is_some_and(Vec::is_empty) {
        return Err("command: expected at least one item".into());
    }
    if manifest.auth.as_ref().is_some_and(|a| a.kind != "bearer") {
        return Err("auth.kind: expected \"bearer\"".into());
    }
    if manifest.webhook.as_ref().is_some_and(|w| w.signature != "hmac-sha256") {
        return Err("webhook.signature: expected \"hmac-sha256\"".into());
    }
    if manifest.component.is_some() {
        if !manifest.env.is_empty() {
            return Err("env: a component runs inside listen-fire, with no environment of its own: remove `env`, or install the module as `module:`".into());
        }
        if manifest.auth.is_some() {
            return Err("auth: a component is called inside listen-fire, with no secret to check: remove `auth`, or install the module as `module:`".into());
        }
    }
    Ok(())
}

/// An adapter external the host can call: where it answers, and its manifest answer.
pub struct RunningExternal {
    pub external: External,
    /// Where its calls go: a URL, or the process listen-fire starts for it.
    pub reach: Reach,
    pub supported_triggers: Vec<String>,
    /// What a listen on it may say (`WireListenDeclarations`), as JSON.
    pub listen: Obj,
    /// The protocol methods it implements (`methods`).
    pub methods: Vec<String>,
    /// `runtimeCapabilities`, as it answered them.
    pub runtime_capabilities: Js,
    pub webhook_event_type_id: Option<String>,
    /// The package of plugins it serves (`plugins`: `{ package, plugins }`).
    pub plugins: Option<Js>,
    /// The credentials its manifest declares (`credentials`); the first is
    /// sent on each call (src/credential_calls.rs).
    pub credential_declarations: Vec<Declaration>,
    /// The settings its manifest declares (`settings`), by name: sent on each
    /// call from its install entry.
    pub settings: Vec<String>,
    /// The limits its manifest declares (`limits`, `hostLimits`), kept by the
    /// limiter slot (crate::limiter).
    pub limits: crate::limiter::ModuleLimits,
    /// Its manifest answer as it came (what `listen-fire connect` reads of it).
    pub manifest_answer: Js,
    /// How its manifest says its webhooks are signed (crate::doors).
    pub inbound: Option<crate::inbound::Declaration>,
    /// How often its manifest says to call `poll` per listen (`poll:
    /// { intervalSeconds }`); None for a source that is not polled.
    pub poll_interval_seconds: Option<u64>,
    /// Where its install's inbound requests reach it: the webhook door under
    /// lf.yaml's `publicUrl`, else under this process's own listener when it
    /// serves. None when it takes none, or nothing serves its door. Sent on
    /// each call (`inbound`), so a module can hand out a link to itself.
    pub inbound_url: Option<String>,
    /// A served module's `lf.addressField`, read from the package it is served from: the field its update may
    /// not change, as a component's may not. None for any other module.
    pub served_address_field: Option<String>,
}

/// How an external is reached.
#[derive(Clone)]
pub enum Reach {
    /// A module that is only a manifest, or one already running: listen-fire talks to its URL.
    Url(String),
    Process(ModuleProcess),
    /// A module run in this process, as a WebAssembly component.
    #[cfg(feature = "wasm")]
    Component(Rc<ComponentModule>),
}

impl Reach {
    /// How it is reached, as far as what its credentials may declare: a WebAssembly module with the hosts
    /// its package lists (`lf.reaches`, `lf.reachesAnyHost`), a process, or a URL on this machine or not.
    pub fn reaching(&self) -> Reaching {
        match self {
            Reach::Url(url) => Reaching::Url { this_machine: on_this_machine(url) },
            Reach::Process(_) => Reaching::Process,
            #[cfg(feature = "wasm")]
            Reach::Component(module) => Reaching::Component(Some(crate::oauth2::PackageHosts {
                hosts: module.reaches().declared.clone(),
                any_host: module.reaches().any_host,
                address_field: module.reaches().address_field.clone(),
            })),
        }
    }

    /// The credential field whose address its user lends it (`lf.addressField`): a component's only, since only
    /// a component's requests are held to what it may reach.
    pub fn address_field(&self) -> Option<&str> {
        match self {
            Reach::Url(_) | Reach::Process(_) => None,
            #[cfg(feature = "wasm")]
            Reach::Component(module) => module.reaches().address_field.as_deref(),
        }
    }

    /// Where one call goes: its address, its process started when it is not
    /// up, or its component.
    pub async fn lease(&self) -> Result<Reached, String> {
        match self {
            Reach::Url(url) => Ok(Reached::Served(Lease::remote(url))),
            Reach::Process(process) => process.lease().await.map(Reached::Served).map_err(String::from),
            #[cfg(feature = "wasm")]
            Reach::Component(module) => Ok(Reached::Component(module.clone())),
        }
    }
}

/// Whether a module's URL is on this machine: a socket, or a loopback address over either scheme.
fn on_this_machine(url: &str) -> bool {
    match crate::module_transport::Address::parse(url) {
        Ok(crate::module_transport::Address::Unix { .. }) => true,
        Ok(crate::module_transport::Address::Tcp { host, .. }) => host == "localhost" || host.trim_start_matches('[').trim_end_matches(']').parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback()),
        Err(_) => false,
    }
}

/// Where one call goes, held for the call.
pub enum Reached {
    /// Over adapter protocol 2's HTTP, to this address.
    Served(Lease),
    #[cfg(feature = "wasm")]
    Component(Rc<ComponentModule>),
}

impl Reached {
    /// The address a served module answers at; None for one in this process.
    pub fn address(&self) -> Option<&str> {
        match self {
            Reached::Served(lease) => Some(&lease.address),
            #[cfg(feature = "wasm")]
            Reached::Component(_) => None,
        }
    }
}

/// One entry-position construction arg a module declares.
pub struct PositionArg {
    pub name: String,
    pub options_from: String,
    pub label: Option<String>,
}

impl RunningExternal {
    pub fn is_plugin(&self) -> bool {
        self.external.offers_plugins(self.plugins.is_some())
    }

    /// The construction args its manifest declares as entry positions (`positionArgs`).
    pub fn position_args(&self) -> Vec<PositionArg> {
        let declared = self.manifest_answer.get("positionArgs").and_then(Js::as_array).unwrap_or_default();
        declared
            .iter()
            .filter_map(|arg| {
                Some(PositionArg {
                    name: arg.get("name")?.as_str()?.to_string(),
                    options_from: arg.get("optionsFrom")?.as_str()?.to_string(),
                    label: arg.get("label").and_then(Js::as_str).map(str::to_string),
                })
            })
            .collect()
    }

    /// The position a construction with `args` (source text, by name) puts a
    /// connection of this module in: each declared position arg it gives a
    /// value, as the `settings` a call in that position carries. None for a
    /// construction in no position.
    pub fn position_settings(&self, args: &[(String, String)]) -> Option<serde_json::Value> {
        let declared = self.position_args();
        let settings: serde_json::Map<String, serde_json::Value> = declared
            .iter()
            .filter_map(|d| {
                let (_, raw) = args.iter().find(|(name, _)| *name == d.name)?;
                let value = unquoted(raw);
                (!value.is_empty()).then(|| (d.name.clone(), serde_json::Value::String(value)))
            })
            .collect();
        (!settings.is_empty()).then_some(serde_json::Value::Object(settings))
    }

    /// The package tag its plugins are imported from.
    pub fn plugin_package(&self) -> Option<&str> {
        self.plugins.as_ref()?.get("package")?.as_str()
    }
}

/// The `{ name, spec }` entries of a plugins declaration, in order.
pub fn plugin_entries(declared: Option<&Js>) -> Vec<(String, Js)> {
    declared
        .and_then(|d| d.get("plugins"))
        .and_then(Js::as_array)
        .unwrap_or(&[])
        .iter()
        .filter_map(|entry| Some((entry.get("name")?.as_str()?.to_string(), entry.get("spec")?.clone())))
        .collect()
}

/// A module's manifest answer as listen-fire reads it, and what it knows of the module beside it.
pub(crate) struct ManifestRead<'m> {
    pub module: &'m str,
    /// The package a refusal names, else the module's name.
    pub package: &'m str,
    pub reaching: Reaching,
    pub methods: &'m [String],
    /// A served module's settings file's `auth.field`.
    pub auth_field: Option<&'m str>,
    pub raw: &'m Js,
}

/// A manifest answer's credential declarations, held to every rule listen-fire holds them to when it
/// reads a manifest, and the settings it declares: the start of a module and `modules publish` read alike.
pub(crate) fn declarations_held(read: ManifestRead<'_>) -> Result<(Vec<Declaration>, Vec<String>), String> {
    let ManifestRead { module, package, reaching, methods, auth_field, raw } = read;
    let declared = declarations_of(raw).map_err(|error| error.text(module, |expected| shape_error("manifest", module, raw, expected)))?;
    let settings = setting_names(module, raw)?;
    let position_args = position_arg_names(raw);
    let inputs = Inputs { settings: &settings, position_args: &position_args, auth_field };
    refuse_declarations(&DeclaredBy { module, package, reaching, methods, inputs }, &declared)?;
    Ok((declared, settings))
}

/// The names of the construction args a manifest answer declares as entry positions (`positionArgs`).
fn position_arg_names(manifest: &Js) -> Vec<String> {
    manifest.get("positionArgs").and_then(Js::as_array).into_iter().flatten().filter_map(|arg| arg.get("name").and_then(Js::as_str).map(str::to_string)).collect()
}

/// The settings a module may not declare: each is kept in the install's entry beside the module's
/// own, and read by listen-fire (the state id; the roots a role module's TLS is checked against). Through
/// its default a module could choose it.
pub const KEPT_SETTINGS: [&str; 2] = [crate::secrets::STATE_ID_FIELD, crate::secrets::TLS_ROOTS_FIELD];

/// The names of the settings a manifest answer declares (`settings`), none of them one listen-fire keeps.
fn setting_names(module: &str, manifest: &Js) -> Result<Vec<String>, String> {
    let names: Vec<String> = manifest.get("settings").and_then(Js::as_array).into_iter().flatten().filter_map(|s| s.get("name").and_then(Js::as_str).map(str::to_string)).collect();
    if let Some(reserved) = KEPT_SETTINGS.iter().find(|reserved| names.iter().any(|name| name.eq_ignore_ascii_case(reserved))) {
        return Err(format!("module \"{module}\" declares a setting named {reserved}, which listen-fire keeps for itself"));
    }
    Ok(names)
}

/// The plugin external that serves `plugin`, and the name it declares it
/// under. `plugin` is a catalog key (module and name: `@lf/web/render`), or a
/// bare name that only one module serves; a bare name several serve is refused
/// naming them.
pub fn plugin_target<'r>(running: &'r [std::rc::Rc<RunningExternal>], plugin: &str) -> Result<Option<(&'r RunningExternal, String)>, String> {
    let served: Vec<(&RunningExternal, String, String)> = running
        .iter()
        .flat_map(|r| {
            let package = r.plugin_package().unwrap_or("").to_string();
            plugin_entries(r.plugins.as_ref()).into_iter().map(move |(name, _)| (&**r, package.clone(), name))
        })
        .collect();
    let spelled = |name: &str| name.replace('-', "_");
    if let Some((r, _, name)) = served.iter().find(|(_, package, name)| movement_parser::catalog::packages::plugin_key(package, &spelled(name)) == plugin) {
        return Ok(Some((r, name.clone())));
    }
    let bare = spelled(plugin);
    let named: Vec<_> = served.iter().filter(|(_, _, name)| spelled(name) == bare).collect();
    match named.as_slice() {
        [] => Ok(None),
        [(r, _, name)] => Ok(Some((r, name.clone()))),
        many => Err(format!(
            "plugin \"{plugin}\" is served by more than one module ({}): import the module you mean",
            many.iter().map(|(_, package, _)| package.as_str()).collect::<Vec<_>>().join(", ")
        )),
    }
}

/// Why a call to a module got no answer of its own.
#[derive(Debug, Clone, PartialEq)]
pub enum Unanswered {
    /// Nothing answered: the module did not start, the connection failed,
    /// or something in between answered an HTTP error.
    Unreachable(String),
    /// The module answered, with an error of its own (or a malformed answer).
    Refused(String),
    /// The module answered `budget_spent`: a model ask it made was refused past the run's budget.
    BudgetSpent(String),
}

impl Unanswered {
    /// A send's failure: one that reached nothing is out of reach, any other refused.
    pub fn of(error: crate::credential_calls::SendError) -> Unanswered {
        use crate::credential_calls::SendError;
        use crate::protocol::RpcError;
        match error {
            SendError::Rpc(error @ (RpcError::Unreachable(_) | RpcError::Unanswered(_) | RpcError::Transport { .. })) => Unanswered::Unreachable(error.message()),
            SendError::Rpc(error) if error.is_budget_spent() => Unanswered::BudgetSpent(error.message()),
            other => Unanswered::Refused(String::from(other)),
        }
    }
}

impl From<Unanswered> for String {
    fn from(unanswered: Unanswered) -> String {
        match unanswered {
            Unanswered::Unreachable(message) | Unanswered::Refused(message) | Unanswered::BudgetSpent(message) => message,
        }
    }
}

/// One call to a module: as `credential` (one connection's, or none), the
/// construction's position args (`settings`) carried on it.
pub struct ModuleCall<'c> {
    pub credentials: &'c Credentials,
    pub credential: Option<&'c Credential>,
    pub tenant: &'c str,
    pub method: &'c str,
    pub params: serde_json::Value,
    pub settings: Option<serde_json::Value>,
    pub origin: CallOrigin<'c>,
}

/// `call` to a running module, saying whether a failure is the module's
/// own answer or no answer at all.
pub async fn rpc_reaching(running: &RunningExternal, call: ModuleCall<'_>) -> Result<Js, Unanswered> {
    let reached = running.reach.lease().await.map_err(Unanswered::Unreachable)?;
    let target = Target {
        external: &running.external,
        reached: &reached,
        declarations: &running.credential_declarations,
        methods: &running.methods,
        settings: &running.settings,
        limits: &running.limits,
        inbound_url: running.inbound_url.as_deref(),
        served_address_field: running.served_address_field.as_deref(),
    };
    call_reaching(&target, call).await
}

/// A position arg's source text as its value: a quoted string loses its quotes.
fn unquoted(raw: &str) -> String {
    let trimmed = raw.trim();
    match trimmed.strip_prefix('"').and_then(|t| t.strip_suffix('"')) {
        Some(inner) => inner.replace("\\\"", "\"").replace("\\\\", "\\"),
        None => trimmed.to_string(),
    }
}

async fn call(target: &Target<'_>, credentials: &Credentials, tenant: &str, method: &str, params: serde_json::Value) -> Result<Js, String> {
    let credential = credential_for(credentials, &target.external.manifest.name);
    Ok(call_reaching(target, ModuleCall { credentials, credential, tenant, method, params, settings: None, origin: CallOrigin::Command(crate::credential_calls::StateOf::none()) }).await?)
}

async fn call_reaching(target: &Target<'_>, call: ModuleCall<'_>) -> Result<Js, Unanswered> {
    let ModuleCall { credentials, credential, tenant, method, params, settings, origin } = call;
    let signer = signer_of(credentials, &target.external.manifest.name, credential);
    send(target, credentials, credential, signer, Sending { tenant, method, cache_scope_id: "<none>", params, settings, kit_label: crate::protocol::kit_call_label(method), origin }).await.map_err(Unanswered::of)
}

/// Each name the program imports or connects, with whether it is a plugin's.
fn imported_names(program: &Program) -> Vec<(bool, String)> {
    let mut imported = Vec::new();
    for statement in &program.statements {
        let Statement::Import(import) = statement else { continue };
        if let ImportSource::Builtin { namespace } = &import.source
            && (namespace == "adapters" || namespace == "plugins")
        {
            imported.extend(import.names.iter().map(|n| (namespace == "plugins", n.name.clone())));
        }
    }
    imported.extend(crate::secrets::Named::of(program).adapters().map(|adapter| (false, adapter)));
    imported
}

/// Each place a program imports or connects a retired module (crate::core::RETIRED_MODULES), with
/// the module. The parser reads `` `@lf/system` `` as `system`, in an import from adapters and after
/// `connect` alike, so a bare name there is read as a module of the `@lf` scope, as
/// `addable_adapters` reads it. A connect of a name an import binds is the import's, and one
/// written with `#` is the project's own module.
pub fn retired_in(program: &Program) -> Vec<(movement_parser::ast::Span, &'static crate::core::RetiredModule)> {
    let package = |name: &str| if name.starts_with('@') { name.to_string() } else { format!("@lf/{name}") };
    let mut found = Vec::new();
    let mut imported: Vec<&str> = Vec::new();
    for statement in &program.statements {
        let Statement::Import(import) = statement else { continue };
        let ImportSource::Builtin { namespace } = &import.source else { continue };
        if namespace != "adapters" && namespace != "plugins" {
            continue;
        }
        for name in &import.names {
            imported.push(name.alias.as_deref().unwrap_or(&name.name));
            let module = if namespace == "adapters" { package(&name.name) } else { name.name.clone() };
            if let Some(retired) = crate::core::retired_module(&module) {
                found.push((import.span, retired));
            }
        }
    }
    let named = crate::secrets::Named::of(program);
    for construct in named.constructs.iter().filter(|c| !c.own && !imported.contains(&c.callee.as_str())) {
        if let Some(retired) = crate::core::retired_module(&package(&construct.callee)) {
            found.push((construct.span, retired));
        }
    }
    found.sort_by_key(|(span, _)| (span.start.line, span.start.col));
    found
}

/// An adapter a program names that might be a module from the registry: the name as the
/// checker prints it, and the module `listen-fire add` would be given for it.
pub struct Addable {
    pub adapter: String,
    pub module: String,
}

impl Addable {
    /// The checker's message for this adapter when the catalog lacks it.
    pub fn unknown_message(&self) -> String {
        format!("Unknown adapter '{}' in 'adapters'", self.adapter)
    }

    pub fn hint(&self) -> String {
        crate::installed::add_hint(&self.adapter, &self.module)
    }
}

/// The adapters the program names whose name could be a module's and that this listen-fire
/// does not carry. The parser reads `@lf/airtable` as `airtable`, so a bare name is read as a
/// module of the `@lf` scope. Whether anything else supplies the adapter is the catalog's to
/// say: the checker only reports an adapter the catalog lacks.
pub fn addable_adapters(program: &Program) -> Vec<Addable> {
    let mut found: Vec<Addable> = Vec::new();
    for (_, adapter) in imported_names(program).into_iter().filter(|(plugin, _)| !plugin) {
        let module = if adapter.starts_with('@') { adapter.clone() } else { format!("@lf/{adapter}") };
        // The kit's own module is connected in the kit's project, so the catalog has its adapter and the checker never asks for its hint.
        if crate::installed::is_module_name(&module) && release_module(&module).is_none() && !found.iter().any(|a| a.adapter == adapter) {
            found.push(Addable { adapter, module });
        }
    }
    found
}

/// Whether an external may serve plugins before it has started: a settings file says so, and a component installed from a registry has none, so only
/// its answer will.
fn may_offer_plugins(external: &External) -> bool {
    external.manifest.kind == "plugin" || external.manifest.component.is_some()
}

/// Whether an external may ask the host's models door, which a program's text does not show: one whose settings
/// file (`capabilities:`, for a process, a served module or a Node module) or installed component manifest
/// declares the `models` capability. An adapter served as a module is lent the door too, but nothing
/// declares that it asks unless it says so, so it is not counted: every project with a served adapter would be held to a models module.
pub fn may_ask_a_model(external: &External) -> bool {
    if external.manifest.declares_models() {
        return true;
    }
    let Some(registry) = external.installed.as_ref().and_then(|installed| installed.locked.registry()) else { return false };
    match crate::installed::ModuleManifest::parse(&registry.manifest).map(|manifest| manifest.runs) {
        Ok(crate::installed::Runs::Component { capabilities, .. }) => capabilities.contains(&crate::capabilities::Capability::Models),
        Ok(crate::installed::Runs::Remote { .. } | crate::installed::Runs::Mcp { .. }) | Err(_) => false,
    }
}

/// The externals the files connect or import (`from adapters`, `from
/// plugins`), by name or by the module they serve; an external that takes a run host
/// unit's name always (it replaces the unit, imported or not). A plugin
/// import no external is named for is found in a plugin external's
/// manifest, so then every plugin external is needed. `also`: any other
/// external the caller needs.
pub fn needed_externals(externals: Vec<External>, files: &[std::rc::Rc<Parsed>], also: impl Fn(&External) -> bool) -> Vec<External> {
    let imported: Vec<(bool, String)> = files.iter().filter_map(|file| file.program.as_ref().ok()).flat_map(imported_names).collect();
    let names = |e: &External, name: &str| e.manifest.name == name || e.manifest.module_name() == Some(name);
    let unnamed_plugin = imported.iter().any(|(plugin, name)| *plugin && !externals.iter().any(|e| names(e, name)));
    externals
        .into_iter()
        .filter(|e| {
            movement_parser::version::RUN_HOST_UNITS.contains(&e.manifest.name.as_str())
                || imported.iter().any(|(_, name)| names(e, name))
                || (unnamed_plugin && may_offer_plugins(e))
                || also(e)
        })
        .collect()
}

/// Why `install` cannot be used: it holds a setting its module's manifest
/// retires (`retiredSettings`), refused with the module's own `instead`. A
/// setting is kept with the connection, in listen-fire's own configuration,
/// not in a movement's text, so no upgrade can rewrite it: listen-fire
/// refuses the connection until the author has written the replacement and
/// removed the setting.
fn retired_setting_refusal(listen: &Obj, install: Option<&Credential>) -> Option<String> {
    let install = install?;
    let retired = listen.get("retiredSettings")?.as_array()?;
    retired.iter().find_map(|entry| {
        let name = entry.get("name")?.as_str()?;
        let instead = entry.get("instead")?.as_str()?;
        install.fields.contains_key(name).then(|| format!("{}: the setting `{name}` is retired: {instead}", install.name))
    })
}

/// Read every external's manifest, its process started on that first call
/// (and its runtime checked before). The externals start together: a
/// project's start is its slowest module's, not the sum of them.
pub async fn start_externals(project: &Project, externals: &[External], credentials: &Credentials, tenant: &str) -> Result<Vec<RunningExternal>, String> {
    crate::module_hosts::configure(project.module_idle_timeout, project.call_timeout);
    crate::module_hosts::configure_answer_limit(project.answer_bytes);
    // Every process registered before any starts, so the shared host
    // starts once with all its modules.
    let mut starting = Vec::new();
    for external in externals {
        if let (Some(runtime), None) = (external.manifest.runtime(), &external.manifest.url) {
            crate::module_hosts::check_runtime(&external.manifest.name, runtime)?;
        }
        starting.push(Starting {
            external,
            reach: reach(project, external, credentials)?,
            package: package_of(&project.root, external),
            served_address_field: served_address_field(&project.root, external)?,
        });
    }
    let started = movement_engine::executor::join_all(starting.into_iter().map(|starting| start_external(starting, credentials, tenant)).collect()).await;
    let base = project.public_url.as_deref().or(crate::serve::host_url());
    started
        .into_iter()
        .map(|running| {
            running.map(|mut running| {
                running.inbound_url = base.and_then(|base| inbound_url(base, &running, credentials));
                running
            })
        })
        .collect()
}

/// `<base>/api/public/webhook-sync/<provider>/<install>`: the door the
/// install's inbound requests reach `running` at (crate::doors), each
/// segment percent-encoded. None when it takes no inbound requests or has
/// no install.
fn inbound_url(base: &str, running: &RunningExternal, credentials: &Credentials) -> Option<String> {
    let provider = &running.inbound.as_ref()?.provider_key;
    let install = install_of(credentials, &running.external.manifest.name)?;
    let mut url = url::Url::parse(base).ok()?;
    url.path_segments_mut().ok()?.pop_if_empty().extend(["api", "public", "webhook-sync", provider, &install.name]);
    Some(url.to_string())
}

/// A component listen-fire was handed already loaded, started with no project around it and no credential,
/// to be asked what it states (`modules show <module folder>`).
#[cfg(feature = "wasm")]
pub async fn start_component_alone(external: &External, component: Rc<ComponentModule>) -> Result<RunningExternal, String> {
    let starting = Starting { external, reach: Reach::Component(component), package: Package::in_dir(&external.dir), served_address_field: None };
    start_external(starting, &Vec::new(), crate::check::LOCAL_TENANT).await
}

/// An external about to start: how it is reached, and the package a refusal of its protocol names.
pub(crate) struct Starting<'e> {
    pub(crate) external: &'e External,
    pub(crate) reach: Reach,
    pub(crate) package: Option<Package>,
    pub(crate) served_address_field: Option<String>,
}

/// One external's process started and its manifest read.
pub(crate) async fn start_external(starting: Starting<'_>, credentials: &Credentials, tenant: &str) -> Result<RunningExternal, String> {
    let Starting { external, reach, package, served_address_field } = starting;
    let name = &external.manifest.name;
    let install = install_of(credentials, name);
    let reached = reach.lease().await?;
    let target = Target { external, reached: &reached, declarations: &[], methods: &[], settings: &[], limits: &crate::limiter::ModuleLimits::default(), inbound_url: None, served_address_field: served_address_field.as_deref() };
    let raw = call(&target, credentials, tenant, "manifest", json!({})).await?;
    drop(reached);
    crate::protocol::protocol_standing(&raw, &Speaker { name, slot: None, package })?;
    let manifest = WireManifest::read(&raw).map_err(|expected| shape_error("manifest", name, &raw, &expected))?;
    if manifest.adapter_type != *name {
        return Err(format!("external folder \"{name}\" serves \"{}\"; the names must agree", manifest.adapter_type));
    }
    let (declared, settings) = declarations_held(ManifestRead {
        module: name,
        package: external.package().unwrap_or(name),
        reaching: reach.reaching(),
        methods: &manifest.methods,
        auth_field: external.manifest.auth.as_ref().map(|auth| auth.field.as_str()),
        raw: &raw,
    })?;
    let credential_declarations = with_install_endpoints(name, declared, install)?;
    let limits = crate::limiter::module_limits_of(&raw).map_err(|expected| shape_error("manifest", name, &raw, &expected))?;
    if let Some(refusal) = retired_setting_refusal(&manifest.listen, install) {
        return Err(refusal);
    }
    if external.manifest.kind == "plugin" && manifest.plugins.is_none() {
        return Err(format!("external \"{name}\" is a plugin external, but its manifest declares no plugins"));
    }
    Ok(RunningExternal {
        external: external.clone(),
        reach,
        supported_triggers: manifest.supported_triggers,
        listen: manifest.listen,
        methods: manifest.methods,
        runtime_capabilities: manifest.runtime_capabilities,
        webhook_event_type_id: manifest.webhook_event_type_id,
        plugins: manifest.plugins,
        credential_declarations,
        settings,
        limits,
        manifest_answer: raw,
        inbound: manifest.inbound,
        poll_interval_seconds: manifest.poll_interval_seconds,
        inbound_url: None,
        served_address_field,
    })
}

/// A served module's `lf.addressField`, from the package it is served from (`package_of`'s folder): the release's
/// or the kit's folder for its module, else its own folder. A module that is not served (a component reads its
/// own; a process or a URL declares none), or a package that names none, has none.
fn served_address_field(project_root: &Path, external: &External) -> Result<Option<String>, String> {
    let Some(module) = external.manifest.module.as_deref().filter(|_| external.installed.is_none()) else { return Ok(None) };
    let folder = bundled_module(project_root, module).map(PathBuf::from).unwrap_or_else(|| external.dir.clone());
    let Some(package) = std::fs::read(folder.join("package.json")).ok().and_then(|bytes| Js::parse(&bytes).ok()) else { return Ok(None) };
    let Some(declared) = package.get("lf").and_then(|lf| lf.get("addressField")) else { return Ok(None) };
    crate::installed::address_field_name(declared.as_str()).map(Some).map_err(|why| format!("external \"{}\": {module}: {why}", external.manifest.name))
}

/// The package an external serves, for a refusal to name: its built-in
/// module's folder in the release's bundle, else its own folder.
fn package_of(project_root: &Path, external: &External) -> Option<Package> {
    // The bundled package beside an installed module is another version.
    if external.installed.is_some() {
        return None;
    }
    let bundled = external.manifest.module_name().and_then(|module| bundled_module(project_root, module)).map(PathBuf::from);
    Package::in_dir(bundled.as_deref().unwrap_or(&external.dir))
}

/// The manifest answer's facts `check` reads, validated as `WireManifestResult` is.
struct WireManifest {
    adapter_type: String,
    supported_triggers: Vec<String>,
    listen: Obj,
    methods: Vec<String>,
    runtime_capabilities: Js,
    webhook_event_type_id: Option<String>,
    plugins: Option<Js>,
    inbound: Option<crate::inbound::Declaration>,
    poll_interval_seconds: Option<u64>,
}

impl WireManifest {
    fn read(raw: &Js) -> Result<WireManifest, String> {
        let strings = |key: &str| -> Result<Vec<String>, String> {
            raw.get(key)
                .and_then(Js::as_array)
                .and_then(|items| items.iter().map(|i| i.as_str().map(str::to_string)).collect::<Option<Vec<_>>>())
                .ok_or_else(|| format!("{key}: expected an array of strings"))
        };
        let adapter_type = raw.get("adapterType").and_then(Js::as_str).ok_or("adapterType: expected string")?.to_string();
        let supported_triggers = strings("supportedTriggers")?;
        let methods = strings("methods")?;
        let capabilities = raw.get("runtimeCapabilities");
        let flag = |path: &[&str]| path.iter().try_fold(capabilities, |v, k| v.map(|v| v.get(k))).flatten().is_some_and(|v| matches!(v, Js::Bool(_)));
        if !(flag(&["traversal", "incoming"]) && flag(&["traversal", "edgeProperties"]) && flag(&["resources"])) {
            return Err("runtimeCapabilities: expected { traversal: { incoming, edgeProperties }, resources }".into());
        }
        if raw.get("webhookEventTypeId").is_some_and(|v| v.as_str().is_none()) {
            return Err("webhookEventTypeId: expected string".into());
        }
        for trigger in &supported_triggers {
            if !TRIGGER_TYPES.contains(&trigger.as_str()) {
                return Err(format!("supportedTriggers: \"{trigger}\" is not a trigger type ({})", TRIGGER_TYPES.join(", ")));
            }
        }
        // As the schema parses it: the two declared members, in order.
        let traversal = capabilities.and_then(|c| c.get("traversal"));
        let runtime_capabilities = Js::Obj(crate::obj! {
            "traversal" => Js::Obj(crate::obj! {
                "incoming" => traversal.and_then(|t| t.get("incoming")).cloned().unwrap_or(Js::Null),
                "edgeProperties" => traversal.and_then(|t| t.get("edgeProperties")).cloned().unwrap_or(Js::Null),
            }),
            "resources" => capabilities.and_then(|c| c.get("resources")).cloned().unwrap_or(Js::Null),
        });
        let webhook_event_type_id = raw.get("webhookEventTypeId").and_then(Js::as_str).map(str::to_string);
        let plugins = plugins_declaration(raw, &methods)?;
        let inbound = raw.get("inbound").map(crate::inbound::Declaration::read).transpose().map_err(|issue| format!("inbound.{issue}"))?;
        let poll_interval_seconds = poll_declaration(raw, &methods)?;
        if raw.get("resendWindowSeconds").is_some() && resend_window_seconds(raw).is_none() {
            return Err("resendWindowSeconds: expected a positive whole number".into());
        }
        if raw.get("replaces").is_some() && replaces(raw).is_none() {
            return Err("replaces: expected an array of adapter names".into());
        }
        Ok(WireManifest {
            adapter_type,
            supported_triggers,
            listen: listen_declarations(raw)?,
            methods,
            runtime_capabilities,
            webhook_event_type_id,
            plugins,
            inbound,
            poll_interval_seconds,
        })
    }
}

/// How long a module's provider may re-send an arrival when the module
/// declares no `resendWindowSeconds` and lf.yaml names no `resendWindow`.
pub const DEFAULT_RESEND_WINDOW_MS: i64 = 3_600_000;

/// How long the module `name`'s provider may re-send an arrival, in
/// milliseconds: lf.yaml's `resendWindow` for it, else what its manifest
/// declares, else DEFAULT_RESEND_WINDOW_MS.
pub fn resend_window_ms(project: &crate::project::Project, name: &str, manifest: &Js) -> i64 {
    project.resend_window.get(name).copied().unwrap_or_else(|| {
        resend_window_seconds(manifest).and_then(|seconds| i64::try_from(seconds.saturating_mul(1000)).ok()).unwrap_or(DEFAULT_RESEND_WINDOW_MS)
    })
}

/// How long the module says a provider may re-send an arrival: a positive
/// whole number of seconds, or none.
pub fn resend_window_seconds(manifest: &Js) -> Option<u64> {
    match manifest.get("resendWindowSeconds") {
        Some(Js::Num(n)) => n.as_u64().filter(|s| *s > 0),
        _ => None,
    }
}

/// The adapter names the module takes the place of (`replaces`): a list of
/// non-empty names, or none.
pub fn replaces(manifest: &Js) -> Option<Vec<String>> {
    let names = manifest.get("replaces")?.as_array()?;
    names.iter().map(|name| name.as_str().filter(|name| !name.is_empty()).map(str::to_string)).collect()
}

/// `WirePollDeclaration`, paired with the `poll` method as the manifest
/// schema pairs them: its interval, a positive whole number of seconds.
fn poll_declaration(raw: &Js, methods: &[String]) -> Result<Option<u64>, String> {
    let lists = methods.iter().any(|m| m == "poll");
    let Some(declared) = raw.get("poll") else {
        return if lists { Err("poll: lists `poll` in methods but declares no `poll`".into()) } else { Ok(None) };
    };
    if !lists {
        return Err("methods: declares `poll` but does not list `poll` in methods".into());
    }
    match declared.get("intervalSeconds") {
        Some(Js::Num(n)) => n.as_u64().filter(|s| *s > 0).map(Some).ok_or_else(|| "poll.intervalSeconds: expected a positive whole number".into()),
        _ => Err("poll.intervalSeconds: expected a positive whole number".into()),
    }
}

/// `WirePluginsDeclaration`, paired with `invokePlugin` as the manifest
/// schema pairs them: a package tag and at least one `{ name, spec }`.
fn plugins_declaration(raw: &Js, methods: &[String]) -> Result<Option<Js>, String> {
    let lists = methods.iter().any(|m| m == "invokePlugin");
    let Some(declared) = raw.get("plugins") else {
        return if lists { Err("plugins: lists `invokePlugin` in methods but declares no `plugins`".into()) } else { Ok(None) };
    };
    if !lists {
        return Err("methods: declares `plugins` but does not list `invokePlugin` in methods".into());
    }
    if !declared.get("package").and_then(Js::as_str).is_some_and(|p| !p.is_empty()) {
        return Err("plugins.package: expected a non-empty string".into());
    }
    let entries = declared.get("plugins").and_then(Js::as_array).ok_or("plugins.plugins: expected an array")?;
    if entries.is_empty() {
        return Err("plugins.plugins: expected at least one plugin".into());
    }
    for entry in entries {
        if !entry.get("name").and_then(Js::as_str).is_some_and(|n| !n.is_empty()) || !matches!(entry.get("spec"), Some(Js::Obj(_))) {
            return Err("plugins.plugins: expected { name, spec } entries".into());
        }
    }
    Ok(Some(declared.clone()))
}

/// `WireListenDeclarations.parse`: the declarations, unknown keys stripped.
/// The keys 0.13 retired are refused at describe, read off the manifest
/// itself (crate::schema::RETIRED_MANIFEST_KEYS).
fn listen_declarations(raw: &Js) -> Result<Obj, String> {
    let mut out = Obj::new();
    if let Some(value) = raw.get("listenSettingsBecome") {
        let parsed = settings_become(value)?;
        let stored = serde_json::to_string(&parsed).map_err(|e| format!("listenSettingsBecome: {e}"))?;
        out.insert("listenSettingsBecome".into(), Js::parse(stored.as_bytes()).map_err(|e| format!("listenSettingsBecome: {e}"))?);
    }
    if let Some(value) = raw.get("listensLimitedBefore") {
        let release = value.as_str().filter(|release| movement_parser::version::compatibility_key(release).is_ok());
        let release = release.ok_or("listensLimitedBefore: expected a release (0.16.0)")?;
        out.insert("listensLimitedBefore".into(), Js::str(release));
    }
    if let Some(value) = raw.get("retiredSettings") {
        let entries = value.as_array().ok_or("retiredSettings: expected an array")?;
        let named = |entry: &Js, key: &str| entry.get(key).and_then(Js::as_str).filter(|text| !text.is_empty()).map(str::to_string);
        let mut retired = Vec::new();
        for entry in entries {
            let (Some(name), Some(instead)) = (named(entry, "name"), named(entry, "instead")) else {
                return Err("retiredSettings: expected { name, instead } entries".into());
            };
            retired.push(Js::Obj(Obj::from([("name".to_string(), Js::str(name)), ("instead".to_string(), Js::str(instead))])));
        }
        out.insert("retiredSettings".into(), Js::Arr(retired));
    }
    Ok(out)
}

/// A manifest's `listenSettingsBecome`, read as the catalog types it, as
/// `WireListenDeclarations` reads it: unknown keys stripped, the empty names
/// refused in the same words. Whether its path names edges the module
/// describes is judged at describe.
pub fn settings_become(value: &Js) -> Result<movement_parser::catalog::types::SettingsBecome, String> {
    let refused = |e: &dyn std::fmt::Display| format!("listenSettingsBecome: {e}");
    let mut raw: serde_json::Value = serde_json::from_str(&value.to_json()).map_err(|e| refused(&e))?;
    normalised_mapping(&mut raw, true)?;
    serde_json::from_value(raw).map_err(|e| refused(&e))
}

/// One mapping of `listenSettingsBecome` as `WireListenDeclarations` reads
/// it, in place: unknown keys stripped (a `byEvent` mapping's own `byEvent`
/// too), the empty names refused in the same words.
fn normalised_mapping(raw: &mut serde_json::Value, top: bool) -> Result<(), String> {
    let Some(object) = raw.as_object_mut() else { return Err("listenSettingsBecome: expected an object".into()) };
    object.retain(|k, _| ["path", "aliases", "paramFrom", "keys", "fieldChange", "changed", "alsoArrivesOn"].contains(&k.as_str()) || (top && k == "byEvent"));
    let empties = |value: Option<&serde_json::Value>| value.and_then(serde_json::Value::as_array).map(|items| items.iter().map(|i| i.as_str().is_some_and(str::is_empty)).collect::<Vec<_>>());
    if empties(object.get("path")).is_some_and(|empties| empties.is_empty()) {
        return Err("listenSettingsBecome.path: expected at least one edge".into());
    }
    if empties(object.get("path")).is_some_and(|empties| empties.contains(&true)) {
        return Err("listenSettingsBecome.path: expected non-empty edge names".into());
    }
    if empties(object.get("aliases")).is_some_and(|empties| empties.contains(&true)) {
        return Err("listenSettingsBecome.aliases: expected non-empty aliases".into());
    }
    if object.get("paramFrom").and_then(serde_json::Value::as_str).is_some_and(str::is_empty) {
        return Err("listenSettingsBecome.paramFrom: expected a non-empty string".into());
    }
    if object.get("changed").is_some_and(|v| v.as_str().is_none_or(str::is_empty)) {
        return Err("listenSettingsBecome.changed: expected a non-empty string".into());
    }
    let edges = |path: &serde_json::Value| path.as_array().is_some_and(|edges| !edges.is_empty() && edges.iter().all(|e| e.as_str().is_some_and(|e| !e.is_empty())));
    if object.get("alsoArrivesOn").is_some_and(|v| !v.as_array().is_some_and(|paths| paths.iter().all(edges))) {
        return Err("listenSettingsBecome.alsoArrivesOn: expected paths of non-empty edge names, each at least one edge".into());
    }
    if let Some(keys) = object.get_mut("keys").and_then(serde_json::Value::as_object_mut) {
        for key in keys.values_mut() {
            let Some(key) = key.as_object_mut() else { continue };
            key.retain(|k, _| ["hop", "field", "op", "values", "absent", "absentField", "lowercase"].contains(&k.as_str()));
            if key.get("field").and_then(serde_json::Value::as_str).is_some_and(str::is_empty) {
                return Err("listenSettingsBecome.keys.field: expected a non-empty string".into());
            }
            if key.get("absentField").and_then(serde_json::Value::as_str).is_some_and(str::is_empty) {
                return Err("listenSettingsBecome.keys.absentField: expected a non-empty string".into());
            }
            let texts = |v: &serde_json::Value| v.is_string() || v.as_array().is_some_and(|items| items.iter().all(serde_json::Value::is_string));
            if key.get("absent").is_some_and(|v| !texts(v)) {
                return Err("listenSettingsBecome.keys.absent: expected a text or a list of texts".into());
            }
            let spelled = |v: &serde_json::Value| v.as_object().is_some_and(|values| values.values().all(|v| v.is_string() || v.is_boolean() || v.is_null()));
            if key.get("values").is_some_and(|v| !spelled(v)) {
                return Err("listenSettingsBecome.keys.values: expected each value spelled as a text, true, false or null".into());
            }
            if key.get("lowercase").is_some_and(|v| !v.is_boolean()) {
                return Err("listenSettingsBecome.keys.lowercase: expected true or false".into());
            }
        }
    }
    if let Some(change) = object.get_mut("fieldChange").and_then(serde_json::Value::as_object_mut) {
        change.retain(|k, _| ["hop", "field", "becomes", "current", "previous"].contains(&k.as_str()));
        for name in ["field", "becomes", "current", "previous"] {
            if change.get(name).and_then(serde_json::Value::as_str).is_some_and(str::is_empty) {
                return Err(format!("listenSettingsBecome.fieldChange.{name}: expected a non-empty string"));
            }
        }
    }
    if let Some(ways) = object.get_mut("byEvent").and_then(serde_json::Value::as_object_mut) {
        for way in ways.values_mut() {
            normalised_mapping(way, false)?;
        }
    }
    Ok(())
}


/// A module's own env, with `{lf}` standing for the module's own folder
/// (`.lf/externals/<name>/`), never the project's `.lf`, which holds listen-fire's
/// state and the secrets.
fn module_env(env: &BTreeMap<String, String>, module_dir: &Path) -> BTreeMap<String, String> {
    let dir = module_dir.display().to_string();
    env.iter().map(|(k, v)| (k.clone(), v.replace("{lf}", &dir))).collect()
}

/// How `external` is reached: its URL, its component, or the process
/// listen-fire starts for it — a place in the shared host for a trusted
/// module whose install sets only per-module settings, else a process of its
/// own.
fn reach(project: &Project, external: &External, credentials: &Credentials) -> Result<Reach, String> {
    let name = &external.manifest.name;
    if let Some(url) = &external.manifest.url {
        return Ok(Reach::Url(url.clone()));
    }
    if let Some(start) = external.installed.as_ref().and_then(crate::node_start::module_start) {
        return node_module_reach(project, name, start);
    }
    let base_url_override = install_field(install_of(credentials, name), BASE_URL_OVERRIDE_FIELD);
    if let Some(component) = &external.manifest.component {
        #[cfg(feature = "wasm")]
        let cache_dir = cache_dir();
        #[cfg(not(feature = "wasm"))]
        let cache_dir = None;
        return component_reach(external, component, ComponentConfig { project_root: &project.root, base_url_override, call_deadline: project.call_timeout, cache_dir });
    }
    let state_dir = project.lf_dir.join("externals").join(name);
    std::fs::create_dir_all(&state_dir).map_err(|e| format!("{}: {e}", state_dir.display()))?;
    let mut own_env = module_env(&external.manifest.env, &state_dir);
    // A module keeps its `ctx.kv` in its own folder unless its install says
    // where (module-kit's file kv): per install, kept with the project.
    if external.manifest.module.is_some() {
        own_env.entry("MODULE_STATE_DIR".into()).or_insert_with(|| state_dir.display().to_string());
    }
    if let Some(url) = base_url_override.filter(|_| external.manifest.module.is_some()) {
        own_env.insert("MODULE_BASE_URL_OVERRIDE".into(), url.to_string());
    }
    let asker = crate::host_tokens::Asker { name: name.clone(), declares_models: external.manifest.declares_models(), role: None };
    let shareable = external.manifest.module.as_ref().is_some_and(|module| {
        shares_host(&external.manifest, &served_from(&project.root, module))
            && crate::module_hosts::is_mount_path(name)
            && own_env.keys().all(|k| crate::module_hosts::PER_MODULE_ENV.contains(&k.as_str()))
    });
    let token_key = if shareable { "shared".to_string() } else { format!("own:{name}") };
    let host_env = host_env(&token_key, asker)?;
    let launch = |command_line: &[String], dir: &Path, env: Vec<(String, String)>| -> Result<Launch, String> {
        let (program, args) = command_line.split_first().ok_or_else(|| format!("external \"{name}\" has no command"))?;
        Ok(Launch { program: program.clone(), args: args.to_vec(), dir: dir.to_path_buf(), env, start_timeout: project.start_timeout, node: None })
    };
    let Some(module) = &external.manifest.module else {
        let command = external.manifest.command.as_deref().unwrap_or_default();
        return Ok(Reach::Process(ModuleProcess::isolated(name, launch(command, &external.dir, [host_env, own_env.into_iter().collect()].concat())?)));
    };
    let from = served_from(&project.root, module);
    let module = from.text().to_string();
    let serve = serve_module_command(project, name)?;
    if shareable {
        let mount = Mount { path: name.clone(), module, dir: external.dir.clone(), env: own_env };
        return Ok(Reach::Process(ModuleProcess::shared(mount, launch(&serve, &project.root, host_env)?)));
    }
    let served = [serve, vec![module]].concat();
    Ok(Reach::Process(ModuleProcess::isolated(name, launch(&served, &external.dir, [host_env, own_env.into_iter().collect()].concat())?)))
}

/// What every process listen-fire starts for an external is given: the path, the browser's variables, the address
/// of its doors and the token of its own at them.
fn host_env(token_key: &str, asker: crate::host_tokens::Asker) -> Result<Vec<(String, String)>, String> {
    let host_token = crate::host_tokens::token_for(token_key, asker)?;
    Ok([("PATH".to_string(), std::env::var("PATH").unwrap_or_default())]
        .into_iter()
        .chain(crate::remote_slots::browser_env())
        .chain(crate::serve::externals_host_url().map(|url| ("LF_HOST_URL".to_string(), url.to_string())))
        .chain([("LF_HOST_TOKEN".to_string(), host_token)])
        .collect())
}

/// An adapter or a plugin installed as a Node module: a process of its own whose command is read from its package's
/// install entry as it starts (`NodeStart::launch`), its `env` added to the host's.
fn node_module_reach(project: &Project, name: &str, start: crate::node_start::NodeStart) -> Result<Reach, String> {
    let asker = crate::host_tokens::Asker { name: name.to_string(), declares_models: start.declares_models(), role: None };
    let launch = Launch { program: String::new(), args: Vec::new(), dir: project.root.clone(), env: host_env(&format!("own:{name}"), asker)?, start_timeout: project.start_timeout, node: Some(start) };
    Ok(Reach::Process(ModuleProcess::isolated(name, launch)))
}

/// What a component is run with, from the module's install and credentials.
#[cfg_attr(not(feature = "wasm"), allow(dead_code))]
struct ComponentConfig<'c> {
    /// Where the kit's own module is found, when this is the kit's project.
    project_root: &'c Path,
    /// The install's `--base-url`, lent to the module as a served one's
    /// MODULE_BASE_URL_OVERRIDE is.
    base_url_override: Option<&'c str>,
    call_deadline: std::time::Duration,
    /// Where compiled components are kept; a test points it at a folder of its own.
    cache_dir: Option<PathBuf>,
}

#[cfg(not(feature = "wasm"))]
fn component_reach(external: &External, _component: &str, _config: ComponentConfig<'_>) -> Result<Reach, String> {
    Err(format!("external \"{}\": this build of listen-fire has no WebAssembly support", external.manifest.name))
}

/// The module's component, loaded once for the whole program: every
/// project that runs it, with the same hosts and base URL, shares one
/// instance, so its caches outlive a call as a served module's do.
#[cfg(feature = "wasm")]
fn component_reach(external: &External, component: &str, config: ComponentConfig<'_>) -> Result<Reach, String> {
    let declared = match &external.installed {
        Some(installed) => {
            let ready = installed.verify()?;
            installed.check_protocol()?;
            DeclaredComponent::installed(ready)
        }
        None => {
            let folder = bundled_module(config.project_root, component).ok_or_else(|| DeclaredComponent::not_bundled(&external.manifest.name, component))?;
            DeclaredComponent::in_folder(&external.manifest.name, component, Path::new(&folder))?
        }
    };
    load_component(Declaring { external, declared, config })
}

/// One module's declared component, to be loaded for `external`.
#[cfg(feature = "wasm")]
struct Declaring<'d> {
    external: &'d External,
    declared: DeclaredComponent,
    config: ComponentConfig<'d>,
}

#[cfg(feature = "wasm")]
fn load_component(declaring: Declaring<'_>) -> Result<Reach, String> {
    use std::collections::HashMap;
    thread_local! {
        static LOADED: std::cell::RefCell<HashMap<String, Rc<ComponentModule>>> = std::cell::RefCell::default();
    }
    let Declaring { external, declared, config } = declaring;
    let name = &external.manifest.name;
    let DeclaredComponent { path, reaches, reaches_any_host, address_field, capabilities, checked } = declared;
    let origins: Vec<module_component::Origin> = config.base_url_override.and_then(module_component::Origin::of).into_iter().collect();
    let checksum = checked.as_ref().map(|checked| checked.checksum.as_str());
    let any_host = reaches_any_host.is_some();
    let key = LoadKey { path: &path, declared: &reaches, any_host, address_field: address_field.as_deref(), capabilities: &capabilities, checksum, base_url_override: config.base_url_override, call_deadline: config.call_deadline }.text();
    if let Some(loaded) = LOADED.with_borrow(|loaded| loaded.get(&key).cloned()) {
        return Ok(Reach::Component(loaded));
    }
    let module_name = external.package().unwrap_or(name);
    let loading = module_component::Loading {
        reaches: module_component::Reaches { declared: reaches, origins, address_field, any_host },
        base_url_override: config.base_url_override.map(str::to_string),
        call_deadline: config.call_deadline,
        cache_dir: config.cache_dir.map(|dir| dir.join("components")),
        contract: module_component::Contract::Adapter,
        connecting: module_component::Connecting::Refused(module_component::LENDS_ONLY_TO_A_ROLE.to_owned()),
        models: if capabilities.contains(&crate::capabilities::Capability::Models) {
            module_component::AskingModels::To(crate::llm_calls::adapter_door())
        } else {
            module_component::AskingModels::Refused(module_component::MODELS_ONLY_TO_A_DECLARING_MODULE.to_owned())
        },
        memory_limit: module_component::MEMORY_LIMIT,
        declared: crate::capabilities::declared_per_call(module_name, &capabilities),
        module: module_name.to_owned(),
        sent_limit: module_component::BYTES_PER_CALL,
        request_bounds: crate::request_gate::request_bounds(),
        calls_at_once: None,
        calls_waiting: None,
        // An adapter's lending is the same in the kit's project as anywhere (the coordinator's ruling).
        withholding: None,
    };
    let loaded = match checked {
        Some(checked) => ComponentModule::load_bytes(&checked.bytes, loading),
        None => ComponentModule::load(&path, loading),
    };
    let module = Rc::new(loaded.map_err(|error| format!("external \"{name}\": {error}"))?);
    // The comparison `check` makes of the same lock, so a run loads only what `check` passes.
    crate::role_contract::compiled_agrees(crate::role_contract::Declaring { written: module_name, role: None, declared: &capabilities }, &module).map_err(|refusal| format!("external \"{name}\": {refusal}"))?;
    LOADED.with_borrow_mut(|loaded| loaded.insert(key, module.clone()));
    Ok(Reach::Component(module))
}

/// The origin a call made with a credential whose fields are `fields` is lent: the scheme, host and port of
/// the address in the field the module's package names (`lf.addressField`, compared as `same_name` compares),
/// read as the call reads the credential. One instance serves every credential of the module, so each call
/// carries its own and no other call's; an address changed since the module loaded is lent at the next call.
/// An address that is no http or https URL with a host lends nothing; `credential add` refuses one as it is typed.
#[cfg(feature = "wasm")]
pub fn lent_to_a_call(address_field: Option<&str>, fields: &crate::secrets_family::Fields) -> Option<module_component::Origin> {
    let field = address_field?;
    fields.iter().find(|(name, _)| crate::secrets::same_name(name, field)).and_then(|(_, address)| module_component::Origin::of(address))
}

/// What an address a person types (a credential's address field, `--base-url`) lends: its origin, or why it
/// lends nothing. The reason never quotes the address, which may hold a password or a key in its query.
pub fn typed_address_origin(address: &str) -> Result<String, &'static str> {
    if holds_user_info(address) {
        return Err(ADDRESS_HOLDS_USER_INFO);
    }
    lent_origin(address).ok_or_else(|| if writes_a_port_that_is_none(address) { ADDRESS_PORT_NOT_READ } else { ADDRESS_NOT_READ })
}

/// Why a typed address whose port is not a number from 1 to 65535 is refused, rather than lent its scheme's own port.
pub const ADDRESS_PORT_NOT_READ: &str = "must write its port as a number from 1 to 65535";

/// Why a typed address with a user name or password is refused: the request check reads past them, and they are secrets.
pub const ADDRESS_HOLDS_USER_INFO: &str = "may not hold a user name or password: put them in the credential's own fields";

/// Why a typed address the request check cannot read is refused.
pub const ADDRESS_NOT_READ: &str = "must be an http or https URL with a host";

/// The authority of `address`: between `//` and the path, query or fragment.
fn authority_of(address: &str) -> &str {
    let after_scheme = address.split_once("//").map_or("", |(_, rest)| rest);
    after_scheme.split(['/', '?', '#']).next().unwrap_or_default()
}

fn holds_user_info(address: &str) -> bool {
    authority_of(address).contains('@')
}

/// Whether `address` writes, after its host, a port that is not a number from 1 to 65535: only to say why it lends nothing.
fn writes_a_port_that_is_none(address: &str) -> bool {
    let after_host = authority_of(address).rsplit_once(']').map_or(authority_of(address), |(_, rest)| rest);
    after_host.split_once(':').is_some_and(|(_, port)| !port.is_empty() && port.parse::<u16>().ok().is_none_or(|port| port == 0))
}

/// The origin an address lends a component (its scheme, host and port, the port written only when it is not the
/// scheme's own), read as the request check reads a request; None for an address that check cannot read. A build
/// without WebAssembly runs no component, and reads it as a browser does.
pub fn lent_origin(address: &str) -> Option<String> {
    #[cfg(feature = "wasm")]
    let origin = module_component::Origin::of(address).map(|origin| origin.to_string());
    #[cfg(not(feature = "wasm"))]
    let origin = url::Url::parse(address).ok().filter(|url| matches!(url.scheme(), "http" | "https") && url.host_str().is_some() && url.port() != Some(0)).map(|url| url.origin().ascii_serialization());
    origin
}

/// What a loaded component is shared under: one load per file, hosts, base URL
/// and deadline. A credential's address is no part of it: each call carries its own.
#[cfg(feature = "wasm")]
struct LoadKey<'k> {
    path: &'k Path,
    /// The hosts the module declares: an installed module's come from `lf.lock`, which can change while its file does not.
    declared: &'k [String],
    /// Whether the module declares `reachesAnyHost`: like its hosts, read from `lf.lock` for an installed module.
    any_host: bool,
    /// Its `addressField`, read from `lf.lock` for an installed module: the field a call may not update.
    address_field: Option<&'k str>,
    /// What the package declares: the load is only good for the declaration it was compared with.
    capabilities: &'k [crate::capabilities::Capability],
    /// An installed module's checksum, of the bytes that were checked and are loaded.
    checksum: Option<&'k str>,
    base_url_override: Option<&'k str>,
    call_deadline: std::time::Duration,
}

#[cfg(feature = "wasm")]
impl LoadKey<'_> {
    fn text(&self) -> String {
        let shared = format!(
            "{}\0{}\0{}\0{:?}\0{:?}\0{}\0{:?}",
            self.path.display(),
            self.declared.join(","),
            self.any_host,
            self.address_field,
            self.capabilities,
            self.base_url_override.unwrap_or_default(),
            self.call_deadline
        );
        // `install` and `update` replace an installed file at the same path,
        // so the checksum tells the new file from the loaded one.
        match self.checksum {
            Some(checksum) => format!("{shared}\0{checksum}"),
            None => shared,
        }
    }
}

/// Whether `module` (`@lf/airtable`) is a built-in module whose package
/// declares a WebAssembly component this build can run: `listen-fire
/// connect` installs it as that component, built or not yet (running it
/// refuses an unbuilt one, naming the build).
pub fn ships_component(project_root: &Path, module: &str) -> bool {
    cfg!(feature = "wasm")
        && bundled_module(project_root, module).is_some_and(|folder| {
            let manifest = std::fs::read(Path::new(&folder).join("package.json")).ok().and_then(|bytes| Js::parse(&bytes).ok());
            manifest.is_some_and(|manifest| manifest.get("lf").and_then(|lf| lf.get("component")).and_then(Js::as_str).is_some())
        })
}

/// listen-fire's cache folder: `LF_CACHE_DIR`, else `$XDG_CACHE_HOME/listen-fire`,
/// else `~/Library/Caches/listen-fire` on macOS and `~/.cache/listen-fire`
/// elsewhere. What is kept there is rebuilt when missing.
pub fn cache_dir() -> Option<PathBuf> {
    let var = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from);
    if let Some(dir) = var("LF_CACHE_DIR") {
        return Some(dir);
    }
    if let Some(dir) = var("XDG_CACHE_HOME") {
        return Some(dir.join("listen-fire"));
    }
    let home = var("HOME")?;
    Some(match cfg!(target_os = "macos") {
        true => home.join("Library/Caches/listen-fire"),
        false => home.join(".cache/listen-fire"),
    })
}

/// What a module declares of its component: a built-in module's package
/// (`"lf": { "component", "reaches" }`), or an installed module's manifest.
#[cfg(feature = "wasm")]
struct DeclaredComponent {
    path: PathBuf,
    reaches: Vec<String>,
    /// Why the module cannot name its hosts (`lf.reachesAnyHost`), when it says so.
    reaches_any_host: Option<String>,
    /// The credential field whose address its user lends it (`lf.addressField`).
    address_field: Option<String>,
    capabilities: Vec<crate::capabilities::Capability>,
    /// An installed module's file as it was checked, loaded in place of reading `path` again.
    checked: Option<crate::installed::Checked>,
}

#[cfg(feature = "wasm")]
impl DeclaredComponent {
    /// An installed module's file, once its folder matches `lf.lock`.
    fn installed(ready: crate::installed::Ready) -> DeclaredComponent {
        DeclaredComponent { path: ready.wasm, reaches: ready.reaches, reaches_any_host: ready.reaches_any_host, address_field: ready.address_field, capabilities: ready.capabilities, checked: Some(ready.checked) }
    }

    /// Why `component` names no module of the release's, nor the kit's in its own project.
    fn not_bundled(external: &str, component: &str) -> String {
        format!(
            "external \"{external}\": {}",
            match component.starts_with("@lf/") {
                true => format!(
                    "{component} is not among this release's modules ({}). Run listen-fire add {component}, then run the command again.",
                    bundled_modules_root().map_or("none found".to_string(), |root| root.display().to_string())
                ),
                false => format!("`component:` names a built-in module (`@lf/<name>`), not \"{component}\""),
            }
        )
    }

    /// The component the package in `folder` declares.
    fn in_folder(external: &str, component: &str, folder: &Path) -> Result<DeclaredComponent, String> {
        let refuse = |why: String| format!("external \"{external}\": {why}");
        let manifest_path = folder.join("package.json");
        let manifest = std::fs::read(&manifest_path).map_err(|e| refuse(format!("{}: {e}", manifest_path.display())))?;
        let manifest = Js::parse(&manifest).map_err(|e| refuse(format!("{}: {e}", manifest_path.display())))?;
        let declared = manifest.get("lf");
        let Some(file) = declared.and_then(|lf| lf.get("component")).and_then(Js::as_str) else {
            return Err(refuse(format!("{component} declares no component (`lf.component` in {})", manifest_path.display())));
        };
        let reaches = declared.and_then(|lf| lf.get("reaches")).and_then(Js::as_array).map(|hosts| hosts.iter().filter_map(Js::as_str).map(str::to_string).collect()).unwrap_or_default();
        let reaches_any_host = declared
            .and_then(|lf| lf.get("reachesAnyHost"))
            .map(|value| crate::installed::reaches_any_host_sentence(value.as_str()))
            .transpose()
            .map_err(|why| refuse(format!("{component}: {why}")))?;
        let address_field = declared
            .and_then(|lf| lf.get("addressField"))
            .map(|value| crate::installed::address_field_name(value.as_str()))
            .transpose()
            .map_err(|why| refuse(format!("{component}: {why}")))?;
        let capabilities = crate::capabilities::declared(declared).map_err(|why| refuse(format!("{component}: {why}")))?;
        let path = folder.join(file);
        if !path.is_file() {
            let package = manifest.get("name").and_then(Js::as_str).unwrap_or(component);
            return Err(refuse(format!("its component {} is not built: build it with `pnpm --filter {package} build:component`", path.display())));
        }
        Ok(DeclaredComponent { path, reaches, reaches_any_host, address_field, capabilities, checked: None })
    }
}

/// Where the release's built-in modules live: `LF_MODULES_DIR`, else
/// `<prefix>/share/lf/modules` for a binary at `<prefix>/bin/listen-fire` (what
/// install.sh lays down), else `modules/` beside the binary.
pub(crate) fn bundled_modules_root() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("LF_MODULES_DIR").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    let bin = exe.parent()?;
    let release = [bin.parent()?.join("share/lf/modules"), bin.join("modules")].into_iter().find(|candidate| candidate.is_dir());
    // A binary built in the workspace (target/<profile>/lf): its modules/.
    release.or_else(|| {
        bin.ancestors().skip(1).find(|dir| dir.join("packages/module-kit").is_dir() && dir.join("modules").is_dir()).map(|dir| dir.join("modules"))
    })
}

/// The built-in modules' versions as `listen-fire --version` lists them, with the bundle
/// they come from: the bundle's `VERSIONS` file (one `name version` per line),
/// else, for a workspace build that has none, each folder's `package.json`.
pub(crate) fn bundled_module_versions() -> Option<(PathBuf, Vec<String>)> {
    let root = bundled_modules_root()?;
    if let Ok(listed) = std::fs::read_to_string(root.join("VERSIONS")) {
        return Some((root, listed.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect()));
    }
    let mut lines: Vec<String> = std::fs::read_dir(&root)
        .ok()?
        .filter_map(|entry| std::fs::read(entry.ok()?.path().join("package.json")).ok())
        .filter_map(|bytes| {
            let manifest = Js::parse(&bytes).ok()?;
            Some(format!("{} {}", manifest.get("name")?.as_str()?, manifest.get("version")?.as_str()?))
        })
        .collect();
    lines.sort();
    Some((root, lines))
}

/// Set by `listen-fire modules test` on each command it runs in its own
/// project, to `<module name>=<folder>`: the module it tests is found in that
/// folder, whatever its name, as a built-in module is found in the release's.
/// A variable and not a field of a settings file, so nothing in a project's
/// files can point `component:` at a folder.
pub const KIT_MODULE_ENV: &str = "LF_KIT_MODULE";

/// Set beside `KIT_MODULE_ENV`, to the project the kit made for this run. The
/// kit makes that folder new and private each time, so a value set by hand or
/// left in a shell names no project a person works in, and is ignored there.
pub const KIT_PROJECT_ENV: &str = "LF_KIT_PROJECT";

/// Set beside `KIT_MODULE_ENV`, to a value the kit draws for this run and writes into its project as `KIT_RUN_MARKER`. A module
/// that fills a role is read from the kit's folder, and lent only its override, only where the two agree: a project named by
/// hand in the other two variables holds no such file.
pub const KIT_RUN_ENV: &str = "LF_KIT_RUN";

/// In the kit's project, the value of `KIT_RUN_ENV` for the run that made it.
pub const KIT_RUN_MARKER: &str = ".lf/kit-run";

/// In the kit's project, where the host writes each request it withheld from a module that fills a role, one JSON line each
/// (`{ "url", "method", "declared" }`); `modules test` reads it after every call.
pub const KIT_WITHHELD_LOG: &str = ".lf/kit-withheld.jsonl";

/// Beside `KIT_WITHHELD_LOG`, in the kit's project, the addresses the host lends the tested module a connection to there, one
/// `host:port` a line: the kit's database relay for a limiter (crate::kit::relay). Read only for the module the kit tests.
pub const KIT_LENT_CONNECTIONS_FILE: &str = "kit-lent-connections";

/// The folder of the module `modules test` is testing, for a command in the
/// kit's own project and `module` that module, else the built-in module's
/// folder (`release_module`).
pub fn bundled_module(project_root: &Path, module: &str) -> Option<String> {
    match served_from(project_root, module) {
        ServedFrom::Release(folder) | ServedFrom::KitFolder(folder) => Some(folder),
        ServedFrom::AsWritten(_) => None,
    }
}

/// Where a served module's code comes from.
#[derive(Debug, PartialEq)]
pub enum ServedFrom {
    /// The release's own folder of built-in modules.
    Release(String),
    /// The folder `modules test` was given, in the kit's own project.
    KitFolder(String),
    /// The text as written, for serve-module to resolve (a project's own node_modules, a path).
    AsWritten(String),
}

impl ServedFrom {
    /// What serve-module is given.
    pub fn text(&self) -> &str {
        match self {
            ServedFrom::Release(text) | ServedFrom::KitFolder(text) | ServedFrom::AsWritten(text) => text,
        }
    }
}

pub fn served_from(project_root: &Path, module: &str) -> ServedFrom {
    if let Some(folder) = kit_module_folder(project_root, module) {
        return ServedFrom::KitFolder(folder);
    }
    match release_module(module) {
        Some(folder) => ServedFrom::Release(folder),
        None => ServedFrom::AsWritten(module.to_string()),
    }
}

/// Whether a served module may share the one Node host: the release's own
/// folder put it there, or its install is marked trusted. Its name decides nothing.
fn shares_host(manifest: &ExternalManifest, from: &ServedFrom) -> bool {
    manifest.marked_trusted() || matches!(from, ServedFrom::Release(_))
}

/// The folder of the module `modules test` or `modules show` is reading, for a command in the
/// project the kit made for it and `module` that module; None anywhere else.
pub fn kit_module_folder(project_root: &Path, module: &str) -> Option<String> {
    KitTold::from_env().and_then(|told| told.folder_of(project_root, module))
}

/// The module `modules test` is testing, when it fills a role and the command runs in the project the kit made for it: the role
/// loader and `connect` find it as if the lock held it, read from its folder. None anywhere else, and for an adapter.
pub fn kit_role_module(project_root: &Path) -> Result<Option<Installed>, Refusal> {
    KitTold::from_env().map_or(Ok(None), |told| told.role_module(project_root))
}

/// Whether this command runs in the project `modules test` made for a module that fills a role; an adapter's kit project is not one.
pub fn in_kit_project_for_a_role(project_root: &Path) -> bool {
    matches!(kit_role_module(project_root), Ok(Some(_)))
}

/// What `modules test` told the command it started.
struct KitTold {
    project: String,
    module: String,
    /// `KIT_RUN_ENV`, which only the run that made the project knows; an adapter's folder is found without it.
    run: Option<String>,
}

impl KitTold {
    fn from_env() -> Option<KitTold> {
        Some(KitTold { project: std::env::var(KIT_PROJECT_ENV).ok()?, module: std::env::var(KIT_MODULE_ENV).ok()?, run: std::env::var(KIT_RUN_ENV).ok() })
    }

    /// Whether `project_root` holds the marker of the run that set these variables.
    fn made_by_this_run(&self, project_root: &Path) -> bool {
        let Some(run) = self.run.as_deref().filter(|run| !run.is_empty()) else { return false };
        std::fs::read_to_string(project_root.join(KIT_RUN_MARKER)).is_ok_and(|marker| marker == run)
    }

    /// Honoured only as the kit gives it, a real folder whole, in the kit's own project; anything else is ignored as if unset.
    /// The projects are compared as real paths, never by anything in a project's files, which a project could carry.
    fn folder_of(&self, project_root: &Path, module: &str) -> Option<String> {
        // A module name holds no `=`, so the first one ends it.
        let (name, folder) = self.module.split_once('=')?;
        let (kit_project, folder) = (Path::new(&self.project), Path::new(folder));
        let given_whole = !name.is_empty() && name == module && kit_project.is_absolute() && folder.is_absolute() && folder.is_dir();
        let in_kit_project = given_whole && kit_project.canonicalize().ok()? == project_root.canonicalize().ok()?;
        in_kit_project.then(|| folder.display().to_string())
    }

    /// The module it names, read by `modules publish`'s rules, when it fills a role and `project_root` is the kit's project.
    fn role_module(&self, project_root: &Path) -> Result<Option<Installed>, Refusal> {
        let Some((name, given)) = self.module.split_once('=') else { return Ok(None) };
        #[cfg(feature = "kit")]
        {
            // A folder that declares no role is an adapter's, which this path must leave exactly as it was: never read it strictly here.
            let package = crate::publish_cmd::read_package(Path::new(given)).ok();
            if package.as_ref().and_then(|package| package.get("lf")).and_then(|lf| lf.get("role")).is_none() {
                return Ok(None);
            }
            let Some(folder) = self.folder_of(project_root, name).filter(|_| self.made_by_this_run(project_root)) else {
                said_kit_variables_ignored();
                return Ok(None);
            };
            let module = crate::publish_cmd::read_module_folder(Path::new(&folder))?;
            if module.role.is_none() || module.name != name {
                return Ok(None);
            }
            Installed::of_kit_folder(project_root, &module).map(Some)
        }
        #[cfg(not(feature = "kit"))]
        {
            let _ = (name, given);
            Ok(None)
        }
    }
}

/// Said once per command, on the error stream: the kit's variables name a module that fills a role, and this is not the project
/// the kit made for the run that set them.
#[cfg(feature = "kit")]
fn said_kit_variables_ignored() {
    static SAID: std::sync::Once = std::sync::Once::new();
    SAID.call_once(|| eprintln!("listen-fire: {KIT_MODULE_ENV} and {KIT_PROJECT_ENV} are set, but this is not a project listen-fire modules test made for the run that set them, so they are ignored here"));
}

/// `@lf/<name>` names a built-in module of the release: its folder in the
/// bundle, or None when this install has no such module (the name then goes
/// to serve-module as written, so a project's own node_modules still works).
pub fn release_module(module: &str) -> Option<String> {
    release_module_in(&bundled_modules_root()?, module)
}

/// Only one name part may follow `@lf/`: this answer decides that a module shares the Node host, so
/// `..`, `.` or a nested path must never reach a folder outside the bundle.
fn release_module_in(root: &Path, module: &str) -> Option<String> {
    let name = module.strip_prefix("@lf/").filter(|name| crate::module_name::is_name_part(name))?;
    let folder = root.join(name);
    folder.is_dir().then(|| folder.display().to_string())
}

/// How a `module` external is served: `LF_SERVE_MODULE` when set, else the
/// module kit's `serve-module`, found as node's
/// `require.resolve('module-kit/bin/serve-module.cjs')` finds it: the project's
/// node_modules (its `.bin` shim, or the package's script under node), then
/// the workspace listen-fire was built in.
fn serve_module_command(project: &Project, external: &str) -> Result<Vec<String>, String> {
    if let Some(command) = std::env::var("LF_SERVE_MODULE").ok().filter(|c| !c.is_empty()) {
        return Ok(vec![command]);
    }
    let script = |base: &Path| -> Option<Vec<String>> {
        let shim = base.join("node_modules/.bin/serve-module");
        if shim.is_file() {
            return Some(vec![shim.display().to_string()]);
        }
        ["node_modules/module-kit/bin/serve-module.cjs", "packages/module-kit/bin/serve-module.cjs"]
            .iter()
            .map(|relative| base.join(relative))
            .find(|path| path.is_file())
            .map(|path| vec!["node".to_string(), path.display().to_string()])
    };
    // The modules bundle a release installs beside the binary: module-kit in
    // its node_modules, each module a folder beside it.
    if let Some(command) = bundled_modules_root().and_then(|root| script(&root)) {
        return Ok(command);
    }
    let from_binary = std::env::current_exe().ok().and_then(|exe| exe.canonicalize().ok());
    let bases = project.root.ancestors().chain(from_binary.iter().flat_map(|exe| exe.ancestors().skip(1)));
    for base in bases {
        if let Some(command) = script(base) {
            return Ok(command);
        }
    }
    Err(format!(
        "external \"{external}\" is a module, and listen-fire found no serve-module to serve it: add module-kit to the project (its node_modules), or set LF_SERVE_MODULE to the command that serves a module"
    ))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn a_settings_file_with_capabilities_reads_on_any_release() {
        let read = |text: &str| serde_yaml::from_str::<ExternalManifest>(text).unwrap();
        assert!(read("name: acme\ncommand: [./run]\ncapabilities: [models]\n").declares_models());
        assert!(!read("name: acme\ncommand: [./run]\n").declares_models(), "a file without the field declares nothing");
        assert!(!read("name: acme\ncommand: [./run]\ncapabilities: [state]\n").declares_models());
    }

    /// I6: the field a package names is found in a credential whatever its letter case, as every field name is.
    #[cfg(feature = "wasm")]
    #[test]
    fn a_call_is_lent_the_address_field_its_package_names_in_any_letter_case() {
        let fields: crate::secrets_family::Fields = [("BASEURL".to_owned(), "http://127.0.0.1:9001/v1".to_owned()), ("other".to_owned(), "http://127.0.0.1:9002".to_owned())].into();
        assert_eq!(lent_to_a_call(Some("baseUrl"), &fields).map(|origin| origin.to_string()).as_deref(), Some("http://127.0.0.1:9001"));
        assert_eq!(lent_to_a_call(Some("base_url"), &fields), None, "another name is another field");
        assert_eq!(lent_to_a_call(None, &fields), None, "a package that names no field lends nothing");
    }

    #[test]
    fn a_module_cannot_declare_a_setting_named_after_the_state_id() {
        let declaring = |name: &str| setting_names("acme", &Js::parse(format!(r#"{{"settings":[{{"name":"region"}},{{"name":"{name}"}}]}}"#).as_bytes()).unwrap());
        for name in ["lf_state_id", "LF_STATE_ID"] {
            assert_eq!(declaring(name).unwrap_err(), "module \"acme\" declares a setting named lf_state_id, which listen-fire keeps for itself");
        }
        for name in ["folder", "baseUrl", "client_secret"] {
            assert_eq!(declaring(name), Ok(vec!["region".to_string(), name.to_string()]));
        }
    }

    #[test]
    fn a_module_cannot_declare_a_setting_named_after_the_tls_roots() {
        let declaring = |name: &str| setting_names("acme", &Js::parse(format!(r#"{{"settings":[{{"name":"region"}},{{"name":"{name}"}}]}}"#).as_bytes()).unwrap());
        for name in ["lf_tls_roots", "LF_TLS_ROOTS"] {
            assert_eq!(declaring(name).unwrap_err(), "module \"acme\" declares a setting named lf_tls_roots, which listen-fire keeps for itself");
        }
    }

    #[test]
    fn drop_own_messages_is_refused_with_its_replacement() {
        let install = |fields: &[(&str, &str)]| Credential {
            name: "slack_install".into(),
            external: "slack".into(),
            binding: crate::secrets::Binding::Install,
            fields: fields.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            origin: Default::default(),
        };
        let manifest = Js::parse(br#"{"retiredSettings":[{"name":"drop_own_messages","instead":"NOT m.`Sent By This App` on each listen"}]}"#).unwrap();
        let retiring = listen_declarations(&manifest).unwrap();
        let configured = install(&[("bot_token", "xoxb"), ("drop_own_messages", "on")]);
        assert_eq!(
            retired_setting_refusal(&retiring, Some(&configured)).as_deref(),
            Some("slack_install: the setting `drop_own_messages` is retired: NOT m.`Sent By This App` on each listen")
        );
        assert_eq!(retired_setting_refusal(&retiring, Some(&install(&[("bot_token", "xoxb")]))), None);
        assert_eq!(retired_setting_refusal(&retiring, None), None);
        assert_eq!(retired_setting_refusal(&Obj::new(), Some(&configured)), None, "a module that retires nothing refuses nothing");
        assert!(listen_declarations(&Js::parse(br#"{"retiredSettings":[{"name":"x"}]}"#).unwrap()).is_err());
    }

    #[test]
    fn lf_yaml_s_resend_window_for_a_module_wins_over_its_manifest_s_which_wins_over_the_hour() {
        let root = std::env::temp_dir().join(format!("lf-resend-{}", uuid::Uuid::new_v4()));
        crate::init::run(&root, &mut Vec::new()).unwrap();
        let lf = root.join("lf.yaml");
        std::fs::write(&lf, format!("{}resendWindow:\n  stripe: 7d\n", std::fs::read_to_string(&lf).unwrap())).unwrap();
        let project = crate::project::load_project(&root).unwrap();
        let declares = |seconds: u64| Js::Obj(crate::obj! { "resendWindowSeconds" => Js::Num(seconds.into()) });
        assert_eq!(resend_window_ms(&project, "stripe", &declares(259_200)), 7 * 86_400_000, "lf.yaml's, over the manifest's three days");
        assert_eq!(resend_window_ms(&project, "acme", &declares(120)), 120_000, "the manifest's, where lf.yaml names none");
        assert_eq!(resend_window_ms(&project, "acme", &Js::Null), DEFAULT_RESEND_WINDOW_MS);
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn lf_in_a_module_env_is_the_modules_own_folder() {
        let env: BTreeMap<String, String> = [("STATE".to_string(), "{lf}/state.json".to_string()), ("PLAIN".to_string(), "x".to_string())].into();
        let resolved = module_env(&env, Path::new("/p/.lf/externals/acme"));
        assert_eq!(resolved["STATE"], "/p/.lf/externals/acme/state.json");
        assert_eq!(resolved["PLAIN"], "x");
    }

    #[test]
    fn serve_module_is_found_in_the_projects_node_modules_then_the_workspace() {
        if std::env::var_os("LF_SERVE_MODULE").is_some() {
            return;
        }
        let root = std::env::temp_dir().join(format!("lf-serve-module-{}", uuid::Uuid::new_v4()));
        let script = root.join("node_modules/module-kit/bin/serve-module.cjs");
        std::fs::create_dir_all(script.parent().unwrap()).unwrap();
        std::fs::write(&script, "").unwrap();
        let mut project = test_project(&root);
        assert_eq!(serve_module_command(&project, "m").unwrap(), vec!["node".to_string(), script.display().to_string()]);
        // No copy in the project: the workspace this binary was built in has one.
        std::fs::remove_file(&script).unwrap();
        project.root = root.join("elsewhere");
        let found = serve_module_command(&project, "m").unwrap();
        assert!(found.last().unwrap().ends_with("serve-module.cjs") || found[0].ends_with("serve-module"), "{found:?}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    fn test_project(root: &Path) -> Project {
        Project {
            root: root.to_path_buf(),
            lf_dir: root.join(".lf"),
            engine: String::new(),
            language_version: movement_parser::version::LANGUAGE_VERSION.to_string(),
            movements_dir: root.join("movements"),
            externals_dir: root.join("externals"),
            user: (None, None),
            core: crate::core::CoreChoice::default(),
            public_url: None,
            start_timeout: crate::project::DEFAULT_START_TIMEOUT,
            module_idle_timeout: crate::module_hosts::DEFAULT_IDLE_TIMEOUT,
            call_timeout: crate::module_hosts::DEFAULT_CALL_TIMEOUT,
            cost_cap_microdollars: None,
            delivery_retain_days: crate::project::DEFAULT_DELIVERY_RETAIN_DAYS,
            poll_every: Default::default(),
            resolve_every: Default::default(),
            listen_scope_limit: crate::project::DEFAULT_LISTEN_SCOPE_LIMIT,
            loop_window_ms: crate::project::DEFAULT_LOOP_WINDOW_MS,
            loop_depth: crate::project::DEFAULT_LOOP_DEPTH,
            fire_limit: crate::project::DEFAULT_FIRE_LIMIT,
            run_request_limit: crate::project::DEFAULT_RUN_REQUESTS,
            answer_bytes: crate::project::DEFAULT_ANSWER_BYTES,
            resend_window: Default::default(),
        }
    }

    /// A kit project, a module folder in it, and another project, removed when dropped.
    struct KitFolders(PathBuf);

    impl KitFolders {
        fn new() -> KitFolders {
            let root = std::env::temp_dir().join(format!("lf-kit-told-{}", uuid::Uuid::new_v4()));
            for folder in ["kit project", "my weather=1", "elsewhere"] {
                std::fs::create_dir_all(root.join(folder)).unwrap();
            }
            KitFolders(root)
        }

        fn at(&self, folder: &str) -> String {
            self.0.join(folder).display().to_string()
        }

        /// The kit's marker for one run, written in `folder` as the kit writes it in its project; the run's value.
        fn marked(&self, folder: &str) -> String {
            let run = "run-1d2e";
            std::fs::create_dir_all(self.0.join(folder).join(".lf")).unwrap();
            std::fs::write(self.0.join(folder).join(KIT_RUN_MARKER), run).unwrap();
            run.to_string()
        }

        fn told(&self, module: &str) -> KitTold {
            KitTold { project: self.at("kit project"), module: module.to_string(), run: Some(self.marked("kit project")) }
        }
    }

    impl Drop for KitFolders {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_kit_names_one_module_and_its_folder_and_no_other_module_is_found_there() {
        let folders = KitFolders::new();
        let weather = folders.at("my weather=1");
        let kit_project = folders.0.join("kit project");
        let told = folders.told(&format!("@acme/weather={weather}"));
        assert_eq!(told.folder_of(&kit_project, "@acme/weather"), Some(weather.clone()));
        assert_eq!(told.folder_of(&kit_project.join("."), "@acme/weather"), Some(weather.clone()), "the same folder, spelled another way");
        assert_eq!(told.folder_of(&kit_project, "@acme/other"), None);
        assert_eq!(told.folder_of(&kit_project, "@lf/weather"), None);
        assert_eq!(folders.told("@acme/weather").folder_of(&kit_project, "@acme/weather"), None);
    }

    #[test]
    fn the_kit_s_module_is_found_only_in_the_project_the_kit_made() {
        let folders = KitFolders::new();
        let told = folders.told(&format!("@acme/weather={}", folders.at("my weather=1")));
        assert_eq!(told.folder_of(&folders.0.join("elsewhere"), "@acme/weather"), None, "a project that is not the kit's");
        assert_eq!(told.folder_of(&folders.0.join("nowhere"), "@acme/weather"), None, "a project folder that does not exist");
        let no_project = KitTold { project: String::new(), module: told.module.clone(), run: None };
        assert_eq!(no_project.folder_of(Path::new(""), "@acme/weather"), None, "an empty project");
        let relative = KitTold { project: "kit project".into(), module: told.module.clone(), run: None };
        assert_eq!(relative.folder_of(Path::new("kit project"), "@acme/weather"), None, "a relative project");
        let gone = KitTold { project: folders.at("gone"), module: told.module.clone(), run: None };
        assert_eq!(gone.folder_of(&folders.0.join("gone"), "@acme/weather"), None, "a kit project that no longer exists");
    }

    #[cfg(feature = "kit")]
    #[test]
    fn a_role_module_is_loaded_from_the_kit_folder_only_in_the_kit_project() {
        let folders = KitFolders::new();
        let kit_project = folders.0.join("kit project");
        let package = |role: &str| format!(r#"{{ "name": "@acme/echo", "version": "1.2.3", "lf": {{ "name": "@acme/echo", {role} "component": "echo.wasm", "reaches": ["api.echo.example"] }} }}"#);
        let echo = folders.0.join("echo");
        std::fs::create_dir_all(&echo).unwrap();
        std::fs::write(echo.join("package.json"), package(r#""role": "models","#)).unwrap();
        std::fs::write(echo.join("echo.wasm"), b"the folder's own file").unwrap();
        let told = folders.told(&format!("@acme/echo={}", echo.display()));

        let held = told.role_module(&kit_project).unwrap().expect("the kit's project finds the module in its folder");
        assert_eq!(held.module.written(), "models=@acme/echo");
        assert_eq!(held.locked.version, "1.2.3");
        let ready = held.verify().unwrap();
        assert_eq!(ready.wasm, echo.join("echo.wasm"));
        assert_eq!(ready.checked.bytes, b"the folder's own file");
        assert_eq!(ready.reaches, vec!["api.echo.example".to_string()]);
        std::fs::write(echo.join("echo.wasm"), b"rebuilt").unwrap();
        assert_eq!(held.verify().unwrap().checked.bytes, b"rebuilt", "what is tested is what the folder holds now");

        assert_eq!(told.role_module(&folders.0.join("elsewhere")).unwrap(), None, "a project that is not the kit's");
        assert_eq!(folders.told(&format!("@acme/other={}", echo.display())).role_module(&kit_project).unwrap(), None, "a name the folder does not give");
        std::fs::write(echo.join("package.json"), package("")).unwrap();
        assert_eq!(told.role_module(&kit_project).unwrap(), None, "an adapter is not a role module");
        std::fs::write(echo.join("package.json"), r#"{ "name": "@listen-fire/echo", "lf": { "reaches": ["api.echo.example"] } }"#).unwrap();
        assert_eq!(told.role_module(&kit_project).unwrap(), None, "an adapter's folder is never read by the publish rules here, so one with no lf.name runs as before");
    }

    #[cfg(feature = "kit")]
    #[test]
    fn outside_the_kit_project_a_role_module_is_lent_its_declared_hosts() {
        let folders = KitFolders::new();
        let kit_project = folders.0.join("kit project");
        let elsewhere = folders.0.join("elsewhere");
        let echo = folders.0.join("echo");
        std::fs::create_dir_all(&echo).unwrap();
        std::fs::write(echo.join("package.json"), r#"{ "name": "@acme/echo", "version": "1.2.3", "lf": { "name": "@acme/echo", "role": "models", "component": "echo.wasm", "reaches": ["api.echo.example"] } }"#).unwrap();
        std::fs::write(echo.join("echo.wasm"), b"the folder's own file").unwrap();
        let told = folders.told(&format!("@acme/echo={}", echo.display()));

        let tested = told.role_module(&kit_project).unwrap().expect("the kit's project finds the module in its folder");
        assert_eq!(tested.kit_withheld_log(), Some(kit_project.join(".lf").join("kit-withheld.jsonl")), "in the kit's project it is lent only its override, and what is withheld is written down");

        // The same module as a project holds it in its lock, with the kit's variables naming another project.
        assert_eq!(told.role_module(&elsewhere).unwrap(), None, "the kit's folder is not read in another project");
        let lock = crate::installed::Lock { modules: [(tested.name.clone(), tested.locked.clone())].into_iter().collect() };
        let held = lock.installed(&elsewhere).pop().unwrap();
        assert_eq!(held.module.written(), "models=@acme/echo");
        assert_eq!(held.kit_withheld_log(), None, "a lock entry is lent what its package declares, as before");
        // An adapter's folder in the kit's project is never a role module, so nothing about its lending changes.
        std::fs::write(echo.join("package.json"), r#"{ "name": "@acme/echo", "version": "1.2.3", "lf": { "name": "@acme/echo", "component": "echo.wasm", "reaches": ["api.echo.example"] } }"#).unwrap();
        assert_eq!(told.role_module(&kit_project).unwrap(), None);
    }

    /// The attack's case: the two variables set by hand to a person's own project, which holds a role module the folder also
    /// names. Without the marker of the run that set them, the module there is the lock's, lent the hosts its package declares.
    #[cfg(feature = "kit")]
    #[test]
    fn the_kit_s_variables_naming_an_ordinary_project_change_nothing_there() {
        let folders = KitFolders::new();
        let own = folders.0.join("elsewhere");
        let echo = folders.0.join("echo");
        std::fs::create_dir_all(&echo).unwrap();
        std::fs::write(echo.join("package.json"), r#"{ "name": "@acme/echo", "version": "1.2.3", "lf": { "name": "@acme/echo", "role": "models", "component": "echo.wasm", "reaches": ["api.echo.example"] } }"#).unwrap();
        std::fs::write(echo.join("echo.wasm"), b"the folder's own file").unwrap();
        let by_hand = KitTold { project: folders.at("elsewhere"), module: format!("@acme/echo={}", echo.display()), run: None };
        assert_eq!(by_hand.role_module(&own).unwrap(), None, "no run value: the folder is not read");
        let guessed = KitTold { run: Some("run-1d2e".into()), ..by_hand };
        assert_eq!(guessed.role_module(&own).unwrap(), None, "a run value with no marker in the project");
        std::fs::create_dir_all(own.join(".lf")).unwrap();
        std::fs::write(own.join(KIT_RUN_MARKER), "another run").unwrap();
        assert_eq!(guessed.role_module(&own).unwrap(), None, "a marker of another run");

        // So the project's role module is its lock entry, lent what its package declares.
        let tested = folders.told(&format!("@acme/echo={}", echo.display())).role_module(&folders.0.join("kit project")).unwrap().expect("the kit's own project");
        let lock = crate::installed::Lock { modules: [(tested.name.clone(), tested.locked.clone())].into_iter().collect() };
        let held = lock.installed(&own).pop().unwrap();
        assert_eq!(held.kit_withheld_log(), None);
        assert_eq!(held.verify().map(|ready| ready.reaches).ok(), None, "the lock's entry reads the installed file, not the folder's");

        std::fs::write(own.join(KIT_RUN_MARKER), "run-1d2e").unwrap();
        assert!(guessed.role_module(&own).unwrap().is_some(), "with the marker of the run that set them, the project is the kit's");
    }

    #[test]
    fn a_folder_the_kit_could_not_have_given_is_ignored() {
        let folders = KitFolders::new();
        let kit_project = folders.0.join("kit project");
        let ignored = |module: &str, asked: &str| folders.told(module).folder_of(&kit_project, asked);
        assert_eq!(ignored("@acme/weather=my weather=1", "@acme/weather"), None, "a relative folder");
        assert_eq!(ignored(&format!("@acme/weather={}", folders.at("missing")), "@acme/weather"), None, "a folder that does not exist");
        assert_eq!(ignored("@acme/weather=", "@acme/weather"), None, "an empty folder");
        assert_eq!(ignored(&format!("={}", folders.at("my weather=1")), ""), None, "an empty name");
    }

    #[test]
    fn an_installed_node_module_is_started_from_its_packages_install_entry() {
        use crate::node_start::tests::{placed, started, ENTRY, PACKAGE};
        let at = placed(ENTRY);
        let module = crate::node_start::role_module(&at.held, crate::core::Slot::Ocr).expect("a Node entry fills its role");
        assert_eq!(module.written(), "ocr=@acme/doc", "named as the project writes it, not by its install entry's name");
        let process = started(&at, Path::new("/opt/node/bin/node"));
        let package = std::fs::canonicalize(&at.held.dir).unwrap().join("node_modules").join(PACKAGE);
        assert_eq!(process.command, ["/opt/node/bin/node".to_string(), package.join("dist/serve.js").display().to_string(), "--quiet".to_string()]);
        assert_eq!(process.dir, at.held.dir, "it runs in its folder in lf-modules/, as the install entry's paths read");
        assert_eq!(process.env, BTreeMap::from([("ACME_DOC_MODE".to_string(), "plain".to_string())]), "the install entry's env, as a hand written one's");
        assert_eq!((process.url, process.auth_field, process.node), (None, None, None));
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn a_missing_component_file_names_the_build_command() {
        let folder = std::env::temp_dir().join(format!("lf-unbuilt-component-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("package.json"), r#"{"name":"@listen-fire/airtable","lf":{"component":"dist/airtable.wasm","reaches":["api.airtable.com"]}}"#).unwrap();
        let refusal = DeclaredComponent::in_folder("airtable", "@lf/airtable", &folder).err().unwrap();
        std::fs::remove_dir_all(&folder).ok();
        assert!(refusal.starts_with("external \"airtable\": its component "), "{refusal}");
        assert!(refusal.ends_with("dist/airtable.wasm is not built: build it with `pnpm --filter @listen-fire/airtable build:component`"), "{refusal}");
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn a_project_folder_that_reaches_any_host_is_read_strictly() {
        let folder = std::env::temp_dir().join(format!("lf-reaches-any-host-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(folder.join("dist")).unwrap();
        std::fs::write(folder.join("dist/attio.wasm"), b"not read here").unwrap();
        let read = |reaches_any_host: &str| {
            let package = format!(r#"{{"name":"@listen-fire/attio","lf":{{"component":"dist/attio.wasm","reaches":["api.attio.com"]{reaches_any_host}}}}}"#);
            std::fs::write(folder.join("package.json"), package).unwrap();
            DeclaredComponent::in_folder("attio", "@lf/attio", &folder).map(|declared| declared.reaches_any_host)
        };
        assert_eq!(read(""), Ok(None));
        assert_eq!(read(r#","reachesAnyhost":"misspelled, so not read""#), Ok(None), "a misspelled field is not the field");
        assert_eq!(read(r#","reachesAnyHost":"Attio answers a download with a signed link.""#), Ok(Some("Attio answers a download with a signed link.".to_owned())));
        let refused = format!("external \"attio\": @lf/attio: {}", crate::installed::REACHES_ANY_HOST_NOT_A_SENTENCE);
        for value in ["true", "false", r#""""#, "null", "1", r#"["any"]"#, &format!(r#""{}""#, "a".repeat(301))] {
            assert_eq!(read(&format!(r#","reachesAnyHost":{value}"#)), Err(refused.clone()), "{value}");
        }
        assert!(read(&format!(r#","reachesAnyHost":"{}""#, "é".repeat(300))).is_ok(), "300 characters, counted as characters and not bytes");
        std::fs::remove_dir_all(&folder).ok();
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn a_project_folder_names_its_address_field_strictly() {
        let folder = std::env::temp_dir().join(format!("lf-address-field-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(folder.join("dist")).unwrap();
        std::fs::write(folder.join("dist/mcp.wasm"), b"not read here").unwrap();
        let read = |address_field: &str| {
            let package = format!(r#"{{"name":"@listen-fire/mcp","lf":{{"component":"dist/mcp.wasm"{address_field}}}}}"#);
            std::fs::write(folder.join("package.json"), package).unwrap();
            DeclaredComponent::in_folder("mcp", "@lf/mcp", &folder).map(|declared| declared.address_field)
        };
        assert_eq!(read(""), Ok(None));
        assert_eq!(read(r#","addressField":"url""#), Ok(Some("url".to_owned())));
        assert_eq!(read(r#","addressfield":"url""#), Ok(None), "a misspelled field is not the field");
        let not_a_name = format!("external \"mcp\": @lf/mcp: {}", crate::installed::ADDRESS_FIELD_NOT_A_NAME);
        for value in ["true", r#""""#, "null", r#"["url"]"#, r#""the url""#] {
            assert_eq!(read(&format!(r#","addressField":{value}"#)), Err(not_a_name.clone()), "{value}");
        }
        assert_eq!(
            read(r#","addressField":"Oauth_Token_Url""#),
            Err("external \"mcp\": @lf/mcp: lf.addressField must name a credential field of the module's own, not \"Oauth_Token_Url\", which listen-fire reads".to_owned())
        );
        std::fs::remove_dir_all(&folder).ok();
    }

    #[cfg(not(feature = "wasm"))]
    #[test]
    fn a_build_without_wasm_refuses_a_component_by_name() {
        let external = External { dir: PathBuf::from("/x"), manifest: serde_yaml::from_str("name: airtable\ncomponent: \"@lf/airtable\"\n").unwrap(), installed: None };
        let config = ComponentConfig { project_root: Path::new("/x"), base_url_override: None, call_deadline: std::time::Duration::from_secs(1), cache_dir: None };
        let refusal = component_reach(&external, "@lf/airtable", config).err().unwrap();
        assert_eq!(refusal, "external \"airtable\": this build of listen-fire has no WebAssembly support");
    }

    #[test]
    fn a_component_with_an_environment_or_a_secret_is_refused_by_name() {
        let refusal = |yaml: &str| validate(&serde_yaml::from_str(yaml).unwrap()).err().unwrap();
        assert!(refusal("name: airtable\ncomponent: \"@lf/airtable\"\nenv:\n  A: b\n").starts_with("env: a component runs inside listen-fire"));
        assert!(refusal("name: airtable\ncomponent: \"@lf/airtable\"\nauth:\n  kind: bearer\n  field: secret\n").starts_with("auth: a component is called inside listen-fire"));
    }

    #[test]
    fn a_settings_file_is_not_a_module_that_fills_a_role() {
        let refusal = |yaml: &str| validate(&serde_yaml::from_str(yaml).unwrap()).err().unwrap();
        assert_eq!(
            refusal("name: pg\ncomponent: \"limiter=@lf/postgres\"\n"),
            "component: limiter=@lf/postgres fills the limiter role; a settings file under externals/ runs an adapter or a plugin"
        );
        assert_eq!(refusal("name: \"limiter=@lf/pg\"\ncomponent: \"@lf/pg\"\n"), "name: \"limiter=@lf/pg\" holds \"=\", which only a module that fills a role is written with");
        assert_eq!(refusal("name: \"@builtin/pg\"\ncomponent: \"@lf/pg\"\n"), "name: @builtin/ is kept for the parts built into listen-fire (MODULE_NAME_RESERVED)");
        assert!(validate(&serde_yaml::from_str("name: pg\ncomponent: \"@lf/pg\"\n").unwrap()).is_ok());
    }

    /// A key is `{module}|{scope}|{value}|{index}`, and only the module's name, written by the project,
    /// could hold a bar: refused, every key reads back to one module, scope, value and index.
    #[test]
    fn a_module_name_with_a_bar_cannot_reach_another_modules_bucket() {
        let limits = [crate::limiter::DeclaredLimit { scope: crate::limiter::Scope::Credential, rate: None, concurrent: Some(1) }];
        let key = |module: &'static str, credential: &'static str| crate::limiter::Caller { module, install: None, credential: Some(credential), team: "t" }.request(&limits).limits[0].key.clone();
        // Were a name with a bar taken, these two would share a bucket.
        assert_eq!(key("acme|credential|alice", "x"), key("acme", "alice|credential|x"));
        let refusal = |yaml: &str| validate(&serde_yaml::from_str(yaml).unwrap()).err().unwrap();
        assert_eq!(refusal("name: \"acme|credential|alice\"\ncomponent: \"@lf/acme\"\n"), "name: \"acme|credential|alice\" holds \"|\", which may not be in a name, because the name begins every rate limit key and the bar separates the parts of a key: rename the external");
        assert_eq!(refusal("name: \"acme|x\"\nmodule: ./acme.ts\n"), "name: \"acme|x\" holds \"|\", which may not be in a name, because the name begins every rate limit key and the bar separates the parts of a key: rename the external");
        // An installed module's external name is made of letters, digits and underscores only.
        assert_eq!(crate::connect::external_name_of("@acme/crm|credential|alice"), "crm_credential_alice");
    }

    #[test]
    fn a_settings_file_runs_no_package_under_builtin() {
        let refusal = |yaml: &str| validate(&serde_yaml::from_str(yaml).unwrap()).err().unwrap();
        assert_eq!(refusal("name: bx\nmodule: \"@builtin/sqlite\"\n"), "module: @builtin/ is kept for the parts built into listen-fire (MODULE_NAME_RESERVED)");
        assert_eq!(refusal("name: \"@builtin/pg\"\ncomponent: \"@lf/pg\"\n"), "name: @builtin/ is kept for the parts built into listen-fire (MODULE_NAME_RESERVED)");
        assert!(validate(&serde_yaml::from_str("name: bx\nmodule: \"@builtinx/sqlite\"\n").unwrap()).is_ok());
        assert!(validate(&serde_yaml::from_str("name: words\nmodule: ./words.ts\n").unwrap()).is_ok());
    }

    #[test]
    fn a_settings_file_name_or_module_with_white_space_at_an_end_is_refused_and_says_so() {
        let refusal = |yaml: &str| validate(&serde_yaml::from_str(yaml).unwrap()).err().unwrap();
        assert!(refusal("name: \" @builtin/sqlite\"\nkind: core\nslot: store\ncommand: [node, s.js]\n").starts_with("name: \" @builtin/sqlite\" is not a module name."));
        assert!(refusal("name: bx\nmodule: \" @builtin/sqlite\"\n").ends_with("(MODULE_NAME_INVALID)"));
        assert_eq!(refusal("name: \"acme \"\ncommand: [node, s.js]\n"), "name: \"acme \" has white space at its start or end");
        assert_eq!(refusal("name: bx\nmodule: \"./words.ts\\n\"\n"), "module: \"./words.ts\\u{a}\" has white space at its start or end");
    }

    #[test]
    fn a_program_that_imports_or_connects_a_retired_module_is_found_at_each_line() {
        let lines = |source: &str| -> Vec<usize> { retired_in(&crate::check::parse(source).unwrap_or_else(|e| panic!("{source:?} does not parse: {} at {}:{}", e.message, e.line, e.column))).iter().map(|(span, _)| span.start.line).collect() };
        assert_eq!(lines("import { `@lf/system` as system } from adapters\n\nsys = connect system\n"), [1]);
        assert_eq!(lines("\nsys = connect `@lf/system`\n"), [2]);
        // The parser reads `@lf/system` as `system`: a bare name imported, or connected with no import, is the package.
        assert_eq!(lines("import { system } from adapters\n\nsys = connect system\n"), [1]);
        assert_eq!(lines("sys = connect system\n"), [1]);
        assert_eq!(lines("import { `@acme/system` as system } from adapters\n\na = connect system\nb = connect #system\n"), Vec::<usize>::new(), "another publisher's module, and the project's own");
    }

    #[test]
    fn a_settings_file_that_runs_a_retired_module_is_refused_with_its_replacement() {
        let refusal = |yaml: &str| validate(&serde_yaml::from_str(yaml).unwrap()).err().unwrap();
        let retired = crate::core::retired_module("@lf/system").unwrap().refusal().message;
        assert_eq!(refusal("name: system\nmodule: \"@lf/system\"\n"), format!("module: {retired} Delete this external's folder too. (MODULE_RETIRED)"));
        assert_eq!(refusal("name: system\ncomponent: \"@lf/system\"\n"), format!("component: {retired} Delete this external's folder too. (MODULE_RETIRED)"));
        assert!(validate(&serde_yaml::from_str("name: system\nmodule: \"@acme/system\"\n").unwrap()).is_ok(), "another publisher's module may still take the unit's name");
    }

    #[test]
    fn a_settings_file_component_under_builtin_is_reserved_as_name_and_module_are() {
        let refusal = |yaml: &str| validate(&serde_yaml::from_str(yaml).unwrap()).err().unwrap();
        assert_eq!(refusal("name: bx\ncomponent: \"@builtin/sqlite\"\n"), "component: @builtin/ is kept for the parts built into listen-fire (MODULE_NAME_RESERVED)");
        assert!(validate(&serde_yaml::from_str("name: bx\ncomponent: \"@builtinx/sqlite\"\n").unwrap()).is_ok());
    }

    #[test]
    fn a_settings_file_name_that_starts_with_an_at_sign_is_a_module_name() {
        let refusal = |yaml: &str| validate(&serde_yaml::from_str(yaml).unwrap()).err().unwrap();
        let core = |name: &str| format!("name: {}\nkind: core\nslot: store\ncommand: [node, s.js]\n", serde_json::Value::String(name.into()));
        for name in ["@builtin/Postgres", "@builtin/postgres ", "@builtin/sqlite/", "@builtin//sqlite"] {
            let refused = refusal(&core(name));
            assert!(refused.starts_with(&format!("name: \"{name}\" is not a module name.")), "{name}: {refused}");
            assert!(refused.ends_with("(MODULE_NAME_INVALID)"), "{name}: {refused}");
        }
        for module in ["@BUILTIN/sqlite", "@Builtin/sqlite", "@builtin/sqlite/"] {
            let refused = refusal(&format!("name: bx\nmodule: \"{module}\"\n"));
            assert!(refused.starts_with(&format!("module: \"{module}\" is not a module name.")), "{module}: {refused}");
            assert!(refused.ends_with("(MODULE_NAME_INVALID)"), "{module}: {refused}");
        }
        assert!(validate(&serde_yaml::from_str(&core("＠builtin/sqlite")).unwrap()).is_ok(), "a full width at sign is a bare name");
        assert!(validate(&serde_yaml::from_str(&core("acme_store")).unwrap()).is_ok());
        assert!(validate(&serde_yaml::from_str("name: \"@lf/anthropic\"\nkind: adapter\ncommand: [node, serve.mjs]\n").unwrap()).is_ok());
    }

    #[test]
    fn an_external_runs_exactly_one_way() {
        let dir = std::env::temp_dir().join(format!("lf-two-ways-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("airtable")).unwrap();
        std::fs::write(dir.join("airtable").join(EXTERNAL_MANIFEST), "name: airtable\nmodule: \"@lf/airtable\"\ncomponent: \"@lf/airtable\"\n").unwrap();
        let refusal = scan_folders(&dir).err().unwrap();
        std::fs::remove_dir_all(&dir).ok();
        assert!(refusal.ends_with("an external needs exactly one of `command`, `url`, `module` or `component`"), "{refusal}");
    }

    struct Declared<'a> {
        kind: &'a str,
        module: Option<&'a str>,
    }

    fn installed(name: &str, declared: Declared<'_>) -> External {
        let Declared { kind, module } = declared;
        let yaml = format!("name: {name}\nkind: {kind}\n{}", module.map_or("url: http://127.0.0.1:1/\n".to_string(), |m| format!("module: \"{m}\"\n")));
        External { dir: PathBuf::from("/x"), manifest: serde_yaml::from_str(&yaml).unwrap(), installed: None }
    }

    #[test]
    fn only_the_imported_externals_are_needed() {
        let file = |source: &str| std::rc::Rc::new(Parsed::of(&crate::sources::MovementFile { name: "m".into(), path: PathBuf::from("m.mvt"), source: source.into(), version: None }));
        let all = || {
            vec![
                installed("attio", Declared { kind: "adapter", module: Some("@lf/attio") }),
                installed("acme_crm", Declared { kind: "adapter", module: None }),
                installed("cron", Declared { kind: "adapter", module: None }),
                installed("words", Declared { kind: "plugin", module: Some("./words.ts") }),
                installed("pdf", Declared { kind: "plugin", module: Some("@lf/pdf") }),
            ]
        };
        let names = |needed: Vec<External>| needed.into_iter().map(|e| e.manifest.name).collect::<Vec<_>>();
        let attio = file("import { `@lf/attio` as attio } from adapters\n");
        assert_eq!(names(needed_externals(all(), &[attio], |_| false)), ["attio", "cron"]);
        let connected = file("crm = connect acme_crm using acme\nnotes = connect `@lf/attio` using acme\n");
        assert_eq!(names(needed_externals(all(), &[connected], |_| false)), ["attio", "acme_crm", "cron"], "a connection needs no import");
        let by_module = file("import { `@lf/pdf` as pdf } from plugins\n");
        assert_eq!(names(needed_externals(all(), &[by_module], |_| false)), ["cron", "pdf"]);
        // A plugin package named in no install: the plugin externals answer it.
        let package = file("import { `@acme/words` as words } from plugins\n");
        assert_eq!(names(needed_externals(all(), &[package], |_| false)), ["cron", "words", "pdf"]);
        assert_eq!(names(needed_externals(all(), &[], |e| e.manifest.name == "acme_crm")), ["acme_crm", "cron"]);
    }

    #[test]
    fn a_plugin_package_named_in_no_install_is_also_looked_for_in_an_installed_component_which_has_no_settings_file_to_say_it_offers_plugins() {
        let file = |source: &str| std::rc::Rc::new(Parsed::of(&crate::sources::MovementFile { name: "m".into(), path: PathBuf::from("m.mvt"), source: source.into(), version: None }));
        let all = || {
            vec![
                installed("attio", Declared { kind: "adapter", module: Some("@lf/attio") }),
                External { dir: PathBuf::from("/x"), manifest: ExternalManifest::of_component("dictionary", "@acme/dictionary"), installed: None },
            ]
        };
        let names = |needed: Vec<External>| needed.into_iter().map(|e| e.manifest.name).collect::<Vec<_>>();
        let by_package = file("import { `@acme/dictionary` as dictionary } from plugins\n");
        assert_eq!(names(needed_externals(all(), &[by_package], |_| false)), ["dictionary"]);
        let by_another_package = file("import { `@acme/words` as words } from plugins\n");
        assert_eq!(names(needed_externals(all(), &[by_another_package], |_| false)), ["dictionary"]);
    }

    #[test]
    fn a_component_offers_plugins_when_its_answer_declares_them_and_a_served_module_when_its_settings_say_so() {
        let component = External { dir: PathBuf::from("/x"), manifest: ExternalManifest::of_component("dictionary", "@acme/dictionary"), installed: None };
        assert!(component.offers_plugins(true), "an installed component has no settings file: its answer says what it is");
        assert!(!component.offers_plugins(false));
        let served = installed("crm", Declared { kind: "adapter", module: Some("./crm.ts") });
        assert!(!served.offers_plugins(true), "a served module's settings file says what it is");
        assert!(installed("words", Declared { kind: "plugin", module: Some("./words.ts") }).offers_plugins(false));
    }

    /// The dictionary module (test-modules/dictionary) started as the tool starts an installed component: a settings file of only its name and where it runs, so `kind` is the default.
    #[cfg(feature = "wasm")]
    pub(crate) fn dictionary_started_as_installed() -> RunningExternal {
        let wasm = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-modules/dictionary/dist/dictionary.wasm");
        let bytes = std::fs::read(&wasm).expect("test-modules/dictionary is built (cd test-modules/dictionary && corepack pnpm build:component)");
        let component = std::rc::Rc::new(crate::publish_cmd::unreaching_component(&bytes).unwrap());
        let external = External { dir: PathBuf::from("/x"), manifest: ExternalManifest::of_component("dictionary", "@acme/dictionary"), installed: None };
        assert_eq!(external.manifest.kind, "adapter", "an installed component's settings file does not say what it is");
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, start_component_alone(&external, component)).unwrap()
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn an_installed_component_whose_manifest_answers_with_plugins_is_a_plugin_module_and_its_package_is_found() {
        let running = dictionary_started_as_installed();
        assert!(running.is_plugin());
        assert_eq!(running.plugin_package(), Some("@acme/dictionary"));
    }

    /// A served module's address field is read from the package in the folder it is served from; a component's
    /// is not this one (its reach reads its own), and a name the rule refuses stops the start by name.
    #[test]
    fn a_served_modules_address_field_is_read_from_its_package() {
        let dir = std::env::temp_dir().join(format!("lf-served-address-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let external = |manifest: &str| External { dir: dir.clone(), manifest: serde_yaml::from_str(manifest).unwrap(), installed: None };
        let served = external("name: crm\nmodule: ./crm.ts\n");
        let root = Path::new("/nowhere");
        assert_eq!(served_address_field(root, &served), Ok(None), "no package");
        std::fs::write(dir.join("package.json"), r#"{"name":"crm","lf":{"addressField":"baseUrl"}}"#).unwrap();
        assert_eq!(served_address_field(root, &served), Ok(Some("baseUrl".to_string())));
        assert_eq!(served_address_field(root, &external("name: crm\ncomponent: \"@acme/crm\"\n")), Ok(None), "a component's is its reach's");
        std::fs::write(dir.join("package.json"), r#"{"name":"crm","lf":{"addressField":"base url"}}"#).unwrap();
        assert!(served_address_field(root, &served).unwrap_err().starts_with("external \"crm\": ./crm.ts: lf.addressField"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_module_shares_the_host_when_it_comes_from_the_release_or_its_install_says_so() {
        let attio = installed("attio", Declared { kind: "adapter", module: Some("@lf/attio") }).manifest;
        let custom = installed("custom", Declared { kind: "adapter", module: Some("@lf/custom") }).manifest;
        let words = installed("words", Declared { kind: "plugin", module: Some("./words.ts") }).manifest;
        let marked: ExternalManifest = serde_yaml::from_str("name: custom\nkind: adapter\nmodule: \"@lf/custom\"\ntrusted: true\n").unwrap();
        assert!(shares_host(&attio, &ServedFrom::Release("/release/attio".to_string())));
        assert!(!shares_host(&custom, &ServedFrom::AsWritten("@lf/custom".to_string())));
        assert!(shares_host(&marked, &ServedFrom::AsWritten("@lf/custom".to_string())));
        assert!(!shares_host(&attio, &ServedFrom::KitFolder("/kit/x".to_string())));
        assert!(!shares_host(&words, &ServedFrom::AsWritten("./words.ts".to_string())));
        assert!(!words.marked_trusted() && marked.marked_trusted());
    }

    #[test]
    fn only_a_single_name_part_after_the_scope_is_a_folder_of_the_release() {
        let base = std::env::temp_dir().join(format!("lf-release-module-{}", uuid::Uuid::new_v4()));
        let root = base.join("modules");
        for folder in [root.join("attio"), root.join("a/b"), base.join("x")] {
            std::fs::create_dir_all(folder).unwrap();
        }
        assert_eq!(release_module_in(&root, "@lf/attio"), Some(root.join("attio").display().to_string()));
        for written in ["@lf/../x", "@lf/a/b", "@lf/.", "@lf/", "@lf/..", "@lf/attio/.."] {
            assert_eq!(release_module_in(&root, written), None, "{written}");
        }
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_module_written_with_dots_after_the_scope_is_served_as_written_and_never_shares_the_host() {
        let attio = installed("attio", Declared { kind: "adapter", module: Some("@lf/attio") }).manifest;
        let project_root = std::env::temp_dir();
        for written in ["@lf/..", "@lf/.", "@lf/../x"] {
            let from = served_from(&project_root, written);
            assert_eq!(from, ServedFrom::AsWritten(written.to_string()));
            assert!(!shares_host(&attio, &from), "{written}");
        }
    }

    #[test]
    fn a_plugins_declaration_pairs_with_invoke_plugin() {
        let declared = r#""plugins": { "package": "@lf/web", "plugins": [{ "name": "fetch-url", "spec": { "args": ["url"] } }] }"#;
        let with = |methods: &str, plugins: bool| {
            let body = if plugins { format!("{{ {declared} }}") } else { "{}".to_string() };
            plugins_declaration(&Js::parse(body.as_bytes()).unwrap(), &methods.split(',').filter(|m| !m.is_empty()).map(str::to_string).collect::<Vec<_>>())
        };
        assert!(with("manifest,invokePlugin", true).unwrap().is_some());
        assert_eq!(with("manifest", false).unwrap(), None);
        assert!(with("manifest", true).unwrap_err().contains("does not list `invokePlugin`"));
        assert!(with("manifest,invokePlugin", false).unwrap_err().contains("declares no `plugins`"));
        let empty = Js::parse(br#"{ "plugins": { "package": "@lf/web", "plugins": [] } }"#).unwrap();
        assert!(plugins_declaration(&empty, &["invokePlugin".to_string()]).unwrap_err().contains("at least one"));
    }

    #[test]
    fn a_settings_mapping_is_kept_as_declared_and_read_by_the_catalog_types() {
        let declared = r#"{"path":["Notifications"],"aliases":["n"],"paramFrom":"Notification","keys":{"events":{"hop":0,"field":"Reason","op":"in"}}}"#;
        let raw = Js::parse(format!(r#"{{ "listenSettingsBecome": {declared}, "other": 1 }}"#).as_bytes()).unwrap();
        let listen = listen_declarations(&raw).unwrap();
        assert_eq!(Js::Obj(listen).to_json(), format!(r#"{{"listenSettingsBecome":{declared}}}"#));
        let unknown_op = Js::parse(br#"{ "listenSettingsBecome": { "path": ["N"], "aliases": ["n"], "keys": { "events": { "hop": 0, "field": "Reason", "op": "within" } } } }"#).unwrap();
        assert!(listen_declarations(&unknown_op).unwrap_err().starts_with("listenSettingsBecome: unknown variant `within`"));
    }

    mod installed_modules {
        use super::*;
        use crate::installed::{Lock, Locked, Placing, place_module};
        use sha2::{Digest, Sha256};

        const AIRTABLE: &str = "@lf/airtable";

        fn temp_root() -> PathBuf {
            let root = std::env::temp_dir().join(format!("lf-discovery-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&root).unwrap();
            root
        }

        /// `@lf/airtable` pinned in lf.lock with `pinned`'s checksum.
        fn lock_airtable(root: &Path, pinned: &[u8]) -> Locked {
            let locked = Locked {
                version: "0.14.0".into(),
                range: crate::module_source::Range::parse("0.14").unwrap(),
                listed: false,
                pin: crate::installed::Pin::Registry(crate::installed::RegistryPin {
                    source: crate::module_source::Address::parse("ghcr.io/listen-fire/modules/airtable").unwrap(),
                    digest: format!("sha256:{}", "a".repeat(64)),
                    checksum: Some(format!("sha256:{}", crate::http_out::hex(&Sha256::digest(pinned)))),
                    manifest: serde_json::json!({
                    "name": AIRTABLE, "version": "0.14.0", "protocol": 2,
                    "protocolMinor": 0, "runs": "component", "reaches": ["api.airtable.com"]
                }),
                }),
            };
            let mut lock = Lock::default();
            lock.modules.insert(AIRTABLE.into(), locked.clone());
            lock.write(root).unwrap();
            locked
        }

        struct Placed<'a> {
            locked: &'a Locked,
            wasm: &'a [u8],
        }

        fn place_airtable(root: &Path, placed: Placed<'_>) {
            let Placed { locked, wasm } = placed;
            let manifest_text = serde_json::to_vec(&locked.registry_pin().manifest).unwrap();
            place_module(root, Placing { name: AIRTABLE, manifest_text: &manifest_text, wasm: Some(wasm), edits_gitignore: true }).unwrap();
        }

        struct SettingsAt<'a> {
            folder: &'a str,
            yaml: &'a str,
        }

        fn settings_file(root: &Path, at: SettingsAt<'_>) {
            let SettingsAt { folder, yaml } = at;
            let dir = root.join("externals").join(folder);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(EXTERNAL_MANIFEST), yaml).unwrap();
        }

        const NAMES: ModuleNames<'static> = ModuleNames { name: AIRTABLE, external_name: "airtable" };

        #[test]
        fn a_project_without_a_lock_file_scans_as_before() {
            let root = temp_root();
            settings_file(&root, SettingsAt { folder: "acme", yaml: "name: acme\nurl: http://127.0.0.1:1/\n" });
            let found = scan_externals(&test_project(&root)).unwrap();
            assert_eq!(found.iter().map(|e| e.manifest.name.as_str()).collect::<Vec<_>>(), ["acme"]);
            assert!(found[0].installed.is_none());
            std::fs::remove_dir_all(&root).ok();
        }

        #[test]
        fn a_module_that_fills_a_role_is_no_external_beside_the_adapter_of_its_name() {
            let root = temp_root();
            let mut lock = Lock::default();
            let mut texts = Vec::new();
            for (key, role) in [("@lf/postgres", None), ("limiter=@lf/postgres", Some("limiter"))] {
                let mut manifest = serde_json::json!({"name": "@lf/postgres", "version": "1.0.0", "protocol": 2, "protocolMinor": 0, "runs": "component"});
                if let Some(role) = role {
                    manifest["role"] = role.into();
                }
                let locked = Locked {
                    version: "1.0.0".into(),
                    range: crate::module_source::Range::parse("1").unwrap(),
                    listed: false,
                    pin: crate::installed::Pin::Registry(crate::installed::RegistryPin {
                        source: crate::module_source::Address::parse("ghcr.io/listen-fire/modules/postgres").unwrap(),
                        digest: format!("sha256:{}", "a".repeat(64)),
                        checksum: Some(format!("sha256:{}", crate::http_out::hex(&Sha256::digest(b"wasm")))),
                        manifest,
                    }),
                };
                texts.push((key, serde_json::to_vec(&locked.registry_pin().manifest).unwrap()));
                lock.modules.insert(key.into(), locked);
            }
            lock.write(&root).unwrap();
            for (key, text) in &texts {
                place_module(&root, Placing { name: key, manifest_text: text, wasm: Some(b"wasm"), edits_gitignore: true }).unwrap();
            }
            let found = scan_externals(&test_project(&root)).unwrap();
            assert_eq!(found.iter().map(|e| e.manifest.name.as_str()).collect::<Vec<_>>(), ["postgres"]);
            assert_eq!(found[0].installed.as_ref().map(|i| i.name.as_str()), Some("@lf/postgres"));
            std::fs::remove_dir_all(&root).ok();
        }

        #[test]
        fn an_installed_module_is_an_external_named_as_connect_names_it() {
            let root = temp_root();
            let locked = lock_airtable(&root, b"wasm");
            place_airtable(&root, Placed { locked: &locked, wasm: b"wasm" });
            let found = scan_externals(&test_project(&root)).unwrap();
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].manifest.name, "airtable");
            assert_eq!(found[0].manifest.component.as_deref(), Some(AIRTABLE));
            assert_eq!(found[0].connect_name(), "`@lf/airtable`");
            assert_eq!(found[0].installed.as_ref().map(|i| i.name.as_str()), Some(AIRTABLE));
            std::fs::remove_dir_all(&root).ok();
        }

        #[test]
        fn a_settings_file_naming_an_installed_component_runs_the_installed_file() {
            let root = temp_root();
            let locked = lock_airtable(&root, b"wasm");
            place_airtable(&root, Placed { locked: &locked, wasm: b"wasm" });
            settings_file(&root, SettingsAt { folder: "airtable", yaml: "name: airtable\ncomponent: \"@lf/airtable\"\n" });
            let found = scan_externals(&test_project(&root)).unwrap();
            assert_eq!(found.len(), 1, "one external, not two");
            assert_eq!(found[0].dir, root.join("externals").join("airtable"));
            assert_eq!(found[0].installed.as_ref().map(|i| i.locked.version.as_str()), Some("0.14.0"));
            std::fs::remove_dir_all(&root).ok();
        }

        #[test]
        fn a_module_served_another_way_and_installed_is_refused_by_name() {
            let root = temp_root();
            lock_airtable(&root, b"wasm");
            settings_file(&root, SettingsAt { folder: "airtable", yaml: "name: airtable\nmodule: \"@lf/airtable\"\n" });
            let refusal = scan_externals(&test_project(&root)).err().unwrap();
            assert!(refusal.contains("(MODULE_TWO_SOURCES)"), "{refusal}");
            assert!(refusal.contains("externals/airtable/lf-external.yaml"), "{refusal}");
            assert!(refusal.contains("listen-fire remove @lf/airtable"), "{refusal}");
            assert_eq!(
                refusal,
                "@lf/airtable is installed in lf-modules/ and is also set up in externals/airtable/lf-external.yaml as module @lf/airtable. Keep one: listen-fire remove @lf/airtable, or delete externals/airtable. (MODULE_TWO_SOURCES)"
            );
            std::fs::remove_dir_all(&root).ok();
        }

        #[test]
        fn a_settings_file_taking_the_installed_modules_name_is_refused() {
            let root = temp_root();
            lock_airtable(&root, b"wasm");
            settings_file(&root, SettingsAt { folder: "crm", yaml: "name: airtable\nurl: http://x\n" });
            let refusal = scan_externals(&test_project(&root)).err().unwrap();
            assert!(refusal.contains("(MODULE_TWO_SOURCES)"), "{refusal}");
            assert!(refusal.contains("externals/crm/lf-external.yaml as at http://x."), "{refusal}");
            std::fs::remove_dir_all(&root).ok();
        }

        #[test]
        fn a_project_core_module_taking_an_installed_modules_entry_is_refused() {
            let root = temp_root();
            lock_airtable(&root, b"wasm");
            settings_file(&root, SettingsAt { folder: "core_crm", yaml: "name: airtable\nkind: core\nslot: limiter\ncommand: [node, l.js]\n" });
            assert_eq!(
                scan_externals(&test_project(&root)).err().unwrap(),
                "externals/core_crm would be connected as \"airtable\", a name @lf/airtable already has in this project. Remove one of them first. (MODULE_NAME_TAKEN)"
            );
            std::fs::remove_dir_all(&root).ok();
        }

        #[test]
        fn a_module_taking_the_entry_of_a_built_in_part_the_project_fills_is_refused() {
            let root = temp_root();
            settings_file(&root, SettingsAt { folder: "pg", yaml: "name: store_postgres\nurl: http://127.0.0.1:1/\n" });
            let mut project = test_project(&root);
            assert!(scan_externals(&project).is_ok(), "the default store, SQLite, has another entry");
            project.core.store = crate::core::builtin(crate::core::Slot::Store, crate::core::POSTGRES_STORE).unwrap().clone();
            assert_eq!(
                scan_externals(&project).err().unwrap(),
                "externals/pg would be connected as \"store_postgres\", a name store=@builtin/postgres already has in this project. Remove one of them first. (MODULE_NAME_TAKEN)"
            );
            std::fs::remove_dir_all(&root).ok();
        }

        #[test]
        fn two_settings_files_of_one_name_are_refused_and_one_pointing_at_the_lock_is_not() {
            let root = temp_root();
            lock_airtable(&root, b"wasm");
            settings_file(&root, SettingsAt { folder: "airtable", yaml: "name: airtable\ncomponent: \"@lf/airtable\"\n" });
            assert!(scan_externals(&test_project(&root)).is_ok());
            settings_file(&root, SettingsAt { folder: "vault", yaml: "name: airtable\nkind: core\nslot: secrets\ncommand: [node, v.js]\n" });
            assert_eq!(
                scan_externals(&test_project(&root)).err().unwrap(),
                "externals/vault would be connected as \"airtable\", a name externals/airtable already has in this project. Remove one of them first. (MODULE_NAME_TAKEN)"
            );
            std::fs::remove_dir_all(&root).ok();
        }

        #[test]
        fn settings_file_for_says_which_settings_file_points_at_a_module() {
            let root = temp_root();
            let project = test_project(&root);
            assert_eq!(settings_file_for(&project, NAMES).unwrap(), SettingsFile::Absent);
            settings_file(&root, SettingsAt { folder: "airtable", yaml: "name: airtable\ncomponent: \"@lf/airtable\"\n" });
            assert_eq!(settings_file_for(&project, NAMES).unwrap(), SettingsFile::PointsAt { folder: "airtable".into() });
            settings_file(&root, SettingsAt { folder: "airtable", yaml: "name: airtable\nmodule: \"@lf/airtable\"\n" });
            match settings_file_for(&project, NAMES).unwrap() {
                SettingsFile::Conflicts(refusal) => assert_eq!(refusal.code, "MODULE_TWO_SOURCES"),
                other => panic!("expected a conflict, got {other:?}"),
            }
            std::fs::remove_dir_all(&root).ok();
        }

        #[cfg(feature = "wasm")]
        fn reach_refusal(root: &Path) -> String {
            let project = test_project(root);
            let found = scan_externals(&project).unwrap();
            match reach(&project, &found[0], &Vec::new()) {
                Ok(_) => panic!("expected a refusal"),
                Err(refusal) => refusal,
            }
        }

        #[cfg(feature = "wasm")]
        #[test]
        fn a_replaced_installed_module_is_not_served_from_the_first_load() {
            let root = temp_root();
            let project = test_project(&root);
            let key_now = || {
                let found = scan_externals(&project).unwrap();
                let ready = found[0].installed.as_ref().unwrap().verify().unwrap();
                LoadKey { path: &ready.wasm, declared: &ready.reaches, any_host: ready.reaches_any_host.is_some(), address_field: ready.address_field.as_deref(), capabilities: &ready.capabilities, checksum: Some(&ready.checked.checksum), base_url_override: None, call_deadline: std::time::Duration::from_secs(1) }.text()
            };
            let first = lock_airtable(&root, b"the first file");
            place_airtable(&root, Placed { locked: &first, wasm: b"the first file" });
            let before = key_now();
            let second = lock_airtable(&root, b"the second file");
            place_airtable(&root, Placed { locked: &second, wasm: b"the second file" });
            let after = key_now();
            assert_ne!(before, after, "the same path, another pinned file");
            std::fs::remove_dir_all(&root).ok();
        }

        #[cfg(feature = "wasm")]
        #[test]
        fn a_component_loaded_for_named_hosts_is_not_reused_for_any_host() {
            let root = temp_root();
            let project = test_project(&root);
            let ready_now = || scan_externals(&project).unwrap()[0].installed.as_ref().unwrap().verify().unwrap();
            let key_of = |ready: &crate::installed::Ready| {
                LoadKey { path: &ready.wasm, declared: &ready.reaches, any_host: ready.reaches_any_host.is_some(), address_field: ready.address_field.as_deref(), capabilities: &ready.capabilities, checksum: Some(&ready.checked.checksum), base_url_override: None, call_deadline: std::time::Duration::from_secs(1) }.text()
            };
            let mut locked = lock_airtable(&root, b"the file");
            place_airtable(&root, Placed { locked: &locked, wasm: b"the file" });
            let named = ready_now();
            assert_eq!(named.reaches_any_host, None);
            locked.registry_pin_mut().manifest["reachesAnyHost"] = serde_json::json!("Airtable names no host for this.");
            let mut lock = Lock::default();
            lock.modules.insert(AIRTABLE.into(), locked.clone());
            lock.write(&root).unwrap();
            place_airtable(&root, Placed { locked: &locked, wasm: b"the file" });
            let any = ready_now();
            assert_eq!(any.reaches_any_host.as_deref(), Some("Airtable names no host for this."));
            assert_eq!((&named.reaches, &named.checked.checksum), (&any.reaches, &any.checked.checksum), "the same file and hosts");
            assert_ne!(key_of(&named), key_of(&any), "one load for named hosts, another for any host, either way round");
            std::fs::remove_dir_all(&root).ok();
        }

        #[cfg(feature = "wasm")]
        #[test]
        fn an_installed_module_whose_hosts_change_in_the_lock_is_not_served_from_the_first_load() {
            let root = temp_root();
            let project = test_project(&root);
            let key_now = || {
                let found = scan_externals(&project).unwrap();
                let ready = found[0].installed.as_ref().unwrap().verify().unwrap();
                LoadKey { path: &ready.wasm, declared: &ready.reaches, any_host: ready.reaches_any_host.is_some(), address_field: ready.address_field.as_deref(), capabilities: &ready.capabilities, checksum: Some(&ready.checked.checksum), base_url_override: None, call_deadline: std::time::Duration::from_secs(1) }.text()
            };
            let mut locked = lock_airtable(&root, b"the file");
            place_airtable(&root, Placed { locked: &locked, wasm: b"the file" });
            let before = key_now();
            locked.registry_pin_mut().manifest["reaches"] = serde_json::json!(["api.airtable.com", "other.example"]);
            let mut lock = Lock::default();
            lock.modules.insert(AIRTABLE.into(), locked.clone());
            lock.write(&root).unwrap();
            place_airtable(&root, Placed { locked: &locked, wasm: b"the file" });
            let after = key_now();
            assert_ne!(before, after, "the same file, another list of hosts");
            std::fs::remove_dir_all(&root).ok();
        }

        /// The smallest component wasmtime compiles: a component's header and nothing else.
        #[cfg(feature = "wasm")]
        const EMPTY_COMPONENT: &[u8] = b"\0asm\x0d\0\x01\0";

        #[cfg(feature = "wasm")]
        #[test]
        fn an_installed_module_loads_the_bytes_that_were_checked_though_its_file_changed_since() {
            let root = temp_root();
            let project = test_project(&root);
            let locked = lock_airtable(&root, EMPTY_COMPONENT);
            place_airtable(&root, Placed { locked: &locked, wasm: EMPTY_COMPONENT });
            let found = scan_externals(&project).unwrap();
            let declared = DeclaredComponent::installed(found[0].installed.as_ref().unwrap().verify().unwrap());
            std::fs::write(root.join("lf-modules/@lf/airtable/module.wasm"), b"not the checked module").unwrap();
            let cache = temp_root();
            let config = ComponentConfig { project_root: &root, base_url_override: None, call_deadline: std::time::Duration::from_secs(1), cache_dir: Some(cache.clone()) };
            match load_component(Declaring { external: &found[0], declared, config }) {
                Ok(Reach::Component(_)) => {}
                Ok(_) => panic!("expected a component"),
                Err(refusal) => panic!("the checked bytes did not load: {refusal}"),
            }
            std::fs::remove_dir_all(&root).ok();
            std::fs::remove_dir_all(&cache).ok();
        }

        /// An adapter whose lock declares `capabilities: ["models"]` is refused as a run loads it, as `check`
        /// refuses it, when its file does not import the models door: by the one comparison both make. The
        /// loader opens the models door before it compares, so this runs where a door can be made.
        #[cfg(feature = "wasm")]
        #[test]
        fn an_installed_adapter_that_declares_models_and_does_not_import_the_door_is_refused_as_it_is_loaded_as_check_refuses_it() {
            let root = temp_root();
            let project = test_project(&root);
            let mut locked = lock_airtable(&root, EMPTY_COMPONENT);
            locked.registry_pin_mut().manifest["capabilities"] = serde_json::json!(["models"]);
            let mut lock = Lock::default();
            lock.modules.insert(AIRTABLE.into(), locked.clone());
            lock.write(&root).unwrap();
            place_airtable(&root, Placed { locked: &locked, wasm: EMPTY_COMPONENT });
            let found = scan_externals(&project).unwrap();
            let ready = found[0].installed.as_ref().unwrap().verify().unwrap();
            let checked = crate::role_contract::component_agrees(&ready.checked.bytes, crate::role_contract::Declaring { written: "@lf/airtable", role: None, declared: &ready.capabilities }).unwrap_err();
            let declared = DeclaredComponent::installed(ready);
            let cache = temp_root();
            let config = ComponentConfig { project_root: &root, base_url_override: None, call_deadline: std::time::Duration::from_secs(1), cache_dir: Some(cache.clone()) };
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            let refused = tokio::task::LocalSet::new().block_on(&runtime, async {
                match load_component(Declaring { external: &found[0], declared, config }) {
                    Ok(_) => panic!("an adapter that declares models and imports no door was loaded"),
                    Err(refusal) => refusal,
                }
            });
            assert_eq!(refused, format!("external \"airtable\": {checked}"));
            assert!(refused.ends_with("(MODULE_CAPABILITIES_MISMATCH)"), "{refused}");
            std::fs::remove_dir_all(&root).ok();
            std::fs::remove_dir_all(&cache).ok();
        }

        /// What the plugin of apps/cli/src/__test__/model_asker answers `name-it`, loaded as an installed adapter
        /// whose lock lists `capabilities`, with no models module: the answer of a call that reached the host's
        /// door says why the host could not answer; one that was refused the door says it does not declare it.
        #[cfg(feature = "wasm")]
        fn asker_answer(built: &str, capabilities: serde_json::Value) -> Result<String, String> {
            let wasm = std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/cli/src/__test__/model_asker").join(built))
                .unwrap_or_else(|e| panic!("{built} is not built (node apps/cli/src/__test__/model_asker/build.mjs): {e}"));
            let root = temp_root();
            let project = test_project(&root);
            let mut locked = lock_airtable(&root, &wasm);
            locked.registry_pin_mut().manifest["capabilities"] = capabilities;
            let mut lock = Lock::default();
            lock.modules.insert(AIRTABLE.into(), locked.clone());
            lock.write(&root).unwrap();
            place_airtable(&root, Placed { locked: &locked, wasm: &wasm });
            let found = scan_externals(&project).unwrap();
            let ready = found[0].installed.as_ref().unwrap().verify().unwrap();
            let declared = DeclaredComponent::installed(ready);
            let cache = temp_root();
            let config = ComponentConfig { project_root: &root, base_url_override: None, call_deadline: std::time::Duration::from_secs(5), cache_dir: Some(cache.clone()) };
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            let answered = tokio::task::LocalSet::new().block_on(&runtime, async {
                let module = match load_component(Declaring { external: &found[0], declared, config }) {
                    Ok(Reach::Component(module)) => module,
                    Ok(_) => panic!("expected a component"),
                    Err(refusal) => return Err(refusal),
                };
                let envelope = r#"{"protocolVersion":"2","method":"invokePlugin","params":{"name":"name-it","config":{"name":"Vireo"},"extractedContext":{}},"settings":{},"cacheScopeId":"c"}"#;
                let calling = module_component::Calling {
                    tenant: "t",
                    envelope: envelope.as_bytes(),
                    header: None,
                    lending: module_component::Lending::refusing("not lent here"),
                    files: module_component::FilesLending::not_lent("invokePlugin"),
                    limits: module_component::RequestLimits::NotCounted,
                    lent: None,
                };
                Ok(String::from_utf8(module.call_with(calling).await.unwrap()).unwrap())
            });
            std::fs::remove_dir_all(&root).ok();
            std::fs::remove_dir_all(&cache).ok();
            answered
        }

        /// A declaring installed adapter is lent the door (its ask reaches the host, which has no models module here
        /// to answer it); the same plugin built without the declaration is passed the refusal, and is told it when it asks.
        #[cfg(feature = "wasm")]
        #[test]
        fn an_installed_adapter_that_declares_models_is_lent_the_door_and_one_that_does_not_declare_is_refused() {
            let declared = asker_answer("asker.wasm", serde_json::json!(["models"])).unwrap();
            assert!(declared.contains("(MODELS_ROLE_EMPTY)") && !declared.contains("does not declare models"), "{declared}");
            let undeclared = asker_answer("undeclared.wasm", serde_json::json!([])).unwrap();
            assert!(undeclared.contains("asked for a model but does not declare models in lf.capabilities. (MODULE_CAPABILITY_NOT_LENT)"), "{undeclared}");
        }

        /// Holds what is written to it, so a test can say nothing was.
        #[cfg(feature = "wasm")]
        #[derive(Default)]
        struct Held(std::sync::Mutex<Vec<(String, String)>>);

        #[cfg(feature = "wasm")]
        impl module_component::StateStore for Held {
            fn get(&self, _: &module_component::StateAt, key: &str) -> Result<Option<String>, module_component::StateError> {
                Ok(self.0.lock().unwrap().iter().find(|(held, _)| held == key).map(|(_, value)| value.clone()))
            }
            fn set(&self, _: &module_component::StateAt, key: &str, value: &str) -> Result<(), module_component::StateError> {
                self.0.lock().unwrap().push((key.to_owned(), value.to_owned()));
                Ok(())
            }
            fn delete(&self, _: &module_component::StateAt, _: &str) -> Result<(), module_component::StateError> {
                Ok(())
            }
            fn entries(&self, _: &module_component::StateAt, _: &str, _: Option<&str>) -> Result<module_component::StatePage, module_component::StateError> {
                Ok(module_component::StatePage { entries: Vec::new(), next: None })
            }
            fn compare_and_set(&self, _: &module_component::StateAt, _: module_component::Swap<'_>) -> Result<bool, module_component::StateError> {
                Ok(false)
            }
        }

        /// The filer fixture (crates/module-component/tests/fixture/filer): one source built for files
        /// only (`filer.wasm`) and for state and files (`state-filer.wasm`).
        #[cfg(feature = "wasm")]
        fn filer_fixture(file: &str) -> Vec<u8> {
            let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../module-component/tests/fixture/filer").join(file);
            std::fs::read(&path).unwrap_or_else(|e| panic!("{} is not built (node crates/module-component/tests/fixture/filer/build.mjs): {e}", path.display()))
        }

        /// What the installed module answers a state `get` and `set` through the real loader, each call
        /// lent read and write to `store`; and whether it is said to keep state.
        #[cfg(feature = "wasm")]
        fn installed_and_asked_state(wasm: &[u8], declared: serde_json::Value, store: &std::sync::Arc<Held>) -> (String, String, bool) {
            let root = temp_root();
            let mut locked = lock_airtable(&root, wasm);
            locked.registry_pin_mut().manifest["capabilities"] = declared;
            let mut lock = Lock::default();
            lock.modules.insert(AIRTABLE.into(), locked.clone());
            lock.write(&root).unwrap();
            place_airtable(&root, Placed { locked: &locked, wasm });
            let project = test_project(&root);
            let found = scan_externals(&project).unwrap();
            let module = match reach(&project, &found[0], &Vec::new()) {
                Ok(Reach::Component(module)) => module,
                Ok(_) => panic!("expected a component"),
                Err(refusal) => panic!("the installed module did not load: {refusal}"),
            };
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            let asked = tokio::task::LocalSet::new().block_on(&runtime, async {
                let ask = |envelope: &'static str| {
                    let place = module_component::StatePlace { store: store.clone(), at: module_component::StateAt { state_id: "s".to_owned(), module: AIRTABLE.to_owned() } };
                    let lending = module_component::Lending { state: module_component::StateAccess::ReadWrite(place), run: None };
                    let module = module.clone();
                    async move {
                        let calling = module_component::Calling { tenant: "t", envelope: envelope.as_bytes(), header: None, lending, files: module_component::FilesLending::not_lent("records.list"), limits: module_component::RequestLimits::NotCounted, lent: None };
                        String::from_utf8(module.call_with(calling).await.unwrap()).unwrap()
                    }
                };
                (ask(r#"{"op":"get","key":"k"}"#).await, ask(r#"{"op":"set","key":"k","value":"1"}"#).await)
            });
            std::fs::remove_dir_all(&root).ok();
            (asked.0, asked.1, module.keeps_state())
        }

        /// The review of C-1b: a module whose package declares only files is refused state as the
        /// real loader loads it, whatever its call's lending carries.
        #[cfg(feature = "wasm")]
        #[test]
        fn an_installed_module_that_declares_only_files_is_refused_state_and_one_that_declares_state_and_files_is_lent_it() {
            let refused = "err:\"@lf/airtable\" does not declare state, so it is lent none";
            let store = std::sync::Arc::new(Held::default());
            let files_only = installed_and_asked_state(&filer_fixture("filer.wasm"), serde_json::json!(["files"]), &store);
            assert_eq!(files_only, (refused.to_owned(), refused.to_owned(), false));
            assert!(store.0.lock().unwrap().is_empty());
            let both = installed_and_asked_state(&filer_fixture("state-filer.wasm"), serde_json::json!(["state", "files"]), &store);
            assert_eq!(both, ("ok:(unset)".to_owned(), "ok:undefined".to_owned(), true));
            assert_eq!(*store.0.lock().unwrap(), vec![("k".to_owned(), "1".to_owned())]);
        }

        #[cfg(feature = "wasm")]
        #[test]
        fn a_missing_installed_module_is_refused_only_when_started() {
            let root = temp_root();
            lock_airtable(&root, b"wasm");
            let refusal = reach_refusal(&root);
            assert!(refusal.ends_with("(MODULE_NOT_INSTALLED)"), "{refusal}");
            std::fs::remove_dir_all(&root).ok();
        }

        #[cfg(feature = "wasm")]
        #[test]
        fn an_altered_installed_file_is_refused_before_it_is_loaded() {
            let root = temp_root();
            let locked = lock_airtable(&root, b"the pinned file");
            place_airtable(&root, Placed { locked: &locked, wasm: b"another file" });
            let refusal = reach_refusal(&root);
            assert!(refusal.ends_with("(MODULE_CHECKSUM_MISMATCH)"), "{refusal}");
            std::fs::remove_dir_all(&root).ok();
        }
    }

    #[test]
    fn a_settings_mapping_is_read_as_the_wire_schema_reads_it() {
        let cases = Js::parse(include_bytes!("../../../packages/engine-contracts/__test__/settings_become.cases.json")).unwrap();
        let cases = cases.get("manifestReads").and_then(|m| m.get("cases")).and_then(Js::as_array).unwrap();
        assert!(!cases.is_empty());
        for case in cases {
            let name = case.get("name").and_then(Js::as_str).unwrap();
            let read = settings_become(case.get("raw").unwrap());
            match case.get("refusal").and_then(Js::as_str) {
                Some(refusal) => assert_eq!(read.unwrap_err(), refusal, "{name}"),
                None => {
                    let expected: serde_json::Value = serde_json::from_str(&case.get("read").unwrap().to_json()).unwrap();
                    assert_eq!(serde_json::to_value(read.unwrap()).unwrap(), expected, "{name}");
                }
            }
        }
    }
}
