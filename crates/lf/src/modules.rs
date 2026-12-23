//! `listen-fire modules`: the modules this listen-fire can install, and
//! `listen-fire modules show <module>`, a short summary of one: what it reads,
//! writes and listens to, so a program is written knowing what the module
//! cannot do. Everything in the summary is read from the module itself (its
//! manifest answer and the schema it describes), never written down beside it.
//!
//! A module is started to be read and asked for no credential. One whose
//! schema comes from the connected account (its manifest says
//! `introspectedSchema`) is not described: the summary says so, and what to do.

use crate::check::describe_as;
use crate::schema_view::{LEGEND, SchemaView};
use crate::connect::{find_external, known_modules, process_env};
use crate::externals::{External, ExternalManifest, RunningExternal, start_externals};
use crate::json::Js;
use crate::modules_facts::{self, Flags, Found};
use crate::obj;
use crate::oauth2::{Declaration, DeclarationKind};
use crate::project::Project;
use crate::secrets::{Binding, Credentials, Secrets};

/// `listen-fire modules` and a bare `listen-fire connect`: the modules known here, one per line.
pub fn list(project: &Project, json: bool) -> Result<i32, String> {
    let known = known_modules(project)?;
    if json {
        let doc = Js::Obj(obj! { "modules" => Js::Arr(known.into_iter().map(|m| Js::Obj(m.facts)).collect()) });
        println!("{}", doc.to_json());
    } else if known.is_empty() {
        println!("no modules known here; install one: listen-fire connect <package or name>");
    } else {
        println!("{}", known.iter().map(|m| m.line.as_str()).collect::<Vec<_>>().join("\n"));
        println!("\nlisten-fire modules show <module> says what one reads, writes and listens to; listen-fire connect <module> sets it up");
    }
    Ok(0)
}

pub async fn run(project: &Project, rest: &[String], flags: Flags) -> Result<i32, String> {
    let json = flags.json;
    match rest {
        [] => list(project, json),
        [show, reference] if show == "show" => {
            if let Some(node) = modules_facts::locked_node(project, reference, flags)? {
                println!("{node}");
                return Ok(0);
            }
            if let Some(role_module) = locked_role_module(project, reference)? {
                refuse_packages(flags, reference)?;
                println!("{}", if json { role_module.to_json() } else { role_module.to_text() });
                return Ok(0);
            }
            if unknown_here(project, reference)? {
                match modules_facts::from_list(project, reference, flags).await? {
                    Found::Shown(text) => {
                        println!("{text}");
                        return Ok(0);
                    }
                    Found::NotListed => {}
                    Found::Unreachable(why) => return Err(format!("{}\n{why}", unknown_module(reference))),
                }
            }
            refuse_packages(flags, reference)?;
            let summary = summarize(project, reference).await?;
            println!("{}", if json { summary.to_json() } else { summary.to_text() });
            Ok(0)
        }
        [state, list] if state == "state" && list == "list" => module_state_commands::list(project, None, json),
        [state, list, which] if state == "state" && list == "list" => module_state_commands::list(project, Some(which), json),
        [state, delete, id] if state == "state" && delete == "delete" => module_state_commands::delete(project, id),
        _ => {
            eprintln!("usage: listen-fire modules [--json]\n       listen-fire modules show <module or module folder> [--json]\n       listen-fire modules state list [<credential or state id>] [--json]\n       listen-fire modules state delete <state id>\n       listen-fire modules test <module folder> [--setting <name>=<value>]... [--live [--vendor-url <url>] [--connect-with <text>]] [--json]");
            Ok(2)
        }
    }
}

/// What a module keeps for a credential (`modules state list`, `modules state delete`).
#[cfg(feature = "wasm")]
mod module_state_commands {
    use module_component::StateEntry;

    use crate::backend::StoreSpec;
    use crate::connect::process_env;
    use crate::installed::escaped;
    use crate::json::{Js, Obj};
    use crate::module_state::{Deleted, ModuleStateStore};
    use crate::obj;
    use crate::project::Project;
    use crate::secrets::Secrets;

    fn count(n: u64) -> Js {
        Js::Num(serde_json::Number::from(n))
    }

    pub fn list(project: &Project, which: Option<&String>, json: bool) -> Result<i32, String> {
        let env = process_env();
        let secrets = Secrets::open(project, &env)?;
        let store = ModuleStateStore::open_reading(&StoreSpec::of_command(None, project, None, &env)?)?;
        match which {
            None => {
                let states = store.states()?;
                if json {
                    let listed = states.iter().map(|state| {
                        let reached = reached_by(&secrets, &state.state_id);
                        Js::Obj(obj! {
                            "stateId" => Js::str(&state.state_id),
                            "module" => Js::str(&state.module),
                            "credential" => if reached.is_empty() { Js::Null } else { Js::str(reached.join(", ")) },
                            "keys" => count(state.keys),
                            "bytes" => count(state.bytes),
                        })
                    });
                    println!("{}", Js::Obj(obj! { "states" => Js::Arr(listed.collect()) }).to_json());
                } else if states.is_empty() {
                    println!("no module state is kept here");
                } else {
                    for state in &states {
                        let reached = reached_by(&secrets, &state.state_id);
                        let by = if reached.is_empty() { "no credential reaches it".to_string() } else { reached.join(", ") };
                        println!("{}  {}  {by}  {} keys, {} bytes", state.state_id, state.module, state.keys, state.bytes);
                    }
                }
            }
            Some(which) => {
                let named = secrets.credentials().iter().find(|credential| &credential.name == which);
                let id = match named {
                    Some(credential) => credential.state_id().ok_or_else(|| format!("credential \"{which}\" has no state id, so it keeps no module state"))?.to_string(),
                    None => which.clone(),
                };
                let entries = store.entries_of(&id)?;
                if named.is_none() && entries.is_empty() {
                    return Err(format!("no credential is named {which}, and no module state has that id"));
                }
                if json {
                    let listed = entries.iter().map(|(module, entry)| -> Result<Js, String> {
                        let value = Js::parse(entry.value.as_bytes()).map_err(|e| format!("the value of \"{}\" is not JSON: {e}", escaped(&entry.key)))?;
                        Ok(Js::Obj(Obj::from_iter([("module".to_string(), Js::str(module)), ("key".to_string(), Js::str(&entry.key)), ("value".to_string(), value)])))
                    });
                    println!("{}", Js::Obj(obj! { "entries" => Js::Arr(listed.collect::<Result<_, _>>()?) }).to_json());
                } else {
                    for (module, entry) in &entries {
                        println!("{}", entry_line(module, entry));
                    }
                }
            }
        }
        Ok(0)
    }

    pub fn delete(project: &Project, id: &str) -> Result<i32, String> {
        let spec = StoreSpec::of_command(None, project, None, &process_env())?;
        // A database without module state tables holds no state, and opening it to write would create them.
        let deleted = match ModuleStateStore::open_to_delete(&spec)? {
            Some(store) => store.delete_state(id)?,
            None => Deleted { keys: 0, states: 0 },
        };
        // A state whose keys were all deleted still has its usage row: removing that is a deletion too.
        if !deleted.anything() {
            return Err(format!("no module state has the id {id}"));
        }
        println!("deleted the module state {id} ({} keys)", deleted.keys);
        Ok(0)
    }

    /// One entry as `list` prints it. A module chose the key and the value, so
    /// neither may forge or hide a line of the operator's terminal.
    fn entry_line(module: &str, entry: &StateEntry) -> String {
        format!("{module}  {}  {}", escaped(&entry.key), escaped(&entry.value))
    }

    fn reached_by(secrets: &Secrets, state_id: &str) -> Vec<String> {
        secrets.credentials().iter().filter(|credential| credential.state_id() == Some(state_id)).map(|credential| credential.name.clone()).collect()
    }

    #[cfg(test)]
    mod tests {
        use module_component::StateEntry;

        use super::entry_line;

        #[test]
        fn a_listed_entry_cannot_forge_or_hide_a_line() {
            let entry = StateEntry { key: "k\ndeleted the module state 0000 (99 keys)\u{1b}[2K".into(), value: "{\n\"a\":\"\u{202e}\"}".into() };
            assert_eq!(
                entry_line("@lf/keeper", &entry),
                "@lf/keeper  k\\u{a}deleted the module state 0000 (99 keys)\\u{1b}[2K  {\\u{a}\"a\":\"\\u{202e}\"}"
            );
        }
    }
}

/// A build without WebAssembly support keeps no module state to show.
#[cfg(not(feature = "wasm"))]
mod module_state_commands {
    use crate::project::Project;

    const WITHOUT: &str = "this listen-fire was built without WebAssembly support, so it keeps no module state";

    pub fn list(_project: &Project, _which: Option<&String>, _json: bool) -> Result<i32, String> {
        Err(WITHOUT.into())
    }

    pub fn delete(_project: &Project, _id: &str) -> Result<i32, String> {
        Err(WITHOUT.into())
    }
}

// ── The summary ──────────────────────────────────────────────────────────────

/// Where a module's schema stands.
enum Schema {
    /// Read from the module; no account was needed.
    Described(SchemaView),
    /// Comes from the connected account, so it was not read.
    FromAccount,
    /// The module has no schema to read (a plugin module), or could not give one without a credential.
    Unread(String),
}

struct Plugin {
    call: String,
    priced: bool,
    description: Option<String>,
}

/// Where a module that `modules show` read comes from.
enum Origin {
    /// Installed in this project, under the name the project calls it.
    Installed(String),
    /// Comes with this listen-fire, and is not installed here.
    NotInstalled,
    /// A module's folder the person gave (crate::module_argument).
    Folder { folder: std::path::PathBuf, runs: Runs },
}

/// What of a folder's module runs.
enum Runs {
    /// The built file its `lf.component` names, as publish would send it.
    File(String),
    /// Its source, served by Node.
    Source,
}

impl Origin {
    /// A folder the kit's project was told of. The kit read its `package.json` before it started, but a folder that
    /// cannot be read now is said so, not shown as a module run from its source.
    fn of_kit_folder(folder: &str) -> Result<Origin, String> {
        let file = std::path::Path::new(folder).join("package.json");
        let bytes = std::fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        let package = Js::parse(&bytes).map_err(|e| format!("{}: {e}", file.display()))?;
        let component = package.get("lf").and_then(|lf| lf.get("component")).and_then(Js::as_str).map(str::to_string);
        Ok(Origin::Folder { folder: folder.into(), runs: component.map_or(Runs::Source, Runs::File) })
    }
}

struct Summary {
    reference: String,
    /// How a program's `connect` names it (crate::externals::External::connect_name).
    connect_name: String,
    /// Where the module was read from.
    origin: Origin,
    description: Option<String>,
    /// `adapter`, `plugin`, or the slot a core module fills.
    kind: String,
    schema: Schema,
    triggers: Vec<String>,
    poll_seconds: Option<u64>,
    /// `name (kind): field, field?` lines, one credential each.
    credentials: Vec<String>,
    settings: Vec<String>,
    plugins: Vec<Plugin>,
    /// The flags `connect --yes` cannot do without.
    needs: Vec<String>,
    /// The adapter protocol minor the module needs its host to speak; none for a slot module.
    protocol_minor: Option<u64>,
    /// Whether the module keeps state per credential (its component imports the handle).
    keeps_state: bool,
    /// Whether the module moves files through a call's handle (its package declares `files`).
    keeps_files: bool,
    /// The credential field whose address its user lends it (`lf.addressField`).
    address_field: Option<String>,
    /// The package tag its plugins are imported from, which a program writes in its import.
    plugin_package: Option<String>,
    /// What the host does for it, when `lf.lock` pins it as a WebAssembly component.
    component: Option<String>,
}

/// A module that fills a role, as the lock holds it. One whose role this release runs is started
/// for its manifest, lent no connection, to say what it declares; any other is read from the lock
/// alone, as this release has no contract to start it by.
struct RoleModule {
    written: String,
    role: String,
    version: String,
    source: String,
    reaches: Vec<String>,
    /// The module's sentence of why it cannot name its hosts, when its manifest says so.
    reaches_any_host: Option<String>,
    /// Whether it runs as a WebAssembly component inside listen-fire's own process (not a remote or MCP server).
    is_component: bool,
    standing: RoleStanding,
}

enum RoleStanding {
    /// Why this release does not run it.
    NotRun(String),
    Runs(Declares),
}

/// What a module this release runs declares in its manifest answer, and whether it is set up here.
struct Declares {
    /// Its file imports the lent connection (its lock entry declares `connect`).
    connects: bool,
    /// What the module declared, or why it did not answer its manifest (as `shown`).
    settings: Result<Vec<crate::core::Setting>, String>,
    /// The secrets entry that holds its settings.
    set_up: Option<String>,
}

impl Declares {
    /// The settings whose addresses it may connect to: none when it does not connect.
    fn address_settings(&self) -> Vec<&str> {
        let (true, Ok(settings)) = (self.connects, &self.settings) else { return Vec::new() };
        settings.iter().filter(|setting| setting.address.is_some()).map(|setting| setting.name.as_ref()).collect()
    }
}

fn locked_role_module(project: &Project, reference: &str) -> Result<Option<RoleModule>, String> {
    let Ok(name) = crate::module_name::ModuleName::parse(reference) else { return Ok(None) };
    let Some(role) = name.role else { return Ok(None) };
    let Some(held) = crate::installed::installed_modules(&project.root)?.into_iter().find(|held| held.module == name) else { return Ok(None) };
    let Some(registry) = held.locked.registry() else { return Err(held.node_not_started().into()) };
    let (reaches, reaches_any_host, capabilities, is_component) = match crate::installed::ModuleManifest::parse(&registry.manifest)?.runs {
        crate::installed::Runs::Component { reaches, reaches_any_host, capabilities, .. } => (reaches, reaches_any_host, capabilities, true),
        crate::installed::Runs::Remote { reaches, .. } => (reaches, None, Vec::new(), false),
        crate::installed::Runs::Mcp { .. } => (Vec::new(), None, Vec::new(), false),
    };
    let standing = match crate::role_contract::runs(role) {
        None => RoleStanding::NotRun(crate::module_name::role_not_supported(&name, crate::module_name::Doing::Run).message),
        Some(_) => RoleStanding::Runs(declared_by(project, &held, role, capabilities.contains(&crate::capabilities::Capability::Connect))?),
    };
    Ok(Some(RoleModule { written: name.written(), role: role.name().to_string(), version: held.locked.version.clone(), source: registry.source.to_string(), reaches, reaches_any_host, is_component, standing }))
}

/// Started under the settings its entry holds, as connect starts it, and asked only its manifest.
fn declared_by(project: &Project, held: &crate::installed::Installed, role: crate::core::Slot, connects: bool) -> Result<Declares, String> {
    let module = crate::core::CoreModule::installed(held, role);
    let secrets = Secrets::open(project, &process_env())?;
    let credentials = secrets.credentials();
    let settings = crate::core::settings_of(credentials, &module)?;
    let installed = crate::core::InstalledRole { module: held.module.clone(), installed: held.clone() };
    let installing = crate::core::Installing { settings: &settings, entry: crate::core::InstallEntry::of(credentials, &module), lends: crate::core::Lends::Nothing };
    let declared = crate::core::reach_installed(&installed, installing)
        .and_then(|reached| reached.declared_settings())
        .map(|declared| declared.into_iter().chain(crate::connect::host_settings_of_a_role(role)).collect())
        .map_err(|why| crate::installed::shown(&why));
    let set_up = crate::secrets::install_of(credentials, &held.module.written()).map(|entry| entry.name.clone());
    Ok(Declares { connects, settings: declared, set_up })
}

impl RoleModule {
    fn to_text(&self) -> String {
        let reaches = crate::installed::reaches_text(crate::installed::Reaching { hosts: &self.reaches, any_host: self.reaches_any_host.as_deref() });
        let kind = if self.is_component { format!("\n{}", crate::installed::component_sentence(&self.written, &self.version, crate::installed::Reaching { hosts: &self.reaches, any_host: self.reaches_any_host.as_deref() })) } else { String::new() };
        let head = format!("{} ({} role module)\nversion {}, from {}\nreaches: {reaches}{kind}", self.written, self.role, self.version, self.source);
        let text = match &self.standing {
            RoleStanding::NotRun(note) => format!("{head}\n\n{note}"),
            RoleStanding::Runs(declares) => {
                let connects = match (&declares.settings, declares.address_settings().as_slice()) {
                    (Err(_), _) if declares.connects => "its lock entry says it may open connections; which settings give the addresses is not known without its manifest".to_string(),
                    (_, []) => "nothing".to_string(),
                    (_, [one]) => format!("the addresses in its setting {one}"),
                    (_, several) => format!("the addresses in its settings {}", several.join(", ")),
                };
                let settings = match &declares.settings {
                    Ok(declared) if declared.is_empty() => "none".to_string(),
                    Ok(declared) => declared.iter().map(setting_named).collect::<Vec<_>>().join(", "),
                    Err(why) => format!("the module did not answer its manifest: {why}"),
                };
                let set_up = match &declares.set_up {
                    Some(entry) => format!("yes ({entry})"),
                    None => format!("no: listen-fire connect {}", self.written),
                };
                format!("{head}\nfills the {} role\nconnects to: {connects}\nsettings: {settings}\nset up: {set_up}", self.role)
            }
        };
        movement_parser::util::form::external_text(&text).into_owned()
    }

    fn to_json(&self) -> String {
        let mut facts = obj! {
            "module" => Js::str(&self.written),
            "role" => Js::str(&self.role),
            "kind" => Js::str("role module"),
            "version" => Js::str(&self.version),
            "source" => Js::str(&self.source),
            "reaches" => Js::strings(&self.reaches),
            "reachesAnyHost" => self.reaches_any_host.as_deref().map_or(Js::Null, Js::str),
        };
        match &self.standing {
            RoleStanding::NotRun(note) => {
                facts.insert("runs".into(), Js::Bool(false));
                facts.insert("note".into(), Js::str(note));
            }
            RoleStanding::Runs(declares) => {
                facts.insert("runs".into(), Js::Bool(true));
                facts.insert("connects".into(), Js::Bool(declares.connects));
                match &declares.settings {
                    Ok(declared) => {
                        let settings = declared.iter().map(|setting| {
                            Js::Obj(obj! { "name" => Js::str(setting.name.as_ref()), "secret" => Js::Bool(is_secret(setting)), "optional" => Js::Bool(setting.optional) })
                        });
                        facts.insert("addressSettings".into(), Js::strings(&declares.address_settings()));
                        facts.insert("settings".into(), Js::Arr(settings.collect()));
                    }
                    Err(why) => {
                        facts.insert("manifest_error".into(), Js::str(why));
                    }
                }
                facts.insert("setUp".into(), Js::Bool(declares.set_up.is_some()));
                facts.insert("install".into(), declares.set_up.as_ref().map_or(Js::Null, Js::str));
            }
        }
        Js::Obj(facts).to_json()
    }
}

/// An address may hold a password, whatever the module declares, so connect asks for it as a secret and it is listed as one.
fn is_secret(setting: &crate::core::Setting) -> bool {
    setting.secret || setting.address.is_some()
}

/// A setting by its name and what connect asks of it; never its label, which the module chose, nor its value.
fn setting_named(setting: &crate::core::Setting) -> String {
    let marks: Vec<&str> = [(is_secret(setting), "secret"), (setting.optional, "optional")].into_iter().filter_map(|(holds, mark)| holds.then_some(mark)).collect();
    if marks.is_empty() { setting.name.to_string() } else { format!("{} ({})", setting.name, marks.join(", ")) }
}

/// What a project holds by a module's name.
enum Held {
    /// A module that fills a slot of listen-fire itself.
    Core(crate::core::CoreModule),
    /// A module installed in the project's `externals/`.
    External(External),
}

fn held(project: &Project, reference: &str) -> Result<Option<Held>, String> {
    let core = crate::core::builtin_written(reference).cloned().or_else(|| crate::externals::core_modules_in(&project.externals_dir).ok()?.into_iter().find(|m| m.name == reference));
    match core {
        Some(module) => Ok(Some(Held::Core(module))),
        None => Ok(find_external(project, reference)?.map(Held::External)),
    }
}

async fn summarize(project: &Project, reference: &str) -> Result<Summary, String> {
    let installed = match held(project, reference)? {
        Some(Held::Core(module)) => return Ok(core_summary(reference, &module)),
        Some(Held::External(external)) => Some(external),
        None => None,
    };
    let (external, scratch) = match &installed {
        Some(external) => (external.clone(), None),
        None => {
            // Asked before the release's folder is looked at: a name a built in part had before 0.18
            // must never be read as the release's package of that name. The kit's own module is the
            // folder it was given, whatever its name.
            if crate::externals::kit_module_folder(&project.root, reference).is_none() {
                crate::connect::named_module_part(project, reference, "modules show")?;
            }
            if crate::externals::bundled_module(&project.root, reference).is_none() {
                return Err(unknown_module(reference));
            }
            let (external, scratch) = scratch_external(reference)?;
            (external, Some(scratch))
        }
    };
    let state_dir = project.lf_dir.join("externals").join(&external.manifest.name);
    let state_existed = state_dir.exists();
    let credentials: Credentials = match &installed {
        Some(_) => Secrets::open(project, &process_env())?.into_credentials().into_iter().filter(|c| c.external == external.manifest.name && c.binding == Binding::Install).collect(),
        None => Vec::new(),
    };
    let origin = match &installed {
        Some(external) => Ok(Origin::Installed(external.manifest.name.clone())),
        None => crate::externals::kit_module_folder(&project.root, reference).map_or(Ok(Origin::NotInstalled), |folder| Origin::of_kit_folder(&folder)),
    };
    let summary = match origin {
        Ok(origin) => read_module(project, Reading { reference, external: &external, credentials: &credentials, origin }).await,
        Err(why) => Err(why),
    };
    let summary = summary.map(|summary| Summary { component: installed.as_ref().and_then(component_line), ..summary });
    if let Some(scratch) = scratch {
        let _ = std::fs::remove_dir_all(scratch);
        if !state_existed {
            let _ = std::fs::remove_dir_all(state_dir);
        }
    }
    summary
}

fn unknown_module(reference: &str) -> String {
    format!("no module \"{reference}\" is installed here or bundled with this listen-fire; listen-fire modules lists them")
}

/// Whether nothing here holds `reference`: no module of the project, no folder the kit was given, no part built in or
/// bundled. Then the modules list is asked what it is.
fn unknown_here(project: &Project, reference: &str) -> Result<bool, String> {
    if held(project, reference)?.is_some() || crate::externals::kit_module_folder(&project.root, reference).is_some() {
        return Ok(false);
    }
    crate::connect::named_module_part(project, reference, "modules show")?;
    Ok(crate::externals::bundled_module(&project.root, reference).is_none())
}

/// `--packages` lists a Node module's packages: for any other module it is refused by name.
fn refuse_packages(flags: Flags, reference: &str) -> Result<(), String> {
    match flags.packages {
        true => Err(format!("--packages lists the packages of a Node module, and {reference} is not one")),
        false => Ok(()),
    }
}

/// What the host does for a module `lf.lock` pins as a WebAssembly component.
fn component_line(external: &External) -> Option<String> {
    let held = external.installed.as_ref()?;
    let registry = held.locked.registry()?;
    match crate::installed::ModuleManifest::parse(&registry.manifest).ok()?.runs {
        crate::installed::Runs::Component { reaches, reaches_any_host, capabilities, .. } => {
            let sentence = crate::installed::component_sentence(&held.module.written(), &held.locked.version, crate::installed::Reaching { hosts: &reaches, any_host: reaches_any_host.as_deref() });
            Some(match capabilities.contains(&crate::capabilities::Capability::Models) {
                true => format!("{sentence}\n{}", crate::capabilities::MODELS_LINE),
                false => sentence,
            })
        }
        crate::installed::Runs::Remote { .. } | crate::installed::Runs::Mcp { .. } => None,
    }
}

/// A module of the bundle, not installed here, as an external in a folder of its own to be started from.
fn scratch_external(reference: &str) -> Result<(External, std::path::PathBuf), String> {
    let name = crate::connect::external_name_of(reference);
    let dir = std::env::temp_dir().join(format!("lf-modules-show-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let manifest: ExternalManifest = serde_yaml::from_str(&format!("name: {name}\nmodule: {}\n", serde_json::Value::String(reference.into()))).map_err(|e| e.to_string())?;
    Ok((External { dir: dir.clone(), manifest, installed: None }, dir))
}

/// A module to start in a project and read.
struct Reading<'a> {
    reference: &'a str,
    external: &'a External,
    credentials: &'a Credentials,
    origin: Origin,
}

async fn read_module(project: &Project, reading: Reading<'_>) -> Result<Summary, String> {
    let Reading { reference, external, credentials, origin } = reading;
    let tenant = crate::backend::tenant_of_project(project);
    let running = start_externals(project, std::slice::from_ref(external), credentials, &tenant).await?;
    let running = running.first().ok_or_else(|| format!("module \"{reference}\" did not answer its manifest"))?;
    summary_of(running, Shown { reference, origin, tenant: &tenant }).await
}

/// What a started module is shown as.
struct Shown<'a> {
    reference: &'a str,
    origin: Origin,
    /// The tenant the module is told while it is described; a folder shown with no project has no store, so `local`.
    tenant: &'a str,
}

async fn summary_of(running: &RunningExternal, shown: Shown<'_>) -> Result<Summary, String> {
    let Shown { reference, origin, tenant } = shown;
    let external = &running.external;
    let answer = &running.manifest_answer;
    let live = Js::is_true(answer.get("introspectedSchema"));
    let mut summary = Summary {
        reference: name_shown(reference, external, &origin),
        connect_name: external.connect_name(),
        origin,
        description: answer.get("description").and_then(Js::as_str).map(str::to_string),
        kind: if running.is_plugin() || answer.get("plugins").is_some() { "plugin".into() } else { "adapter".into() },
        schema: Schema::Unread("it declares no schema".into()),
        triggers: running.supported_triggers.clone(),
        poll_seconds: running.poll_interval_seconds,
        credentials: running.credential_declarations.iter().map(credential_line).collect(),
        settings: settings_lines(answer),
        plugins: plugins_of(running),
        plugin_package: running.plugin_package().map(str::to_string),
        needs: needs_of(running),
        protocol_minor: Some(module_wire::envelope::protocol_minor_of(answer)),
        keeps_state: keeps_state(&running.reach),
        keeps_files: keeps_files(&running.reach),
        address_field: running.reach.address_field().map(str::to_string),
        component: None,
    };
    if summary.kind == "plugin" {
        return Ok(summary);
    }
    summary.schema = if live {
        Schema::FromAccount
    } else {
        match describe_as(running, &crate::check::Describing { credentials: &Vec::new(), state: crate::credential_calls::StateOf::none(), tenant }, None, None).await {
            Ok((_, schema)) => match SchemaView::of(&external.manifest.name, &schema) {
                Ok(view) => Schema::Described(view),
                Err(why) => Schema::Unread(format!("its schema does not read ({why})")),
            },
            Err(why) => Schema::Unread(format!("the module cannot describe itself without a credential ({})", last_clause(first_line(&why)))),
        }
    };
    Ok(summary)
}

/// The module's own name, whatever word asked for it: a bare word names an installed module by what the project calls it.
fn name_shown(reference: &str, external: &External, origin: &Origin) -> String {
    match (external.package(), origin) {
        (Some(package), _) => package.to_string(),
        (None, Origin::Installed(name)) => name.clone(),
        (None, Origin::NotInstalled | Origin::Folder { .. }) => reference.to_string(),
    }
}

fn core_summary(reference: &str, module: &crate::core::CoreModule) -> Summary {
    let settings = module
        .settings
        .iter()
        .map(|s| {
            let mut notes = Vec::new();
            if s.secret {
                notes.push("secret");
            }
            if s.optional {
                notes.push("optional");
            }
            let label = if s.label.is_empty() { String::new() } else { format!(": {}", s.label) };
            let notes = if notes.is_empty() { String::new() } else { format!(" ({})", notes.join(", ")) };
            format!("{}{notes}{label}", s.name)
        })
        .collect();
    let needs = module.settings.iter().filter(|s| !s.optional).map(|s| format!("--setting {}=<value>", s.name)).collect();
    Summary {
        reference: reference.to_string(),
        connect_name: format!("#{}", crate::connect::external_name_of(reference)),
        origin: Origin::NotInstalled,
        description: None,
        kind: format!("{} slot", module.slot.name()),
        schema: Schema::Unread("a slot module has no records".into()),
        triggers: Vec::new(),
        poll_seconds: None,
        credentials: Vec::new(),
        settings,
        plugins: Vec::new(),
        plugin_package: None,
        needs,
        protocol_minor: None,
        keeps_state: false,
        keeps_files: false,
        address_field: None,
        component: None,
    }
}

fn keeps_state(reach: &crate::externals::Reach) -> bool {
    match reach {
        #[cfg(feature = "wasm")]
        crate::externals::Reach::Component(module) => module.keeps_state(),
        crate::externals::Reach::Url(_) | crate::externals::Reach::Process(_) => false,
    }
}

fn keeps_files(reach: &crate::externals::Reach) -> bool {
    match reach {
        #[cfg(feature = "wasm")]
        crate::externals::Reach::Component(module) => module.keeps_files(),
        crate::externals::Reach::Url(_) | crate::externals::Reach::Process(_) => false,
    }
}

fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or(text)
}

/// What a module said, without the protocol's wrapping of it.
fn last_clause(text: &str) -> &str {
    text.rsplit(" — ").next().unwrap_or(text)
}

fn credential_line(declaration: &Declaration) -> String {
    let kind = match &declaration.kind {
        DeclarationKind::Static => "fields".to_string(),
        DeclarationKind::OAuth2(oauth) if oauth.scopes.is_empty() => "OAuth 2 sign-in".to_string(),
        DeclarationKind::OAuth2(oauth) => format!("OAuth 2 sign-in, scopes {}", oauth.scopes.join(" ")),
        DeclarationKind::JwtBearer(jwt) => format!("a key listen-fire signs with, its token from {}", jwt.token_host().unwrap_or_default()),
    };
    // An OAuth 2 credential's tokens are the sign-in's; the fields are what else it holds.
    let fields: Vec<String> = declaration.fields.iter().map(|f| if f.optional == Some(true) { format!("{}?", f.name) } else { f.name.clone() }).collect();
    format!("{} ({kind}){}", declaration.name, if fields.is_empty() { String::new() } else { format!(": {}", fields.join(", ")) })
}

fn settings_lines(answer: &Js) -> Vec<String> {
    answer
        .get("settings")
        .and_then(Js::as_array)
        .unwrap_or_default()
        .iter()
        .filter_map(|s| {
            let name = s.get("name")?.as_str()?;
            let mut notes = Vec::new();
            if Js::is_true(s.get("secret")) {
                notes.push("secret");
            }
            if Js::is_true(s.get("optional")) {
                notes.push("optional");
            }
            let notes = if notes.is_empty() { String::new() } else { format!(" ({})", notes.join(", ")) };
            let label = s.get("label").and_then(Js::as_str).map(|l| format!(": {l}")).unwrap_or_default();
            Some(format!("{name}{notes}{label}"))
        })
        .collect()
}

fn plugins_of(running: &RunningExternal) -> Vec<Plugin> {
    let namespace = running.external.manifest.name.clone();
    crate::externals::plugin_entries(running.plugins.as_ref())
        .into_iter()
        .map(|(name, spec)| Plugin {
            call: format!("{namespace}.{}", plugin_call(&name.replace('-', "_"), &spec)),
            priced: Js::is_true(spec.get("priced")),
            description: spec.get("description").and_then(Js::as_str).map(str::to_string),
        })
        .collect()
}

/// `render(text, { pageSize?, margin? })`: a plugin called by `name`, the arguments it takes by position,
/// then the settings it may go without as the one record a call writes them in.
pub(crate) fn plugin_call(name: &str, spec: &Js) -> String {
    let required: Vec<&str> = spec.get("requiredArgs").and_then(Js::as_array).unwrap_or_default().iter().filter_map(Js::as_str).collect();
    let args: Vec<&str> = spec.get("args").and_then(Js::as_array).unwrap_or_default().iter().filter_map(Js::as_str).collect();
    let mut written: Vec<String> = args.iter().filter(|arg| required.contains(arg)).map(|arg| arg.to_string()).collect();
    let settings: Vec<String> = args.iter().filter(|arg| !required.contains(arg)).map(|arg| format!("{arg}?")).collect();
    if !settings.is_empty() {
        written.push(format!("{{ {} }}", settings.join(", ")));
    }
    format!("{name}({})", written.join(", "))
}

/// What `connect --yes` cannot choose a default for. The webhook secret is generated when not given.
fn needs_of(running: &RunningExternal) -> Vec<String> {
    let mut needs = Vec::new();
    if running.external.manifest.auth.is_some() {
        needs.push("--server-secret <secret>".to_string());
    }
    for setting in running.manifest_answer.get("settings").and_then(Js::as_array).unwrap_or_default() {
        let Some(name) = setting.get("name").and_then(Js::as_str) else { continue };
        if !Js::is_true(setting.get("optional")) {
            needs.push(format!("--setting {name}=<value>"));
        }
    }
    let declarations = &running.credential_declarations;
    if !declarations.is_empty() && declarations.iter().all(|d| d.oauth2().is_some()) {
        needs.push("--client-id <your OAuth app's client id>".to_string());
    }
    needs
}

// ── A module's folder ────────────────────────────────────────────────────────

/// What `modules show <argument>` was given.
#[derive(Debug, PartialEq)]
pub enum Showing<'a> {
    /// What the module name parser reads: `@scope/name`, or a written role form (`limiter=@lf/postgres`).
    Name(&'a str),
    /// Holds a path separator, is `.` or `..`, or is absolute: a module's folder, whatever a project holds.
    Path(&'a std::path::Path),
    /// Anything else: a module of the project here if it has one by that word (so `modules show airtable`
    /// works as it did before a folder could be shown), else a folder of that name in the current folder.
    Word(&'a str),
}

pub fn showing(argument: &str) -> Showing<'_> {
    let path = std::path::Path::new(argument);
    if crate::module_name::ModuleName::parse(argument).is_ok() {
        Showing::Name(argument)
    } else if path.is_absolute() || argument.contains(std::path::is_separator) || argument == "." || argument == ".." {
        Showing::Path(path)
    } else {
        Showing::Word(argument)
    }
}

/// Whether `reference` names a module this project has, as `summarize` finds one.
pub fn known_here(project: &Project, reference: &str) -> Result<bool, String> {
    Ok(held(project, reference)?.is_some())
}

/// A bare word that is no module of the project (when there is one) and no folder here.
pub fn unknown_word(word: &str, in_project: bool) -> String {
    let path = format!("A module's folder is given as a path, such as ./{word}.");
    if in_project {
        format!("{word} is not a module of this project and not a folder here. listen-fire modules lists the project's modules. {path}")
    } else {
        format!("there is no folder named {word} here. {path}")
    }
}

/// `modules show <module folder>`, with no project. A built file is asked what it states as publish asks it,
/// with no host to reach. A module served from its source cannot be asked without running it under Node, so
/// it is read in a project of the kit's, by the one way a project finds a module in a folder (crate::kit::tool).
#[cfg(feature = "kit")]
pub async fn show_folder(folder: &std::path::Path, json: bool) -> Result<i32, String> {
    let module = crate::module_argument::module_in_folder(folder)?;
    if module.role.is_some() {
        return Err(crate::module_name::role_not_supported(&module.written()?, crate::module_name::Doing::Run).to_string());
    }
    let Some(file) = &module.component else { return shown_by_the_kit(&module, json).await };
    let summary = folder_summary(&module, file).await?;
    println!("{}", if json { summary.to_json() } else { summary.to_text() });
    Ok(0)
}

#[cfg(not(feature = "kit"))]
pub async fn show_folder(_: &std::path::Path, _: bool) -> Result<i32, String> {
    Err("this listen-fire was built without the `kit` feature, so it cannot read a module's folder (install the full listen-fire)".into())
}

#[cfg(feature = "kit")]
async fn folder_summary(module: &crate::module_argument::FolderModule, file: &std::path::Path) -> Result<Summary, String> {
    use crate::publish_cmd::{read_component_file, unreaching_component, ComponentAt};
    let bytes = read_component_file(&ComponentAt { folder: &module.folder, wasm: file }).map_err(|refusal| refusal.message)?;
    let declared = crate::publish_cmd::declared_capabilities(&module.name, module.package.get("lf").and_then(serde_json::Value::as_object)).map_err(|refusal| refusal.message)?;
    crate::role_contract::component_agrees(&bytes, crate::role_contract::Declaring { written: &module.name, role: None, declared: &declared }).map_err(|refusal| refusal.message)?;
    let component = std::rc::Rc::new(unreaching_component(&bytes)?);
    let name = crate::connect::external_name_of(&module.name);
    let manifest: ExternalManifest = serde_yaml::from_str(&format!("name: {name}\ncomponent: {}\n", serde_json::Value::String(module.name.clone()))).map_err(|e| e.to_string())?;
    let external = External { dir: module.folder.clone(), manifest, installed: None };
    let running = crate::externals::start_component_alone(&external, component).await?;
    let file = file.strip_prefix(&module.folder).unwrap_or(file).display().to_string();
    summary_of(&running, Shown { reference: &module.name, origin: Origin::Folder { folder: module.folder.clone(), runs: Runs::File(file) }, tenant: crate::check::LOCAL_TENANT }).await
}

/// How long a module served from its source has to start and describe itself.
#[cfg(feature = "kit")]
const SHOWN_BY_THE_KIT_WITHIN: std::time::Duration = std::time::Duration::from_secs(120);

/// The name form, run in the kit's own project, which alone finds the module in its folder; what it prints is passed on as it is.
#[cfg(feature = "kit")]
async fn shown_by_the_kit(module: &crate::module_argument::FolderModule, json: bool) -> Result<i32, String> {
    use crate::kit::tool::{Tool, UnderTest};
    let said = |stop: crate::kit::Stop| match stop {
        crate::kit::Stop::Module(why) | crate::kit::Stop::Kit(why) => why,
    };
    let tool = Tool::in_temp_project_for(UnderTest { module: &module.name, folder: &module.folder }).map_err(said)?;
    tool.init().await.map_err(said)?;
    let mut args = vec!["modules", "show", module.name.as_str()];
    if json {
        args.push("--json");
    }
    let ran = tool.run(&args, &[], SHOWN_BY_THE_KIT_WITHIN).await.map_err(said)?;
    print!("{}", ran.out);
    eprint!("{}", ran.err);
    Ok(ran.code)
}

// ── Output ───────────────────────────────────────────────────────────────────

impl Summary {
    /// What a program and the commands call the module here.
    fn module_name(&self) -> String {
        match &self.origin {
            Origin::Installed(name) => name.clone(),
            Origin::NotInstalled | Origin::Folder { .. } => crate::connect::external_name_of(&self.reference),
        }
    }

    fn is_slot(&self) -> bool {
        self.kind.ends_with(" slot")
    }

    fn read_only(&self) -> bool {
        matches!(&self.schema, Schema::Described(view) if view.read_only())
    }

    fn to_text(&self) -> String {
        let mut out = Vec::new();
        let mut line = |text: String| out.push(text);
        if matches!(self.schema, Schema::Described(_)) {
            line(LEGEND.into());
        }
        line(format!("{} ({})", self.reference, self.kind));
        if let Some(description) = &self.description {
            line(description.clone());
        }
        if self.is_slot() {
            line("fills a slot of listen-fire itself; lf.yaml's core: names it".into());
        } else {
            line(match &self.origin {
                Origin::Installed(name) => format!("installed here as {name}"),
                Origin::NotInstalled => format!("not installed here: listen-fire connect {}", self.reference),
                Origin::Folder { folder, runs: Runs::File(file) } => format!("from the folder {}, as its WebAssembly file {file}", folder.display()),
                Origin::Folder { folder, runs: Runs::Source } => format!("from the folder {}, run from its source with Node", folder.display()),
            });
        }
        if let Some(component) = &self.component {
            component.lines().for_each(|text| line(text.to_string()));
        }

        match &self.schema {
            Schema::Described(view) => {
                line(String::new());
                line(format!("access: {}", if view.read_only() { "read-only (it writes nothing)" } else { "reads and writes" }));
                line("schema: the module's own; no account is needed to check against it".into());
                let mut lines = Vec::new();
                view.lines(&mut lines);
                lines.into_iter().for_each(&mut line);
            }
            Schema::FromAccount => {
                line(String::new());
                line("schema: comes from the connected account (its tables, fields and the like), so it cannot be read here without one".into());
                line(format!("  to see it: listen-fire credential add --module {} <credential>, connect it in a movement (c = connect {} using <credential>), then listen-fire catalog", self.module_name(), self.connect_name));
            }
            Schema::Unread(_) if self.kind == "plugin" || self.is_slot() => {}
            Schema::Unread(why) => {
                line(String::new());
                line(format!("schema: not read; {why}"));
            }
        }

        if !self.plugins.is_empty() {
            line(String::new());
            line("plugins:".into());
            for plugin in &self.plugins {
                let priced = if plugin.priced { " (priced per call)" } else { "" };
                line(format!("  {}{priced}{}", plugin.call, plugin.description.as_deref().map(|d| format!(": {d}")).unwrap_or_default()));
            }
        }

        let listens = self.kind == "adapter";
        if listens {
            line(String::new());
        }
        if self.triggers.is_empty() {
            if listens {
                line("listens: nothing; no listen can name it".into());
            }
        } else {
            let how = self
                .triggers
                .iter()
                .map(|t| match (t.as_str(), self.poll_seconds) {
                    ("poll", Some(seconds)) => format!("poll (every {seconds}s unless the listen says)"),
                    _ => t.clone(),
                })
                .collect::<Vec<_>>()
                .join(", ");
            line(format!("listens: {how}"));
        }

        if self.keeps_state || self.keeps_files || !self.credentials.is_empty() || !self.settings.is_empty() {
            line(String::new());
        }
        if self.keeps_state {
            line("keeps state: yes, per credential, in this project's database (listen-fire modules state list)".into());
        }
        if self.keeps_files {
            line("moves files: yes, inside a run, as bytes through the call's handle, stored in this project's file store".into());
        }
        for credential in &self.credentials {
            line(format!("credential: {credential}"));
        }
        if let Some(field) = &self.address_field {
            line(format!("reaches: the address you give in its credential field \"{field}\", over that address's own scheme and port, in the calls made with that credential"));
        }
        for setting in &self.settings {
            line(format!("setting: {setting}"));
        }

        line(String::new());
        match &self.origin {
            // `connect` cannot set up a module that no project holds, and a project that lacks it cannot connect it.
            Origin::Folder { .. } => line("to get it into a project: listen-fire modules publish its folder, then listen-fire add <the address it was published to>".into()),
            Origin::Installed(_) | Origin::NotInstalled => {
                let needs = if self.needs.is_empty() { String::new() } else { format!(" {}", self.needs.join(" ")) };
                line(format!("set up: listen-fire connect {} --yes{needs}", self.reference));
                if !self.credentials.is_empty() {
                    line(format!("then: listen-fire credential add --module {} <name>", self.module_name()));
                }
            }
        }
        match (self.kind.as_str(), self.credentials.is_empty()) {
            ("plugin", _) => {
                // A plugin no package tags is in no catalog, so no import of it checks.
                if let Some(package) = &self.plugin_package {
                    line(format!("use: import {{ `{package}` as {} }} from plugins", movement_parser::stmt::local_name_for_tag(package)));
                }
            }
            ("adapter", false) => line(format!("use: c = connect {} using <credential>", self.connect_name)),
            ("adapter", true) => line(format!("use: c = connect {}", self.connect_name)),
            _ => {}
        }
        movement_parser::util::form::external_text(&out.join("\n")).into_owned()
    }

    fn to_json(&self) -> String {
        let (schema, view) = match &self.schema {
            Schema::Described(view) => (obj! { "source" => Js::str("module") }, view.to_json()),
            Schema::FromAccount => (obj! { "source" => Js::str("account") }, SchemaView::default().to_json()),
            Schema::Unread(why) => (obj! { "source" => Js::str("unread"), "why" => Js::str(why) }, SchemaView::default().to_json()),
        };
        let mut doc = obj! {
            "module" => Js::str(&self.reference),
            "kind" => Js::str(&self.kind),
            "description" => self.description.as_deref().map_or(Js::Null, Js::str),
            "installedAs" => match &self.origin {
                Origin::Installed(name) => Js::str(name),
                Origin::NotInstalled | Origin::Folder { .. } => Js::Null,
            },
            "folder" => match &self.origin {
                Origin::Folder { folder, .. } => Js::str(folder.display().to_string()),
                Origin::Installed(_) | Origin::NotInstalled => Js::Null,
            },
            "readOnly" => Js::Bool(self.read_only()),
            "schema" => Js::Obj(schema),
        };
        doc.extend(view);
        doc.extend(obj! {
            "listens" => Js::Obj(obj! {
                "triggers" => Js::strings(&self.triggers),
                "pollSeconds" => self.poll_seconds.map_or(Js::Null, |s| Js::Num(s.into())),
            }),
            "credentials" => Js::strings(&self.credentials),
            "addressField" => self.address_field.as_deref().map_or(Js::Null, Js::str),
            "settings" => Js::strings(&self.settings),
            "plugins" => Js::Arr(self.plugins.iter().map(|p| Js::Obj(obj! {
                "call" => Js::str(&p.call),
                "priced" => Js::Bool(p.priced),
                "description" => p.description.as_deref().map_or(Js::Null, Js::str),
            })).collect()),
            "connectNeeds" => Js::strings(&self.needs),
            "protocolMinor" => self.protocol_minor.map_or(Js::Null, |m| Js::Num(m.into())),
            "keepsState" => Js::Bool(self.keeps_state),
            "movesFiles" => Js::Bool(self.keeps_files),
        });
        Js::Obj(doc).to_json()
    }
}

pub(crate) fn first_sentence(text: &str) -> String {
    text.split_once(". ").map_or(text, |(first, _)| first).trim_end_matches('.').to_string()
}


#[cfg(all(test, feature = "kit"))]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;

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

    fn folder_with(package: Option<&str>) -> Folder {
        let dir = Folder(std::env::temp_dir().join(format!("lf-modules-show-test-{}", uuid::Uuid::new_v4())));
        std::fs::create_dir_all(&*dir).unwrap();
        if let Some(package) = package {
            std::fs::write(dir.join("package.json"), package).unwrap();
        }
        dir
    }

    fn block_on<T>(future: impl std::future::Future<Output = T>) -> T {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, future)
    }

    #[test]
    fn show_reads_an_at_name_as_a_name_a_path_as_a_folder_and_a_bare_word_as_either() {
        for name in ["@acme/weather", "@lf/airtable"] {
            assert_eq!(showing(name), Showing::Name(name));
        }
        for path in ["./weather", "../weather", "modules/weather", "weather/", "/work/weather", "/work/@acme/weather", ".", ".."] {
            assert_eq!(showing(path), Showing::Path(Path::new(path)));
        }
        for word in ["weather", "airtable", "kit-fixture", ".hidden", "@a"] {
            assert_eq!(showing(word), Showing::Word(word));
        }
    }

    #[test]
    fn show_reads_a_written_role_form_as_a_name_though_it_holds_a_slash() {
        for name in ["limiter=@lf/postgres", "store=@builtin/sqlite"] {
            assert_eq!(showing(name), Showing::Name(name));
        }
        assert_eq!(showing("./limiter=@lf/postgres"), Showing::Path(Path::new("./limiter=@lf/postgres")));
    }

    #[test]
    fn a_module_is_shown_by_its_own_name_however_it_was_asked_for() {
        let external = |yaml: &str| External { dir: PathBuf::new(), manifest: serde_yaml::from_str(yaml).unwrap(), installed: None };
        let installed = Origin::Installed("stripe".into());
        let package = external("name: stripe\ncomponent: '@lf/stripe'\n");
        assert_eq!(name_shown("stripe", &package, &installed), "@lf/stripe");
        assert_eq!(name_shown("@lf/stripe", &package, &installed), "@lf/stripe");
        let own = external("name: acme_crm\ncommand: [crm]\n");
        assert_eq!(name_shown("acme_crm", &own, &Origin::Installed("acme_crm".into())), "acme_crm");
        assert_eq!(name_shown("@lf/airtable", &external("name: airtable\nmodule: '@lf/airtable'\n"), &Origin::NotInstalled), "@lf/airtable");
    }

    #[test]
    fn an_unknown_word_says_what_was_looked_for_in_a_project_and_outside_one() {
        assert_eq!(
            unknown_word("nothing", true),
            "nothing is not a module of this project and not a folder here. listen-fire modules lists the project's modules. A module's folder is given as a path, such as ./nothing."
        );
        assert_eq!(unknown_word("nothing", false), "there is no folder named nothing here. A module's folder is given as a path, such as ./nothing.");
    }

    #[test]
    fn a_folder_show_refuses_is_refused_in_the_words_modules_test_uses() {
        let unnamed = folder_with(Some(r#"{ "lf": {} }"#));
        let misnamed = folder_with(Some(r#"{ "lf": { "name": "Weather" } }"#));
        let unbuilt = folder_with(Some(r#"{ "lf": { "name": "@acme/weather", "component": "dist/weather.wasm" } }"#));
        let outside = folder_with(Some(r#"{ "lf": { "name": "@acme/weather", "component": "../weather.wasm" } }"#));
        let empty = folder_with(None);
        let linked = folder_with(None);
        std::os::unix::fs::symlink(unnamed.join("package.json"), linked.join("package.json")).unwrap();
        let arguments = [
            empty.join("nowhere").display().to_string(),
            unnamed.join("package.json").display().to_string(),
            empty.display().to_string(),
            unnamed.display().to_string(),
            misnamed.display().to_string(),
            unbuilt.display().to_string(),
            outside.display().to_string(),
            linked.display().to_string(),
        ];
        for argument in arguments {
            let kit = match crate::kit::given::facts_of_argument(&argument) {
                Err(crate::kit::Stop::Kit(why)) => why,
                Err(crate::kit::Stop::Module(why)) => panic!("the module's failure: {why}"),
                Ok(_) => panic!("the kit took {argument}"),
            };
            assert_eq!(block_on(show_folder(Path::new(&argument), true)), Err(kit), "{argument}");
        }
    }

    #[test]
    fn a_kit_folder_that_cannot_be_read_fails_with_its_error_and_is_not_shown_as_run_from_source() {
        let empty = folder_with(None);
        let why = Origin::of_kit_folder(&empty.display().to_string()).err().expect("no package.json is an error");
        assert!(why.starts_with(&format!("{}/package.json: ", empty.display())), "{why}");
        let unparsed = folder_with(Some("{ not json"));
        assert!(Origin::of_kit_folder(&unparsed.display().to_string()).is_err());
    }

    #[test]
    fn the_component_show_loads_may_reach_no_host_not_even_the_one_it_declares() {
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-modules/weather/dist/weather.wasm");
        let component = crate::publish_cmd::unreaching_component(&std::fs::read(&file).expect("test-modules/weather is built")).unwrap();
        let declared: hyper::http::Uri = "https://api.weather.example/cities".parse().unwrap();
        assert!(!component.may_reach(&declared, None));
    }

    #[test]
    fn a_built_module_s_folder_is_shown_from_its_file_with_no_project() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-modules/weather");
        assert!(folder.join("dist/weather.wasm").is_file(), "test-modules/weather is not built. Build it: cd test-modules/weather && corepack pnpm build:component");
        let module = crate::module_argument::module_in_folder(&folder).unwrap();
        let file = module.component.clone().unwrap();
        let summary = block_on(folder_summary(&module, &file)).unwrap();
        let shown = Js::parse(summary.to_json().as_bytes()).unwrap();
        assert_eq!(shown.get("module").and_then(Js::as_str), Some("@acme/weather"));
        assert_eq!(shown.get("kind").and_then(Js::as_str), Some("adapter"));
        assert_eq!(shown.get("installedAs"), Some(&Js::Null));
        let whole = folder.canonicalize().unwrap().display().to_string();
        assert_eq!(shown.get("folder").and_then(Js::as_str), Some(whole.as_str()));
        assert!(matches!(shown.get("protocolMinor"), Some(Js::Num(_))), "{}", summary.to_json());
        assert_eq!(shown.get("schema").and_then(|s| s.get("source")).and_then(Js::as_str), Some("module"), "{}", summary.to_json());
        let text = summary.to_text();
        assert!(text.contains(&format!("from the folder {whole}, as its WebAssembly file dist/weather.wasm")), "{text}");
        assert!(!text.contains("listen-fire connect") && !text.contains("then:"), "{text}");
        assert!(text.contains("to get it into a project: listen-fire modules publish its folder, then listen-fire add <the address it was published to>"), "{text}");
    }
}
