//! Core services as modules filling slots (plans/cloud-native-2026-10-06/
//! 22_everywhere_plan.md, Henry 2026-10-17). The engine and the run host's
//! rules stay fixed; what they lean on — the models a call reaches, the judge
//! that settles a fuzzy identity match, the store run state lives in, where
//! files are kept — is a module of a kind (its slot), named per slot by
//! lf.yaml's `core:` and configured as every module is: `listen-fire connect <module>`
//! writes its settings to its install entry in the secrets file, and runs its
//! setup (the Postgres store creates and migrates its own schema there).
//!
//! listen-fire's built-ins run in process. A slot's contract is its slot's methods
//! plus its conformance suite (docs/contracts/*-slot.md). A third-party
//! module fills any slot: a folder in the externals folder whose
//! lf-external.yaml says `kind: core`, the `slot` and either its `command`
//! (listen-fire starts it) or its `url` (a remote module), spoken to over adapter
//! protocol 2's HTTP — a Unix socket on this box, HTTPS elsewhere
//! (crate::slot_client): the store (crate::store_module), the limiter
//! (crate::limiter_module), and the models, judge and files slots
//! (crate::remote_slots). The browser slot (a real page a module drives: a
//! gated deck, a viewer that draws with script) has no built-in in listen-fire, so it
//! is empty unless a browser module is named; then listen-fire hands its address to
//! the modules it starts (docs/contracts/browser-slot.md). The wake slot
//! (listen-fire telling whatever starts its workers, a cloud queue, that work is
//! ready now or at a time) has no built-in either, so it is empty unless
//! named (crate::wake, docs/contracts/wake-slot.md). The ocr slot (a scanned
//! file's text) has no built-in either: empty unless named, a scanned file
//! is refused saying so (crate::ocr, docs/contracts/ocr-slot.md). The
//! secrets slot (where credentials are kept) defaults to secrets=@builtin/file,
//! the secrets file; a secrets module's own settings come from the
//! environment and that file, never from itself (crate::secrets_slot). The
//! movements slot (the project's movement files, by name) defaults to
//! movements=@builtin/folder, the movements folder lf.yaml names; its module's
//! own settings come from the same two places (crate::movements_slot).

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::module_name::{role_not_supported, Doing, ModuleName};
use crate::project::Project;
use crate::secrets::{Binding, Credential, install_of};

/// A kind of core service a module can fill (protocol.ts `CORE_SLOTS`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Slot {
    Models,
    Judge,
    Store,
    Files,
    Limiter,
    Browser,
    Wake,
    Ocr,
    Secrets,
    Movements,
}

impl Slot {
    pub const ALL: [Slot; 10] = [Slot::Models, Slot::Judge, Slot::Store, Slot::Files, Slot::Limiter, Slot::Browser, Slot::Wake, Slot::Ocr, Slot::Secrets, Slot::Movements];

    pub fn name(self) -> &'static str {
        match self {
            Slot::Models => "models",
            Slot::Judge => "judge",
            Slot::Store => "store",
            Slot::Files => "files",
            Slot::Limiter => "limiter",
            Slot::Browser => "browser",
            Slot::Wake => "wake",
            Slot::Ocr => "ocr",
            Slot::Secrets => "secrets",
            Slot::Movements => "movements",
        }
    }

    pub fn of(name: &str) -> Option<Slot> {
        Slot::ALL.into_iter().find(|s| s.name() == name)
    }

    /// The module a project gets when lf.yaml names none for the slot; None
    /// for a slot that stays empty unless filled (the models, the browser, the wake, OCR).
    pub fn default_module(self) -> Option<&'static CoreModule> {
        let name = match self {
            Slot::Judge => JUDGE,
            Slot::Store => SQLITE_STORE,
            Slot::Files => LOCAL_FILES,
            Slot::Limiter => MEMORY_LIMITER,
            Slot::Secrets => FILE_SECRETS,
            Slot::Movements => FOLDER_MOVEMENTS,
            Slot::Models | Slot::Browser | Slot::Wake | Slot::Ocr => return None,
        };
        Some(builtin(self, name).expect("a slot's default is a built-in"))
    }
}

/// One construction argument a module declares (protocol.ts `WireModuleSetting`):
/// prompted by `listen-fire connect`, kept on the module's install entry.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
pub struct Setting {
    pub name: Cow<'static, str>,
    #[serde(default)]
    pub label: Cow<'static, str>,
    #[serde(default)]
    pub secret: bool,
    #[serde(default)]
    pub optional: bool,
    /// The setting's value is a URL whose host and port the module, which fills a role, may connect
    /// to (crate::lent_connections).
    #[serde(default)]
    pub address: Option<AddressOf>,
}

#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
pub struct AddressOf {
    /// The port of a URL that names none.
    #[serde(rename = "defaultPort")]
    pub default_port: u16,
}

const fn setting(name: &'static str, label: &'static str, secret: bool, optional: bool) -> Setting {
    Setting { name: Cow::Borrowed(name), label: Cow::Borrowed(label), secret, optional, address: None }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CoreModule {
    pub name: Cow<'static, str>,
    pub slot: Slot,
    pub settings: Cow<'static, [Setting]>,
    pub fills: Fills,
}

/// What fills the role: a part built into listen-fire, a project's own module it starts or reaches,
/// or a module the lock holds under the role (`limiter=@lf/postgres`).
#[derive(Debug, Clone, PartialEq)]
pub enum Fills {
    BuiltIn,
    Process(ProcessModule),
    Installed(InstalledRole),
}

/// A module the lock holds under a role this release runs (crate::role_contract::RUNS).
#[derive(Debug, Clone, PartialEq)]
pub struct InstalledRole {
    pub module: ModuleName,
    pub installed: crate::installed::Installed,
}

impl CoreModule {
    /// The module the lock holds as `held`, filling `slot`. Its settings are the module's to declare, in its manifest answer
    /// (`settings_declared`): a command that reads them keeps them here.
    pub fn installed(held: &crate::installed::Installed, slot: Slot) -> CoreModule {
        CoreModule {
            name: Cow::Owned(held.module.name()),
            slot,
            settings: Cow::Owned(Vec::new()),
            fills: Fills::Installed(InstalledRole { module: held.module.clone(), installed: held.clone() }),
        }
    }

    /// What fills `slot` when the lock holds `held` under it: a Node module started as a process, in any role a
    /// process fills; else the installed component, in a role this release runs one in; else nothing.
    pub fn held(held: &crate::installed::Installed, slot: Slot) -> Option<CoreModule> {
        crate::node_start::role_module(held, slot).or_else(|| crate::role_contract::runs(slot).map(|_| CoreModule::installed(held, slot)))
    }
}

/// What a command lends an installed module that fills a role of `lf:module/net`.
#[derive(Debug, Clone, PartialEq)]
pub enum Lends {
    /// No connection: the module answers what it declares, and nothing it does connects (`check`,
    /// and `connect` before it asks for the settings).
    Nothing,
    /// The addresses its settings give, once its manifest answer has said which settings hold one
    /// (crate::lent_connections); a relative `lf_tls_roots` is read from `project_root`.
    AfterManifest { project_root: PathBuf },
}

/// The install entry the token of an installed module that fills a role is made from, when its manifest answer
/// declares a `jwtBearer` credential.
#[derive(Clone)]
pub enum InstallEntry {
    /// Each call after the manifest carries the token the host makes from it, beside the settings.
    Held(Credential),
    /// The role has no install entry: a call that needs a token fails by name.
    Missing,
    /// `connect` sets the module up before it writes the entry: those calls carry no credential, and no token is made.
    BeingWritten,
}

impl InstallEntry {
    /// The install entry of `module` among `credentials`, as `settings_of` reads its settings.
    pub fn of(credentials: &[Credential], module: &CoreModule) -> InstallEntry {
        install_of(credentials, &module.written()).cloned().map_or(InstallEntry::Missing, InstallEntry::Held)
    }
}

/// The settings an installed module that fills a role is reached under, the entry its token is made from, and what
/// the command lends it.
pub struct Installing<'a> {
    pub settings: &'a BTreeMap<String, String>,
    pub entry: InstallEntry,
    pub lends: Lends,
}

/// An installed module that fills a role, reached over its role's slot methods: compiled and kept for the process.
pub fn reach_installed(role: &InstalledRole, installing: Installing<'_>) -> Result<crate::slot_client::SlotClient, String> {
    #[cfg(feature = "wasm")]
    return crate::kept_module::reach(role, installing);
    #[cfg(not(feature = "wasm"))]
    {
        let _ = installing;
        Err(format!("{} is an installed module, and this build of listen-fire has no WebAssembly support (install the full listen-fire)", role.module.written()))
    }
}

/// The most settings a module that fills a role declares.
pub const SETTINGS_AT_MOST: usize = 32;
/// The longest name one of its settings has, in bytes.
pub const SETTING_NAME_BYTES: usize = 64;

/// Whether `name` is a setting name the host takes: 1 to `SETTING_NAME_BYTES` letters, digits and `_`.
pub fn is_setting_name(name: &str) -> bool {
    (1..=SETTING_NAME_BYTES).contains(&name.len()) && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The fields of an entry that say whose it is: a setting by one of these names would overwrite it.
const ENTRY_KEYS: [&str; 3] = [crate::secrets::MODULE_KEY, crate::secrets::EXTERNAL_KEY, crate::secrets::CREDENTIAL_KEY];

/// The settings a module that fills a role declares, read from its manifest answer: what `connect`
/// asks for, and which hold an address it may connect to. Read only where the answer is read
/// (crate::slot_client), so no caller meets settings that were not checked.
pub fn settings_declared(written: &str, manifest: &crate::json::Js) -> Result<Vec<Setting>, String> {
    use crate::installed::shown;
    let Some(declared) = manifest.get("settings") else { return Ok(Vec::new()) };
    let count = declared.as_array().map_or(0, <[crate::json::Js]>::len);
    if count > SETTINGS_AT_MOST {
        return Err(format!("{written}'s manifest declares {count} settings; a module declares at most {SETTINGS_AT_MOST}"));
    }
    let declared: Vec<Setting> = serde_json::from_str(&declared.to_json()).map_err(|e| format!("{written}'s manifest declares settings that cannot be read: {}", shown(&e.to_string())))?;
    let mut seen = std::collections::BTreeSet::new();
    declared
        .into_iter()
        .map(|setting| {
            let name = setting.name.as_ref();
            if !is_setting_name(name) {
                return Err(format!(
                    "{written}'s manifest declares a setting named \"{}\", which is not a setting name (1 to {SETTING_NAME_BYTES} letters, digits and \"_\")",
                    shown(name)
                ));
            }
            if let Some(kept) = crate::externals::KEPT_SETTINGS.iter().chain(&ENTRY_KEYS).find(|kept| name.eq_ignore_ascii_case(kept)) {
                return Err(format!("module \"{written}\" declares a setting named {kept}, which listen-fire keeps for itself"));
            }
            // A field by such a name is never sent to a module (crate::slot_client).
            if name.to_ascii_lowercase().starts_with("outgoing_") {
                return Err(format!("module \"{written}\" declares a setting named {name}, and listen-fire keeps every setting whose name starts with outgoing_ for itself"));
            }
            if !seen.insert(name.to_ascii_lowercase()) {
                return Err(format!("{written}'s manifest declares the setting {name} twice"));
            }
            Ok(Setting { label: Cow::Owned(shown(&setting.label)), ..setting })
        })
        .collect()
}

/// A core module listen-fire does not build in (an externals folder whose
/// lf-external.yaml says `kind: core`): started in its folder from its
/// `command`, or reached at its `url` (a remote module), and spoken to over
/// adapter protocol 2's HTTP (crate::slot_client).
#[derive(Debug, Clone, PartialEq)]
pub struct ProcessModule {
    pub dir: PathBuf,
    pub command: Vec<String>,
    pub env: BTreeMap<String, String>,
    /// A remote module's address; None for one listen-fire starts.
    pub url: Option<String>,
    /// The install field holding a remote module's secret (lf-external.yaml's `auth.field`).
    pub auth_field: Option<String>,
    /// An installed Node module: its command is read from its package and checked as it starts, never before.
    pub node: Option<crate::node_start::NodeStart>,
    /// Whether its settings file or install entry declares `models` (crate::host_tokens).
    pub declares_models: bool,
}

const fn built_in(name: &'static str, slot: Slot, settings: &'static [Setting]) -> CoreModule {
    CoreModule { name: Cow::Borrowed(name), slot, settings: Cow::Borrowed(settings), fills: Fills::BuiltIn }
}

pub const JUDGE: &str = "@builtin/none";
pub const SQLITE_STORE: &str = "@builtin/sqlite";
pub const POSTGRES_STORE: &str = "@builtin/postgres";

/// What a build without the `oauth` cargo feature says of a sign-in or a token
/// refresh, so a light listen-fire refuses it by name.
#[cfg(not(feature = "oauth"))]
pub const NO_OAUTH: &str = "this listen-fire was built without the `oauth` feature, so it cannot sign anyone in at a provider or refresh a token (install the full listen-fire)";

/// What a build without the `postgres` cargo feature says of a Postgres
/// store, so a light listen-fire refuses it by name instead of failing to connect.
#[cfg(not(feature = "postgres"))]
pub const NO_POSTGRES: &str = "this listen-fire was built without the `postgres` feature, so it has no Postgres store (use the SQLite store, or install the full listen-fire)";
pub const LOCAL_FILES: &str = "@builtin/local";
pub const MEMORY_LIMITER: &str = "@builtin/memory";
pub const FILE_SECRETS: &str = "@builtin/file";
pub const FOLDER_MOVEMENTS: &str = "@builtin/folder";

const SQLITE_SETTINGS: &[Setting] = &[setting("path", "the state file, from the project folder (empty: .lf/state.db)", false, true)];
const POSTGRES_SETTINGS: &[Setting] = &[setting("url", "the database URL (postgres://…; TLS is required unless the address ends ?sslmode=disable)", true, false)];

pub const BUILTIN: &[CoreModule] = &[
    // Declines every question today: an ambiguous match creates a new record.
    built_in(JUDGE, Slot::Judge, &[]),
    built_in(SQLITE_STORE, Slot::Store, SQLITE_SETTINGS),
    built_in(POSTGRES_STORE, Slot::Store, POSTGRES_SETTINGS),
    built_in(LOCAL_FILES, Slot::Files, &[]),
    // Keeps the limits in this process: one listen-fire's calls, not a fleet's.
    built_in(MEMORY_LIMITER, Slot::Limiter, &[]),
    // The secrets file (plain or SOPS) and its lock file: listen-fire's secrets as they always were.
    built_in(FILE_SECRETS, Slot::Secrets, &[]),
    // The movements folder lf.yaml names, walked as it always was.
    built_in(FOLDER_MOVEMENTS, Slot::Movements, &[]),
];

pub fn builtin(slot: Slot, name: &str) -> Option<&'static CoreModule> {
    BUILTIN.iter().find(|m| m.slot == slot && m.name == name)
}

/// A built in part asked for by its written form (`store=@builtin/postgres`).
pub fn builtin_written(written: &str) -> Option<&'static CoreModule> {
    let name = ModuleName::parse(written).ok().filter(ModuleName::is_builtin)?;
    builtin(name.role?, &name.name())
}

/// A built in part asked for by its name alone (`@builtin/postgres`), whatever role it fills.
pub fn builtin_in_any_role(name: &str) -> Option<&'static CoreModule> {
    BUILTIN.iter().find(|m| m.name == name)
}

impl CoreModule {
    /// What a command says when it was given a built in part's name without its role.
    pub fn needs_role(&self, command: &str) -> String {
        let written = self.written();
        format!("{} is built into listen-fire and fills the {} role, so it is written {written}: listen-fire {command} {written}", self.name, self.slot.name())
    }

    /// A built in part is written with its role (`store=@builtin/postgres`), as an installed
    /// module is (`limiter=@lf/postgres`); a project's own module keeps its bare name.
    pub fn written(&self) -> String {
        match &self.fills {
            Fills::BuiltIn => match ModuleName::parse(&self.name) {
                Ok(name) => ModuleName { role: Some(self.slot), ..name }.written(),
                Err(_) => self.name.to_string(),
            },
            Fills::Process(_) => self.name.to_string(),
            Fills::Installed(role) => role.module.written(),
        }
    }

    pub fn is_built_in(&self) -> bool {
        match self.fills {
            Fills::BuiltIn => true,
            Fills::Process(_) | Fills::Installed(_) => false,
        }
    }
}

/// A built in part's name before listen-fire 0.18, kept only to refuse it with
/// the new one: read in silence, `@lf/anthropic` could be an adapter's name.
#[derive(Debug, Clone, PartialEq)]
pub struct Retired {
    pub old: &'static str,
    pub slot: Slot,
    pub name: &'static str,
}

pub const RETIRED: &[Retired] = &[
    Retired { old: "@lf/judge", slot: Slot::Judge, name: JUDGE },
    Retired { old: "@lf/sqlite-store", slot: Slot::Store, name: SQLITE_STORE },
    Retired { old: "@lf/postgres-store", slot: Slot::Store, name: POSTGRES_STORE },
    Retired { old: "@lf/local-files", slot: Slot::Files, name: LOCAL_FILES },
    Retired { old: "@lf/memory-limiter", slot: Slot::Limiter, name: MEMORY_LIMITER },
    Retired { old: "@lf/file-secrets", slot: Slot::Secrets, name: FILE_SECRETS },
    Retired { old: "@lf/folder-movements", slot: Slot::Movements, name: FOLDER_MOVEMENTS },
];

/// The Postgres limiter that ran as a Node process before 0.18, kept only to refuse a project's module of that name.
pub const RETIRED_NODE_LIMITER: &str = "postgres_limiter";

fn limiter_node_retired(at: &str) -> String {
    format!(
        "{at}: core.limiter: {RETIRED_NODE_LIMITER} is the Postgres limiter that ran as a Node process before listen-fire 0.18. It is now an installed module: run listen-fire add limiter=@lf/postgres, then listen-fire connect limiter=@lf/postgres, and write core: {{ limiter: \"@lf/postgres\" }}. (LIMITER_NODE_RETIRED)"
    )
}

/// The Node judge the releases before 0.18 bundled, which a project named without installing anything.
/// Only a name nothing else answers to is refused with its replacement: a folder of the project's own
/// that is named so, or a module installed as `judge=`, still fills the role.
const RETIRED_BUNDLED_JUDGES: [&str; 2] = ["@listen-fire/judge-llm", "@lf/judge-llm"];

fn bundled_judge_retired(at: &str, old: &str) -> String {
    format!(
        "{at}: core.judge: \"{old}\" was the Node judge the release bundled before listen-fire 0.18, and the release no longer bundles it. Its replacement is an installed module: run listen-fire add judge=@lf/model, then write core: {{ judge: \"@lf/model\" }}. (MODULE_NOT_INSTALLED)"
    )
}

/// A module the releases before 0.18 bundled whose job is now the host's own,
/// so nothing installs it again (Henry 2026-12-20). Kept only to refuse the
/// name with what to write instead: wherever a program imports or connects it,
/// and in `connect`, `add`, `modules publish` and a project's external.
pub struct RetiredModule {
    pub old: &'static str,
    /// What replaces it, and how a program written for it changes.
    pub instead: &'static str,
}

pub const RETIRED_MODULES: &[RetiredModule] = &[RetiredModule {
    old: "@lf/system",
    instead: "the host's own events are the unit system, in every file's scope with no import or connect. Delete the import and the connect line, and write system-[e:Events WHERE …]-> where you wrote sys-[…]->.",
}];

/// The retired module `name` names, written as a module (`@lf/system`).
pub fn retired_module(name: &str) -> Option<&'static RetiredModule> {
    RETIRED_MODULES.iter().find(|r| r.old == name)
}

impl RetiredModule {
    pub fn refusal(&self) -> crate::installed::Refusal {
        crate::installed::Refusal { code: "MODULE_RETIRED", message: format!("{} is no longer a module: {}", self.old, self.instead) }
    }
}

pub fn retired(old: &str) -> Option<&'static Retired> {
    RETIRED.iter().find(|r| r.old == old)
}

impl Retired {
    pub fn written(&self) -> String {
        builtin(self.slot, self.name).expect("a retired name's part is built in").written()
    }

    pub fn in_command(&self, command: &str) -> String {
        let written = self.written();
        format!(
            "{} was the name of the built in {} part before listen-fire 0.18. It is now {written}: listen-fire {command} {written} (BUILTIN_NAME_RETIRED)",
            self.old,
            self.slot.name()
        )
    }

    /// `modules test` has no project, so it cannot tell a retired name from an adapter installed under it:
    /// it says what the name was, and that it takes an adapter by its folder only.
    pub fn in_kit(&self) -> String {
        format!(
            "{} was the name of the built in {} part before listen-fire 0.18, which is now {}; a built in part has no test kit facts to run. modules test does not test an adapter installed in a project by its name: to test one, give its folder. (BUILTIN_NAME_RETIRED)",
            self.old,
            self.slot.name(),
            self.written()
        )
    }

    fn in_lf_yaml(&self, at: &str, key: &str) -> String {
        format!(
            "{at}: core.{key}: \"{}\" was the name of the built in {role} part before listen-fire 0.18. It is now {}: write core: {{ {role}: \"{}\" }}. (BUILTIN_NAME_RETIRED)",
            self.old,
            self.written(),
            self.name,
            role = self.slot.name()
        )
    }

    fn in_secrets_entry(&self, entry: &Credential) -> crate::installed::Refusal {
        let field = match entry.binding {
            Binding::Legacy => "external",
            Binding::Install | Binding::Credential(_) => "module",
        };
        let written = self.written();
        crate::installed::Refusal {
            code: "BUILTIN_NAME_RETIRED",
            message: format!(
                "the secrets entry \"{}\" names {}, the name of the built in {} part before listen-fire 0.18. It is now {written}: change the entry's {field}: to {written} (in the environment, LF_SECRET__{}__{}={written}).",
                entry.name,
                self.old,
                self.slot.name(),
                entry.name.to_uppercase(),
                field.to_uppercase()
            ),
        }
    }
}

/// What `CoreChoice::of` finds a `core:` value among, besides the built in parts.
pub struct Choosing<'a> {
    /// The project's own modules: folders under externals/ whose lf-external.yaml says `kind: core`.
    pub project_modules: &'a [CoreModule],
    /// The modules lf.lock holds, with where each one's folder is.
    pub installed: &'a [crate::installed::Installed],
    /// Where `core:` was read, for the refusals.
    pub at: &'a str,
}

/// The module filling each slot for one project.
#[derive(Debug, Clone)]
pub struct CoreChoice {
    /// None: a program that asks a model is refused before it runs (crate::models_role).
    pub models: Option<CoreModule>,
    pub judge: CoreModule,
    pub store: CoreModule,
    pub files: CoreModule,
    pub limiter: CoreModule,
    /// None: a module asking for a page is refused by name.
    pub browser: Option<CoreModule>,
    /// None: listen-fire tells no one when work is due; a drain finds it on its own tick.
    pub wake: Option<CoreModule>,
    /// None: a file with no text layer is unreadable, saying the slot is empty.
    pub ocr: Option<CoreModule>,
    pub secrets: CoreModule,
    pub movements: CoreModule,
}

impl Default for CoreChoice {
    fn default() -> Self {
        CoreChoice {
            models: None,
            judge: Slot::Judge.default_module().expect("judge has a default").clone(),
            store: Slot::Store.default_module().expect("store has a default").clone(),
            files: Slot::Files.default_module().expect("files has a default").clone(),
            limiter: Slot::Limiter.default_module().expect("limiter has a default").clone(),
            browser: None,
            wake: None,
            ocr: None,
            secrets: Slot::Secrets.default_module().expect("secrets has a default").clone(),
            movements: Slot::Movements.default_module().expect("movements has a default").clone(),
        }
    }
}

impl CoreChoice {
    /// lf.yaml's `core:` (role → name), every role it leaves out at its
    /// default. A name is looked up under the role it is given: a built in
    /// part, a project's own module, or a module the lock holds as `role=name`.
    pub fn of(named: &BTreeMap<String, String>, choosing: Choosing<'_>) -> Result<CoreChoice, String> {
        let Choosing { project_modules, installed, at } = choosing;
        let mut choice = CoreChoice::default();
        for (slot_name, module_name) in named {
            if slot_name == RETIRED_LOOP_GUARD {
                return Err(format!("{at}: core.loopGuard: {}", loop_guard_retired()));
            }
            let Some(slot) = Slot::of(slot_name) else {
                let slots: Vec<&str> = Slot::ALL.iter().map(|s| s.name()).collect();
                return Err(format!("{at}: core.{slot_name}: not a core slot (the slots: {})", slots.join(", ")));
            };
            let parsed = ModuleName::parse(module_name).ok();
            if let Some(written) = parsed.as_ref().filter(|name| name.role.is_some()) {
                let refusal = crate::installed::Refusal { code: "MODULE_NAME_INVALID", message: format!("write \"{}\": the key gives the role.", written.name()) };
                return Err(format!("{at}: core.{slot_name}: {refusal}"));
            }
            let as_role = parsed.map(|name| ModuleName { role: Some(slot), ..name });
            let installed_as_role = as_role.as_ref().and_then(|name| installed.iter().find(|held| held.module == *name));
            if let (Some(old), None) = (retired(module_name), installed_as_role) {
                return Err(old.in_lf_yaml(at, slot_name));
            }
            let found = builtin(slot, module_name).or_else(|| project_modules.iter().find(|m| m.name == *module_name));
            if slot == Slot::Limiter && found.is_some_and(|module| module.name == RETIRED_NODE_LIMITER && matches!(module.fills, Fills::Process(_))) {
                return Err(limiter_node_retired(at));
            }
            let module = match (found, installed_as_role) {
                (Some(module), _) if module.slot != slot => {
                    return Err(format!("{at}: core.{slot_name}: {module_name} fills the {} slot, not {slot_name}", module.slot.name()));
                }
                (Some(module), _) => module.clone(),
                (None, Some(held)) => match CoreModule::held(held, slot) {
                    Some(module) => module,
                    None => return Err(format!("{at}: core.{slot_name}: {}", role_not_supported(&held.module, Doing::Run))),
                },
                (None, None) if slot == Slot::Judge && RETIRED_BUNDLED_JUDGES.contains(&module_name.as_str()) => return Err(bundled_judge_retired(at, module_name)),
                (None, None) => return Err(format!("{at}: core.{slot_name}: {}", not_found(Missing { slot, value: module_name, installed_as: as_role.as_ref() }))),
            };
            match slot {
                Slot::Models => choice.models = Some(module),
                Slot::Judge => choice.judge = module,
                Slot::Store => choice.store = module,
                Slot::Files => choice.files = module,
                Slot::Limiter => choice.limiter = module,
                Slot::Browser => choice.browser = Some(module),
                Slot::Wake => choice.wake = Some(module),
                Slot::Ocr => choice.ocr = Some(module),
                Slot::Secrets => choice.secrets = module,
                Slot::Movements => choice.movements = module,
            }
        }
        Ok(choice)
    }

    /// Every module the project fills a role with.
    pub fn filled(&self) -> Vec<&CoreModule> {
        let CoreChoice { models, judge, store, files, limiter, browser, wake, ocr, secrets, movements } = self;
        let mut filled = vec![judge, store, files, limiter, secrets, movements];
        filled.extend([models, browser, wake, ocr].into_iter().flatten());
        filled
    }
}

/// A name asked for under a role that nothing of that name fills.
pub struct Missing<'a> {
    pub slot: Slot,
    pub value: &'a str,
    /// The written form the lock was searched for, when the name is a module name.
    pub installed_as: Option<&'a ModuleName>,
}

/// What a name asked for under a role is told when nothing of that name fills it.
pub fn not_found(missing: Missing<'_>) -> String {
    let Missing { slot, value, installed_as } = missing;
    if ModuleName::parse(value).is_ok_and(|name| name.is_builtin()) {
        return builtin_not_found(slot, value);
    }
    match slot {
        Slot::Browser => format!(
            "{value} is not a folder in the externals folder whose lf-external.yaml says `kind: core` and `name: {value}`; listen-fire builds no browser in, so the slot takes a browser module (a process or a remote url) or stays empty"
        ),
        Slot::Wake => format!(
            "{value} is not a folder in the externals folder whose lf-external.yaml says `kind: core` and `name: {value}`; listen-fire builds no wake in, so the slot takes a wake module (a process or a remote url) or stays empty"
        ),
        Slot::Ocr => format!(
            "{value} is not a folder in the externals folder whose lf-external.yaml says `kind: core` and `name: {value}`; listen-fire builds no OCR in, so the slot takes an OCR module (an installed one, such as ocr=@lf/gemini, a process or a remote url) or stays empty"
        ),
        Slot::Models | Slot::Judge | Slot::Store | Slot::Files | Slot::Limiter | Slot::Secrets | Slot::Movements => {
            let not_installed = installed_as.map_or_else(String::new, |name| format!(", not installed as {}", name.written()));
            let found = format!(
                "\"{value}\" is not built in (the built in {} parts: {}){not_installed}, and not a folder in the externals folder whose lf-external.yaml says `kind: core` and `name: {value}`",
                slot.name(),
                builtin_names(slot)
            );
            // Only a role this release runs an installed module in is worth installing one for.
            match installed_as.filter(|_| crate::role_contract::runs(slot).is_some()) {
                Some(name) => format!("{found}. To install it: listen-fire add {written}, then listen-fire connect {written}", written = name.written()),
                None => found,
            }
        }
    }
}

/// Nothing under @builtin/ is installed or a project's own folder, so only the parts themselves are named.
fn builtin_not_found(slot: Slot, value: &str) -> String {
    let role = slot.name();
    match builtin_in_any_role(value) {
        Some(part) => format!(
            "\"{value}\" is not a built in {role} part (the built in {role} parts: {}); {value} is the built in {} part: {}",
            builtin_names(slot),
            part.slot.name(),
            part.written()
        ),
        None => format!("\"{value}\" is not built in (the built in {role} parts: {})", builtin_names(slot)),
    }
}

fn builtin_names(slot: Slot) -> String {
    let names: Vec<&str> = BUILTIN.iter().filter(|m| m.slot == slot).map(|m| m.name.as_ref()).collect();
    if names.is_empty() { "none".to_string() } else { names.join(", ") }
}

/// The loop guard slot's name: retired in 0.14, refused by name wherever a
/// project still names it (lf.yaml's `core:`, a module's lf-external.yaml).
pub const RETIRED_LOOP_GUARD: &str = "loopGuard";

/// What a project naming the retired loop guard slot is told to do.
pub fn loop_guard_retired() -> &'static str {
    "the loop guard slot is retired: remove it; the loop breaker (lf.yaml's loopWindow and loopDepth) replaces it"
}

/// A core module's settings as its install entry holds them (`listen-fire connect`
/// writes it; `LF_SECRET__<ENTRY>__<FIELD>` supplies or overrides fields).
/// The secrets slot's own module reads its from the environment and the
/// secrets file only (crate::secrets_slot::module_settings). An entry that
/// names a built in part by its name before 0.18 is refused, never read.
pub fn settings_of(credentials: &[Credential], module: &CoreModule) -> Result<BTreeMap<String, String>, String> {
    if let Some(install) = install_of(credentials, &module.written()) {
        // A value of spaces alone is no value, so a module that needs it is not ready.
        return Ok(install.fields.iter().filter(|(_, v)| !no_value(v)).map(|(k, v)| (k.clone(), v.clone())).collect());
    }
    match retired_entry(credentials, module) {
        Some(refusal) => Err(refusal.to_string()),
        None => Ok(BTreeMap::new()),
    }
}

/// A setting of white space, or of characters that only shape how text is set and show nothing (a zero
/// width space or joiner, a word joiner, a byte order mark), holds no value.
fn no_value(value: &str) -> bool {
    value.chars().all(|c| c.is_whitespace() || matches!(c, '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{2060}' | '\u{FEFF}'))
}

/// The refusal `settings_of` meets when the part has no entry under its written form but one
/// under its name before 0.18; `check` reads it so that it fails where a run would.
pub fn retired_entry(credentials: &[Credential], module: &CoreModule) -> Option<crate::installed::Refusal> {
    if install_of(credentials, &module.written()).is_some() {
        return None;
    }
    let old = RETIRED.iter().find(|r| module.is_built_in() && r.slot == module.slot && r.name == module.name)?;
    install_of(credentials, old.old).map(|entry| old.in_secrets_entry(entry))
}

/// A required setting, or what to run to give it one.
pub fn required<'a>(settings: &'a BTreeMap<String, String>, module: &CoreModule, field: &str) -> Result<&'a str, String> {
    settings.get(field).map(String::as_str).ok_or_else(|| {
        format!(
            "{written} has no `{field}` setting: run `listen-fire connect {written}` (or set LF_SECRET__<ENTRY>__{} on an entry whose module is {written})",
            field.to_uppercase(),
            written = module.written()
        )
    })
}

/// What a module's setup is run with.
pub struct SettingUp<'a> {
    pub project: &'a Project,
    pub settings: &'a BTreeMap<String, String>,
    /// An installed module the command has reached already under these settings, so it is compiled
    /// once (`reach_installed`); None reaches it here.
    pub reached: Option<crate::slot_client::SlotClient>,
    /// The entry its token is made from, when it reaches the module here.
    pub entry: InstallEntry,
}

/// A module's setup, run by `listen-fire connect` once its settings are written: what
/// it did, line by line.
pub fn set_up(module: &CoreModule, setting_up: SettingUp<'_>) -> Result<Vec<String>, String> {
    let SettingUp { project, settings, reached, entry } = setting_up;
    let installing = |lends: Lends| Installing { settings, entry: entry.clone(), lends };
    match (&module.fills, module.slot) {
        (Fills::Installed(role), Slot::Limiter) => {
            let client = match reached {
                Some(client) => client,
                None => reach_installed(role, installing(Lends::AfterManifest { project_root: project.root.clone() }))?,
            };
            crate::limiter_module::ModuleLimiter::start(client)?;
            Ok(vec![format!("{} answered as a limiter", module.written())])
        }
        (Fills::Installed(role), Slot::Models) => {
            // Its manifest answer is read and checked, and nothing is asked of its vendor.
            let client = match reached {
                Some(client) => client,
                None => reach_installed(role, installing(Lends::Nothing))?,
            };
            client.declared_settings()?;
            Ok(vec![format!("{} answered as a models module", module.written())])
        }
        (Fills::Installed(role), Slot::Judge) => {
            // Its manifest answer is read and checked, and nothing is asked of the models role.
            let client = match reached {
                Some(client) => client,
                None => reach_installed(role, installing(Lends::Nothing))?,
            };
            client.declared_settings()?;
            Ok(vec![format!("{} answered as a judge module", module.written())])
        }
        (Fills::Installed(role), Slot::Ocr) => {
            // Its manifest answer is read and checked, and no file is read.
            let client = match reached {
                Some(client) => client,
                None => reach_installed(role, installing(Lends::Nothing))?,
            };
            client.declared_settings()?;
            Ok(vec![format!("{} answered as an OCR module", module.written())])
        }
        (Fills::Installed(role), Slot::Files) => {
            // Its manifest answer is read and checked, and no file is stored or read.
            let client = match reached {
                Some(client) => client,
                None => crate::remote_slots::installed_files(role, installing(Lends::Nothing))?,
            };
            client.declared_settings()?;
            crate::files_role::answers_every_method(&client)?;
            Ok(vec![format!("{} answered as a files module", module.written())])
        }
        (Fills::Installed(role), Slot::Store | Slot::Browser | Slot::Wake | Slot::Secrets | Slot::Movements) => {
            Err(role_not_supported(&role.module, Doing::Run).to_string())
        }
        (Fills::Process(process), Slot::Limiter) => {
            crate::limiter_module::ModuleLimiter::start(crate::limiter_module::ModuleLimiter::process_client(&module.name, process, settings)?)?;
            Ok(vec![format!("{} answered as a limiter", module.name)])
        }
        (Fills::Process(process), slot @ (Slot::Models | Slot::Judge | Slot::Files | Slot::Browser | Slot::Wake | Slot::Ocr | Slot::Secrets | Slot::Movements)) => {
            let client = crate::slot_client::SlotClient::start(slot.name(), &module.name, process, settings)?;
            // Read through the client, which refuses one outside the protocol
            // range listen-fire speaks (crate::slot_client::Reached::manifest).
            let manifest = client.call_text("manifest", Default::default())?;
            let answered = manifest.get("slot").and_then(crate::json::Js::as_str);
            if answered != Some(slot.name()) {
                return Err(format!("{}'s manifest names the slot {}, not {}", module.name, answered.unwrap_or("(none)"), slot.name()));
            }
            Ok(vec![format!("{} answered as a {} module", module.name, slot.name())])
        }
        (Fills::Process(process), Slot::Store) => {
            // A store module sets itself up when it is opened.
            let opened = crate::store_module::ProcessStore::start(&module.name, process, settings).map_err(|e| e.to_string())?;
            Ok(vec![format!("{} answered as a store (its tenant: {})", module.name, crate::backend::RunHostStore::tenant(&opened))])
        }
        (Fills::BuiltIn, _) => set_up_built_in(project, module, settings),
    }
}

fn set_up_built_in(project: &Project, module: &CoreModule, settings: &BTreeMap<String, String>) -> Result<Vec<String>, String> {
    match module.name.as_ref() {
        #[cfg(not(feature = "postgres"))]
        POSTGRES_STORE => Err(NO_POSTGRES.to_string()),
        #[cfg(feature = "postgres")]
        POSTGRES_STORE => {
            let url = required(settings, module, "url")?;
            let applied = crate::pg_store::PgStore::migrate(url).map_err(|e| e.to_string())?;
            Ok(vec![if applied.is_empty() {
                "the lf schema is up to date".to_string()
            } else {
                format!("created the lf schema (migrations {})", applied.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(", "))
            }])
        }
        SQLITE_STORE => {
            let path = sqlite_path(project, settings)?;
            crate::store::Store::open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            Ok(vec![format!("the state file is {}", path.display())])
        }
        _ => Ok(Vec::new()),
    }
}

/// The SQLite store's state file: its `path` setting from the project
/// folder, else `.lf/state.db`.
pub fn sqlite_path(project: &Project, settings: &BTreeMap<String, String>) -> Result<std::path::PathBuf, String> {
    state_file_at(&project.root, &project.lf_dir, settings.get("path").map(String::as_str))
}

/// A `path` setting that names no file listen-fire could keep its state in is
/// refused when it is read, not met later as a SQLite error.
fn state_file_at(root: &std::path::Path, lf_dir: &std::path::Path, setting: Option<&str>) -> Result<std::path::PathBuf, String> {
    let Some(setting) = setting else { return Ok(lf_dir.join("state.db")) };
    let written = |name: &str| builtin(Slot::Store, name).expect("a built in store").written();
    let sqlite = written(SQLITE_STORE);
    let refuse = |why: &str| Err(format!("{sqlite}'s `path` setting \"{setting}\" {why}: run `listen-fire connect {sqlite}` to set it again (empty for .lf/state.db)"));
    if setting.contains("://") {
        return refuse(&format!("is a URL, not a file (a Postgres database is {}'s)", written(POSTGRES_STORE)));
    }
    let path = root.join(setting);
    if path.is_dir() {
        return refuse("is a folder; name the state file inside it");
    }
    if path.parent().is_some_and(|parent| !parent.as_os_str().is_empty() && !parent.is_dir()) {
        return refuse("is in a folder that does not exist");
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::Origin;

    #[test]
    fn a_retired_module_names_its_replacement() {
        let system = retired_module("@lf/system").expect("@lf/system is retired");
        assert_eq!(
            system.refusal().to_string(),
            "@lf/system is no longer a module: the host's own events are the unit system, in every file's scope with no import or connect. Delete the import and the connect line, and write system-[e:Events WHERE …]-> where you wrote sys-[…]->. (MODULE_RETIRED)"
        );
        assert!(retired_module("@acme/system").is_none(), "another publisher's module of that name is still a module");
        assert!(retired_module("system").is_none());
    }

    fn named(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn choosing<'a>(project_modules: &'a [CoreModule], installed: &'a [crate::installed::Installed]) -> Choosing<'a> {
        Choosing { project_modules, installed, at: "lf.yaml" }
    }

    /// The lock's entries for these written forms; nothing is read from disk.
    fn locked(written: &[&str]) -> Vec<crate::installed::Installed> {
        let mut lock = crate::installed::Lock::default();
        for one in written {
            let name = parsed(one);
            let mut manifest = serde_json::json!({"name": name.name(), "version": "1.0.0", "protocol": 2, "runs": "component"});
            if let Some(role) = name.role {
                manifest["role"] = serde_json::json!(role.name());
            }
            let entry = crate::installed::Locked {
                version: "1.0.0".into(),
                range: crate::module_source::Range::parse("1").unwrap(),
                listed: false,
                pin: crate::installed::Pin::Registry(crate::installed::RegistryPin {
                    source: crate::module_source::Address::parse("ghcr.io/acme/m").unwrap(),
                    digest: format!("sha256:{}", "a".repeat(64)),
                    checksum: Some(format!("sha256:{}", "b".repeat(64))),
                    manifest,
                }),
            };
            lock.modules.insert(name.written(), entry);
        }
        lock.installed(std::path::Path::new("/p"))
    }

    fn parsed(written: &str) -> ModuleName {
        ModuleName::parse(written).unwrap()
    }

    #[test]
    fn every_slot_but_the_empty_ones_has_a_built_in_default() {
        let choice = CoreChoice::of(&BTreeMap::new(), choosing(&[], &[])).unwrap();
        assert_eq!([choice.store.written(), choice.secrets.written()], ["store=@builtin/sqlite", "secrets=@builtin/file"]);
        assert_eq!([choice.judge.name, choice.store.name, choice.files.name, choice.limiter.name], [JUDGE, SQLITE_STORE, LOCAL_FILES, MEMORY_LIMITER]);
        assert_eq!(choice.models, None, "nothing fills the models role unless lf.yaml names a module");
        assert_eq!(choice.secrets.name, FILE_SECRETS, "credentials are kept in the secrets file unless lf.yaml names a module");
        assert_eq!(choice.movements.name, FOLDER_MOVEMENTS, "movement files are read from the movements folder unless lf.yaml names a module");
    }

    #[test]
    fn each_built_in_part_has_the_settings_form_and_the_written_form_of_its_role() {
        let written: Vec<String> = BUILTIN.iter().map(CoreModule::written).collect();
        assert_eq!(
            written,
            [
                "judge=@builtin/none",
                "store=@builtin/sqlite",
                "store=@builtin/postgres",
                "files=@builtin/local",
                "limiter=@builtin/memory",
                "secrets=@builtin/file",
                "movements=@builtin/folder"
            ]
        );
        assert_eq!(builtin(Slot::Store, "@builtin/postgres").map(|m| m.name.as_ref()), Some(POSTGRES_STORE));
        assert_eq!(builtin(Slot::Limiter, "@builtin/postgres"), None, "a built in part is found only under its own role");
        assert_eq!(builtin_written("store=@builtin/postgres").map(|m| m.name.as_ref()), Some(POSTGRES_STORE));
        assert_eq!(builtin_written("@builtin/postgres"), None);
        assert_eq!(builtin_written("limiter=@builtin/postgres"), None);
    }

    #[test]
    fn every_retired_name_says_its_part_under_its_new_name() {
        let pairs: Vec<(&str, String)> = RETIRED.iter().map(|r| (r.old, r.written())).collect();
        assert_eq!(
            pairs,
            [
                ("@lf/judge", "judge=@builtin/none".to_string()),
                ("@lf/sqlite-store", "store=@builtin/sqlite".to_string()),
                ("@lf/postgres-store", "store=@builtin/postgres".to_string()),
                ("@lf/local-files", "files=@builtin/local".to_string()),
                ("@lf/memory-limiter", "limiter=@builtin/memory".to_string()),
                ("@lf/file-secrets", "secrets=@builtin/file".to_string()),
                ("@lf/folder-movements", "movements=@builtin/folder".to_string())
            ]
        );
        assert_eq!(retired("@lf/postgres"), None);
    }

    #[test]
    fn a_command_told_an_old_name_or_a_bare_built_in_name_says_how_the_part_is_written() {
        assert_eq!(
            retired("@lf/postgres-store").unwrap().in_command("connect"),
            "@lf/postgres-store was the name of the built in store part before listen-fire 0.18. It is now store=@builtin/postgres: listen-fire connect store=@builtin/postgres (BUILTIN_NAME_RETIRED)"
        );
        assert_eq!(
            builtin(Slot::Store, POSTGRES_STORE).unwrap().needs_role("connect"),
            "@builtin/postgres is built into listen-fire and fills the store role, so it is written store=@builtin/postgres: listen-fire connect store=@builtin/postgres"
        );
        assert_eq!(builtin_in_any_role("@builtin/sqlite").map(|m| m.slot), Some(Slot::Store));
        assert_eq!(builtin_in_any_role("@builtin/nothing"), None);
    }

    #[test]
    fn a_part_that_is_not_found_under_its_role_says_where_it_looked() {
        assert_eq!(
            not_found(Missing { slot: Slot::Store, value: "acme_store", installed_as: None }),
            "\"acme_store\" is not built in (the built in store parts: @builtin/sqlite, @builtin/postgres), and not a folder in the externals folder whose lf-external.yaml says `kind: core` and `name: acme_store`"
        );
        let installed = ModuleName::parse("store=@lf/pg").unwrap();
        assert!(not_found(Missing { slot: Slot::Store, value: "@lf/pg", installed_as: Some(&installed) }).contains("), not installed as store=@lf/pg, and not a folder"));
    }

    #[test]
    fn a_built_in_name_that_is_not_found_offers_no_folder_and_names_the_role_its_part_fills() {
        let installed_as = parsed("store=@builtin/nothing");
        assert_eq!(
            not_found(Missing { slot: Slot::Store, value: "@builtin/nothing", installed_as: Some(&installed_as) }),
            "\"@builtin/nothing\" is not built in (the built in store parts: @builtin/sqlite, @builtin/postgres)"
        );
        assert_eq!(
            not_found(Missing { slot: Slot::Store, value: "@builtin/memory", installed_as: None }),
            "\"@builtin/memory\" is not a built in store part (the built in store parts: @builtin/sqlite, @builtin/postgres); @builtin/memory is the built in limiter part: limiter=@builtin/memory"
        );
        assert_eq!(
            not_found(Missing { slot: Slot::Browser, value: "@builtin/sqlite", installed_as: None }),
            "\"@builtin/sqlite\" is not a built in browser part (the built in browser parts: none); @builtin/sqlite is the built in store part: store=@builtin/sqlite"
        );
    }

    #[test]
    fn an_old_built_in_name_in_lf_yaml_is_refused_with_the_new_one_under_any_role() {
        assert_eq!(
            CoreChoice::of(&named(&[("store", "@lf/postgres-store")]), choosing(&[], &[])).unwrap_err(),
            "lf.yaml: core.store: \"@lf/postgres-store\" was the name of the built in store part before listen-fire 0.18. It is now store=@builtin/postgres: write core: { store: \"@builtin/postgres\" }. (BUILTIN_NAME_RETIRED)"
        );
        let refused = CoreChoice::of(&named(&[("judge", "@lf/sqlite-store")]), choosing(&[], &[])).unwrap_err();
        assert!(refused.contains("It is now store=@builtin/sqlite"), "{refused}");
        assert!(refused.starts_with("lf.yaml: core.judge: \"@lf/sqlite-store\""), "{refused}");
    }

    #[test]
    fn a_name_is_looked_up_under_the_role_it_is_given() {
        let refused = CoreChoice::of(&named(&[("limiter", "@builtin/postgres")]), choosing(&[], &[])).unwrap_err();
        assert!(refused.contains("the built in limiter parts: @builtin/memory"), "{refused}");
        assert_eq!(
            refused,
            "lf.yaml: core.limiter: \"@builtin/postgres\" is not a built in limiter part (the built in limiter parts: @builtin/memory); @builtin/postgres is the built in store part: store=@builtin/postgres"
        );
        assert_eq!(CoreChoice::of(&named(&[("store", POSTGRES_STORE)]), choosing(&[], &[])).unwrap().store.name, POSTGRES_STORE);
        assert!(CoreChoice::of(&named(&[("store", LOCAL_FILES)]), choosing(&[], &[])).unwrap_err().contains("the built in store parts: @builtin/sqlite, @builtin/postgres"));
        assert!(CoreChoice::of(&named(&[("vision", LOCAL_FILES)]), choosing(&[], &[])).unwrap_err().contains("not a core slot"));
    }

    #[test]
    fn a_core_value_holding_a_role_is_refused_because_the_key_gives_the_role() {
        let installed = locked(&["limiter=@lf/postgres", "store=@lf/postgres"]);
        for value in ["store=@lf/postgres", "limiter=@lf/postgres"] {
            assert_eq!(
                CoreChoice::of(&named(&[("limiter", value)]), choosing(&[], &installed)).unwrap_err(),
                "lf.yaml: core.limiter: write \"@lf/postgres\": the key gives the role. (MODULE_NAME_INVALID)",
                "{value}"
            );
        }
        assert_eq!(
            CoreChoice::of(&named(&[("store", "store=@builtin/sqlite")]), choosing(&[], &[])).unwrap_err(),
            "lf.yaml: core.store: write \"@builtin/sqlite\": the key gives the role. (MODULE_NAME_INVALID)"
        );
    }

    #[test]
    fn a_limiter_installed_under_its_role_fills_the_limiter() {
        let installed = locked(&["limiter=@lf/postgres"]);
        let limiter = CoreChoice::of(&named(&[("limiter", "@lf/postgres")]), choosing(&[], &installed)).unwrap().limiter;
        assert_eq!(limiter.written(), "limiter=@lf/postgres");
        assert_eq!(limiter.slot, Slot::Limiter);
        assert!(limiter.settings.is_empty());
        match &limiter.fills {
            Fills::Installed(role) => {
                assert_eq!(role.module, parsed("limiter=@lf/postgres"));
                assert_eq!(role.installed, installed[0], "the choice holds the lock's entry, and so the module's folder");
            }
            other => panic!("the limiter is filled by {other:?}"),
        }
    }

    #[test]
    fn a_module_installed_under_a_role_this_release_does_not_run_is_found_and_refused() {
        assert_eq!(
            CoreChoice::of(&named(&[("wake", "@lf/x")]), choosing(&[], &locked(&["wake=@lf/x"]))).unwrap_err(),
            "lf.yaml: core.wake: wake=@lf/x fills the wake role. This release of listen-fire can run an installed module that fills a role only in the limiter, models, judge, ocr and files roles. (MODULE_ROLE_NOT_SUPPORTED)"
        );
        let refused = CoreChoice::of(&named(&[("limiter", "@lf/postgres")]), choosing(&[], &locked(&["@lf/postgres"]))).unwrap_err();
        assert!(refused.contains("not installed as limiter=@lf/postgres"), "an adapter is never found by a role: {refused}");
        let refused = CoreChoice::of(&named(&[("limiter", "@lf/postgres")]), choosing(&[], &locked(&["store=@lf/postgres"]))).unwrap_err();
        assert!(refused.contains("not installed as limiter=@lf/postgres"), "a module of another role is not found: {refused}");
        let ocr = CoreChoice::of(&named(&[("ocr", "@lf/x")]), choosing(&[], &locked(&["ocr=@lf/x"]))).unwrap();
        assert!(matches!(ocr.ocr.as_ref().map(|m| &m.fills), Some(Fills::Installed(role)) if role.module == parsed("ocr=@lf/x")), "an installed OCR module fills the ocr role");
        let found = CoreChoice::of(&named(&[("models", "@lf/anthropic")]), choosing(&[], &locked(&["models=@lf/anthropic"]))).unwrap();
        assert!(matches!(found.models.as_ref().map(|m| &m.fills), Some(Fills::Installed(role)) if role.module == parsed("models=@lf/anthropic")), "the installed module fills the role");
    }

    #[test]
    fn a_module_name_not_installed_in_a_role_this_release_runs_is_told_the_two_commands_that_install_it() {
        let refused = CoreChoice::of(&named(&[("models", "@lf/anthropic")]), choosing(&[], &[])).unwrap_err();
        assert!(refused.contains("not installed as models=@lf/anthropic"), "{refused}");
        assert!(refused.ends_with("To install it: listen-fire add models=@lf/anthropic, then listen-fire connect models=@lf/anthropic"), "{refused}");
        let store = CoreChoice::of(&named(&[("store", "@lf/pg")]), choosing(&[], &[])).unwrap_err();
        assert!(!store.contains("listen-fire add"), "this release runs no installed store: {store}");
    }

    #[test]
    fn a_name_that_is_not_a_module_name_is_not_said_to_be_uninstalled() {
        let refused = CoreChoice::of(&named(&[("models", "acme_llm")]), choosing(&[], &[])).unwrap_err();
        assert_eq!(
            refused,
            "lf.yaml: core.models: \"acme_llm\" is not built in (the built in models parts: none), and not a folder in the externals folder whose lf-external.yaml says `kind: core` and `name: acme_llm`"
        );
    }

    #[test]
    fn the_movements_slot_takes_a_movements_module() {
        assert_eq!(Slot::of("movements"), Some(Slot::Movements));
        assert_eq!(CoreChoice::of(&BTreeMap::new(), choosing(&[], &[])).unwrap().movements.name, FOLDER_MOVEMENTS);
        let project_modules = [process_module("acme_movements", Slot::Movements)];
        assert_eq!(CoreChoice::of(&named(&[("movements", "acme_movements")]), choosing(&project_modules, &[])).unwrap().movements, project_modules[0]);
        let refused = CoreChoice::of(&named(&[("movements", "@lf/git-movements")]), choosing(&[], &[])).unwrap_err();
        assert!(refused.contains("the built in movements parts: @builtin/folder"), "{refused}");
        let refused = CoreChoice::of(&named(&[("store", "acme_movements")]), choosing(&project_modules, &[])).unwrap_err();
        assert!(refused.contains("fills the movements slot"), "{refused}");
    }

    #[test]
    fn the_secrets_slot_takes_a_secrets_module() {
        assert_eq!(Slot::of("secrets"), Some(Slot::Secrets));
        let project_modules = [process_module("acme_vault", Slot::Secrets)];
        let choice = CoreChoice::of(&named(&[("secrets", "acme_vault")]), choosing(&project_modules, &[])).unwrap();
        assert_eq!(choice.secrets, project_modules[0]);
        assert_eq!(choice.secrets.written(), "acme_vault", "a project's own module keeps its bare name");
        assert!(CoreChoice::of(&named(&[("secrets", "@lf/vault")]), choosing(&[], &[])).unwrap_err().contains("the built in secrets parts: @builtin/file"));
        assert!(CoreChoice::of(&named(&[("store", "acme_vault")]), choosing(&project_modules, &[])).unwrap_err().contains("fills the secrets slot"));
    }

    #[test]
    fn the_browser_slot_stays_empty_unless_a_browser_module_is_installed() {
        assert_eq!(Slot::of("browser"), Some(Slot::Browser));
        assert_eq!(Slot::Browser.default_module(), None);
        assert_eq!(CoreChoice::of(&BTreeMap::new(), choosing(&[], &[])).unwrap().browser, None);
        let refused = CoreChoice::of(&named(&[("browser", "@lf/chromium")]), choosing(&[], &[])).unwrap_err();
        assert!(refused.contains("listen-fire builds no browser in"), "{refused}");
        let project_modules = [process_module("acme_browser", Slot::Browser)];
        assert_eq!(CoreChoice::of(&named(&[("browser", "acme_browser")]), choosing(&project_modules, &[])).unwrap().browser, Some(project_modules[0].clone()));
    }

    #[test]
    fn the_wake_slot_stays_empty_unless_a_wake_module_is_installed() {
        assert_eq!(Slot::of("wake"), Some(Slot::Wake));
        assert_eq!(Slot::Wake.default_module(), None);
        assert_eq!(CoreChoice::of(&BTreeMap::new(), choosing(&[], &[])).unwrap().wake, None);
        let refused = CoreChoice::of(&named(&[("wake", "@lf/cloud-tasks")]), choosing(&[], &[])).unwrap_err();
        assert!(refused.contains("listen-fire builds no wake in"), "{refused}");
        let project_modules = [process_module("acme_wake", Slot::Wake)];
        assert_eq!(CoreChoice::of(&named(&[("wake", "acme_wake")]), choosing(&project_modules, &[])).unwrap().wake, Some(project_modules[0].clone()));
        assert!(CoreChoice::of(&named(&[("limiter", "acme_wake")]), choosing(&project_modules, &[])).unwrap_err().contains("fills the wake slot"));
    }

    #[test]
    fn the_ocr_slot_stays_empty_unless_an_ocr_module_is_installed() {
        assert_eq!(Slot::of("ocr"), Some(Slot::Ocr));
        assert_eq!(Slot::Ocr.default_module(), None);
        assert_eq!(CoreChoice::of(&BTreeMap::new(), choosing(&[], &[])).unwrap().ocr, None);
        let refused = CoreChoice::of(&named(&[("ocr", "@listen-fire/document-ai")]), choosing(&[], &[])).unwrap_err();
        assert!(refused.contains("listen-fire builds no OCR in"), "{refused}");
        let project_modules = [process_module("document_ai", Slot::Ocr)];
        assert_eq!(CoreChoice::of(&named(&[("ocr", "document_ai")]), choosing(&project_modules, &[])).unwrap().ocr, Some(project_modules[0].clone()));
        assert!(CoreChoice::of(&named(&[("models", "document_ai")]), choosing(&project_modules, &[])).unwrap_err().contains("fills the ocr slot"));
    }

    #[test]
    fn the_retired_loop_guard_slot_is_refused_by_name_with_what_replaces_it() {
        assert_eq!(
            CoreChoice::of(&named(&[("loopGuard", "@lf/fingerprint-guard")]), choosing(&[], &[])).unwrap_err(),
            "lf.yaml: core.loopGuard: the loop guard slot is retired: remove it; the loop breaker (lf.yaml's loopWindow and loopDepth) replaces it"
        );
        assert!(Slot::of("loopGuard").is_none());
    }

    #[test]
    fn the_sqlite_stores_path_names_a_file_in_a_folder_that_exists() {
        let root = std::env::temp_dir().join(format!("lf-core-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("state")).unwrap();
        let lf_dir = root.join(".lf");
        assert_eq!(state_file_at(&root, &lf_dir, None), Ok(lf_dir.join("state.db")));
        assert_eq!(state_file_at(&root, &lf_dir, Some("state/run.db")), Ok(root.join("state/run.db")));
        assert!(state_file_at(&root, &lf_dir, Some("state")).unwrap_err().contains("is a folder"));
        assert!(state_file_at(&root, &lf_dir, Some("nowhere/run.db")).unwrap_err().contains("a folder that does not exist"));
        let refused = state_file_at(&root, &lf_dir, Some("postgres://db/lf")).unwrap_err();
        assert_eq!(
            refused,
            "store=@builtin/sqlite's `path` setting \"postgres://db/lf\" is a URL, not a file (a Postgres database is store=@builtin/postgres's): run `listen-fire connect store=@builtin/sqlite` to set it again (empty for .lf/state.db)"
        );
    }

    fn process_module(name: &str, slot: Slot) -> CoreModule {
        let process = ProcessModule { dir: PathBuf::from("/p/externals/x"), command: vec!["./store".into()], env: BTreeMap::new(), url: None, auth_field: None, node: None, declares_models: false };
        CoreModule { name: Cow::Owned(name.into()), slot, settings: Cow::Owned(Vec::new()), fills: Fills::Process(process) }
    }

    #[test]
    fn a_module_lf_does_not_build_in_fills_any_slot_of_its_kind() {
        let project_modules = [process_module("acme_store", Slot::Store), process_module("acme_llm", Slot::Models), process_module("acme_limits", Slot::Limiter), process_module("acme_files", Slot::Files)];
        let choice = CoreChoice::of(&named(&[("store", "acme_store"), ("limiter", "acme_limits"), ("models", "acme_llm"), ("files", "acme_files")]), choosing(&project_modules, &[])).unwrap();
        assert_eq!(choice.store, project_modules[0]);
        assert_eq!(choice.models.as_ref(), Some(&project_modules[1]));
        assert_eq!(choice.limiter, project_modules[2]);
        assert_eq!(choice.files, project_modules[3]);
        assert!(CoreChoice::of(&named(&[("models", "acme_store")]), choosing(&project_modules, &[])).unwrap_err().contains("fills the store slot"));
    }

    #[test]
    fn the_node_limiter_of_before_0_18_is_refused_under_the_limiter_role_only() {
        let project_modules = [process_module(RETIRED_NODE_LIMITER, Slot::Limiter)];
        assert_eq!(
            CoreChoice::of(&named(&[("limiter", RETIRED_NODE_LIMITER)]), choosing(&project_modules, &[])).unwrap_err(),
            "lf.yaml: core.limiter: postgres_limiter is the Postgres limiter that ran as a Node process before listen-fire 0.18. It is now an installed module: run listen-fire add limiter=@lf/postgres, then listen-fire connect limiter=@lf/postgres, and write core: { limiter: \"@lf/postgres\" }. (LIMITER_NODE_RETIRED)"
        );
        let secrets = [process_module(RETIRED_NODE_LIMITER, Slot::Secrets)];
        assert_eq!(CoreChoice::of(&named(&[("secrets", RETIRED_NODE_LIMITER)]), choosing(&secrets, &[])).unwrap().secrets, secrets[0]);
    }

    #[test]
    fn the_node_judge_the_old_bundle_held_is_refused_by_name_with_its_replacement_but_a_folder_of_that_name_still_fills_the_role() {
        for old in RETIRED_BUNDLED_JUDGES {
            let refused = CoreChoice::of(&named(&[("judge", old)]), choosing(&[], &[])).unwrap_err();
            assert_eq!(
                refused,
                format!("lf.yaml: core.judge: \"{old}\" was the Node judge the release bundled before listen-fire 0.18, and the release no longer bundles it. Its replacement is an installed module: run listen-fire add judge=@lf/model, then write core: {{ judge: \"@lf/model\" }}. (MODULE_NOT_INSTALLED)")
            );
            let own = [process_module(old, Slot::Judge)];
            assert_eq!(CoreChoice::of(&named(&[("judge", old)]), choosing(&own, &[])).unwrap().judge, own[0]);
            assert!(CoreChoice::of(&named(&[("store", old)]), choosing(&[], &[])).unwrap_err().contains("is not built in"));
        }
    }

    fn entry(name: &str, external: &str, binding: Binding, fields: &[(&str, &str)]) -> Credential {
        Credential { name: name.into(), external: external.into(), binding, fields: fields.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), origin: Origin::default() }
    }

    fn part(slot: Slot, name: &str) -> &'static CoreModule {
        builtin(slot, name).unwrap()
    }

    #[test]
    fn a_built_in_parts_settings_are_its_entry_under_its_written_form() {
        let credentials = vec![entry("store_postgres", "store=@builtin/postgres", Binding::Install, &[("url", "postgres://db/lf")])];
        assert_eq!(settings_of(&credentials, part(Slot::Store, POSTGRES_STORE)), Ok(named(&[("url", "postgres://db/lf")])));
        assert_eq!(settings_of(&credentials, part(Slot::Store, SQLITE_STORE)), Ok(BTreeMap::new()));
    }

    /// E15 finding 6: white space of any kind alone is no value, a tab, a newline and Unicode spaces too.
    #[test]
    fn a_setting_of_any_white_space_alone_is_no_value() {
        for blank in ["\t", "\n", "\r\n", "\u{a0}", "\u{2007}", "\u{3000}", "\u{2028}", " \t\u{a0}\n "] {
            let credentials = vec![entry("store_postgres", "store=@builtin/postgres", Binding::Install, &[("url", blank), ("schema", "lf")])];
            assert_eq!(settings_of(&credentials, part(Slot::Store, POSTGRES_STORE)), Ok(named(&[("schema", "lf")])), "{blank:?}");
        }
    }

    /// E21 finding 8: a setting of characters that show nothing is no value either.
    #[test]
    fn a_setting_of_format_characters_alone_is_no_value() {
        for blank in ["\u{200B}", "\u{200C}", "\u{200D}", "\u{2060}", "\u{FEFF}", " \u{200B}\u{FEFF} "] {
            let credentials = vec![entry("store_postgres", "store=@builtin/postgres", Binding::Install, &[("url", blank), ("schema", "lf")])];
            assert_eq!(settings_of(&credentials, part(Slot::Store, POSTGRES_STORE)), Ok(named(&[("schema", "lf")])), "{blank:?}");
        }
        let credentials = vec![entry("store_postgres", "store=@builtin/postgres", Binding::Install, &[("url", "\u{FEFF}postgres://db/lf")])];
        assert_eq!(settings_of(&credentials, part(Slot::Store, POSTGRES_STORE)), Ok(named(&[("url", "\u{FEFF}postgres://db/lf")])));
    }

    #[test]
    fn a_setting_of_spaces_alone_is_no_value() {
        let credentials = vec![entry("store_postgres", "store=@builtin/postgres", Binding::Install, &[("url", " \t "), ("schema", " lf ")])];
        assert_eq!(settings_of(&credentials, part(Slot::Store, POSTGRES_STORE)), Ok(named(&[("schema", " lf ")])));
    }

    #[test]
    fn an_entry_naming_a_built_in_part_by_its_old_name_is_refused_with_the_new_one() {
        let credentials = vec![entry("postgres_store", "@lf/postgres-store", Binding::Install, &[("url", "postgres://db/lf")])];
        assert_eq!(
            settings_of(&credentials, part(Slot::Store, POSTGRES_STORE)),
            Err("the secrets entry \"postgres_store\" names @lf/postgres-store, the name of the built in store part before listen-fire 0.18. It is now store=@builtin/postgres: change the entry's module: to store=@builtin/postgres (in the environment, LF_SECRET__POSTGRES_STORE__MODULE=store=@builtin/postgres). (BUILTIN_NAME_RETIRED)".to_string())
        );
        assert_eq!(settings_of(&credentials, part(Slot::Store, SQLITE_STORE)), Ok(BTreeMap::new()), "only the part the old name was is refused");
    }

    #[test]
    fn an_adapters_credential_under_an_old_name_is_not_read_as_a_built_in_part() {
        let credentials = vec![
            entry("alice", "@lf/postgres-store", Binding::Credential("api".into()), &[("url", "alice-url")]),
            entry("store_postgres", "store=@builtin/postgres", Binding::Install, &[("url", "install-url")]),
        ];
        assert_eq!(settings_of(&credentials, part(Slot::Store, POSTGRES_STORE)), Ok(named(&[("url", "install-url")])));
        assert_eq!(settings_of(&credentials[..1], part(Slot::Store, POSTGRES_STORE)), Ok(BTreeMap::new()), "a user credential is no install, so it is neither read nor refused");
    }

    #[test]
    fn a_project_module_reads_its_entry_by_its_bare_name() {
        let vault = process_module("acme_vault", Slot::Secrets);
        let credentials = vec![entry("acme_vault", "acme_vault", Binding::Install, &[("token", "t")])];
        assert_eq!(settings_of(&credentials, &vault), Ok(named(&[("token", "t")])));
    }

    #[test]
    fn a_required_setting_names_the_part_by_its_written_form() {
        assert_eq!(
            required(&BTreeMap::new(), part(Slot::Store, POSTGRES_STORE), "url"),
            Err("store=@builtin/postgres has no `url` setting: run `listen-fire connect store=@builtin/postgres` (or set LF_SECRET__<ENTRY>__URL on an entry whose module is store=@builtin/postgres)".to_string())
        );
    }

    fn declaring(settings: &str) -> Result<Vec<Setting>, String> {
        settings_declared("limiter=@lf/postgres", &crate::json::Js::parse(format!(r#"{{"protocolVersion":2,"settings":{settings}}}"#).as_bytes()).unwrap())
    }

    #[test]
    fn a_role_modules_settings_are_read_with_the_address_they_give() {
        let declared = declaring(r#"[{"name":"url","label":"the database","secret":true,"address":{"defaultPort":5432}},{"name":"schema","optional":true}]"#).unwrap();
        assert_eq!(declared[0].address, Some(AddressOf { default_port: 5432 }));
        assert_eq!((declared[1].name.as_ref(), declared[1].optional, declared[1].address.as_ref()), ("schema", true, None));
        assert_eq!(settings_declared("limiter=@lf/postgres", &crate::json::Js::parse(br#"{"protocolVersion":2}"#).unwrap()), Ok(Vec::new()), "none declared");
        assert!(declaring(r#""url""#).unwrap_err().starts_with("limiter=@lf/postgres's manifest declares settings that cannot be read: "));
        assert!(declaring(r#"[{"name":"url","address":{"defaultPort":70000}}]"#).unwrap_err().contains("cannot be read"));
    }

    #[test]
    fn a_role_module_may_not_declare_a_setting_listen_fire_keeps() {
        for name in ["lf_tls_roots", "LF_TLS_ROOTS", "lf_state_id", "module", "External", "credential"] {
            let kept = name.to_ascii_lowercase();
            assert_eq!(
                declaring(&format!(r#"[{{"name":"{name}"}}]"#)).unwrap_err(),
                format!("module \"limiter=@lf/postgres\" declares a setting named {kept}, which listen-fire keeps for itself")
            );
        }
        assert_eq!(
            declaring(r#"[{"name":"outgoing_token"}]"#).unwrap_err(),
            "module \"limiter=@lf/postgres\" declares a setting named outgoing_token, and listen-fire keeps every setting whose name starts with outgoing_ for itself"
        );
        assert_eq!(declaring(r#"[{"name":"url"},{"name":"URL"}]"#).unwrap_err(), "limiter=@lf/postgres's manifest declares the setting URL twice");
    }

    #[test]
    fn a_role_modules_setting_names_are_limited_in_length_and_in_count() {
        let longest = "a".repeat(SETTING_NAME_BYTES);
        assert!(declaring(&format!(r#"[{{"name":"{longest}"}}]"#)).is_ok());
        for name in ["a".repeat(SETTING_NAME_BYTES + 1), String::new(), "a b".to_string(), "a\\u001b".to_string()] {
            let refused = declaring(&format!(r#"[{{"name":"{name}"}}]"#)).unwrap_err();
            assert!(refused.starts_with("limiter=@lf/postgres's manifest declares a setting named \""), "{refused}");
            assert!(refused.ends_with("\", which is not a setting name (1 to 64 letters, digits and \"_\")"), "{refused}");
            assert!(!refused.chars().any(char::is_control), "{refused:?}");
        }
        let most: Vec<String> = (0..SETTINGS_AT_MOST).map(|n| format!(r#"{{"name":"s{n}"}}"#)).collect();
        assert_eq!(declaring(&format!("[{}]", most.join(","))).map(|d| d.len()), Ok(SETTINGS_AT_MOST));
        let one_more: Vec<String> = (0..=SETTINGS_AT_MOST).map(|n| format!(r#"{{"name":"s{n}"}}"#)).collect();
        assert_eq!(declaring(&format!("[{}]", one_more.join(","))).unwrap_err(), "limiter=@lf/postgres's manifest declares 33 settings; a module declares at most 32");
    }
}
