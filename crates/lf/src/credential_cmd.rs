//! `listen-fire credential add|update|delete|list`: a
//! person's credentials for a module, as the platform's credential pages hold
//! them (a name, the module it is for, its fields), written to the secrets
//! file by these commands only.
//!
//!   add --module <module> [name]   a new credential bound to the module and the
//!                                  credential its manifest declares: signed in
//!                                  at the provider for an OAuth 2 one, its
//!                                  fields asked for a static one
//!   update <name>                  signed in again / its fields edited; an
//!                                  entry written by hand gets its binding
//!   delete <name>
//!   list
//!
//! The OAuth app's client id and secret are the module's install's (`listen-fire
//! connect <module>`), never copied into a user's credential. The command
//! lines of `connect`, `credential` and `completion` are read here too.

use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::completion;
use crate::connect::{CLIENT_ID_FIELD, CLIENT_SECRET_FIELD, ConnectOptions, Given, REDIRECT_PORT_FIELD, connect_module, entry_content, find_external, oauth_redirect_uri, process_env, public_url, read_manifest};
use crate::json::{Js, Obj};
use crate::obj;
use crate::oauth2::{ClientApp, Declaration, DeclarationKind};
use crate::oauth_redirect::{RedirectMode, authorize_at_provider, public_redirect_uri};
use crate::project::{Project, load_project};
use crate::prompt::{Ask, Prompter};
use crate::secrets::{Binding, Credential, Credentials, ENV_PREFIX, STATE_ID_FIELD, Secrets, install_of, new_state_id};
use crate::secrets_family::Fields;
use crate::secrets_slot::EntryError;

/// How the provider sends the person back, as the command line asked.
pub struct RedirectChoice {
    pub how: How,
    /// --redirect-port; absent: the install's registered port.
    pub port: Option<u16>,
    pub open_browser: bool,
}

#[derive(Clone, Copy)]
pub enum How {
    Loopback,
    Headless,
    Public,
}

const TOKEN_FIELDS: [&str; 3] = ["access_token", "refresh_token", "expires_at"];

/// A credential name a movement can import.
fn is_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn fields_vec(fields: &Fields) -> Vec<(String, String)> {
    fields.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
}

pub struct AddInput<'a> {
    pub module: &'a str,
    pub name: Option<&'a str>,
    pub declared: Option<&'a str>,
    pub redirect: &'a RedirectChoice,
    /// `--approve-declaration <digest>`: must be the digest of the `jwtBearer` declaration added.
    pub approve_declarations: &'a [String],
}

pub async fn add_credential(project: &Project, input: AddInput<'_>, prompter: &mut Prompter) -> Result<(), EntryError> {
    if let Ok(name) = crate::module_name::ModuleName::parse(input.module)
        && let Some(role) = name.role
    {
        let written = name.written();
        return Err(match crate::core::builtin_written(&written) {
            Some(_) => format!("{written} is built into listen-fire and takes no user credential: listen-fire connect {written} sets it up"),
            None if name.is_builtin() => crate::core::not_found(crate::core::Missing { slot: role, value: &name.name(), installed_as: None }),
            None if crate::role_contract::runs(role).is_some() && crate::installed::installed_modules(&project.root).map_err(|refusal| refusal.to_string())?.iter().any(|held| held.module == name) => {
                format!("{written} fills the {} role and takes no user credential: listen-fire connect {written} sets it up", role.name())
            }
            None => crate::connect::not_a_part(project, &name)?,
        }
        .into());
    }
    // A built in part takes no user credential; its next step is `connect`, which tells what the name was or is.
    crate::connect::named_module_part(project, input.module, "connect")?;
    let secrets = Secrets::open(project, &process_env())?;
    let credentials = secrets.credentials();
    let Some(external) = find_external(project, input.module)? else {
        return Err(format!("module \"{}\" is not installed here; set it up first: listen-fire connect {}", input.module, input.module).into());
    };
    let module = external.manifest.name.clone();
    let install = install_of(credentials, &module);
    if install.is_none() && external.manifest.auth.is_some() {
        return Err(format!("module \"{module}\" is not set up here (its server secret): listen-fire connect {module}").into());
    }
    let facts = read_manifest(project, &external, install).await?;
    let declaration = choose_declared(&module, &facts.declarations, input.declared)?;

    let name = match input.name {
        Some(name) => name.to_string(),
        None => {
            let user: String = user_name().chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect();
            prompter.ask("a name for the credential", Ask { default: Some(&format!("{user}_{module}")), ..Ask::default() }).await?
        }
    };
    if !is_name(&name) {
        return Err(format!("\"{name}\" cannot be a credential name: letters, digits and _ (a movement imports it by this name)").into());
    }
    if credentials.iter().any(|c| c.name == name) {
        return Err(format!("there is already a credential \"{name}\"; change it with listen-fire credential update {name}").into());
    }
    secrets.store().entries_writable(&name)?;
    // Refused before any question: an OAuth sign-in needs the install's app.
    let client = match &declaration.kind {
        DeclarationKind::OAuth2(_) => Some(client_of(&module, declaration, &facts.declarations, install)?),
        _ => None,
    };
    let pin = crate::token_pin::pin_for(declaration, &external);
    crate::token_pin::digests_given(&module, input.approve_declarations, pin.as_slice())?;
    let asking = Asking { module: &module, external: &external, declaration, held_to_its_hosts: external.manifest.component.is_some(), print_declaration: true };
    let address = Address::of(&module, facts.address_field.as_deref(), declaration);
    address.print_before(prompter);
    let mut fields: Vec<(String, String)> = ask_fields(&asking.printing(), asking.print_declaration, &Fields::new(), prompter).await?.into_iter().filter(|(_, v)| !v.is_empty()).collect();
    address.print_lent(Lent { credential: &name, was: None, typed: &fields.iter().cloned().collect() }, prompter)?;
    // What was printed before the key is what the host makes a token from.
    fields.extend(pin.map(|pin| pin.fields()).unwrap_or_default());
    if let (DeclarationKind::OAuth2(oauth2), Some(client)) = (&declaration.kind, client) {
        let mode = redirect_mode(project, input.redirect, install)?;
        let grant = authorize_at_provider(oauth2, &client, &mode, prompter, &format!("\"{name}\" ({module})")).await?;
        fields = crate::connect::spread(fields, fields_vec(&grant));
    }
    fields.push((STATE_ID_FIELD.to_string(), new_state_id()));
    let binding = Binding::Credential(declaration.name.clone());
    secrets.store().create(&name, entry_content(&module, &binding, &fields)).await?;
    // A plugin module's calls carry its credential themselves: a movement
    // imports the package and calls it, and connects nothing.
    if let Some(package) = plugin_package(&external, &facts.answer) {
        prompter.print(&format!("added {name} ({module}, credential {}); its plugins use it, and a movement calls them as:", declaration.name));
        prompter.print(&format!("  import {{ `{package}` as {} }} from plugins", movement_parser::stmt::local_name_for_tag(&package)));
        return Ok(());
    }
    prompter.print(&format!("added {name} ({module}, credential {}); a movement uses it as:", declaration.name));
    prompter.print(&format!("  x = connect {} using {name}", external.connect_name()));
    Ok(())
}

/// The package a plugin module's manifest serves its plugins under, which a
/// movement imports them by.
fn plugin_package(external: &crate::externals::External, manifest: &Js) -> Option<String> {
    if !external.offers_plugins(manifest.get("plugins").is_some()) {
        return None;
    }
    let Js::Obj(manifest) = manifest else { return None };
    let Some(Js::Obj(plugins)) = manifest.get("plugins") else { return None };
    match plugins.get("package") {
        Some(Js::Str(package)) => Some(package.clone()),
        _ => None,
    }
}

pub struct UpdateInput<'a> {
    pub name: &'a str,
    pub declared: Option<&'a str>,
    pub reauthorize: bool,
    pub redirect: &'a RedirectChoice,
    /// `--approve-declaration <digest>`: approves the declaration whose digest it is when it changed since the entry's pin.
    pub approve_declarations: &'a [String],
}

pub async fn update_credential(project: &Project, input: UpdateInput<'_>, prompter: &mut Prompter) -> Result<(), EntryError> {
    let name = input.name;
    let secrets = Secrets::open(project, &process_env())?;
    let credentials = secrets.credentials();
    let credential = writable(credentials, name)?;
    if credential.binding == Binding::Install {
        return Err(format!("\"{name}\" is the install of {}; change it with listen-fire connect {}", credential.external, credential.external).into());
    }
    let Some(external) = find_external(project, &credential.external)? else {
        return Err(format!(
            "\"{name}\" is for module \"{}\", which is not installed here (listen-fire connect {})",
            credential.external, credential.external
        )
        .into());
    };
    let install = install_of(credentials, &credential.external);
    let facts = read_manifest(project, &external, install).await?;
    let named = match &credential.binding {
        Binding::Credential(declared) => Some(declared.clone()),
        _ => input.declared.map(str::to_string).or_else(|| declared_by_name(&facts.declarations, name)),
    };
    let declaration = choose_declared(&credential.external, &facts.declarations, named.as_deref())?;

    secrets.store().entries_writable(name)?;
    let held_to_its_hosts = external.manifest.component.is_some();
    let asking = Asking { module: &credential.external, external: &external, declaration, held_to_its_hosts, print_declaration: true };
    let printed = changed_declaration_approved(&asking, credential, input.approve_declarations, prompter).await?;
    let asking = Asking { print_declaration: !printed, ..asking };
    let address = Address::of(&credential.external, facts.address_field.as_deref(), declaration);
    address.print_before(prompter);
    let mut edited = ask_fields(&asking.printing(), asking.print_declaration, &credential.fields, prompter).await?;
    let typed: Fields = credential.fields.iter().map(|(k, v)| (k.clone(), v.clone())).chain(edited.iter().map(|(k, v)| (k.clone(), v.clone()))).collect();
    address.print_lent(Lent { credential: name, was: Some(&credential.fields), typed: &typed }, prompter)?;
    edited.extend(crate::token_pin::pin_for(declaration, &external).map(|pin| pin.fields()).unwrap_or_default());
    if let (DeclarationKind::OAuth2(oauth2), true) = (&declaration.kind, input.reauthorize) {
        // A hand-written entry holds its own app; a bound one uses the install's.
        let own_app = credential.binding == Binding::Legacy && credential.fields.contains_key(CLIENT_ID_FIELD);
        let client = client_of(&credential.external, declaration, &facts.declarations, if own_app { Some(credential) } else { install })?;
        let mode = redirect_mode(project, input.redirect, install)?;
        let grant = authorize_at_provider(oauth2, &client, &mode, prompter, &format!("\"{name}\" ({})", credential.external)).await?;
        edited.extend(grant);
    }
    // A new sign-in is a new account, so its state starts empty; the id it replaces is the one
    // whose state is left behind.
    let signed_in_again = input.reauthorize && matches!(declaration.kind, DeclarationKind::OAuth2(_));
    // Recorded from the entry the store really replaced (every run overwrites it), not from the
    // snapshot read before the prompts and the sign-in.
    let replaced = std::cell::RefCell::new(None::<String>);
    let bound = Binding::Credential(declaration.name.clone());
    let cleared: Vec<&str> = declaration
        .fields
        .iter()
        .filter(|f| f.optional == Some(true) && edited.get(&f.name).is_some_and(String::is_empty))
        .map(|f| f.name.as_str())
        .collect();
    // One write of the whole entry, under the store's lock as a refresh's is: a store that
    // keeps its entries read-only refuses it before anything is changed.
    let next = |stored: Option<Vec<(String, String)>>| -> Result<Vec<(String, String)>, String> {
        let stored = stored.ok_or_else(|| format!("\"{name}\" was deleted meanwhile"))?;
        let kept: Vec<(String, String)> = stored
            .into_iter()
            .filter(|(k, _)| !["external", "module", "credential"].contains(&k.as_str()) && !cleared.contains(&k.as_str()))
            .collect();
        let kept = without_a_token_made_from_other_fields(kept, declaration, &edited);
        let mut changed: Vec<(String, String)> = edited.iter().filter(|(k, _)| !cleared.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect();
        let stored_id = kept.iter().find(|(k, v)| k == STATE_ID_FIELD && !v.is_empty()).map(|(_, v)| v.as_str());
        let choice = state_id_after(stored_id, signed_in_again);
        *replaced.borrow_mut() = choice.replaced;
        if let Some(written) = choice.written {
            changed.push((STATE_ID_FIELD.to_string(), written));
        }
        Ok(entry_content(&credential.external, &bound, &crate::connect::spread(kept, changed)))
    };
    secrets.store().replace(name, &next).await?;
    let replaced_state_id: Option<String> = replaced.into_inner();
    let recorded = if credential.binding == Binding::Legacy { "; its binding is now recorded" } else { "" };
    prompter.print(&format!("updated {name} ({}, credential {}){recorded}", credential.external, declaration.name));
    prompter.print(SERVE_KEEPS_THE_OLD_VALUE);
    match replaced_state_id {
        Some(old) => forget_state(project, name, &old),
        None => Ok(()),
    }
}

/// Each thread of a running `serve` keeps the credentials it has read (crate::secret_stores), so it does not read
/// one this command changed: said where the change is made, since nothing else tells the person.
const SERVE_KEEPS_THE_OLD_VALUE: &str = "a running listen-fire serve keeps the old value until it is restarted";

/// `kept` without the token, its kept answer fields and the last attempt's marks when the update changes a field
/// the token was made from (the key, or a field a claim or the token address reads, such as the identity): that
/// token is not the new fields', and they are tried at the next call.
fn without_a_token_made_from_other_fields(kept: Vec<(String, String)>, declaration: &Declaration, edited: &Fields) -> Vec<(String, String)> {
    use crate::oauth2::{TOKEN_ATTEMPTED_AT_FIELD, TOKEN_LAST_FAILURE_FIELD};
    use crate::secrets::same_name;
    let Some(jwt) = declaration.jwt_bearer() else { return kept };
    let changed = jwt.signing_fields().any(|field| {
        let new = edited.iter().find(|(name, _)| same_name(name, field)).map(|(_, value)| value);
        let old = kept.iter().find(|(name, _)| same_name(name, field)).map(|(_, value)| value);
        new.is_some() && new != old
    });
    if !changed {
        return kept;
    }
    let made_with_the_token = |name: &str| jwt.answer_fields().chain([TOKEN_ATTEMPTED_AT_FIELD, TOKEN_LAST_FAILURE_FIELD]).any(|field| same_name(field, name));
    kept.into_iter().filter(|(name, _)| !made_with_the_token(name)).collect()
}

/// The state a credential no longer reaches, and every credential as the store holds them after the change.
#[cfg_attr(not(feature = "wasm"), allow(dead_code))]
struct Forgetting<'a> {
    name: &'a str,
    state_id: &'a str,
    credentials: &'a Credentials,
}

/// The module state a credential no longer reaches goes with it: an account's state is no use to its next sign-in.
/// The entry is already changed when this runs, so a failure names what is left and how to remove it.
/// An entry copied by hand shares its id: the state stays while another entry still reaches it.
/// The entries are read again here, after the change, so two commands running at once each see the
/// other's write and cannot both keep the state, or both delete what an entry still reaches.
#[cfg(feature = "wasm")]
fn forget_state(project: &Project, name: &str, state_id: &str) -> Result<(), EntryError> {
    use crate::backend::StoreSpec;
    let secrets = Secrets::open(project, &process_env()).map_err(|why| left_behind(name, state_id, why))?;
    let forgetting = Forgetting { name, state_id, credentials: secrets.credentials() };
    if held_elsewhere(&forgetting) {
        return Ok(());
    }
    let spec = StoreSpec::of_command(None, project, None, &process_env()).map_err(|why| left_behind(name, state_id, why))?;
    match &spec {
        // A store module keeps no module state.
        StoreSpec::Module { .. } => Ok(()),
        StoreSpec::Sqlite(_) | StoreSpec::Postgres { .. } => forget_in(crate::module_state::ModuleStateStore::open_to_delete(&spec), &forgetting),
    }
}

/// A database with no module state tables holds no state, so there is nothing to delete; one
/// that cannot be reached leaves the state behind, and the person is told how to remove it.
#[cfg(feature = "wasm")]
fn forget_in(opened: Result<Option<crate::module_state::ModuleStateStore>, String>, forgetting: &Forgetting<'_>) -> Result<(), EntryError> {
    match opened {
        Ok(None) => Ok(()),
        Ok(Some(store)) => store.delete_state(forgetting.state_id).map(drop).map_err(|why| left_behind(forgetting.name, forgetting.state_id, why)),
        Err(why) => Err(left_behind(forgetting.name, forgetting.state_id, why)),
    }
}

#[cfg(feature = "wasm")]
fn left_behind(name: &str, state_id: &str, why: String) -> EntryError {
    EntryError::from(format!("{name}'s module state {state_id} could not be deleted ({why}): listen-fire modules state delete {state_id}"))
}

#[cfg(feature = "wasm")]
fn held_elsewhere(forgetting: &Forgetting<'_>) -> bool {
    forgetting.credentials.iter().any(|credential| credential.name != forgetting.name && credential.state_id() == Some(forgetting.state_id))
}

#[cfg(not(feature = "wasm"))]
fn forget_state(_project: &Project, _name: &str, _state_id: &str) -> Result<(), EntryError> {
    Ok(())
}

/// The id an update writes, and the id it replaced.
struct StateIdChoice {
    written: Option<String>,
    replaced: Option<String>,
}

/// A new sign-in is a new account and an entry with no id has none to keep: both get a fresh id.
/// Only a fresh id written over an existing one replaces it.
fn state_id_after(stored: Option<&str>, signed_in_again: bool) -> StateIdChoice {
    if signed_in_again || stored.is_none() {
        StateIdChoice { written: Some(new_state_id()), replaced: stored.map(str::to_string) }
    } else {
        StateIdChoice { written: None, replaced: None }
    }
}

pub async fn delete_credential(project: &Project, name: &str, prompter: &mut Prompter) -> Result<(), EntryError> {
    let secrets = Secrets::open(project, &process_env())?;
    let credential = writable(secrets.credentials(), name)?;
    if credential.binding == Binding::Install {
        return Err(format!("\"{name}\" is the install of {}, not a user credential", credential.external).into());
    }
    secrets.store().delete(name).await?;
    prompter.print(&format!("deleted {name} ({})", credential.external));
    match credential.state_id() {
        Some(id) => forget_state(project, name, id),
        None => Ok(()),
    }
}

/// A credential `list` shows: its line, and the same facts as JSON. Never a value.
pub struct ListedCredential {
    pub line: String,
    pub facts: Obj,
}

/// Each credential's name, module, declared credential, where it is kept and its token's expiry.
pub fn list_credentials(project: &Project) -> Result<Vec<ListedCredential>, String> {
    let secrets = Secrets::open(project, &process_env())?;
    Ok(secrets
        .credentials()
        .iter()
        .map(|credential| {
            let (what, binding, declared) = match &credential.binding {
                Binding::Install => ("install".to_string(), "install", Js::Null),
                Binding::Credential(declared) => (format!("credential {declared}"), "credential", Js::str(declared)),
                Binding::Legacy => ("written by hand (listen-fire credential update records its binding)".to_string(), "legacy", Js::Null),
            };
            let mut where_ = Vec::new();
            if credential.origin.slot_ref.is_some() {
                where_.push(secrets.store().label());
            }
            if !credential.origin.env_fields.is_empty() {
                where_.push("environment".to_string());
            }
            let expires_at = credential.fields.get("expires_at");
            let expires = expires_at.map(|at| format!("; token expires {at}")).unwrap_or_default();
            ListedCredential {
                line: format!("{}  {}  {what}  ({}){expires}", credential.name, credential.external, where_.join(" + ")),
                facts: obj! {
                    "name" => Js::str(&credential.name),
                    "module" => Js::str(&credential.external),
                    "binding" => Js::str(binding),
                    "declaredCredential" => declared,
                    "kept" => Js::strings(&where_),
                    "expiresAt" => expires_at.map_or(Js::Null, Js::str),
                },
            }
        })
        .collect())
}

// ── Helpers ─────────────────────────────────────────────────────────────────

/// A credential listen-fire may write: held by the secrets module, no field from the environment.
fn writable<'c>(credentials: &'c Credentials, name: &str) -> Result<&'c Credential, String> {
    let credential = credentials.iter().find(|c| c.name == name).ok_or_else(|| format!("there is no credential \"{name}\" (listen-fire credential list)"))?;
    if credential.origin.slot_ref.is_none() || !credential.origin.env_fields.is_empty() {
        return Err(format!(
            "\"{name}\" has fields from the environment ({ENV_PREFIX}{}__…), which listen-fire cannot write; change it there, or unset them",
            name.to_uppercase()
        ));
    }
    Ok(credential)
}

fn choose_declared<'d>(module: &str, declared: &'d [Declaration], named: Option<&str>) -> Result<&'d Declaration, String> {
    let names = || declared.iter().map(|d| d.name.as_str()).collect::<Vec<_>>().join(", ");
    if declared.is_empty() {
        return Err(format!("module \"{module}\" declares no credential; it needs none"));
    }
    if let Some(named) = named {
        return declared.iter().find(|d| d.name == named).ok_or_else(|| format!("module \"{module}\" declares no credential \"{named}\" (it declares {})", names()));
    }
    match declared {
        [only] => Ok(only),
        _ => Err(format!("module \"{module}\" declares several credentials ({}); name one with --credential", names())),
    }
}

/// A hand-written entry's declared credential: the one named like it, if any.
fn declared_by_name(declared: &[Declaration], name: &str) -> Option<String> {
    if declared.len() > 1 { declared.iter().find(|d| d.name == name).map(|d| d.name.clone()) } else { None }
}

/// The field of a credential whose address the module's package lends it (`lf.addressField`), as the
/// declaration spells it: what `credential add` and `update` say of it, before its question and after.
struct Address<'a> {
    module: &'a str,
    field: Option<&'a str>,
}

/// The credential an address was typed for, what it held before (an update's) and what it holds now.
struct Lent<'a> {
    credential: &'a str,
    was: Option<&'a BTreeMap<String, String>>,
    typed: &'a Fields,
}

impl<'a> Address<'a> {
    /// The field is compared as the host compares every field name; a declaration that has no such field lends nothing.
    fn of(module: &'a str, address_field: Option<&str>, declaration: &'a Declaration) -> Address<'a> {
        let field = address_field.and_then(|named| declaration.fields.iter().map(|field| field.name.as_str()).find(|name| crate::secrets::same_name(name, named)));
        Address { module, field }
    }

    fn print_before(&self, prompter: &mut Prompter) {
        if let Some(field) = self.field {
            prompter.print(&format!("{} sends requests to the address you type for \"{}\" (its scheme, host and port).", self.module, crate::installed::escaped(field)));
        }
    }

    /// What the address typed lends, said once it is typed: only its origin. One the request check cannot read is
    /// refused before anything is written; one stored before is read as it stands, and lends nothing if unread.
    fn print_lent(&self, lent: Lent<'_>, prompter: &mut Prompter) -> Result<(), String> {
        let Some(field) = self.field else { return Ok(()) };
        let Lent { credential, was, typed } = lent;
        let value_of = |fields: &BTreeMap<String, String>| fields.iter().find(|(name, _)| crate::secrets::same_name(name, field)).map(|(_, value)| value.clone()).filter(|value| !value.is_empty());
        let Some(now) = value_of(typed) else { return Ok(()) };
        let origin = crate::externals::typed_address_origin(&now).map_err(|why| format!("the address in \"{}\" {why}", crate::installed::escaped(field)))?;
        let before = was.and_then(value_of).and_then(|value| crate::externals::lent_origin(&value));
        let shown = |origin: &str| crate::installed::escaped(origin);
        let module = self.module;
        prompter.print(&match before {
            Some(before) if before != origin => format!("{module} may reach {} instead of {} in the calls made with {credential}.", shown(&origin), shown(&before)),
            _ => format!("{module} may reach {} in the calls made with {credential}.", shown(&origin)),
        });
        Ok(())
    }
}

/// Who a credential's fields are asked for.
struct Asking<'a> {
    module: &'a str,
    /// The installed module a `jwtBearer` declaration's pin is approved for (crate::token_pin::pin_for).
    external: &'a crate::externals::External,
    declaration: &'a Declaration,
    /// A WebAssembly module, held to the hosts its package lists (crate::token_pin).
    held_to_its_hosts: bool,
    /// False when the declaration was printed already, for the question about its change.
    print_declaration: bool,
}

impl<'a> Asking<'a> {
    fn printing(&self) -> crate::token_pin::Printing<'a> {
        crate::token_pin::Printing { module: self.module, declaration: self.declaration, held_to_its_hosts: self.held_to_its_hosts, serves_every_tenant: false }
    }
}

/// `credential update` of an entry whose pin is another declaration's: approved by a person at a terminal (enter
/// is no) or by the digest given, else refused before anything is asked or written. Whether the declaration was
/// printed for the question.
async fn changed_declaration_approved(asking: &Asking<'_>, credential: &Credential, digests: &[String], prompter: &mut Prompter) -> Result<bool, String> {
    use crate::token_pin::{Approval, Approver, Printing, Step};
    let Asking { module, external, declaration, held_to_its_hosts, .. } = *asking;
    let Some(pin) = crate::token_pin::pin_for(declaration, external) else { return Ok(false) };
    crate::token_pin::digests_given(module, digests, std::slice::from_ref(&pin))?;
    let standing = crate::token_pin::standing(&Approval { module, credential: &credential.name, pin: &pin }, &credential.fields);
    let printing = Printing { module, declaration, held_to_its_hosts, serves_every_tenant: false };
    match crate::token_pin::step(standing, &pin, &Approver { at_a_terminal: prompter.is_terminal(), digests }) {
        Step::Nothing | Step::Pin | Step::AskFirst => Ok(false),
        Step::Refuse => Err(crate::token_pin::not_approved(&printing, &credential.name)),
        Step::AskChanged => {
            for line in crate::token_pin::printout(&printing) {
                prompter.print(&line);
            }
            match crate::token_pin::decision(Step::AskChanged, &printing, &credential.name, prompter).await? {
                true => Ok(true),
                false => Err(format!("not approved: credential \"{}\" makes no token until it is; nothing was written", credential.name)),
            }
        }
    }
}

/// Ask each field the declaration lists (not the tokens a sign-in writes);
/// the current value is the default. The answers that changed. A `jwtBearer`
/// declaration is printed first and its key asked before any other field;
/// Google's key file typed there gives the key and the email, which is then
/// not asked. No field but the key may hold a private key.
pub(crate) async fn ask_fields(printing: &crate::token_pin::Printing<'_>, print_declaration: bool, current: &BTreeMap<String, String>, prompter: &mut Prompter) -> Result<Fields, String> {
    let crate::token_pin::Printing { module, declaration, .. } = *printing;
    let key = declaration.jwt_bearer().map(|jwt| jwt.key.as_str());
    if print_declaration {
        for line in crate::token_pin::printout(printing) {
            prompter.print(&line);
        }
    }
    let mut ordered: Vec<&crate::oauth2::DeclaredField> = declaration.fields.iter().filter(|f| Some(f.name.as_str()) == key).collect();
    ordered.extend(declaration.fields.iter().filter(|f| Some(f.name.as_str()) != key));
    let mut answers = Fields::new();
    let mut from_file: Vec<String> = Vec::new();
    for field in ordered {
        if (TOKEN_FIELDS.contains(&field.name.as_str()) && declaration.oauth2().is_some()) || from_file.contains(&field.name) {
            continue;
        }
        let now = current.get(&field.name).filter(|v| !v.is_empty());
        // A jwtBearer declaration's texts are shown as its printout shows them.
        let shown = |text: &str| if key.is_some() { crate::token_pin::escaped(text) } else { text.to_string() };
        let question = match &field.label {
            Some(label) => format!("{} ({})", shown(label), shown(&field.name)),
            None => shown(&field.name),
        };
        let question = match Some(field.name.as_str()) == key {
            true => format!("{question} (the key: paste its PEM, or a Google service account's whole JSON key file, of which only the private_key and client_email are kept)"),
            false => question,
        };
        let ask = Ask { secret: field.secret != Some(false), default: now.map(String::as_str), optional: field.optional == Some(true), flag: None };
        let answer = prompter.ask(&question, ask).await?;
        // At once, so that no answer is printed back and no further question is asked after a key typed in the wrong place.
        prompter.settle(crate::token_pin::private_key_in(module, key, &[(field.name.clone(), answer.clone())]))?;
        let read = match crate::token_pin::from_key_file(declaration, &answer).filter(|_| Some(field.name.as_str()) == key) {
            Some(kept) => {
                from_file = kept.iter().map(|(name, _)| name.clone()).collect();
                prompter.print(&format!("  read as Google's key file: kept {}; the rest of the file is not kept", from_file.join(" and ")));
                kept
            }
            None => vec![(field.name.clone(), answer)],
        };
        for (name, value) in read {
            if current.get(&name) != Some(&value) {
                answers.insert(name, value);
            }
        }
    }
    let after: Vec<(String, String)> = declaration
        .fields
        .iter()
        .filter_map(|f| answers.get(&f.name).or_else(|| current.get(&f.name)).map(|value| (f.name.clone(), value.clone())))
        .collect();
    prompter.settle(crate::token_pin::private_key_in(module, key, &after))?;
    if declaration.jwt_bearer().is_some() {
        for line in crate::token_pin::as_typed(declaration, &after.into_iter().collect()) {
            prompter.print(&line);
        }
    }
    Ok(answers)
}

/// The install's OAuth app, or a refusal naming how to set it up: a module
/// whose users may sign in otherwise is installed without one unless asked
/// (crate::connect), so its remedy says how to ask.
fn client_of(module: &str, declaration: &Declaration, declarations: &[Declaration], holder: Option<&Credential>) -> Result<ClientApp, String> {
    let holder = holder.filter(|h| h.fields.get(CLIENT_ID_FIELD).is_some_and(|id| !id.is_empty()));
    let Some(holder) = holder else {
        if declarations.iter().all(|d| d.oauth2().is_some()) {
            return Err(format!("module \"{module}\" has no OAuth app set up: listen-fire connect {module}"));
        }
        return Err(format!(
            "module \"{module}\" has no OAuth app set up, so its \"{}\" credential cannot sign in: listen-fire connect {module} and answer yes to the OAuth app, or listen-fire connect {module} --oauth-authorize-url <url> --oauth-token-url <url>",
            declaration.name
        ));
    };
    Ok(ClientApp {
        client_id: holder.fields[CLIENT_ID_FIELD].clone(),
        client_secret: holder.fields.get(CLIENT_SECRET_FIELD).filter(|s| !s.is_empty()).cloned(),
    })
}

fn redirect_mode(project: &Project, choice: &RedirectChoice, install: Option<&Credential>) -> Result<RedirectMode, String> {
    let registered = install.and_then(|i| i.fields.get(REDIRECT_PORT_FIELD)).and_then(|p| p.parse::<u16>().ok()).unwrap_or(0);
    let port = choice.port.unwrap_or(registered);
    match choice.how {
        How::Loopback => Ok(RedirectMode::Loopback { port, open_browser: choice.open_browser }),
        How::Headless if port == 0 => Err("--headless needs the redirect port your app registered: --redirect-port <port>, or set it with listen-fire connect".into()),
        How::Headless => Ok(RedirectMode::Headless { port }),
        How::Public => {
            let redirect_uri = match (oauth_redirect_uri(project)?, public_url(project)) {
                (Some(relay), _) => relay,
                (None, Some(public)) => public_redirect_uri(&public),
                (None, None) => return Err("--public needs lf.yaml's publicUrl, where listen-fire serve is reached (or oauth.redirectUri, where a relay forwards the redirect from)".into()),
            };
            Ok(RedirectMode::Public { redirect_uri, lf_dir: project.lf_dir.clone() })
        }
    }
}

fn user_name() -> String {
    std::env::var("USER").or_else(|_| std::env::var("LOGNAME")).unwrap_or_else(|_| "user".into())
}

// ── The command lines ───────────────────────────────────────────────────────

pub const COMMANDS: &[&str] = &["connect", "credential", "completion", "modules"];

pub const USAGE: &str = "  listen-fire modules [--json]                  the modules this listen-fire can install (the bundled @lf/* ones, each with a line on what it is) and the ones this project has
  listen-fire modules show <module or module folder> [--packages] [--json]    what one module reads, writes and listens to, read from the module itself (no credential needed; a module whose schema comes from a live account says so); give a path to a folder (./weather) to read a module you are writing, with no project; showing a module that runs from its source starts that module with Node on this machine, as modules test does
  listen-fire modules test <module folder> [--setting <name>=<value>]... [--live [--vendor-url <url>] [--connect-with <text>]] [--json]   run the module against its fake through the module test kit: every message checked against the vendor's description, the vendor's answers broken one way at a time
  listen-fire modules publish <module folder> --to <registry address> [--dry-run] [--json]   push a built WebAssembly module to a container registry, as listen-fire add reads it; publish refuses a version that is already there (the token: LF_REGISTRY_TOKEN_<HOST>)
  listen-fire connect [<module>] [--url <server url>] [--yes]     set a module up (a module that signs users in with OAuth ends by offering the first sign-in): install it, its server and webhook secrets, its OAuth app (no module: the same list as `modules`)
    --yes asks nothing: each answer comes from a flag or its default, else the command names the flag it needs and writes nothing
    a module with a jwtBearer credential: connect prints how its token is made and approves it for the credentials it holds; --yes and input that is not a terminal approve only a credential never approved before, and a changed declaration needs --approve-declaration <digest>, the digest --print-pin prints; --print-pin prints the values to set for an entry from the environment and writes nothing
    the answers as flags: --setting <name>=<value> (repeat)  --server-secret <secret>  --webhook-secret <secret>  --client-id <id>  --client-secret <secret>  --redirect-port <port>  (a secret on a command line shows in the process list)
    pointing it elsewhere (a fake, a proxy): --base-url <its API root>  --oauth-authorize-url <url>  --oauth-token-url <url>  ('' goes back to the provider's own)
  listen-fire credential add --module <module> [<name>] [--credential <declared>]   a user credential for the module: sign in at the provider, or its fields
  listen-fire credential update <name> [--no-reauthorize] [--approve-declaration <digest>]   sign in again and edit its fields (a changed jwtBearer declaration is approved as connect approves it)
  listen-fire credential delete <name>
  listen-fire credential list [--json]
    signing in: --redirect-port N (the port your app registered)  --no-browser  --headless (paste the redirect back)  --public (through listen-fire serve at publicUrl; oauth.redirectUri in lf.yaml names a relay's URI instead)
  listen-fire completion <bash|zsh|fish>   a shell's tab completion for listen-fire (subcommands, modules, credentials)";

#[derive(Default)]
struct Line {
    positionals: Vec<String>,
    dir: Option<PathBuf>,
    module: Option<String>,
    credential: Option<String>,
    url: Option<String>,
    base_url: Option<String>,
    oauth_authorize_url: Option<String>,
    oauth_token_url: Option<String>,
    redirect_port: Option<String>,
    server_secret: Option<String>,
    webhook_secret: Option<String>,
    client_id: Option<String>,
    client_secret: Option<String>,
    settings: Vec<(String, String)>,
    list: Option<String>,
    no_browser: bool,
    headless: bool,
    public: bool,
    no_reauthorize: bool,
    live: bool,
    vendor_url: Option<String>,
    connect_with: Option<String>,
    json: bool,
    yes: bool,
    to: Option<String>,
    dry_run: bool,
    print_pin: bool,
    packages: bool,
    approve_declarations: Vec<String>,
}

fn parse(argv: &[String]) -> Result<Line, String> {
    let mut line = Line::default();
    let mut rest = argv.iter();
    while let Some(arg) = rest.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => (flag, Some(value.to_string())),
            _ => (arg.as_str(), None),
        };
        let mut value = |name: &str| inline.clone().or_else(|| rest.next().cloned()).ok_or_else(|| format!("{name} needs a value"));
        match flag {
            "--dir" => line.dir = Some(PathBuf::from(value("--dir")?)),
            "--module" => line.module = Some(value("--module")?),
            "--credential" => line.credential = Some(value("--credential")?),
            "--url" => line.url = Some(value("--url")?),
            "--base-url" => line.base_url = Some(value("--base-url")?),
            "--oauth-authorize-url" => line.oauth_authorize_url = Some(value("--oauth-authorize-url")?),
            "--oauth-token-url" => line.oauth_token_url = Some(value("--oauth-token-url")?),
            "--redirect-port" => line.redirect_port = Some(value("--redirect-port")?),
            "--server-secret" => line.server_secret = Some(value("--server-secret")?),
            "--webhook-secret" => line.webhook_secret = Some(value("--webhook-secret")?),
            "--client-id" => line.client_id = Some(value("--client-id")?),
            "--client-secret" => line.client_secret = Some(value("--client-secret")?),
            "--setting" => {
                let given = value("--setting")?;
                let (name, setting) = given.split_once('=').filter(|(name, _)| !name.is_empty()).ok_or_else(|| "--setting takes <name>=<value>; the argument given has no name before an equals sign (it is not shown)".to_string())?;
                line.settings.push((name.to_string(), setting.to_string()));
            }
            "--list" => line.list = Some(value("--list")?),
            "--no-browser" => line.no_browser = true,
            "--headless" => line.headless = true,
            "--public" => line.public = true,
            "--no-reauthorize" => line.no_reauthorize = true,
            "--live" => line.live = true,
            "--vendor-url" => line.vendor_url = Some(value("--vendor-url")?),
            "--connect-with" => line.connect_with = Some(value("--connect-with")?),
            "--json" => line.json = true,
            "--yes" => line.yes = true,
            "--to" => line.to = Some(value("--to")?),
            "--dry-run" => line.dry_run = true,
            "--print-pin" => line.print_pin = true,
            "--packages" => line.packages = true,
            "--approve-declaration" => line.approve_declarations.push(value("--approve-declaration")?),
            "--ephemeral" => {}
            flag if flag.starts_with('-') && flag != "-" => return Err(format!("unknown option \"{flag}\"")),
            positional => line.positionals.push(positional.to_string()),
        }
    }
    Ok(line)
}

/// `connect`, `credential` or `completion`: the exit code, or None when the
/// command line is another command's.
pub async fn dispatch(argv: &[String]) -> Option<Result<i32, String>> {
    let command = argv.iter().find(|a| !a.starts_with('-'))?;
    if !COMMANDS.contains(&command.as_str()) || argv.iter().any(|a| a == "-h" || a == "--help") {
        return None;
    }
    Some(run(argv).await)
}

/// Where the command looks for its project: `--dir`, or the folder it runs in.
fn project_dir(line: &Line) -> Result<std::path::PathBuf, String> {
    match &line.dir {
        Some(dir) => Ok(dir.clone()),
        None => std::env::current_dir().map_err(|e| e.to_string()),
    }
}

fn project_at(line: &Line) -> Result<Project, String> {
    load_project(&project_dir(line)?)
}

/// The project the command runs in, or None when no `lf.yaml` is in the folder or above it. A project that is there but does not load is an error.
fn project_here(line: &Line) -> Result<Option<Project>, String> {
    let dir = project_dir(line)?;
    match crate::project::project_root_above(&dir)? {
        Some(_) => load_project(&dir).map(Some),
        None => Ok(None),
    }
}

fn flags_of(line: &Line) -> crate::modules_facts::Flags {
    crate::modules_facts::Flags { json: line.json, packages: line.packages }
}

/// A module's folder holds no installed packages to list.
fn refuse_packages_of_a_folder(line: &Line) -> Result<(), String> {
    match line.packages {
        true => Err("--packages lists the packages of a Node module the modules list holds or lf.lock pins; a module's folder is not one".to_string()),
        false => Ok(()),
    }
}

/// `modules show <argument>`: a name needs a project, a path never looks for one, and a bare word is a
/// module of the project when it has one by that word and a folder of that name otherwise.
async fn show_module(line: &Line, rest: &[String]) -> Result<i32, String> {
    use crate::modules::Showing;
    let argument = &rest[1];
    match crate::modules::showing(argument) {
        Showing::Name(_) => {
            let project = project_here(line)?.ok_or_else(|| format!("{}. A module's folder is given as a path, such as ./weather, and needs no project.", crate::project::no_project()))?;
            crate::modules::run(&project, rest, flags_of(line)).await
        }
        Showing::Path(folder) => {
            refuse_packages_of_a_folder(line)?;
            crate::modules::show_folder(folder, line.json).await
        }
        Showing::Word(word) => {
            let project = project_here(line)?;
            if let Some(project) = &project
                && crate::modules::known_here(project, word)?
            {
                return crate::modules::run(project, rest, flags_of(line)).await;
            }
            let folder = std::path::Path::new(word);
            if !folder.exists() {
                return Err(crate::modules::unknown_word(word, project.is_some()));
            }
            refuse_packages_of_a_folder(line)?;
            crate::modules::show_folder(folder, line.json).await
        }
    }
}

async fn run(argv: &[String]) -> Result<i32, String> {
    let line = parse(argv)?;
    let (command, rest) = line.positionals.split_first().ok_or("no command")?;
    let publishing = command == "modules" && rest.first().map(String::as_str) == Some("publish");
    // These belong to publish; to any other command they are as unknown as they were before.
    for (flag, given) in [("--to", line.to.is_some()), ("--dry-run", line.dry_run)] {
        if given && !publishing {
            return Err(format!("unknown option \"{flag}\""));
        }
    }
    // `--packages` belongs to `modules show`; to any other command it is as unknown as it was before.
    if line.packages && !(command == "modules" && rest.first().map(String::as_str) == Some("show")) {
        return Err("unknown option \"--packages\"".to_string());
    }
    match command.as_str() {
        "completion" => completion::run(rest.first().map(String::as_str), line.list.as_deref(), line.dir.as_deref()),
        "modules" if rest.first().map(String::as_str) == Some("test") => {
            let [_, module] = rest else {
                eprintln!("usage: listen-fire modules test <module folder> [--setting <name>=<value>]... [--live [--vendor-url <url>] [--connect-with <text>]] [--json]");
                return Ok(2);
            };
            let options = crate::kit::KitOptions { json: line.json, live: line.live, vendor_url: line.vendor_url.clone(), connect_with: line.connect_with.clone(), settings: line.settings.clone() };
            crate::kit::command(module, &options).await
        }
        "modules" if publishing => {
            const USAGE: &str = "usage: listen-fire modules publish <module folder> --to <registry address> [--dry-run] [--json]";
            let [_, folder] = rest else {
                eprintln!("{USAGE}");
                return Ok(2);
            };
            let mut out = std::io::stdout().lock();
            let publishing = crate::publish_cmd::Publishing { folder: std::path::Path::new(folder), to: line.to.as_deref(), dry_run: line.dry_run, json: line.json, out: &mut out };
            crate::publish_cmd::publish(publishing).await
        }
        "modules" if rest.first().map(String::as_str) == Some("show") && rest.len() == 2 => show_module(&line, rest).await,
        "modules" => crate::modules::run(&project_at(&line)?, rest, flags_of(&line)).await,
        "connect" => {
            let project = project_at(&line)?;
            let Some(reference) = rest.first() else { return crate::modules::list(&project, line.json) };
            let redirect = match redirect_of(&line) {
                Ok(redirect) => redirect,
                Err(message) => {
                    eprintln!("{message}");
                    return Ok(2);
                }
            };
            let options = ConnectOptions {
                sign_in: (!line.yes).then_some(&redirect),
                url: line.url.as_deref(),
                base_url: line.base_url.as_deref(),
                oauth_authorize_url: line.oauth_authorize_url.as_deref(),
                oauth_token_url: line.oauth_token_url.as_deref(),
                yes: line.yes,
                print_pin: line.print_pin,
                approve_declarations: &line.approve_declarations,
                given: Given {
                    server_secret: line.server_secret.as_deref(),
                    webhook_secret: line.webhook_secret.as_deref(),
                    client_id: line.client_id.as_deref(),
                    client_secret: line.client_secret.as_deref(),
                    redirect_port: line.redirect_port.as_deref(),
                    settings: &line.settings,
                },
            };
            refused(connect_module(&project, reference, &mut Prompter::terminal(), &options).await)
        }
        _ => credential(&line, rest).await,
    }
}

/// A module that keeps its credentials read-only is a refusal of the request (exit 2), not a fault.
fn refused(done: Result<(), EntryError>) -> Result<i32, String> {
    match done {
        Ok(()) => Ok(0),
        Err(refusal @ EntryError::ReadOnly { .. }) => {
            eprintln!("listen-fire: {}", refusal.refusal());
            Ok(2)
        }
        Err(EntryError::Failed(message)) => Err(message),
    }
}

/// How the sign-in goes back from the provider, as the command line asked.
fn redirect_of(line: &Line) -> Result<RedirectChoice, String> {
    if line.headless && line.public {
        return Err("listen-fire credential: --headless and --public are two ways back from the provider; pick one".into());
    }
    let port = match &line.redirect_port {
        Some(port) => match port.parse::<u16>() {
            Ok(n) if port.chars().all(|c| c.is_ascii_digit()) => Some(n),
            _ => return Err(format!("--redirect-port: a port number, not \"{port}\"")),
        },
        None => None,
    };
    let how = if line.headless {
        How::Headless
    } else if line.public {
        How::Public
    } else {
        How::Loopback
    };
    Ok(RedirectChoice { how, port, open_browser: !line.no_browser && !line.headless })
}

async fn credential(line: &Line, rest: &[String]) -> Result<i32, String> {
    let project = project_at(line)?;
    let (action, name) = (rest.first().map(String::as_str), rest.get(1).map(String::as_str));
    if action == Some("list") {
        let listed = list_credentials(&project)?;
        if line.json {
            let doc = Js::Obj(obj! { "credentials" => Js::Arr(listed.into_iter().map(|c| Js::Obj(c.facts)).collect()) });
            println!("{}", doc.to_json());
        } else {
            let lines: Vec<&str> = listed.iter().map(|c| c.line.as_str()).collect();
            println!("{}", if lines.is_empty() { "no credentials".to_string() } else { lines.join("\n") });
        }
        return Ok(0);
    }
    let redirect = match redirect_of(line) {
        Ok(redirect) => redirect,
        Err(message) => {
            eprintln!("{message}");
            return Ok(2);
        }
    };
    let mut prompter = Prompter::terminal();
    match (action, name) {
        (Some("add"), _) => {
            let Some(module) = &line.module else {
                eprintln!("listen-fire credential add needs --module <module>");
                return Ok(2);
            };
            let input = AddInput { module, name, declared: line.credential.as_deref(), redirect: &redirect, approve_declarations: &line.approve_declarations };
            refused(add_credential(&project, input, &mut prompter).await)
        }
        (Some("update"), Some(name)) => {
            let input = UpdateInput { name, declared: line.credential.as_deref(), reauthorize: !line.no_reauthorize, redirect: &redirect, approve_declarations: &line.approve_declarations };
            refused(update_credential(&project, input, &mut prompter).await)
        }
        (Some("delete"), Some(name)) => refused(delete_credential(&project, name, &mut prompter).await),
        (Some(action @ ("update" | "delete")), None) => {
            eprintln!("listen-fire credential {action} needs a credential name");
            Ok(2)
        }
        (other, _) => {
            eprintln!("listen-fire credential: add, update, delete or list, not \"{}\"", other.unwrap_or_default());
            Ok(2)
        }
    }
}

#[cfg(all(test, feature = "wasm"))]
mod tests {
    use super::*;

    const WAKE: &str = r#"{ "name": "gsa", "kind": "jwtBearer",
      "fields": [{ "name": "client_email", "secret": false }, { "name": "private_key" }],
      "jwtBearer": { "key": "private_key", "algorithm": "RS256", "claims": { "iss": { "field": "client_email" } },
        "audience": "tokenAddress", "statementSeconds": 300, "tokenAddress": [{ "text": "https://oauth2.googleapis.com/token" }],
        "statementIn": "assertionForm", "answer": { "token": "access_token", "expiresIn": "expires_in" } } }"#;

    /// `credential update` of an entry pinned to another declaration, answered at a terminal by `typed`: what it comes to, and the fields the entry held after.
    async fn updated_at_a_terminal(typed: &str) -> (Result<bool, String>, std::collections::BTreeMap<String, String>) {
        let declaration = crate::oauth2::declarations_of(&Js::parse(format!("{{\"credentials\": [{WAKE}]}}").as_bytes()).unwrap()).unwrap().remove(0);
        let other = crate::token_pin::pin_of(&declaration, "@other/wake").unwrap();
        let external = crate::externals::External { dir: std::env::temp_dir(), manifest: crate::externals::ExternalManifest::of_component("wake", "@acme/wake"), installed: None };
        let fields: BTreeMap<String, String> = other.fields().into_iter().collect();
        let credential = Credential { name: "gsa".into(), external: "wake".into(), binding: Binding::Credential("gsa".into()), fields: fields.clone(), origin: Default::default() };
        let asking = Asking { module: "wake", external: &external, declaration: &declaration, held_to_its_hosts: true, print_declaration: true };
        let mut prompter = Prompter::from_lines(typed, true);
        (changed_declaration_approved(&asking, &credential, &[], &mut prompter).await, credential.fields)
    }

    /// A token made from fields an update changes (the key, or a field a claim or the token address reads, such as
    /// the identity) is not kept beside them, nor its kept answer fields, nor the marks of its last attempt; an
    /// update that changes none of them keeps the token.
    #[test]
    fn an_update_that_changes_a_field_the_token_is_made_from_drops_the_token_made_from_the_old_ones() {
        let keeping = WAKE.replace(r#""expiresIn": "expires_in" }"#, r#""expiresIn": "expires_in", "keep": ["instance_url"] }"#);
        let declaration = crate::oauth2::declarations_of(&Js::parse(format!("{{\"credentials\": [{keeping}]}}").as_bytes()).unwrap()).unwrap().remove(0);
        let pairs = |all: &[(&str, &str)]| all.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<Vec<_>>();
        let kept = pairs(&[
            ("client_email", "wake@p.example"),
            ("private_key", "old key"),
            ("access_token", "ya29.old"),
            ("expires_at", "2099-01-01T00:00:00.000Z"),
            ("instance_url", "https://old.example"),
            (crate::oauth2::TOKEN_ATTEMPTED_AT_FIELD, "2026-12-20T00:00:00.000Z"),
            (crate::oauth2::TOKEN_LAST_FAILURE_FIELD, "refused"),
            ("region", "eu"),
        ]);
        let edited = |email: &str, key: &str| -> Fields { pairs(&[("client_email", email), ("private_key", key)]).into_iter().collect() };
        let names = |fields: Vec<(String, String)>| fields.into_iter().map(|(k, _)| k).collect::<Vec<_>>();
        let dropped = ["client_email", "private_key", "region"];
        assert_eq!(names(without_a_token_made_from_other_fields(kept.clone(), &declaration, &edited("wake@p.example", "new key"))), dropped, "a new key");
        assert_eq!(names(without_a_token_made_from_other_fields(kept.clone(), &declaration, &edited("other@p.example", "old key"))), dropped, "a new identity");
        let in_another_case: Fields = pairs(&[("Client_Email", "other@p.example")]).into_iter().collect();
        assert_eq!(names(without_a_token_made_from_other_fields(kept.clone(), &declaration, &in_another_case)), dropped, "a field named in another case");
        assert_eq!(without_a_token_made_from_other_fields(kept.clone(), &declaration, &edited("wake@p.example", "old key")), kept);
        let region_only: Fields = pairs(&[("region", "us")]).into_iter().collect();
        assert_eq!(without_a_token_made_from_other_fields(kept.clone(), &declaration, &region_only), kept);
    }

    #[tokio::test]
    async fn credential_update_at_a_terminal_is_not_approved_by_enter_or_no_and_writes_nothing_then() {
        for typed in ["\n", "", "n\n"] {
            let (approved, fields) = updated_at_a_terminal(typed).await;
            assert_eq!(approved, Err("not approved: credential \"gsa\" makes no token until it is; nothing was written".to_string()), "{typed:?}");
            assert!(fields.contains_key(crate::oauth2::TOKEN_DECLARATION_FIELD), "the entry is as it was");
        }
        assert_eq!(updated_at_a_terminal("y\n").await.0, Ok(true));
    }

    #[tokio::test]
    async fn credential_update_with_the_digest_of_the_declaration_approves_it_without_a_question_and_another_digest_is_refused() {
        let declaration = crate::oauth2::declarations_of(&Js::parse(format!("{{\"credentials\": [{WAKE}]}}").as_bytes()).unwrap()).unwrap().remove(0);
        let external = crate::externals::External { dir: std::env::temp_dir(), manifest: crate::externals::ExternalManifest::of_component("wake", "@acme/wake"), installed: None };
        let held = crate::token_pin::pin_of(&declaration, "@other/wake").unwrap();
        let now = crate::token_pin::pin_for(&declaration, &external).unwrap();
        let credential = Credential { name: "gsa".into(), external: "wake".into(), binding: Binding::Credential("gsa".into()), fields: held.fields().into_iter().collect(), origin: Default::default() };
        let asking = Asking { module: "wake", external: &external, declaration: &declaration, held_to_its_hosts: true, print_declaration: true };
        // Piped input and the digest the person read: approved, nothing asked (the declaration is printed by the fields' own question).
        let approved = changed_declaration_approved(&asking, &credential, std::slice::from_ref(&now.digest), &mut Prompter::from_lines("", false)).await;
        assert_eq!(approved, Ok(false));
        let refused = changed_declaration_approved(&asking, &credential, &["0".repeat(64)], &mut Prompter::from_lines("", false)).await.unwrap_err();
        assert!(refused.starts_with("DECLARATION_DIGEST_DIFFERS: --approve-declaration 0000"), "{refused}");
        let unread = changed_declaration_approved(&asking, &credential, &[], &mut Prompter::from_lines("", false)).await.unwrap_err();
        assert!(unread.starts_with("TOKEN_DECLARATION_NOT_APPROVED"), "{unread}");
    }

    #[test]
    fn an_installed_component_that_answers_with_plugins_is_told_to_import_its_package_not_to_connect() {
        let running = crate::externals::tests::dictionary_started_as_installed();
        assert_eq!(plugin_package(&running.external, &running.manifest_answer).as_deref(), Some("@acme/dictionary"));
    }

    #[test]
    fn a_mistyped_setting_is_refused_without_the_text_typed() {
        for given in ["tcp://u:made-up-pw@h", "=made-up-pw"] {
            let refused = parse(&["--setting".to_string(), given.to_string()]).err().unwrap();
            assert!(refused.starts_with("--setting takes <name>=<value>"), "{refused}");
            assert!(!refused.contains("made-up-pw") && !refused.contains("tcp://"), "{refused}");
        }
    }

    #[cfg(feature = "wasm")]
    fn entry(name: &str, state_id: &str) -> Credential {
        let fields = std::collections::BTreeMap::from([(STATE_ID_FIELD.to_string(), state_id.to_string())]);
        Credential { name: name.into(), external: "keeper".into(), binding: Binding::Credential("token".into()), fields, origin: Default::default() }
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn a_state_another_entry_still_holds_is_kept() {
        let credentials = vec![entry("k1", "shared"), entry("k1_copy", "shared"), entry("k2", "own")];
        assert!(held_elsewhere(&Forgetting { name: "k1", state_id: "shared", credentials: &credentials }));
        assert!(!held_elsewhere(&Forgetting { name: "k2", state_id: "own", credentials: &credentials }));
        let alone = vec![entry("k1", "shared")];
        assert!(!held_elsewhere(&Forgetting { name: "k1", state_id: "shared", credentials: &alone }));
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn a_database_without_module_state_tables_has_nothing_to_delete_and_one_unreached_names_the_remedy() {
        let credentials = Vec::new();
        let forgetting = Forgetting { name: "k1", state_id: "9b1f", credentials: &credentials };
        assert!(forget_in(Ok(None), &forgetting).is_ok());
        match forget_in(Err("connection refused".into()), &forgetting) {
            Err(EntryError::Failed(message)) => assert_eq!(message, "k1's module state 9b1f could not be deleted (connection refused): listen-fire modules state delete 9b1f"),
            _ => panic!("an unreached database was not an error"),
        }
    }

    /// What a new sign-in calls with the id it replaced: the old id's entries go, another credential's stay.
    #[cfg(feature = "wasm")]
    #[test]
    fn forgetting_the_replaced_id_deletes_its_state_and_leaves_another_ids_alone() {
        use module_component::{StateAt, StateStore};
        let dir = std::env::temp_dir().join(format!("lf-forget-state-{}", crate::store::uuid()));
        std::fs::create_dir_all(&dir).unwrap();
        let spec = crate::backend::StoreSpec::Sqlite(dir.join("state.db"));
        let held = |id: &str| StateAt { state_id: id.into(), module: "@lf/keeper".into() };
        let store = crate::module_state::ModuleStateStore::open(&spec).unwrap();
        store.set(&held("old"), "reads", "3").unwrap();
        store.set(&held("old"), "seen", "\"hello\"").unwrap();
        store.set(&held("other"), "reads", "7").unwrap();
        drop(store);

        let credentials = vec![entry("k1", "new"), entry("k2", "other")];
        let forgetting = Forgetting { name: "k1", state_id: "old", credentials: &credentials };
        forget_in(crate::module_state::ModuleStateStore::open_to_delete(&spec), &forgetting).unwrap();

        let after = crate::module_state::ModuleStateStore::open(&spec).unwrap();
        assert!(after.entries_of("old").unwrap().is_empty());
        assert_eq!(after.entries_of("other").unwrap().len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_update_replaces_the_id_only_when_a_new_sign_in_or_a_missing_id_calls_for_a_fresh_one() {
        let kept = state_id_after(Some("old"), false);
        assert_eq!((kept.written, kept.replaced), (None, None));

        let signed_in = state_id_after(Some("old"), true);
        assert_eq!(signed_in.replaced.as_deref(), Some("old"));
        assert!(signed_in.written.is_some_and(|id| id != "old" && !id.is_empty()));

        for signed_in_again in [false, true] {
            let first = state_id_after(None, signed_in_again);
            assert_eq!(first.replaced, None);
            assert!(first.written.is_some_and(|id| !id.is_empty()));
        }
    }
}
