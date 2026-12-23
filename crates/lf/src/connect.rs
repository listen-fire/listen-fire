//! `listen-fire connect <module>`: set a module up for this project, once, by prompts —
//! never by editing the secrets file. Everything the
//! module needs before any user signs in:
//!   - installed: an `externals/<name>/lf-external.yaml`, serving a module
//!     package with serve-module, or reaching a module run separately at its
//!     server URL;
//!   - its install's secrets: the server secret a separately-run module checks
//!     (the external's `auth` field), the webhook secret its inbound deliveries
//!     are signed with, and the OAuth app's client id and secret, stored once
//!     per module, with the redirect port the app registered.
//!
//! User credentials are not set up here: `listen-fire credential add --module <module>`.
//! With no module named, it lists the modules it knows.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::externals::{
    AUTHORIZE_URL_OVERRIDE_FIELD, BASE_URL_OVERRIDE_FIELD, EXTERNAL_MANIFEST, External, ExternalManifest, TOKEN_URL_OVERRIDE_FIELD, scan_externals, start_externals,
};
use crate::http_out::{hex, random_bytes};
use crate::json::{Js, Obj};
use crate::obj;
use crate::oauth2::{Declaration, TOKEN_DECLARATION_FIELD, TOKEN_KEPT_FIELDS_FIELD, TOKEN_KEY_FIELD_FIELD};
use crate::oauth_redirect::{PUBLIC_CALLBACK_PATH, loopback_redirect_uri, public_redirect_uri};
use crate::project::Project;
use crate::prompt::{Ask, Prompter};
use crate::secrets::{Binding, Credential, Credentials, Origin, Secrets, install_of};
use crate::secrets_slot::EntryError;
use crate::token_pin::Pin;

/// The install's fields for the OAuth app at the provider.
pub const CLIENT_ID_FIELD: &str = "client_id";
pub const CLIENT_SECRET_FIELD: &str = "client_secret";
/// The loopback port the app registered (`http://127.0.0.1:<port>/callback`); 0: any.
pub const REDIRECT_PORT_FIELD: &str = "redirect_port";
/// The server secret field of a separately-run module listen-fire connect installs.
const SERVER_SECRET_FIELD: &str = "server_secret";
/// The field of an install that holds the webhook secret, unless its external says another.
const DEFAULT_WEBHOOK_SECRET_FIELD: &str = "webhook_secret";

pub fn process_env() -> Vec<(String, String)> {
    std::env::vars().collect()
}

/// An installed external named by its name, its folder, or the module it serves.
pub fn find_external(project: &Project, reference: &str) -> Result<Option<External>, String> {
    let folder = project.externals_dir.join(reference);
    Ok(scan_externals(project)?.into_iter().find(|e| e.manifest.name == reference || e.manifest.module_name() == Some(reference) || e.dir == folder))
}

/// What one external's manifest answer says that these commands read.
pub struct ManifestFacts {
    pub declarations: Vec<Declaration>,
    pub answer: Js,
    /// The credential field whose address the module's package lends it (`lf.addressField`).
    pub address_field: Option<String>,
}

/// Start one external long enough to read its manifest answer.
pub async fn read_manifest(project: &Project, external: &External, install: Option<&Credential>) -> Result<ManifestFacts, String> {
    let credentials: Credentials = install.into_iter().cloned().collect();
    let running = start_externals(project, std::slice::from_ref(external), &credentials, &crate::backend::tenant_of_project(project)).await?;
    let started = running.into_iter().next().ok_or_else(|| format!("external \"{}\" did not answer its manifest", external.manifest.name))?;
    Ok(ManifestFacts { declarations: started.credential_declarations.clone(), answer: started.manifest_answer.clone(), address_field: started.reach.address_field().map(str::to_string) })
}

/// One module `listen-fire connect` lists: the line it prints, and the same facts as JSON.
pub struct KnownModule {
    pub line: String,
    pub facts: Obj,
}

/// `listen-fire connect` with no module: the installed externals, and module packages
/// the project can install.
pub fn known_modules(project: &Project) -> Result<Vec<KnownModule>, String> {
    let credentials = Secrets::open(project, &process_env())?.into_credentials();
    let installed = scan_externals(project)?;
    let bundled = bundled_packages();
    let described = |module: &str| bundled.iter().find(|b| b.reference == module).map(|b| b.description.as_str());
    let mut modules = Vec::new();
    for external in &installed {
        let name = &external.manifest.name;
        let how = external.how();
        let install = install_of(&credentials, name);
        let install_text = match install {
            Some(install) => format!("install set up ({})", install.name),
            None => "install not set up".to_string(),
        };
        let users: Vec<&str> = credentials.iter().filter(|c| c.external == *name && c.binding != Binding::Install).map(|c| c.name.as_str()).collect();
        let users_text = if users.is_empty() { "none".to_string() } else { users.join(", ") };
        let description = external.manifest.module_name().and_then(described);
        let mut facts = obj! {
            "name" => Js::str(name),
            "kind" => Js::str("external"),
            "state" => Js::str("installed"),
            "how" => Js::str(&how),
            "installSetUp" => Js::Bool(install.is_some()),
            "install" => install.map_or(Js::Null, |i| Js::str(&i.name)),
            "credentials" => Js::strings(users),
        };
        if let Some(description) = description {
            facts.insert("description".into(), Js::str(description));
        }
        modules.push(KnownModule { line: format!("{name}  installed ({how}); {install_text}; credentials: {users_text}{}", with_description(description)), facts });
    }
    let core_processes = crate::externals::core_modules_in(&project.externals_dir)?;
    for module in crate::core::BUILTIN.iter().chain(&core_processes) {
        let written = module.written();
        let needs_setup = module.settings.iter().any(|s| !s.optional);
        let has_install = install_of(&credentials, &written).is_some();
        let set_up = match (has_install, needs_setup) {
            (true, _) => "set up",
            (false, false) => "ready with its defaults",
            (false, true) => "not set up",
        };
        let how = match module.fills {
            crate::core::Fills::BuiltIn => "built-in",
            crate::core::Fills::Process(_) | crate::core::Fills::Installed(_) => "installed",
        };
        modules.push(KnownModule {
            line: format!("{written}  {how} {} module; {set_up} (listen-fire connect {written})", module.slot.name()),
            facts: obj! {
                "name" => Js::str(&written),
                "kind" => Js::str("core"),
                "slot" => Js::str(module.slot.name()),
                "state" => Js::str(how),
                "setUp" => Js::Bool(has_install || !needs_setup),
                "setupNote" => Js::str(set_up),
            },
        });
    }
    for (held, role) in crate::installed::installed_modules(&project.root)?.iter().filter_map(|held| Some((held, held.module.role?))) {
        let can = match crate::role_contract::runs(role) {
            Some(_) => format!("{} (listen-fire connect {})", if install_of(&credentials, &held.name).is_some() { "set up" } else { "not set up" }, held.name),
            None => "this release of listen-fire cannot run it yet".to_string(),
        };
        let role = role.name();
        modules.push(KnownModule {
            line: format!("{}  installed {role} module; {can}", held.name),
            facts: obj! { "name" => Js::str(&held.name), "kind" => Js::str("role module"), "role" => Js::str(role), "state" => Js::str("installed") },
        });
    }
    let installed_modules: BTreeSet<&str> = installed.iter().filter_map(|e| e.manifest.module_name()).collect();
    for name in module_packages(&project.root) {
        if !installed_modules.contains(name.as_str()) {
            let description = described(&name);
            let mut facts = obj! { "name" => Js::str(&name), "kind" => Js::str("package"), "state" => Js::str("not installed"), "bundled" => Js::Bool(description.is_some()) };
            if let Some(description) = description {
                facts.insert("description".into(), Js::str(description));
            }
            let line = match description {
                Some(description) => format!("{name}  not installed - {description}"),
                None => format!("{name}  not installed (listen-fire connect {name})"),
            };
            modules.push(KnownModule { line, facts });
        }
    }
    Ok(modules)
}

fn with_description(description: Option<&str>) -> String {
    description.map_or_else(String::new, |d| format!(" - {d}"))
}

/// A module this release bundles, which `listen-fire connect <reference>` installs.
pub struct BundledModule {
    pub reference: String,
    /// The first sentence of its package's description.
    pub description: String,
}

/// The adapter and plugin modules in the release's bundle (`@lf/<folder>`). The
/// bundle's slot modules (a folder with an `lf-external.yaml`) are installed by
/// copying that file, and the built-in core modules need no install, so
/// neither is one `connect @lf/<folder>` installs.
pub fn bundled_packages() -> Vec<BundledModule> {
    crate::externals::bundled_modules_root().map_or_else(Vec::new, |root| bundled_packages_in(&root))
}

/// The modules bundled in `root`, as `bundled_packages` lists them.
fn bundled_packages_in(root: &Path) -> Vec<BundledModule> {
    let Ok(entries) = std::fs::read_dir(root) else { return Vec::new() };
    let mut modules: Vec<BundledModule> = entries
        .filter_map(Result::ok)
        .filter(|e| !e.path().join(EXTERNAL_MANIFEST).exists())
        .filter_map(|e| {
            let reference = format!("@lf/{}", e.file_name().to_string_lossy());
            let package = Js::parse(&std::fs::read(e.path().join("package.json")).ok()?).ok()?;
            let description = package.get("description")?.as_str()?;
            let first = description.split_once(". ").map_or(description, |(first, _)| first).trim_end_matches('.');
            // packages/anthropic is the TypeScript model client other modules share, no module `connect`
            // installs: its name is the installed models module's, models=@lf/anthropic.
            let listed = crate::core::retired(&reference).is_none() && crate::core::retired_module(&reference).is_none() && reference != "@lf/anthropic";
            listed.then(|| BundledModule { reference, description: first.to_string() })
        })
        .collect();
    modules.sort_by(|a, b| a.reference.cmp(&b.reference));
    modules
}

/// The `@lf/*` modules `connect` can install here: the release's bundled ones
/// and the packages in the project's node_modules.
pub fn module_packages(root: &Path) -> Vec<String> {
    let mut names: Vec<String> = bundled_packages().into_iter().map(|b| b.reference).collect();
    if let Ok(entries) = std::fs::read_dir(root.join("node_modules").join("@lf")) {
        names.extend(
            entries
                .filter_map(Result::ok)
                .filter(|e| e.file_type().is_ok_and(|t| t.is_dir() || t.is_symlink()))
                .map(|e| format!("@lf/{}", e.file_name().to_string_lossy())),
        );
    }
    names.sort();
    names.dedup();
    names
}

/// The secret field the installer sets for the external's inbound deliveries,
/// when it takes any (doors.ts `inboundSetupOf`): declared in its manifest
/// answer, or by the `webhook` block of its lf-external.yaml. None for a
/// provider that issues its own when the webhook is registered.
fn inbound_secret_field(external: &External, answer: &Js) -> Option<String> {
    let file: Option<serde_yaml::Value> = std::fs::read_to_string(external.dir.join(EXTERNAL_MANIFEST)).ok().and_then(|t| serde_yaml::from_str(&t).ok());
    let webhook = file.as_ref().and_then(|f| f.get("webhook")).filter(|w| !w.is_null());
    let secret_field = webhook.and_then(|w| w.get("secretField")).and_then(|f| f.as_str()).map(str::to_string);
    if let Some(inbound) = answer.get("inbound") {
        if inbound.get("secretIssuedBy").and_then(Js::as_str) == Some("provider") {
            return None;
        }
        return Some(secret_field.unwrap_or_else(|| DEFAULT_WEBHOOK_SECRET_FIELD.into()));
    }
    webhook.and(secret_field)
}

/// lf.yaml's `publicUrl`, when it names one: where `listen-fire serve` is reached.
pub fn public_url(project: &Project) -> Option<String> {
    let text = std::fs::read_to_string(project.root.join(crate::project::PROJECT_FILE)).ok()?;
    let value: serde_yaml::Value = serde_yaml::from_str(&text).ok()?;
    value.get("publicUrl")?.as_str().map(str::to_string)
}

/// lf.yaml's `oauth: { redirectUri }`: the redirect URI a public-mode sign-in sends
/// the provider, when a relay stands between the provider and `listen-fire serve`.
pub fn oauth_redirect_uri(project: &Project) -> Result<Option<String>, String> {
    let Ok(text) = std::fs::read_to_string(project.root.join(crate::project::PROJECT_FILE)) else { return Ok(None) };
    let Ok(value) = serde_yaml::from_str::<serde_yaml::Value>(&text) else { return Ok(None) };
    let Some(uri) = value.get("oauth").and_then(|o| o.get("redirectUri")) else { return Ok(None) };
    match uri.as_str() {
        Some(uri) if crate::project::is_http_url(uri) => Ok(Some(uri.to_string())),
        _ => Err(format!("{}: oauth.redirectUri: an http(s) URL, e.g. https://relay.example.com/oauth/callback", project.root.join(crate::project::PROJECT_FILE).display())),
    }
}

/// An entry as written to a secrets file: its binding keys first (secrets.ts `entryContent`).
pub fn entry_content(external: &str, binding: &Binding, fields: &[(String, String)]) -> Vec<(String, String)> {
    let mut entry = match binding {
        Binding::Legacy => vec![("external".to_string(), external.to_string())],
        Binding::Install => vec![("module".to_string(), external.to_string())],
        Binding::Credential(declared) => vec![("module".to_string(), external.to_string()), ("credential".to_string(), declared.clone())],
    };
    entry.extend(fields.iter().cloned());
    entry
}

/// `{ ...stored, ...next }` as an object spread orders it: a key keeps its
/// place, a new one goes at the end.
pub fn spread(mut stored: Vec<(String, String)>, next: Vec<(String, String)>) -> Vec<(String, String)> {
    for (key, value) in next {
        match stored.iter_mut().find(|(k, _)| *k == key) {
            Some(slot) => slot.1 = value,
            None => stored.push((key, value)),
        }
    }
    stored
}

/// What `listen-fire connect <module>` was told on its command line.
#[derive(Default)]
pub struct ConnectOptions<'a> {
    /// The server URL of a separately-run module (`--url`).
    pub url: Option<&'a str>,
    /// Where the module reaches its provider's API instead of the provider
    /// itself — a fake, a proxy (`--base-url`); empty clears it.
    pub base_url: Option<&'a str>,
    /// Where its OAuth credential signs in and refreshes instead of the
    /// endpoints its manifest declares (`--oauth-authorize-url`,
    /// `--oauth-token-url`); empty clears them.
    pub oauth_authorize_url: Option<&'a str>,
    pub oauth_token_url: Option<&'a str>,
    /// How the first sign-in goes back from the provider; None (`--yes`) asks
    /// nothing more than the setup does.
    pub sign_in: Option<&'a crate::credential_cmd::RedirectChoice>,
    /// `--yes`: nothing is asked. An answer comes from a flag, else from its
    /// default, else the command fails naming the flag that gives it.
    pub yes: bool,
    /// `--print-pin`: print each `jwtBearer` credential's declaration and the values that pin it for an entry
    /// from the environment; ask nothing, write nothing.
    pub print_pin: bool,
    /// `--approve-declaration <digest>` (repeatable): approves a changed `jwtBearer` declaration whose digest it is,
    /// which `--yes` and piped input never do alone.
    pub approve_declarations: &'a [String],
    pub given: Given<'a>,
}

/// The answers the command line gives, which a question is then not asked.
#[derive(Default)]
pub struct Given<'a> {
    /// `--server-secret`: the secret a separately-run module's server checks.
    pub server_secret: Option<&'a str>,
    /// `--webhook-secret`: the secret its webhooks are signed with.
    pub webhook_secret: Option<&'a str>,
    /// `--client-id`, `--client-secret`, `--redirect-port`: the OAuth app at the provider.
    pub client_id: Option<&'a str>,
    pub client_secret: Option<&'a str>,
    pub redirect_port: Option<&'a str>,
    /// `--setting <name>=<value>`: a setting the module declares.
    pub settings: &'a [(String, String)],
}

impl Given<'_> {
    fn setting(&self, name: &str) -> Option<&str> {
        self.settings.iter().rev().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    /// The given settings the module does not declare, as a refusal.
    fn unknown_settings<'n>(&self, module: &str, declared: impl Iterator<Item = &'n str>) -> Result<(), String> {
        let declared: Vec<&str> = declared.collect();
        match self.settings.iter().find(|(k, _)| !declared.contains(&k.as_str())) {
            None => Ok(()),
            Some((name, _)) if declared.is_empty() => Err(format!("--setting {name}: {module} declares no settings")),
            Some((name, _)) => Err(format!("--setting {name}: {module} has no such setting (it has: {})", declared.join(", "))),
        }
    }
}

/// One question the setup has: what is asked, and the flag that answers it.
struct Question<'a> {
    text: String,
    /// The flag with its placeholder, as a refusal names it (`--client-id <id>`).
    flag: String,
    given: Option<&'a str>,
    ask: Ask<'a>,
}

/// Where each answer of a setup comes from: its flag, else (`--yes`) its
/// default, else the person at the terminal. Under `--yes` an answer with none
/// of these is collected, so one refusal names every flag still needed.
pub struct Interview<'p> {
    pub prompter: &'p mut Prompter,
    yes: bool,
    missing: Vec<String>,
}

impl<'p> Interview<'p> {
    pub fn new(prompter: &'p mut Prompter, yes: bool) -> Interview<'p> {
        Interview { prompter, yes, missing: Vec::new() }
    }

    /// An optional setting is not asked about, unless it is a secret and a person is at a terminal: a secret has no
    /// default to leave it at, and `--setting` would put it in the shell's history.
    fn asks_about_optional(&self, secret: bool) -> bool {
        secret && !self.yes && self.prompter.is_terminal()
    }

    async fn answer(&mut self, question: Question<'_>) -> Result<String, String> {
        if let Some(given) = question.given {
            return Ok(given.to_string());
        }
        if !self.yes {
            return self.prompter.ask(&question.text, Ask { flag: Some(&question.flag), ..question.ask }).await;
        }
        match (question.ask.default, question.ask.optional) {
            (Some(default), _) => Ok(default.to_string()),
            (None, true) => Ok(String::new()),
            (None, false) => {
                self.missing.push(question.flag);
                Ok(String::new())
            }
        }
    }

    /// Refuse, writing nothing, if a question went without an answer.
    fn finish(&mut self, module: &str) -> Result<(), String> {
        if self.missing.is_empty() {
            return Ok(());
        }
        Err(format!(
            "connect {module} --yes asks nothing, so it needs {} (nothing was written)",
            self.missing.iter().map(|f| format!("`{f}`")).collect::<Vec<_>>().join(" and ")
        ))
    }
}

pub async fn connect_module(project: &Project, reference: &str, prompter: &mut Prompter, options: &ConnectOptions<'_>) -> Result<(), EntryError> {
    if let Some(retired) = crate::core::retired_module(reference) {
        return Err(retired.refusal().to_string().into());
    }
    let mut interview = Interview::new(prompter, options.yes);
    if let Some(module) = named_module_part(project, reference, "connect")? {
        return connect_core(project, &module, &mut interview, options).await;
    }
    if let Some(module) = crate::externals::core_modules_in(&project.externals_dir)?.into_iter().find(|m| m.name == reference) {
        return connect_core(project, &module, &mut interview, options).await;
    }
    let secrets = Secrets::open(project, &process_env())?;
    if options.print_pin {
        let Some(external) = find_external(project, reference)? else {
            return Err(format!("module \"{reference}\" is not installed here; set it up first: listen-fire connect {reference}").into());
        };
        return print_pin(project, &external, &secrets, interview.prompter, options.oauth_token_url).await;
    }
    let (external, created) = match find_external(project, reference)? {
        Some(found) => (found, false),
        None => {
            read_as_a_name(reference)?;
            (install_external(project, reference, &mut interview, options.url).await?, true)
        }
    };
    // "installed" is said once the setup has written, never before: a setup
    // that is refused removes the folder it made.
    let outcome = set_up(project, &external, &secrets, &mut interview, options, created.then_some(reference)).await;
    match outcome {
        Err(message) => {
            if created {
                let _ = std::fs::remove_dir_all(&external.dir);
            }
            Err(message)
        }
        // Installed as an adapter, as every package is until its manifest is
        // read: one that answers with plugins is a plugin external.
        Ok(facts) if created && facts.answer.get("plugins").is_some() => Ok(mark_plugin(&external)?),
        Ok(facts) => match options.sign_in {
            Some(redirect) if expects_one_sign_in(&facts) => offer_sign_in(project, &external.manifest.name, redirect, interview.prompter).await,
            _ => Ok(()),
        },
    }
}

/// `connect <module> --print-pin`: each `jwtBearer` credential the module declares, as the host holds it (after
/// the install's token address override), and the three values that pin it, one set for each entry bound to it.
async fn print_pin(project: &Project, external: &External, secrets: &Secrets, prompter: &mut Prompter, token_url: Option<&str>) -> Result<(), EntryError> {
    let credentials = secrets.credentials();
    let name = &external.manifest.name;
    let install = with_token_address_on(install_of(credentials, name), name, token_url)?;
    let facts = read_manifest(project, external, install.as_ref()).await?;
    let pinned: Vec<&Declaration> = facts.declarations.iter().filter(|d| d.jwt_bearer().is_some()).collect();
    if pinned.is_empty() {
        return Err(format!("{name} declares no jwtBearer credential, so there is no token declaration to pin").into());
    }
    for declaration in pinned {
        for line in crate::token_pin::printout(&crate::token_pin::Printing { module: name, declaration, held_to_its_hosts: external.manifest.component.is_some(), serves_every_tenant: false }) {
            prompter.print(&line);
        }
        let Some(pin) = crate::token_pin::pin_for(declaration, external) else { continue };
        let entries: Vec<&str> = bound_to(credentials, name, &facts.declarations, declaration).map(|c| c.name.as_str()).collect();
        let entries = if entries.is_empty() { vec!["<ENTRY>"] } else { entries };
        for entry in entries {
            for line in crate::token_pin::pin_lines(&pin, entry) {
                prompter.print(&line);
            }
        }
    }
    Ok(())
}

/// The entries of `module` a call makes as `declaration`: bound to it by name, or written by hand when it is the
/// first the module declares (as a call takes them). Never the install `connect` writes, which holds no key.
fn bound_to<'c>(credentials: &'c Credentials, module: &str, declarations: &[Declaration], declaration: &Declaration) -> impl Iterator<Item = &'c Credential> {
    let first = declarations.first().is_some_and(|d| d.name == declaration.name);
    let name = declaration.name.clone();
    credentials.iter().filter(move |c| {
        c.external == module
            && match &c.binding {
                Binding::Credential(bound) => *bound == name,
                Binding::Legacy => first,
                Binding::Install => false,
            }
    })
}

/// Each `jwtBearer` credential the module declares is printed, and the entries made as it that get its pin are
/// decided, before the setup writes anything: an entry whose pin is another declaration's is approved by a person
/// at a terminal (enter is no) or by its digest given, never by `--yes` or piped input alone, and is otherwise
/// refused with the declaration it would have approved. An entry from the environment is told the values to set.
pub(crate) async fn token_approvals<'s>(credentials: &'s Credentials, external: &External, facts: &ManifestFacts, interview: &mut Interview<'_>, options: &ConnectOptions<'_>) -> Result<Vec<(&'s Credential, Pin)>, EntryError> {
    use crate::token_pin::{Approval, Approver, Printing, Standing, Step};
    let name = &external.manifest.name;
    let held_to_its_hosts = external.manifest.component.is_some();
    let declared: Vec<(&Declaration, Pin)> = facts.declarations.iter().filter_map(|d| crate::token_pin::pin_for(d, external).map(|pin| (d, pin))).collect();
    let pins: Vec<Pin> = declared.iter().map(|(_, pin)| pin.clone()).collect();
    crate::token_pin::digests_given(name, options.approve_declarations, &pins)?;
    let approver = Approver { at_a_terminal: !options.yes && interview.prompter.is_terminal(), digests: options.approve_declarations };
    let mut approved = Vec::new();
    for (declaration, pin) in declared {
        let printing = Printing { module: name, declaration, held_to_its_hosts, serves_every_tenant: false };
        let stale: Vec<(&Credential, Step)> = bound_to(credentials, name, &facts.declarations, declaration)
            .filter_map(|c| {
                let standing = crate::token_pin::standing(&Approval { module: name, credential: &c.name, pin: &pin }, &c.fields);
                (standing != Standing::Approved).then(|| (c, crate::token_pin::step(standing, &pin, &approver)))
            })
            .collect();
        let from_environment = |c: &Credential| c.origin.slot_ref.is_none() || !c.origin.env_fields.is_empty();
        if let Some((refused, _)) = stale.iter().find(|(c, step)| *step == Step::Refuse && !from_environment(c)) {
            return Err(crate::token_pin::not_approved(&printing, &refused.name).into());
        }
        for line in crate::token_pin::printout(&printing) {
            interview.prompter.print(&line);
        }
        for (credential, step) in stale {
            if from_environment(credential) {
                interview.prompter.print(&format!("credential \"{}\" comes from the environment, which listen-fire cannot write; to approve this declaration for it, set:", credential.name));
                for line in crate::token_pin::pin_lines(&pin, &credential.name) {
                    interview.prompter.print(&format!("  {line}"));
                }
                continue;
            }
            let approve = crate::token_pin::decision(step, &printing, &credential.name, interview.prompter).await?;
            if !approve {
                interview.prompter.print(&format!("not approved: credential \"{}\" makes no token until it is", credential.name));
                continue;
            }
            approved.push((credential, pin.clone()));
        }
    }
    Ok(approved)
}

/// The pins `token_approvals` decided on, written once the setup has written the install.
async fn write_token_approvals(secrets: &Secrets, approved: Vec<(&Credential, Pin)>, prompter: &mut Prompter) -> Result<(), EntryError> {
    for (credential, pin) in approved {
        let next = |stored: Option<Vec<(String, String)>>| -> Result<Vec<(String, String)>, String> {
            let stored = stored.ok_or_else(|| format!("\"{}\" was deleted meanwhile", credential.name))?;
            Ok(spread(stored, pin.fields()))
        };
        secrets.store().replace(&credential.name, &next).await?;
        prompter.print(&format!("approved for credential \"{}\": its next token is made from this declaration", credential.name));
    }
    Ok(())
}

/// The part a written name asks for, when it asks for one: a built in part by `role=@builtin/name`, or a module the lock
/// holds under a role this release runs. Any other name that fills a role, a built in part named without its role, and a
/// built in part's name from before 0.18 are told what they are called now, never connected.
/// `command` is the command the refusal tells the person to run with the written name.
pub(crate) fn named_module_part(project: &Project, reference: &str, command: &str) -> Result<Option<crate::core::CoreModule>, String> {
    use crate::module_name::ModuleName;
    if let Ok(name) = ModuleName::parse(reference) {
        match (name.role, name.is_builtin()) {
            (Some(role), true) => {
                return match crate::core::builtin(role, &name.name()) {
                    Some(part) => Ok(Some(part.clone())),
                    None => Err(crate::core::not_found(crate::core::Missing { slot: role, value: &name.name(), installed_as: None })),
                };
            }
            (Some(role), false) => {
                return match crate::installed::installed_modules(&project.root)?.iter().find(|held| held.module == name).and_then(|held| crate::core::CoreModule::held(held, role)) {
                    Some(part) => Ok(Some(part)),
                    None => Err(not_a_part(project, &name)?),
                };
            }
            (None, true) => {
                return Err(match crate::core::builtin_in_any_role(&name.name()) {
                    Some(part) => part.needs_role(command),
                    None => format!("{} is not built into listen-fire (the built in parts: {})", name.name(), built_in_written().join(", ")),
                });
            }
            (None, false) => {}
        }
    }
    match crate::core::retired(reference) {
        Some(old) if find_external(project, reference)?.is_none() => Err(old.in_command(command)),
        Some(_) | None => Ok(None),
    }
}

/// A reference written as a module's name (it starts with `@` or holds `=`) that the name parser
/// cannot read is a mistyped name, never a remote module to be asked a url for.
fn read_as_a_name(reference: &str) -> Result<(), String> {
    if crate::module_name::is_meant_as_a_name(reference) {
        crate::module_name::ModuleName::parse(reference).map_err(|refusal| refusal.to_string())?;
    }
    Ok(())
}

/// What a module written with a role, which is no built in part, is told: this release cannot run it
/// when the lock holds it, and how to add it when it does not.
pub(crate) fn not_a_part(project: &Project, name: &crate::module_name::ModuleName) -> Result<String, String> {
    let locked = crate::installed::installed_modules(&project.root)?.iter().any(|held| held.module == *name);
    Ok(if locked {
        crate::module_name::role_not_supported(name, crate::module_name::Doing::Run).to_string()
    } else {
        format!("{} is not installed here: listen-fire add {}", name.written(), name.written())
    })
}

fn built_in_written() -> Vec<String> {
    crate::core::BUILTIN.iter().map(|part| part.written()).collect()
}

/// The module's only credential that must be had is one OAuth 2 sign-in.
fn expects_one_sign_in(facts: &ManifestFacts) -> bool {
    let mut required = facts.declarations.iter().filter(|d| !crate::catalog::optional_credential(d));
    matches!((required.next(), required.next()), (Some(only), None) if only.oauth2().is_some())
}

/// Whether the install's OAuth app is set up: always for a module with no
/// other way to sign in, an install that has one, or one given its OAuth
/// endpoints. A module whose users may sign in otherwise (a token) is asked
/// (None), the default being no; `--yes` sets none up.
fn oauth_app_wanted(declarations: &[Declaration], fields: &[(String, String)], options: &ConnectOptions<'_>) -> Option<bool> {
    let given = |flag: Option<&str>| flag.is_some_and(|url| !url.is_empty());
    let has_app = fields.iter().any(|(k, v)| k == CLIENT_ID_FIELD && !v.is_empty());
    let only_oauth = declarations.iter().all(|d| d.oauth2().is_some());
    if only_oauth || has_app || given(options.oauth_authorize_url) || given(options.oauth_token_url) || given(options.given.client_id) {
        return Some(true);
    }
    match options.sign_in {
        None => Some(false),
        Some(_) => None,
    }
}

/// The setup's last step: `listen-fire credential add` for the first user, if they want it now.
async fn offer_sign_in(project: &Project, module: &str, redirect: &crate::credential_cmd::RedirectChoice, prompter: &mut Prompter) -> Result<(), EntryError> {
    if !prompter.confirm("Sign in now?").await? {
        prompter.print(&format!("next, a user credential: listen-fire credential add --module {module} <name>"));
        return Ok(());
    }
    let input = crate::credential_cmd::AddInput { module, name: None, declared: None, redirect, approve_declarations: &[] };
    crate::credential_cmd::add_credential(project, input, prompter).await
}

/// Write `kind: plugin` into an external listen-fire connect just installed.
fn mark_plugin(external: &External) -> Result<(), String> {
    let path = external.dir.join(EXTERNAL_MANIFEST);
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let marked = text.replacen("\nname: ", "\nkind: plugin\nname: ", 1);
    std::fs::write(&path, marked).map_err(|e| format!("{}: {e}", path.display()))
}

/// `installing`: the reference an install of this external was made from, to say so once the entry is written.
async fn set_up(project: &Project, external: &External, secrets: &Secrets, interview: &mut Interview<'_>, options: &ConnectOptions<'_>, installing: Option<&str>) -> Result<ManifestFacts, EntryError> {
    let credentials = secrets.credentials();
    let name = &external.manifest.name;
    // What the person typed, for a refusal to name.
    let label = installing.unwrap_or(name);
    let existing = install_of(credentials, name).filter(|c| !matches!(c.binding, Binding::Credential(_)));
    if let Some(existing) = existing
        && (existing.origin.slot_ref.is_none() || !existing.origin.env_fields.is_empty())
    {
        return Err(format!("the install of \"{name}\" (\"{}\") comes from the environment, which listen-fire cannot write; change it there", existing.name).into());
    }
    let mut fields: Vec<(String, String)> = existing.map(|c| c.fields.iter().map(|(k, v)| (k.clone(), v.clone())).collect()).unwrap_or_default();
    let mut cleared: BTreeSet<String> = BTreeSet::new();
    let current = |fields: &[(String, String)], field: &str| fields.iter().find(|(k, v)| k == field && !v.is_empty()).map(|(_, v)| v.clone());
    let put = |fields: &mut Vec<(String, String)>, field: &str, value: String| match fields.iter_mut().find(|(k, _)| k == field) {
        Some(slot) => slot.1 = value,
        None => fields.push((field.to_string(), value)),
    };

    // The server secret is needed to read the manifest of a module that checks it.
    if let Some(auth) = &external.manifest.auth {
        let now = current(&fields, &auth.field);
        let question = Question {
            text: format!("the secret {name}'s server checks (field \"{}\")", auth.field),
            flag: "--server-secret <secret>".into(),
            given: options.given.server_secret,
            ask: Ask { secret: true, default: now.as_deref(), ..Ask::default() },
        };
        let answer = interview.answer(question).await?;
        put(&mut fields, &auth.field, answer);
        // The manifest below is read with it.
        interview.finish(label)?;
    }
    // Before the manifest is read: the module is started with its base URL.
    let overrides = [
        ("--base-url", BASE_URL_OVERRIDE_FIELD, options.base_url),
        ("--oauth-authorize-url", AUTHORIZE_URL_OVERRIDE_FIELD, options.oauth_authorize_url),
        ("--oauth-token-url", TOKEN_URL_OVERRIDE_FIELD, options.oauth_token_url),
    ];
    for (flag, field, value) in overrides {
        match value {
            None => {}
            Some("") => {
                fields.retain(|(k, _)| k != field);
                cleared.insert(field.to_string());
            }
            Some(url) => {
                http_url_given(flag, url)?;
                put(&mut fields, field, url.to_string());
            }
        }
    }
    if let Some(origin) = current(&fields, BASE_URL_OVERRIDE_FIELD).as_deref().and_then(crate::externals::lent_origin) {
        interview.prompter.print(&base_url_line(name, &origin));
    }
    let install_name = match existing {
        Some(existing) => existing.name.clone(),
        None if credentials.iter().any(|c| c.name == *name) => format!("{name}_install"),
        None => name.clone(),
    };
    let provisional = Credential {
        name: install_name.clone(),
        external: name.clone(),
        binding: Binding::Install,
        fields: fields.iter().cloned().collect(),
        origin: Origin::default(),
    };
    let facts = read_manifest(project, external, Some(&provisional)).await?;

    // The module's declared settings (its construction arguments), sent on each call.
    let declared_settings = facts.answer.get("settings").and_then(Js::as_array).unwrap_or_default();
    options.given.unknown_settings(name, declared_settings.iter().filter_map(|s| s.get("name").and_then(Js::as_str)))?;

    if let Some(field) = inbound_secret_field(external, &facts.answer) {
        let held = current(&fields, &field);
        let generated = hex(&random_bytes(24)?);
        let default = held.clone().unwrap_or(generated);
        let question = Question {
            text: format!("the secret {name}'s webhooks are signed with (field \"{field}\"; enter generates one)"),
            flag: "--webhook-secret <secret>".into(),
            given: options.given.webhook_secret,
            ask: Ask { secret: true, default: Some(&default), ..Ask::default() },
        };
        let answer = interview.answer(question).await?;
        if options.yes && held.is_none() && options.given.webhook_secret.is_none() {
            interview.prompter.print(&format!("{name}: generated the secret its webhooks are signed with (field \"{field}\"); --webhook-secret <secret> gives the one the sender uses"));
        }
        put(&mut fields, &field, answer);
    }

    // The credential's own questions come before the module's settings: what is required before what is optional.
    let oauth2: Vec<&Declaration> = facts.declarations.iter().filter(|d| d.oauth2().is_some()).collect();
    let names: Vec<&str> = oauth2.iter().map(|d| d.name.as_str()).collect();
    let wanted = match oauth_app_wanted(&facts.declarations, &fields, options) {
        _ if oauth2.is_empty() => false,
        Some(wanted) => wanted,
        None => {
            let question = format!("{name}'s users may also sign in with OAuth 2 ({}); set up your OAuth app at the provider now?", names.join(", "));
            interview.prompter.confirm_no(&question).await?
        }
    };
    let mut redirect_port = None;
    if !oauth2.is_empty() && !wanted {
        interview.prompter.print(&format!(
            "{name}: no OAuth app, so its OAuth sign-in ({}) is off; listen-fire connect {name} again sets one up",
            names.join(", ")
        ));
    } else if !oauth2.is_empty() {
        interview.prompter.print(&format!("{name} signs users in with OAuth 2 ({}): your app at the provider, once for every credential", names.join(", ")));
        let client_id = interview
            .answer(Question {
                text: "your app's client id".into(),
                flag: "--client-id <your OAuth app's client id>".into(),
                given: options.given.client_id,
                ask: Ask { default: current(&fields, CLIENT_ID_FIELD).as_deref(), ..Ask::default() },
            })
            .await?;
        put(&mut fields, CLIENT_ID_FIELD, client_id);
        let now_secret = current(&fields, CLIENT_SECRET_FIELD);
        let secret = interview
            .answer(Question {
                text: "your app's client secret (empty for a public client)".into(),
                flag: "--client-secret <secret>".into(),
                given: options.given.client_secret,
                ask: Ask { secret: true, optional: true, default: now_secret.as_deref(), ..Ask::default() },
            })
            .await?;
        if secret.is_empty() {
            fields.retain(|(k, _)| k != CLIENT_SECRET_FIELD);
            cleared.insert(CLIENT_SECRET_FIELD.into());
        } else {
            put(&mut fields, CLIENT_SECRET_FIELD, secret);
        }
        let registered = fields.iter().find(|(k, _)| k == REDIRECT_PORT_FIELD).map(|(_, v)| v.clone()).unwrap_or_else(|| "0".into());
        let port = interview
            .answer(Question {
                text: "the loopback port your app registered for its redirect (0: any port)".into(),
                flag: "--redirect-port <port>".into(),
                given: options.given.redirect_port,
                ask: Ask { default: Some(&registered), ..Ask::default() },
            })
            .await?;
        redirect_port = Some(port);
    }

    let mut left_at_default = LeftUnasked::default();
    for setting in declared_settings {
        let Some(field) = setting.get("name").and_then(Js::as_str) else { continue };
        let label = setting.get("label").and_then(Js::as_str).unwrap_or(field);
        let ask = Ask {
            secret: setting.get("secret") == Some(&Js::Bool(true)),
            optional: setting.get("optional") == Some(&Js::Bool(true)),
            default: None,
            flag: None,
        };
        if ask.optional && options.given.setting(field).is_none() && !interview.asks_about_optional(ask.secret) {
            // The entry keeps what it holds: a setting not asked about is neither cleared nor made one.
            if current(&fields, field).is_none() {
                left_at_default.count(ask.secret);
            }
            continue;
        }
        let now = current(&fields, field);
        let question = Question {
            text: format!("{label} (setting \"{field}\")"),
            flag: format!("--setting {field}=<value>"),
            given: options.given.setting(field),
            ask: Ask { default: now.as_deref(), ..ask },
        };
        let answer = interview.answer(question).await?;
        if crate::oauth2::holds_private_key(&answer) {
            return Err(interview.prompter.refused(format!("{}: the setting {field} holds a private key; {name} is sent every setting it declares", crate::credential_calls::PRIVATE_KEY_IN_FIELD)).into());
        }
        if answer.is_empty() {
            fields.retain(|(k, _)| k != field);
            cleared.insert(field.to_string());
        } else {
            put(&mut fields, field, answer);
        }
    }

    if let Some((setting, _)) = fields.iter().find(|(field, value)| declared_settings.iter().any(|s| s.get("name").and_then(Js::as_str) == Some(field.as_str())) && crate::oauth2::holds_private_key(value)) {
        return Err(interview.prompter.refused(format!("{}: the setting {setting} holds a private key; {name} is sent every setting it declares", crate::credential_calls::PRIVATE_KEY_IN_FIELD)).into());
    }

    interview.finish(label)?;
    if let Some(port) = redirect_port {
        let number = port.parse::<u32>().ok().filter(|p| *p <= 65535 && port.chars().all(|c| c.is_ascii_digit()));
        let Some(number) = number else { return Err(format!("the redirect port must be a number from 0 to 65535, not \"{port}\"").into()) };
        put(&mut fields, REDIRECT_PORT_FIELD, port.clone());
        interview.prompter.print("register these redirect URIs with the provider:");
        if number == 0 {
            interview.prompter.print(&format!(
                "  {}   (listen-fire credential add; a provider that matches the port exactly needs a fixed one: listen-fire connect {name} again)",
                loopback_redirect_uri(0).replace(":0", ":<any port>")
            ));
        } else {
            interview.prompter.print(&format!("  {}   (listen-fire credential add, and --headless)", loopback_redirect_uri(number as u16)));
        }
        if let Some(relay) = oauth_redirect_uri(project)? {
            interview.prompter.print(&format!("  {relay}   (listen-fire credential add --public, forwarded on to listen-fire serve's {PUBLIC_CALLBACK_PATH})"));
        } else if let Some(public) = public_url(project) {
            interview.prompter.print(&format!("  {}   (listen-fire credential add --public, through listen-fire serve)", public_redirect_uri(&public)));
        }
    }
    let approved = token_approvals(secrets.credentials(), external, &facts, interview, options).await?;
    let binding = existing.map(|e| e.binding.clone()).unwrap_or(Binding::Install);
    let content = entry_content(name, &binding, &fields);
    // A refresh beside this keeps its tokens: they are not an install's.
    let next = |stored: Option<Vec<(String, String)>>| -> Result<Vec<(String, String)>, String> {
        let kept: Vec<(String, String)> = stored.unwrap_or_default().into_iter().filter(|(k, _)| !cleared.contains(k)).collect();
        Ok(spread(kept, content.clone()))
    };
    secrets.store().replace(&install_name, &next).await?;
    write_token_approvals(secrets, approved, interview.prompter).await?;
    if let Some(reference) = installing {
        interview.prompter.print(&format!("installed {reference} as externals/{name}"));
    }
    interview.prompter.print(&format!("connected {name}: its install is \"{install_name}\" in {}", secrets.store().label()));
    for line in settings_at_default_lines(name, &left_at_default) {
        interview.prompter.print(&line);
    }
    if facts.declarations.iter().all(crate::catalog::optional_credential) {
        if !facts.declarations.is_empty() {
            interview.prompter.print(&format!("{name} works without a user credential; what needs one asks for it by name: listen-fire credential add --module {name} <name>"));
        }
    } else if !(options.sign_in.is_some() && expects_one_sign_in(&facts)) {
        // The offer to sign in now follows, and says it if declined.
        interview.prompter.print(&format!("next, a user credential: listen-fire credential add --module {name} <name>"));
    }
    Ok(facts)
}

/// Optional settings a connect did not ask about and the entry holds nothing for: those with a default, and the
/// secret ones, which have no default and can then only be given with `--setting`.
#[derive(Default)]
struct LeftUnasked {
    at_default: usize,
    secrets: usize,
}

impl LeftUnasked {
    fn count(&mut self, secret: bool) {
        if secret {
            self.secrets += 1;
        } else {
            self.at_default += 1;
        }
    }
}

/// The lines after a connect that did not ask about some optional settings: how many, where they are read with
/// their defaults, and the command that changes one or puts it back.
fn settings_at_default_lines(module: &str, left: &LeftUnasked) -> Vec<String> {
    let mut lines = Vec::new();
    let (count, were) = match left.at_default {
        0 => ("".to_string(), ""),
        1 => ("1 setting".to_string(), "is"),
        n => (format!("{n} settings"), "are"),
    };
    if left.at_default > 0 {
        lines.push(format!(
            "{module}: {count} {were} at the default (not asked about); listen-fire modules show {module} lists them; to change one: listen-fire connect {module} --yes --setting <name>=<value> (--setting <name>= puts it back to the default)"
        ));
    }
    if left.secrets > 0 {
        let (count, was) = if left.secrets == 1 { ("1 optional secret setting".to_string(), "was") } else { (format!("{} optional secret settings", left.secrets), "were") };
        lines.push(format!("{module}: {count} {was} not asked about (no terminal, or --yes); listen-fire connect {module} --setting <name>=<value> gives one"));
    }
    lines
}

/// What `connect` says a `--base-url` lends: its origin only, to every call of the install.
fn base_url_line(name: &str, origin: &str) -> String {
    let origin = crate::installed::escaped(origin);
    format!("{name} may reach {origin}, the address given at --base-url (listen-fire connect {name} --base-url '' goes back to the provider's own)")
}

/// An address lends what the request check reads of it (crate::externals::typed_address_origin), so one it cannot
/// read is refused, saying why and not what was given.
fn http_url_given(flag: &str, url: &str) -> Result<(), String> {
    crate::externals::typed_address_origin(url).map(drop).map_err(|why| format!("{flag} {why}"))
}

/// A role module's install settings with the operator's token address: the one the entry holds, unless
/// `--oauth-token-url` gives another (an empty one goes back to the declaration's own). The module is read under
/// these, so the pin is of the declaration with the address, and the entry is written with it.
fn with_token_address(mut settings: BTreeMap<String, String>, flag: Option<&str>) -> Result<BTreeMap<String, String>, String> {
    match flag {
        None => {}
        Some("") => {
            settings.remove(TOKEN_URL_OVERRIDE_FIELD);
        }
        Some(url) => {
            http_url_given("--oauth-token-url", url)?;
            settings.insert(TOKEN_URL_OVERRIDE_FIELD.to_string(), url.to_string());
        }
    }
    Ok(settings)
}

/// The install a manifest is read with: the one the secrets hold, with `--oauth-token-url` laid over its token
/// address when given (an install is made for it when the module has none), and nothing written.
fn with_token_address_on(install: Option<&Credential>, module: &str, flag: Option<&str>) -> Result<Option<Credential>, String> {
    let Some(flag) = flag else { return Ok(install.cloned()) };
    let mut install = install.cloned().unwrap_or_else(|| Credential { name: module.to_string(), external: module.to_string(), binding: Binding::Install, fields: BTreeMap::new(), origin: Origin::default() });
    install.fields = with_token_address(install.fields, Some(flag))?;
    Ok(Some(install))
}

/// The pin was made over the declaration with the install's token address, so the entry rewritten keeps it.
fn keep_token_address(fields: &mut Vec<(String, String)>, settings: &BTreeMap<String, String>) {
    if let Some(url) = settings.get(TOKEN_URL_OVERRIDE_FIELD) {
        fields.push((TOKEN_URL_OVERRIDE_FIELD.to_string(), url.clone()));
    }
}

/// The `jwtBearer` credential a module that fills a role declares, which its install entry fills.
struct RoleToken {
    declaration: Declaration,
}

impl RoleToken {
    fn printing<'a>(&'a self, written: &'a str) -> crate::token_pin::Printing<'a> {
        // A role module is always a WebAssembly module held to the hosts its package lists.
        crate::token_pin::Printing { module: written, declaration: &self.declaration, held_to_its_hosts: true, serves_every_tenant: true }
    }
}

/// The `jwtBearer` credential `module` declares and its pin, when it is an installed module that fills a role and
/// declares one: its manifest read under `settings`, lent nothing.
fn role_token_declaration(module: &crate::core::CoreModule, settings: &BTreeMap<String, String>) -> Result<Option<(RoleToken, Pin)>, EntryError> {
    let crate::core::Fills::Installed(role) = &module.fills else { return Ok(None) };
    let reading = crate::core::reach_installed(role, crate::core::Installing { settings, entry: crate::core::InstallEntry::BeingWritten, lends: crate::core::Lends::Nothing })?;
    Ok(reading.declared_credential()?.and_then(|declaration| crate::token_pin::pin_for_role(&declaration, &role.module).map(|pin| (RoleToken { declaration }, pin))))
}

/// For a module that fills a role, one line for each setting its first call leaves out for the shape of its value.
fn print_left_out(module: &crate::core::CoreModule, settings: &BTreeMap<String, String>, interview: &mut Interview<'_>) {
    #[cfg(feature = "wasm")]
    if let crate::core::Fills::Installed(_) = &module.fills {
        for line in crate::slot_client::left_out_at_first_call(&module.written(), settings) {
            interview.prompter.print(&line);
        }
    }
    #[cfg(not(feature = "wasm"))]
    let _ = (module, settings, interview);
}

/// Whose install a role module's credential is asked for.
struct RoleCredentialAsking<'a> {
    written: &'a str,
    entry: &'a str,
    token: &'a RoleToken,
    pin: &'a Pin,
    existing: Option<&'a Credential>,
}

/// The fields of a role module's credential its install keeps: printed first; at a terminal its fields asked, the
/// key before any other; then approved by the one function that asks every approval (crate::token_pin::decision),
/// so `--yes` or input that is not a terminal pins only an install never pinned. An install not approved keeps the
/// pin it held, so it makes no token from this declaration and a later `--yes` does not pin it.
async fn role_credential_fields(asking: RoleCredentialAsking<'_>, interview: &mut Interview<'_>, options: &ConnectOptions<'_>) -> Result<RoleCredentialFields, EntryError> {
    use crate::token_pin::{Approval, Approver, Step};
    let RoleCredentialAsking { written, entry, token, pin, existing } = asking;
    crate::token_pin::digests_given(written, options.approve_declarations, std::slice::from_ref(pin))?;
    let printing = token.printing(written);
    let held: crate::secrets_family::Fields = existing.map(|e| e.fields.iter().map(|(k, v)| (k.clone(), v.clone())).collect()).unwrap_or_default();
    let approver = Approver { at_a_terminal: !options.yes && interview.prompter.is_terminal(), digests: options.approve_declarations };
    let step = crate::token_pin::step(crate::token_pin::standing(&Approval { module: written, credential: entry, pin }, &held), pin, &approver);
    if step == Step::Refuse {
        return Err(crate::token_pin::not_approved(&printing, entry).into());
    }
    // A changed declaration is approved or not as printed: the key and the other fields are held, and asked again by
    // nobody who is only approving.
    let answers = if approver.at_a_terminal && step != Step::AskChanged {
        crate::credential_cmd::ask_fields(&printing, true, &held, interview.prompter).await?
    } else {
        for line in crate::token_pin::printout(&printing) {
            interview.prompter.print(&line);
        }
        if !approver.at_a_terminal
            && let Some(missing) = token.declaration.fields.iter().find(|f| !f.optional.unwrap_or(false) && !held.get(&f.name).is_some_and(|v| !v.is_empty()))
        {
            // Nothing is asked here, so a field the entry does not hold would be signed from at the first run.
            return Err(format!(
                "{written} declares the credential field {field}, and the install \"{entry}\" holds none: a script puts it in that entry of the secrets file (the field {field}) or in the environment as LF_SECRET__{upper}__{} (with LF_SECRET__{upper}__MODULE={written}), then runs connect {written} again (nothing was written)",
                missing.name.to_uppercase(),
                upper = entry.to_uppercase(),
                field = missing.name,
            )
            .into());
        }
        crate::secrets_family::Fields::new()
    };
    let mut fields: Vec<(String, String)> =
        token.declaration.fields.iter().filter_map(|f| answers.get(&f.name).or_else(|| held.get(&f.name)).filter(|v| !v.is_empty()).map(|v| (f.name.clone(), v.clone()))).collect();
    let approved = crate::token_pin::decision(step, &printing, entry, interview.prompter).await?;
    let mut after = Vec::new();
    if approved {
        fields.extend(pin.fields());
        if step != Step::Nothing {
            after.push(format!("approved for credential \"{entry}\": its next token is made from this declaration"));
        }
    } else {
        fields.extend(held.iter().filter(|(name, _)| [TOKEN_DECLARATION_FIELD, TOKEN_KEY_FIELD_FIELD, TOKEN_KEPT_FIELDS_FIELD].iter().any(|pinned| crate::secrets::same_name(pinned, name))).map(|(k, v)| (k.clone(), v.clone())));
        if step != Step::Nothing {
            after.push(format!("not approved: credential \"{entry}\" makes no token until it is"));
        }
    }
    Ok(RoleCredentialFields { fields, after })
}

/// What a role module's credential questions come to: the fields its entry keeps, and the lines to print once the
/// entry is written, since a setting refused after them writes nothing.
struct RoleCredentialFields {
    fields: Vec<(String, String)>,
    after: Vec<String>,
}

/// A built-in core module (crate::core): its settings asked for and written
/// to its install entry, then its setup run (a store's schema created).
async fn connect_core(project: &Project, module: &crate::core::CoreModule, interview: &mut Interview<'_>, options: &ConnectOptions<'_>) -> Result<(), EntryError> {
    let written = module.written();
    unread_flags_refused(&written, options)?;
    let env = process_env();
    // A secrets or movements module's own settings are kept where it is not
    // (crate::secrets_slot, crate::movements_slot).
    let secrets = match module.slot {
        crate::core::Slot::Secrets | crate::core::Slot::Movements => Secrets::local(project, &env)?,
        _ => Secrets::open(project, &env)?,
    };
    let credentials = secrets.credentials();
    let existing = install_of(credentials, &written);
    // An entry under a built in part's old name is refused rather than left beside a new one.
    let settings = crate::core::settings_of(credentials, module)?;
    let entry_name = existing.map(|e| e.name.clone()).unwrap_or_else(|| core_entry_name(module));
    if options.print_pin {
        let settings = with_token_address(settings, options.oauth_token_url)?;
        let Some((printing, pin)) = role_token_declaration(module, &settings)? else {
            return Err(format!("{written} declares no jwtBearer credential, so there is no token declaration to pin").into());
        };
        for line in crate::token_pin::printout(&printing.printing(&written)).into_iter().chain(crate::token_pin::pin_lines(&pin, &entry_name)) {
            interview.prompter.print(&line);
        }
        return Ok(());
    }
    // Settings the environment supplies (a deployed listen-fire) are not listen-fire's to
    // write: the setup alone runs, over them.
    if let Some(existing) = existing
        && (existing.origin.slot_ref.is_none() || !existing.origin.env_fields.is_empty())
    {
        if options.base_url.is_some() || !options.given.settings.is_empty() {
            return Err(format!("the settings of {written} (\"{}\") come from the environment, which listen-fire cannot write; change them there (nothing was written)", existing.name).into());
        }
        for line in crate::core::set_up(module, crate::core::SettingUp { project, settings: &settings, reached: None, entry: crate::core::InstallEntry::BeingWritten })? {
            interview.prompter.print(&line);
        }
        print_left_out(module, &settings, interview);
        let settings = with_token_address(settings, options.oauth_token_url)?;
        if let Some((printing, pin)) = role_token_declaration(module, &settings)?
            && crate::token_pin::standing(&crate::token_pin::Approval { module: &written, credential: &existing.name, pin: &pin }, &existing.fields) != crate::token_pin::Standing::Approved
        {
            for line in crate::token_pin::printout(&printing.printing(&written)) {
                interview.prompter.print(&line);
            }
            interview.prompter.print(&format!("credential \"{}\" comes from the environment, which listen-fire cannot write; to approve this declaration for it, set:", existing.name));
            for line in crate::token_pin::pin_lines(&pin, &existing.name) {
                interview.prompter.print(&format!("  {line}"));
            }
        }
        interview.prompter.print(&format!("{written} is set up; its settings (\"{}\") come from the environment", existing.name));
        return Ok(());
    }
    let install_name = entry_name;
    if let Some(other) = credentials.iter().find(|c| c.name == install_name && c.external != written) {
        return Err(format!("the secrets entry \"{install_name}\" belongs to {}; rename it, then run listen-fire connect {written} again", other.external).into());
    }
    // An installed module declares its settings in its manifest answer, asked with what its entry holds now and
    // lent no connection; they are kept with the module. Nothing is fetched: one the lock does not hold was
    // refused before this. Its operator may also name the roots its TLS connections are checked against.
    let settings = match &module.fills {
        crate::core::Fills::Installed(_) => with_token_address(settings, options.oauth_token_url)?,
        crate::core::Fills::BuiltIn | crate::core::Fills::Process(_) => settings,
    };
    let (module, reading, token) = match &module.fills {
        crate::core::Fills::Installed(role) => {
            let reading = crate::core::reach_installed(role, crate::core::Installing { settings: &settings, entry: crate::core::InstallEntry::BeingWritten, lends: crate::core::Lends::Nothing })?;
            let declared = reading.declared_settings()?;
            let token = reading.declared_credential()?.and_then(|declaration| crate::token_pin::pin_for_role(&declaration, &role.module).map(|pin| (RoleToken { declaration }, pin)));
            (std::borrow::Cow::Owned(crate::core::CoreModule { settings: std::borrow::Cow::Owned(declared), ..module.clone() }), Some(reading), token)
        }
        crate::core::Fills::BuiltIn | crate::core::Fills::Process(_) => (std::borrow::Cow::Borrowed(module), None, None),
    };
    if options.oauth_token_url.is_some() && token.is_none() {
        return Err(format!("--oauth-token-url: {written} declares no jwtBearer credential, so it has no token address to replace").into());
    }
    let host_settings = reading.as_ref().map(|_| host_settings_of_a_role(module.slot)).unwrap_or_default();
    let asked: Vec<crate::core::Setting> = module.settings.iter().cloned().chain(host_settings).collect();
    let given_settings = settings_with_base_url(&written, options, asked.iter().any(|s| s.name == BASE_URL_OVERRIDE_FIELD))?;
    let given = Given { settings: &given_settings, ..Given::default() };
    given.unknown_settings(&written, asked.iter().map(|s| s.name.as_ref()))?;
    // The credential's questions come before the module's settings, as `connect` asks an adapter's.
    let RoleCredentialFields { fields: credential_fields, after: credential_notes } = match &token {
        Some((token, pin)) => role_credential_fields(RoleCredentialAsking { written: &written, entry: &install_name, token, pin, existing }, interview, options).await?,
        None => RoleCredentialFields { fields: Vec::new(), after: Vec::new() },
    };
    let mut fields: Vec<(String, String)> = Vec::new();
    let mut left_at_default = LeftUnasked::default();
    for setting in &asked {
        let label = if setting.label.is_empty() { &setting.name } else { &setting.label };
        let now = existing.and_then(|e| e.fields.get(setting.name.as_ref())).filter(|v| !v.is_empty()).cloned();
        let secret = setting.secret || setting.address.is_some();
        // Only a declared secret is asked about: an optional address has a default, as any optional setting does.
        if setting.optional && given.setting(&setting.name).is_none() && !interview.asks_about_optional(setting.secret) {
            // This entry is written whole from the answers, so what it holds of a setting not asked about is kept.
            match now {
                Some(held) => fields.push((setting.name.to_string(), held)),
                None => left_at_default.count(secret),
            }
            continue;
        }
        let question = Question {
            text: format!("{label} (setting \"{}\")", setting.name),
            flag: format!("--setting {}=<value>", setting.name),
            given: given.setting(&setting.name),
            // An address may hold a password, whatever the module declares.
            ask: Ask { secret, optional: setting.optional, default: now.as_deref(), flag: None },
        };
        let answer = interview.answer(question).await?;
        if !answer.is_empty() {
            fields.push((setting.name.to_string(), answer));
        }
    }
    interview.finish(&written)?;
    if let Some((token, _)) = &token
        && let Err(refused) = crate::token_pin::private_key_in(&written, token.declaration.jwt_bearer().map(|jwt| jwt.key.as_str()), &fields)
    {
        return Err(interview.prompter.refused(refused).into());
    }
    fields.extend(credential_fields);
    if token.is_some() {
        keep_token_address(&mut fields, &settings);
    }
    if let Some((_, url)) = fields.iter().find(|(name, _)| name == BASE_URL_OVERRIDE_FIELD)
        && let Err(why) = crate::externals::typed_address_origin(url)
    {
        return Err(format!("the setting {BASE_URL_OVERRIDE_FIELD} {why}").into());
    }
    if let Some(origin) = fields.iter().find(|(name, _)| name == BASE_URL_OVERRIDE_FIELD).and_then(|(_, url)| crate::externals::lent_origin(url)) {
        interview.prompter.print(&base_url_line(&written, &origin));
    }
    let settings = fields.iter().cloned().collect();
    print_left_out(&module, &settings, interview);
    // The module already compiled, lent the addresses these settings give once it answers again under them.
    let reached = reading.map(|reading| reading.kept_again(&settings, crate::core::InstallEntry::BeingWritten, crate::core::Lends::AfterManifest { project_root: project.root.clone() })).transpose()?;
    for line in crate::core::set_up(&module, crate::core::SettingUp { project, settings: &settings, reached, entry: crate::core::InstallEntry::BeingWritten })? {
        interview.prompter.print(&line);
    }
    // Nothing to keep (a module with no settings, or every one left at its
    // default) and no entry to change: the secrets file is not touched.
    if fields.is_empty() && existing.is_none() {
        interview.prompter.print(&format!("connected {written}: it has no settings to keep"));
        for line in settings_at_default_lines(&written, &left_at_default) {
            interview.prompter.print(&line);
        }
        return Ok(());
    }
    let content = entry_content(&written, &Binding::Install, &fields);
    secrets.store().replace(&install_name, &|_| Ok(content.clone())).await?;
    for line in credential_notes {
        interview.prompter.print(&line);
    }
    interview.prompter.print(&format!("connected {written}: its settings are \"{install_name}\" in {}", secrets.store().label()));
    for line in settings_at_default_lines(&written, &left_at_default) {
        interview.prompter.print(&line);
    }
    let filling = match module.slot {
        crate::core::Slot::Store => Some(&project.core.store),
        crate::core::Slot::Models => project.core.models.as_ref(),
        crate::core::Slot::Judge => Some(&project.core.judge),
        crate::core::Slot::Files => Some(&project.core.files),
        crate::core::Slot::Limiter => Some(&project.core.limiter),
        crate::core::Slot::Browser => project.core.browser.as_ref(),
        crate::core::Slot::Wake => project.core.wake.as_ref(),
        crate::core::Slot::Ocr => project.core.ocr.as_ref(),
        crate::core::Slot::Secrets => Some(&project.core.secrets),
        crate::core::Slot::Movements => Some(&project.core.movements),
    };
    if filling.is_none_or(|filling| filling.name != module.name) {
        interview.prompter.print(&format!("to use it, name it in lf.yaml: core: {{ {}: \"{}\" }}", module.slot.name(), module.name));
    }
    Ok(())
}

/// The flags of an adapter's setup that a part filling a role has nothing to set with: each is refused by name rather
/// than dropped. None of their values is shown.
fn unread_flags_refused(written: &str, options: &ConnectOptions<'_>) -> Result<(), String> {
    let no_oauth_app = "signs no user in with OAuth, so it has no OAuth app";
    let unread = [
        ("--url", options.url.is_some(), "is no module run separately at a server URL"),
        ("--oauth-authorize-url", options.oauth_authorize_url.is_some(), "signs no user in with OAuth, so it has no sign in page to replace"),
        ("--server-secret", options.given.server_secret.is_some(), "is no module run separately, so no server checks a secret"),
        ("--webhook-secret", options.given.webhook_secret.is_some(), "takes no webhooks"),
        ("--client-id", options.given.client_id.is_some(), no_oauth_app),
        ("--client-secret", options.given.client_secret.is_some(), no_oauth_app),
        ("--redirect-port", options.given.redirect_port.is_some(), no_oauth_app),
    ];
    match unread.into_iter().find(|(_, given, _)| *given) {
        Some((flag, _, why)) => Err(format!("{flag}: {written} {why} (nothing was written)")),
        None => Ok(()),
    }
}

/// The settings a part is given: `--setting`, and `--base-url` as its setting `base_url_override`, the field an adapter's
/// `--base-url` fills too. A part that has no such setting refuses the flag rather than drop it, and so does one given
/// two addresses.
fn settings_with_base_url(written: &str, options: &ConnectOptions<'_>, takes_one: bool) -> Result<Vec<(String, String)>, String> {
    let mut settings = options.given.settings.to_vec();
    let Some(url) = options.base_url else { return Ok(settings) };
    if !takes_one {
        return Err(format!("--base-url: {written} takes no address: it reaches no provider over the web, so there is nothing to point elsewhere (nothing was written)"));
    }
    if !url.is_empty() {
        http_url_given("--base-url", url)?;
    }
    if let Some(other) = options.given.setting(BASE_URL_OVERRIDE_FIELD)
        && other != url
    {
        // Neither value is shown: an address may hold a password.
        return Err(format!("--base-url and --setting {BASE_URL_OVERRIDE_FIELD}=<url> give {written} two different addresses: give one (nothing was written)"));
    }
    settings.push((BASE_URL_OVERRIDE_FIELD.to_string(), url.to_string()));
    Ok(settings)
}

/// What `connect` asks an installed module that fills `role` beside the settings it declares, which `modules show`
/// lists with them: the roots its TLS connections are checked against, and, for a role whose module reaches its vendor
/// over the web, the address it reaches in place of the vendor's own (a proxy, a fake), as an adapter may.
pub(crate) fn host_settings_of_a_role(role: crate::core::Slot) -> Vec<crate::core::Setting> {
    let base_url = matches!(role, crate::core::Slot::Models | crate::core::Slot::Ocr | crate::core::Slot::Files).then(base_url_override_setting);
    std::iter::once(tls_roots_setting()).chain(base_url).collect()
}

fn base_url_override_setting() -> crate::core::Setting {
    crate::core::Setting {
        name: std::borrow::Cow::Borrowed(BASE_URL_OVERRIDE_FIELD),
        label: std::borrow::Cow::Borrowed("the base URL this module reaches its provider at, in place of the provider's own (a proxy, a test fake; empty: the provider's own). The module may reach this address's scheme, host and port besides the hosts it declares"),
        secret: false,
        optional: true,
        address: None,
    }
}

fn tls_roots_setting() -> crate::core::Setting {
    crate::core::Setting {
        name: std::borrow::Cow::Borrowed(crate::secrets::TLS_ROOTS_FIELD),
        label: std::borrow::Cow::Borrowed("a PEM file of the certificate authorities this module's TLS connections are checked against, in place of the usual web ones (empty: the web ones)"),
        secret: false,
        optional: true,
        address: None,
    }
}

/// The entry a core module's settings are kept under: a built in part's role
/// and name (`store=@builtin/postgres` → `store_postgres`), so
/// `LF_SECRET__STORE_POSTGRES__URL` reaches it; a project's own module's bare name.
pub fn core_entry_name(module: &crate::core::CoreModule) -> String {
    external_name_of(&module.written())
}

/// Install `reference`: a module package the project has, else a module run
/// separately at a server URL.
async fn install_external(project: &Project, reference: &str, interview: &mut Interview<'_>, url: Option<&str>) -> Result<External, String> {
    let as_package = url.is_none() && (resolves_from(&project.root, reference) || crate::externals::bundled_module(&project.root, reference).is_some());
    let url = match (as_package, url) {
        (true, _) => None,
        (false, Some(url)) => Some(url.to_string()),
        (false, None) => {
            // `add` finds any `@scope/name` through the modules list; anything else is fetched by its address.
            let asked = crate::module_name::ModuleName::parse(reference).map_or_else(|_| "<its registry address>".to_string(), |name| name.written());
            interview.prompter.print(&format!("{reference} is not installed here and is not one of this release's modules. To fetch it: listen-fire add {asked}"));
            let question = Question {
                text: format!("\"{reference}\" is not installed or a package here; the server URL of the separately-run module"),
                flag: "--url <server url>".into(),
                given: None,
                ask: Ask::default(),
            };
            let answer = interview.answer(question).await?;
            interview.finish(reference)?;
            Some(answer)
        }
    };
    if let Some(url) = &url
        && !(url.starts_with("http://") || url.starts_with("https://"))
    {
        return Err(format!("the server URL must be http(s), not \"{url}\""));
    }
    let name = external_name_of(reference);
    let dir = project.externals_dir.join(&name);
    if dir.join(EXTERNAL_MANIFEST).exists() {
        return Err(format!("{} already holds another external; connect it by its name", dir.display()));
    }
    // A path is kept absolute: the manifest is read from the external's folder.
    let module = if reference.starts_with('.') { project.root.join(reference).display().to_string() } else { reference.to_string() };
    let body = match &url {
        None if crate::externals::ships_component(&project.root, &module) => format!("name: {}\ncomponent: {}\n", yaml_scalar(&name), yaml_scalar(&module)),
        None => format!("name: {}\nmodule: {}\n", yaml_scalar(&name), yaml_scalar(&module)),
        Some(url) => format!("name: {}\nurl: {}\nauth:\n  kind: bearer\n  field: {SERVER_SECRET_FIELD}\n", yaml_scalar(&name), yaml_scalar(url)),
    };
    let text = format!("# Installed by `listen-fire connect {reference}`.\n{body}");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let path = dir.join(EXTERNAL_MANIFEST);
    std::fs::write(&path, &text).map_err(|e| format!("{}: {e}", path.display()))?;
    let manifest: ExternalManifest = serde_yaml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(External { dir, manifest, installed: None })
}

fn yaml_scalar(text: &str) -> String {
    let plain = !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || "_-./:@".contains(c)) && !text.starts_with(['@', '-', ':']);
    let reads_back = matches!(serde_yaml::from_str::<serde_yaml::Value>(text), Ok(serde_yaml::Value::String(s)) if s == text);
    if plain && reads_back { text.to_string() } else { serde_json::Value::String(text.into()).to_string() }
}

/// The external's name for a module reference: a module name's entry name
/// (`@acme/hubspot` → `hubspot`, `limiter=@lf/postgres` → `limiter_postgres`),
/// or the last part of a path or a URL.
pub(crate) fn external_name_of(reference: &str) -> String {
    if let Ok(module) = crate::module_name::ModuleName::parse(reference) {
        return module.entry_name();
    }
    let last = reference.split('/').rfind(|part| !part.is_empty()).unwrap_or(reference);
    last.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect()
}

/// Whether Node resolves `reference` from the project (a path that exists,
/// or a package in a node_modules at or above it).
fn resolves_from(root: &Path, reference: &str) -> bool {
    if reference.starts_with('.') || reference.starts_with('/') {
        return root.join(reference).exists();
    }
    root.ancestors().any(|dir| dir.join("node_modules").join(reference).join("package.json").exists())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bundled_list_skips_a_retired_module() {
        let root = std::env::temp_dir().join(format!("lf-bundled-{}", uuid::Uuid::new_v4()));
        for (folder, description) in [("airtable", "Airtable bases and records."), ("system", "The host's own events.")] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
            std::fs::write(root.join(folder).join("package.json"), format!("{{\"description\": \"{description}\"}}")).unwrap();
        }
        let listed: Vec<String> = bundled_packages_in(&root).into_iter().map(|m| m.reference).collect();
        assert_eq!(listed, ["@lf/airtable"]);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn an_optional_secret_is_asked_only_at_a_terminal_and_never_under_yes() {
        let mut at_terminal = Prompter::from_lines("", true);
        assert!(Interview::new(&mut at_terminal, false).asks_about_optional(true));
        assert!(!Interview::new(&mut at_terminal, false).asks_about_optional(false), "an optional setting with a default is not asked");
        assert!(!Interview::new(&mut at_terminal, true).asks_about_optional(true), "--yes asks nothing");
        let mut piped = Prompter::from_lines("", false);
        assert!(!Interview::new(&mut piped, false).asks_about_optional(true), "no terminal asks nothing");
    }

    #[test]
    fn a_skipped_optional_secret_is_not_counted_as_at_its_default() {
        let mut left = LeftUnasked::default();
        left.count(true);
        let lines = settings_at_default_lines("probe", &left);
        assert_eq!(lines, ["probe: 1 optional secret setting was not asked about (no terminal, or --yes); listen-fire connect probe --setting <name>=<value> gives one"]);
        left.count(false);
        left.count(false);
        let lines = settings_at_default_lines("probe", &left);
        assert_eq!(lines.len(), 2);
        assert!(lines[0].starts_with("probe: 2 settings are at the default (not asked about)"), "{lines:?}");
        assert!(lines[1].starts_with("probe: 1 optional secret setting was not asked about"), "{lines:?}");
    }

    #[test]
    fn the_base_url_line_says_the_origin_lent() {
        assert_eq!(base_url_line("airtable", "http://127.0.0.1:9"), "airtable may reach http://127.0.0.1:9, the address given at --base-url (listen-fire connect airtable --base-url '' goes back to the provider's own)");
        assert_eq!(base_url_line("airtable", "http://a\u{7}b"), "airtable may reach http://a\\u{7}b, the address given at --base-url (listen-fire connect airtable --base-url '' goes back to the provider's own)");
    }

    /// M8: a role's base URL question says what is lent: the address's origin, not its whole host.
    #[test]
    fn a_roles_base_url_question_says_only_its_origin_is_lent() {
        let label = base_url_override_setting().label;
        assert!(label.ends_with("The module may reach this address's scheme, host and port besides the hosts it declares"), "{label}");
    }

    /// I5: `connect --base-url` and `credential add` refuse an address by the one reading, for the same reasons.
    #[test]
    fn a_base_url_is_refused_as_a_typed_address_is() {
        for (url, why) in [
            ("http://10.0.0.5:99999", crate::externals::ADDRESS_PORT_NOT_READ),
            ("http://10.0.0.5:0", crate::externals::ADDRESS_PORT_NOT_READ),
            ("http://me:pw@10.0.0.5", crate::externals::ADDRESS_HOLDS_USER_INFO),
            ("ftp://10.0.0.5", crate::externals::ADDRESS_NOT_READ),
        ] {
            assert_eq!(http_url_given("--base-url", url), Err(format!("--base-url {why}")), "{url}");
            assert_eq!(crate::externals::typed_address_origin(url), Err(why), "{url}");
        }
        assert_eq!(http_url_given("--base-url", "http://10.0.0.5:65535/v1"), Ok(()));
    }

    /// The design's Google service account, its key `private_key`.
    const ROLE_GOOGLE: &str = r#"[{ "name": "gsa", "kind": "jwtBearer",
      "fields": [{ "name": "private_key" }, { "name": "client_email", "secret": false }],
      "jwtBearer": { "key": "private_key", "algorithm": "RS256",
        "claims": { "iss": { "field": "client_email" }, "scope": { "text": "https://www.googleapis.com/auth/cloud-platform" } },
        "audience": "tokenAddress", "statementSeconds": 300,
        "tokenAddress": [{ "text": "https://oauth2.googleapis.com/token" }], "statementIn": "assertionForm",
        "answer": { "token": "access_token", "expiresIn": "expires_in" } } }]"#;

    /// `connect` deciding a role module's install, as `typed` answers at a terminal (or piped, or under `--yes`).
    async fn role_install(existing: Option<&Credential>, typed: &str, terminal: bool, yes: bool, digests: &[String]) -> (Result<Vec<(String, String)>, String>, Pin) {
        let declaration = crate::oauth2::declarations_of(&Js::parse(format!("{{\"credentials\": {ROLE_GOOGLE}}}").as_bytes()).unwrap()).unwrap().remove(0);
        let module = crate::module_name::ModuleName::parse("limiter=@acme/probe").unwrap();
        let pin = crate::token_pin::pin_for_role(&declaration, &module).unwrap();
        let token = RoleToken { declaration };
        let mut prompter = Prompter::from_lines(typed, terminal);
        let mut interview = Interview::new(&mut prompter, yes);
        let options = ConnectOptions { yes, approve_declarations: digests, ..ConnectOptions::default() };
        let asking = RoleCredentialAsking { written: "limiter=@acme/probe", entry: "limiter_probe", token: &token, pin: &pin, existing };
        let fields = role_credential_fields(asking, &mut interview, &options).await.map(|done| done.fields).map_err(|error| error.refusal());
        (fields, pin)
    }

    fn install_holding(fields: &[(String, String)]) -> Credential {
        Credential { name: "limiter_probe".into(), external: "limiter=@acme/probe".into(), binding: Binding::Install, fields: fields.iter().cloned().collect(), origin: Origin::default() }
    }

    fn names(fields: &[(String, String)]) -> Vec<&str> {
        let mut names: Vec<&str> = fields.iter().map(|(name, _)| name.as_str()).collect();
        names.sort();
        names
    }

    #[tokio::test]
    async fn a_role_modules_install_is_printed_and_pinned_under_the_rules_connect_has() {
        // A first install by a script, its entry holding the credential's fields: nothing asked, the declaration printed and pinned.
        let scripted = install_holding(&[("private_key".into(), "the-key".into()), ("client_email".into(), "robot@example.test".into())]);
        let (fields, pin) = role_install(Some(&scripted), "", false, true, &[]).await;
        let fields = fields.unwrap();
        assert_eq!(names(&fields), ["client_email", "lf_token_declaration", "lf_token_kept_fields", "lf_token_key_field", "private_key"]);
        assert!(fields.contains(&("lf_token_declaration".to_string(), pin.digest.clone())));

        // At a terminal: the key asked first, then the email, then the approval of a first declaration.
        let (fields, _) = role_install(None, "the-key\nrobot@example.test\ny\n", true, false, &[]).await;
        let fields = fields.unwrap();
        assert_eq!(names(&fields), ["client_email", "lf_token_declaration", "lf_token_kept_fields", "lf_token_key_field", "private_key"]);

        // Pinned to another declaration: --yes and piped input refuse it, carrying the printout.
        let other = install_holding(&[("private_key".into(), "the-key".into()), ("client_email".into(), "robot@example.test".into()), ("lf_token_declaration".into(), "0".repeat(64))]);
        let (refused, _) = role_install(Some(&other), "", false, true, &[]).await;
        let refused = refused.unwrap_err();
        assert!(refused.starts_with("TOKEN_DECLARATION_NOT_APPROVED: limiter=@acme/probe's credential \"limiter_probe\" was approved for another declaration"), "{refused}");
        assert!(refused.contains("one copy of limiter=@acme/probe serves every tenant of this host"), "{refused}");

        // At a terminal, enter keeps each field and does not approve: the old pin stays, so a later --yes does not pin.
        let (kept, _) = role_install(Some(&other), "\n\n\n", true, false, &[]).await;
        let kept = kept.unwrap();
        assert!(kept.contains(&("lf_token_declaration".to_string(), "0".repeat(64))), "{kept:?}");
        assert!(kept.contains(&("private_key".to_string(), "the-key".to_string())), "the key is kept, never asked again");

        // The digest someone read approves it under --yes, asking nothing.
        let (approved, pin) = role_install(Some(&other), "", false, true, &[role_install(Some(&scripted), "", false, true, &[]).await.1.digest]).await;
        assert!(approved.unwrap().contains(&("lf_token_declaration".to_string(), pin.digest)));
    }

    #[tokio::test]
    async fn connect_at_a_terminal_approves_a_changed_declaration_only_when_y_is_typed_and_piped_input_never() {
        let declaration = crate::oauth2::declarations_of(&Js::parse(format!("{{\"credentials\": {ROLE_GOOGLE}}}").as_bytes()).unwrap()).unwrap().remove(0);
        let external = External { dir: std::env::temp_dir(), manifest: ExternalManifest::of_component("wake", "@acme/wake"), installed: None };
        let other = crate::token_pin::pin_of(&declaration, "@other/wake").unwrap();
        let origin = Origin { slot_ref: Some("gsa".into()), ..Origin::default() };
        let credentials = vec![Credential { name: "gsa".into(), external: "wake".into(), binding: Binding::Credential("gsa".into()), fields: other.fields().into_iter().collect(), origin }];
        let facts = ManifestFacts { declarations: vec![declaration], answer: Js::Null, address_field: None };
        let options = ConnectOptions::default();
        for (typed, approved) in [("\n", 0), ("", 0), ("n\n", 0), ("y\n", 1)] {
            let mut prompter = Prompter::from_lines(typed, true);
            let mut interview = Interview::new(&mut prompter, false);
            let decided = token_approvals(&credentials, &external, &facts, &mut interview, &options).await.map_err(|error| error.refusal()).unwrap();
            assert_eq!(decided.len(), approved, "{typed:?}");
        }
        let mut prompter = Prompter::from_lines("y\n", false);
        let mut interview = Interview::new(&mut prompter, false);
        let refused = token_approvals(&credentials, &external, &facts, &mut interview, &options).await.map_err(|error| error.refusal()).unwrap_err();
        assert!(refused.starts_with("TOKEN_DECLARATION_NOT_APPROVED: "), "piped input never approves a changed declaration: {refused}");
    }

    #[tokio::test]
    async fn a_scripted_first_install_of_a_role_that_holds_no_key_is_refused_by_name_with_where_to_put_it() {
        let (refused, _) = role_install(None, "", false, true, &[]).await;
        assert_eq!(
            refused.unwrap_err(),
            "limiter=@acme/probe declares the credential field private_key, and the install \"limiter_probe\" holds none: a script puts it in that entry of the secrets file (the field private_key) or in the environment as LF_SECRET__LIMITER_PROBE__PRIVATE_KEY (with LF_SECRET__LIMITER_PROBE__MODULE=limiter=@acme/probe), then runs connect limiter=@acme/probe again (nothing was written)"
        );
        // The key held and the email not: the email is named.
        let keyed = install_holding(&[("private_key".into(), "the-key".into())]);
        let (refused, _) = role_install(Some(&keyed), "", false, true, &[]).await;
        assert!(refused.unwrap_err().contains("the credential field client_email"));
        // Piped input asks nothing either.
        let (refused, _) = role_install(None, "the-key\nrobot@example.test\ny\n", false, false, &[]).await;
        assert!(refused.unwrap_err().contains("the credential field private_key"));
    }

    #[tokio::test]
    async fn approving_a_changed_declaration_at_a_terminal_asks_only_the_approval() {
        let other = install_holding(&[("private_key".into(), "the-key".into()), ("client_email".into(), "robot@example.test".into()), ("lf_token_declaration".into(), "0".repeat(64))]);
        let (approved, pin) = role_install(Some(&other), "y\n", true, false, &[]).await;
        let approved = approved.unwrap();
        assert!(approved.contains(&("lf_token_declaration".to_string(), pin.digest)), "{approved:?}");
        assert!(approved.contains(&("private_key".to_string(), "the-key".to_string())), "the key held is not asked again, nor replaced by the answer: {approved:?}");
    }

    #[tokio::test]
    async fn a_role_modules_install_refuses_a_private_key_typed_into_another_field() {
        let typed = "the-key\n-----BEGIN PRIVATE KEY-----\nnot-a-key\n-----END PRIVATE KEY-----\n";
        let (refused, _) = role_install(None, typed, true, false, &[]).await;
        let refused = refused.unwrap_err();
        assert_eq!(refused, "PRIVATE_KEY_IN_FIELD: the field client_email holds a private key; limiter=@acme/probe is sent every field but private_key");
    }

    #[test]
    fn a_role_modules_token_address_is_kept_across_connects_and_given_by_the_flag() {
        let entry = |fields: &[(&str, &str)]| -> BTreeMap<String, String> { fields.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect() };
        let rewritten = |settings: BTreeMap<String, String>| {
            let mut fields = vec![("private_key".to_string(), "k".to_string())];
            keep_token_address(&mut fields, &settings);
            fields
        };
        let held = entry(&[("oauth_token_url", "http://127.0.0.1:9/token"), ("private_key", "k")]);
        // A later connect without the flag keeps what the entry holds.
        let kept = rewritten(with_token_address(held.clone(), None).unwrap());
        assert!(kept.contains(&("oauth_token_url".to_string(), "http://127.0.0.1:9/token".to_string())), "{kept:?}");
        // The flag replaces it, as an adapter's connect does; an empty one goes back to the declaration's own.
        let given = rewritten(with_token_address(held.clone(), Some("http://127.0.0.1:10/token")).unwrap());
        assert!(given.contains(&("oauth_token_url".to_string(), "http://127.0.0.1:10/token".to_string())), "{given:?}");
        let cleared = rewritten(with_token_address(held.clone(), Some("")).unwrap());
        assert!(!cleared.iter().any(|(name, _)| name == "oauth_token_url"), "{cleared:?}");
        // A first connect with the flag writes it; one that is no address is refused by the flag's name.
        let first = rewritten(with_token_address(BTreeMap::new(), Some("http://127.0.0.1:9/token")).unwrap());
        assert!(first.contains(&("oauth_token_url".to_string(), "http://127.0.0.1:9/token".to_string())), "{first:?}");
        assert_eq!(with_token_address(held, Some("ftp://x")).unwrap_err(), "--oauth-token-url must be an http or https URL with a host");
    }

    #[test]
    fn the_install_a_manifest_is_read_with_takes_the_flags_token_address_and_nothing_is_written() {
        let held = Credential { name: "acme".into(), external: "acme_crm".into(), binding: Binding::Install, fields: [("oauth_token_url".to_string(), "http://127.0.0.1:9/token".to_string())].into(), origin: Origin::default() };
        let address = |install: Option<Credential>| install.and_then(|i| i.fields.get("oauth_token_url").cloned());
        assert_eq!(address(with_token_address_on(Some(&held), "acme_crm", None).unwrap()), Some("http://127.0.0.1:9/token".to_string()));
        assert_eq!(address(with_token_address_on(Some(&held), "acme_crm", Some("http://127.0.0.1:10/token")).unwrap()), Some("http://127.0.0.1:10/token".to_string()));
        assert_eq!(address(with_token_address_on(Some(&held), "acme_crm", Some("")).unwrap()), None);
        assert_eq!(address(with_token_address_on(None, "acme_crm", Some("http://127.0.0.1:10/token")).unwrap()), Some("http://127.0.0.1:10/token".to_string()));
        assert!(with_token_address_on(None, "acme_crm", None).unwrap().is_none());
    }

    #[test]
    fn a_module_reference_names_its_external() {
        assert_eq!(external_name_of("@acme/hubspot"), "hubspot");
        assert_eq!(external_name_of("@lf/google-drive"), "google_drive");
        assert_eq!(external_name_of("./mods/crm/"), "crm");
    }

    #[test]
    fn a_built_in_parts_entry_is_named_by_its_role_and_name_and_a_projects_own_module_by_its_bare_name() {
        use crate::core::{builtin, CoreModule, ProcessModule, Slot, POSTGRES_STORE};
        assert_eq!(core_entry_name(builtin(Slot::Store, POSTGRES_STORE).unwrap()), "store_postgres");
        let process = ProcessModule { dir: "/p/externals/acme_vault".into(), command: vec![], env: Default::default(), url: None, auth_field: None, node: None, declares_models: false };
        let vault = CoreModule { name: "acme_vault".into(), slot: Slot::Secrets, settings: Vec::new().into(), fills: crate::core::Fills::Process(process) };
        assert_eq!(core_entry_name(&vault), "acme_vault");
    }

    #[test]
    fn find_external_finds_an_installed_module_by_its_name() {
        let root = std::env::temp_dir().join(format!("lf-connect-installed-{}", uuid::Uuid::new_v4()));
        crate::init::run(&root, &mut Vec::new()).unwrap();
        let manifest = serde_json::json!({"name": "@lf/airtable", "version": "0.14.0", "protocol": 2, "runs": "component"});
        let mut lock = crate::installed::Lock::default();
        let locked = crate::installed::Locked {
            version: "0.14.0".into(),
            range: crate::module_source::Range::parse("0.14").unwrap(),
            listed: false,
            pin: crate::installed::Pin::Registry(crate::installed::RegistryPin {
                source: crate::module_source::Address::parse("ghcr.io/listen-fire/modules/airtable").unwrap(),
                digest: format!("sha256:{}", "a".repeat(64)),
                checksum: Some(format!("sha256:{}", "b".repeat(64))),
                manifest,
            }),
        };
        lock.modules.insert("@lf/airtable".into(), locked);
        lock.write(&root).unwrap();
        let project = crate::project::load_project(&root).unwrap();
        let externals_before = std::fs::read_dir(&project.externals_dir).map(|d| d.count()).unwrap_or(0);
        let found = find_external(&project, "@lf/airtable").unwrap().expect("the installed module");
        assert_eq!(found.manifest.name, "airtable");
        assert_eq!(found.installed.map(|i| i.name), Some("@lf/airtable".to_string()));
        assert_eq!(std::fs::read_dir(&project.externals_dir).map(|d| d.count()).unwrap_or(0), externals_before, "nothing is written under externals/");
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn a_spread_keeps_places_and_appends_new_keys() {
        let pair = |k: &str, v: &str| (k.to_string(), v.to_string());
        let merged = spread(vec![pair("module", "m"), pair("access_token", "t"), pair("token", "old")], vec![pair("module", "m"), pair("token", "new"), pair("client_id", "c")]);
        assert_eq!(merged, vec![pair("module", "m"), pair("access_token", "t"), pair("token", "new"), pair("client_id", "c")]);
    }
}
