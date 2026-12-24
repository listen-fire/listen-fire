//! Starting a Node module that `add`, `install` or `update` placed in `lf-modules/<name>/`, to fill a role. The person
//! agrees to a Node module only when it is installed, and nothing in a project folder can show that this person
//! agreed on this machine: a cloned project can carry a ready made folder and a matching `lf.lock`. So a checked
//! install also writes a record outside the project, and a start requires that record to name what `lf.lock` pins.
//! The start reads the install entry the package ships (`lf-external.yaml`) as the settings file of a process module,
//! and runs it with the `node` on the path, as a hand written settings file's process is run. The files npm placed
//! are not hashed again before a start: only npm's own record of the tree is read.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::core::{CoreModule, Fills, ProcessModule, Setting, Slot};
use crate::installed::{folder_chain, refuse_links, shown, Installed, Pin, Refusal, LOCK_FILE, MODULES_DIR};
use crate::module_name::ModuleName;
use crate::node_module::{on_path, version_of, NodePin};

/// The folder of this machine's install records, in place of the user's own state folder: a machine where the
/// install ran as another user (an image build) points the user that runs it at the records the build wrote.
pub const RECORDS_DIR_ENV: &str = "LF_INSTALL_RECORDS_DIR";

/// npm's record of the tree it placed, inside the module's folder.
const PLACED_RECORD: &str = "node_modules/.package-lock.json";

/// listen-fire's own file at the top of the module's folder: the value this machine's install wrote there and into its
/// record. It is written after every check of the install passed, so npm never runs where it is and the install's
/// check that nothing stray sits beside `node_modules` never sees it.
pub const INSTALL_VALUE_FILE: &str = ".lf-install";

/// What one checked install of a Node module on this machine was: where, which module in which role, and the
/// package, version and integrity it placed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Record {
    project: String,
    module: String,
    role: Option<String>,
    package: String,
    version: String,
    integrity: String,
    /// The value written into `INSTALL_VALUE_FILE` of the folder this install placed; never printed.
    install: String,
}

/// The folder of this machine's install records, and whether the operator named it (`LF_INSTALL_RECORDS_DIR`).
#[derive(Debug, Clone, PartialEq)]
pub struct Records {
    dir: PathBuf,
    /// At the user's own place the records are written with the user's rights only; in a folder the operator named
    /// they keep the read bits the process's umask gives, so a build that installs as one user can leave records
    /// another user reads, and never a write bit for group or others. A start refuses a record or its folder that
    /// has one of those write bits, wherever it is (the mode is read, not the owner).
    named: bool,
}

/// `LF_INSTALL_RECORDS_DIR` (a full path), else listen-fire's folder in the user's state folder:
/// `$XDG_STATE_HOME/listen-fire`, else `~/Library/Application Support/listen-fire` on macOS and
/// `~/.local/state/listen-fire` elsewhere, with the records in `node-installs/` inside it. Not the cache folder: a
/// cache may be emptied by anything, and a record is not rebuilt.
pub fn records_dir() -> Result<Records, String> {
    let var = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from);
    if let Some(dir) = var(RECORDS_DIR_ENV) {
        // A relative folder would be read against wherever the command runs, often a project that could ship one.
        return match dir.is_absolute() {
            true => Ok(Records { dir, named: true }),
            false => Err(format!("{RECORDS_DIR_ENV} is {}, which is not a full path", shown(&dir.display().to_string()))),
        };
    }
    let unset = || format!("no folder is set to keep install records in ({RECORDS_DIR_ENV}, XDG_STATE_HOME and HOME are all unset)");
    // A unit test never reads or writes a record in the user's own folders.
    if cfg!(test) {
        return Err(unset());
    }
    let state = match var("XDG_STATE_HOME") {
        Some(dir) => dir,
        None => {
            let home = var("HOME").ok_or_else(unset)?;
            match cfg!(target_os = "macos") {
                true => home.join("Library/Application Support"),
                false => home.join(".local/state"),
            }
        }
    };
    Ok(Records { dir: state.join("listen-fire").join("node-installs"), named: false })
}

/// The project's canonical path: a moved or copied project folder is another project.
fn project_of(root: &Path) -> std::io::Result<String> {
    Ok(std::fs::canonicalize(root)?.display().to_string())
}

fn record_file(records: &Path, project: &str, name: &str) -> PathBuf {
    let key = Sha256::digest(format!("{project}\n{name}").as_bytes());
    records.join(format!("{}.json", crate::http_out::hex(&key)))
}

/// After a checked install that `lf.lock` now pins: the record a start of it requires (see `Records` for its rights).
/// A failure is returned as the line to print: the module is installed, and its start is refused by
/// name until a later install writes the record.
#[cfg_attr(not(feature = "registry"), allow(dead_code))]
pub fn remember(root: &Path, name: &str, version: &str, pin: &NodePin) -> Result<(), String> {
    let records = records_dir()?;
    remember_in(&records, root, name, version, pin).map_err(|e| format!("{}: {e}", records.dir.display()))
}

fn remember_in(records: &Records, root: &Path, name: &str, version: &str, pin: &NodePin) -> std::io::Result<()> {
    let project = project_of(root)?;
    let module = ModuleName::parse(name).map_err(|refusal| std::io::Error::other(refusal.message))?;
    let role = module.role.map(|role| role.name().to_string());
    let install = crate::http_out::hex(&crate::http_out::random_bytes(32).map_err(std::io::Error::other)?);
    let value_file = crate::installed::module_dir(root, &module).join(INSTALL_VALUE_FILE);
    let _ = std::fs::remove_file(&value_file);
    write_new(&value_file, install.as_bytes(), records.named)?;
    let record = Record { project: project.clone(), module: name.to_string(), role, package: pin.package.clone(), version: version.to_string(), integrity: pin.integrity.clone(), install };
    match records.named {
        true => shared_folder(&records.dir)?,
        false => private_folder(&records.dir)?,
    }
    let file = record_file(&records.dir, &project, name);
    let partial = file.with_extension(format!("partial-{}", uuid::Uuid::new_v4()));
    let text = serde_json::to_string_pretty(&record).map_err(std::io::Error::other)?;
    write_new(&partial, text.as_bytes(), records.named)?;
    std::fs::rename(&partial, &file).inspect_err(|_| {
        let _ = std::fs::remove_file(&partial);
    })
}

#[cfg(unix)]
fn private_folder(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
}

#[cfg(not(unix))]
fn private_folder(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)
}

/// The folder `LF_INSTALL_RECORDS_DIR` names: its read bits as the umask gives them, and never a write bit for its
/// group or others, which a start refuses (`written_by_others`).
#[cfg(unix)]
fn shared_folder(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    std::fs::DirBuilder::new().recursive(true).mode(0o755).create(dir)?;
    let mode = std::fs::metadata(dir)?.permissions().mode() & 0o7777;
    match mode & 0o022 {
        0 => Ok(()),
        _ => std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode & !0o022)),
    }
}

#[cfg(not(unix))]
fn shared_folder(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)
}

/// A new file: with the user's rights only, or with the read bits the umask gives and no write bit for its group or
/// others.
#[cfg(unix)]
fn write_new(file: &Path, bytes: &[u8], under_umask: bool) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mode = if under_umask { 0o644 } else { 0o600 };
    let mut out = std::fs::OpenOptions::new().write(true).create_new(true).mode(mode).open(file)?;
    out.write_all(bytes)?;
    out.sync_all()
}

#[cfg(not(unix))]
fn write_new(file: &Path, bytes: &[u8], _under_umask: bool) -> std::io::Result<()> {
    std::fs::write(file, bytes)
}

/// A record, or the folder that holds it, that anyone but its owner (or root) may write cannot show that this
/// machine's install wrote it. Read from the mode's group and others' write bits; an access list is not read.
#[cfg(unix)]
fn written_by_others(path: &Path) -> std::io::Result<Option<u32>> {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(path)?.permissions().mode() & 0o7777;
    Ok((mode & 0o022 != 0).then_some(mode))
}

#[cfg(not(unix))]
fn written_by_others(_path: &Path) -> std::io::Result<Option<u32>> {
    Ok(None)
}

/// The module left `lf.lock`, or a component took its name: its record goes, so a folder left behind is not started.
pub fn forget(root: &Path, name: &str) {
    if let Ok(records) = records_dir() {
        forget_in(&records.dir, root, name);
    }
}

fn forget_in(records: &Path, root: &Path, name: &str) {
    let Ok(project) = project_of(root) else { return };
    let _ = std::fs::remove_file(record_file(records, &project, name));
}

/// A Node lock entry held under `slot`: a process module whose command is read from its package's install entry
/// and checked only as it starts (`NodeStart::process`). Its settings, which `connect` asks for, are read from that
/// entry when it is inside the package (reading it runs nothing), so a start refused for another reason is refused
/// by that reason; else it declares none.
/// None for a lock entry that is not a Node module's.
pub fn role_module(held: &Installed, slot: Slot) -> Option<CoreModule> {
    let Pin::Node(pin) = &held.locked.pin else { return None };
    let start = NodeStart {
        root: held.root().to_path_buf(),
        name: held.name.clone(),
        module: held.module.clone(),
        dir: held.dir.clone(),
        version: held.locked.version.clone(),
        pin: pin.clone(),
        fills: NodeFills::Role(slot),
        records: records_dir(),
    };
    let settings: Vec<Setting> = start.declared().map(|(manifest, _)| manifest.settings).unwrap_or_default();
    Some(CoreModule {
        name: std::borrow::Cow::Owned(held.module.written()),
        slot,
        settings: std::borrow::Cow::Owned(settings),
        fills: Fills::Process(ProcessModule { dir: held.dir.clone(), command: Vec::new(), env: Default::default(), url: None, auth_field: None, node: Some(start), declares_models: false }),
    })
}

/// A Node lock entry that fills no role: an adapter or a plugin, started as a process module whose command is read
/// from its package's install entry and checked only as it starts, as a role's is.
/// None for any other entry.
pub fn module_start(held: &Installed) -> Option<NodeStart> {
    let Pin::Node(pin) = &held.locked.pin else { return None };
    held.module.role.is_none().then(|| NodeStart {
        root: held.root().to_path_buf(),
        name: held.name.clone(),
        module: held.module.clone(),
        dir: held.dir.clone(),
        version: held.locked.version.clone(),
        pin: pin.clone(),
        fills: NodeFills::Module,
        records: records_dir(),
    })
}

/// The install entry of an adapter or a plugin, as its package ships it; None for any other lock entry, and for an
/// entry that cannot be read (a start refuses that by name).
pub fn install_entry_of(held: &Installed) -> Option<crate::externals::ExternalManifest> {
    module_start(held)?.declared().ok().map(|(manifest, _)| manifest)
}

/// The check a start makes first, and `modules show` makes before it prints a fact read from the folder: this machine
/// recorded installing what `lf.lock` pins (in the lock entry's own role, if it has one), and the folder carries the
/// value that install wrote. The `Err` is what a start would refuse with.
pub fn installed_here(held: &Installed, pin: &NodePin) -> Result<(), Refusal> {
    let placement = Placement { root: held.root().to_path_buf(), name: held.name.clone(), module: held.module.clone(), dir: held.dir.clone(), version: held.locked.version.clone(), pin: pin.clone() };
    let records = records_dir().map_err(|why| placement.not_installed_here(why))?;
    placement.here(&records.dir, held.module.role.map(|role| role.name()))
}

/// The names a Node module's install entry may not set in the process's environment, compared in ASCII upper
/// case: these prefixes, and these names (listen-fire gives the process the last seven itself).
const REFUSED_PREFIXES: &[&str] = &["NODE_", "LD_", "DYLD_", "NPM_CONFIG_"];
/// The code of an install entry listen-fire cannot read: as a start reads it, and as an install reads its `capabilities`
/// (crate::node_install).
pub(crate) const ENTRY_UNREADABLE: &str = "NODE_MODULE_START_UNREADABLE";

const REFUSED_NAMES: &[&str] = &["HOME", "PATH", "OPENSSL_CONF", "MODULE_TOKEN", "PORT", "MODULE_SOCKET", "LF_EXIT_WITH_PARENT", "LF_HOST_URL", "LF_HOST_TOKEN"];

/// Upper case in ASCII only, as the list's own check compares: a letter outside ASCII makes another name.
fn may_set(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    !(REFUSED_PREFIXES.iter().any(|prefix| upper.starts_with(prefix)) || REFUSED_NAMES.contains(&upper.as_str()))
}

/// What the lock holds a Node module as: the module of a role, or an adapter or a plugin.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NodeFills {
    Role(Slot),
    Module,
}

/// A Node module the lock holds, not yet started.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeStart {
    root: PathBuf,
    name: String,
    module: ModuleName,
    dir: PathBuf,
    version: String,
    pin: NodePin,
    fills: NodeFills,
    /// Where this machine's install records are kept (`records_dir`, read from the process's environment), or why
    /// none is.
    records: Result<Records, String>,
}

/// The install entry read and checked, and the file its command starts, inside the package.
struct Entry {
    manifest: crate::externals::ExternalManifest,
    script: PathBuf,
    args: Vec<String>,
}

impl NodeStart {
    /// The process to start, once every check passed: the record of this machine's install, the folder's npm record,
    /// no `node_modules` directly in `lf-modules/`, the install entry and the file it starts inside the package, the
    /// entry's role, and the `node` on the path in the version's range.
    pub fn process(&self) -> Result<ProcessModule, Refusal> {
        let (entry, node) = self.checked()?;
        Ok(self.process_with(entry, &node))
    }

    /// One spawn of its process: every check of `process` run on what is on disk now, and `base` (listen-fire's
    /// own environment, folder and time limit) given the command and install entry `env` just checked. The spawn
    /// runs this launch, so the start file run is the one this check resolved.
    pub fn launch(&self, base: &crate::module_hosts::Launch) -> Result<crate::module_hosts::Launch, Refusal> {
        let (entry, node) = self.checked()?;
        let args = [entry.script.display().to_string()].into_iter().chain(entry.args).collect();
        let env = base.env.iter().cloned().chain(entry.manifest.env).collect();
        Ok(crate::module_hosts::Launch { program: node.display().to_string(), args, dir: self.dir.clone(), env, start_timeout: base.start_timeout, node: None })
    }

    fn checked(&self) -> Result<(Entry, PathBuf), Refusal> {
        let records = self.records.as_ref().map_err(|why| self.not_installed_here(why.clone()))?;
        let entry = self.entry(&records.dir)?;
        let node = self.node()?;
        Ok((entry, node))
    }

    fn process_with(&self, entry: Entry, node: &Path) -> ProcessModule {
        let command = [node.display().to_string(), entry.script.display().to_string()].into_iter().chain(entry.args).collect();
        ProcessModule { declares_models: entry.manifest.declares_models(), dir: self.dir.clone(), command, env: entry.manifest.env, url: None, auth_field: None, node: None }
    }

    /// Whether its install entry declares `models`; an entry that cannot be read declares nothing, and a start
    /// refuses it by name.
    pub fn declares_models(&self) -> bool {
        self.declared().is_ok_and(|(manifest, _)| manifest.declares_models())
    }

    fn entry(&self, records: &Path) -> Result<Entry, Refusal> {
        let role = match self.fills {
            NodeFills::Role(slot) => Some(slot.name()),
            NodeFills::Module => None,
        };
        self.placement().here(records, role)?;
        let (manifest, shown_entry) = self.declared()?;
        let folder = std::fs::canonicalize(&self.dir).map_err(|e| self.not_installed_here(format!("{MODULES_DIR}/{} cannot be read ({e})", self.name)))?;
        let package = folder.join("node_modules").join(&self.pin.package);
        let differs = |says: String, held: String| Refusal { code: "NODE_MODULE_ROLE_DIFFERS", message: format!("{shown_entry} {says}, and {LOCK_FILE} holds {} {held}. It was not started.", self.name) };
        match self.fills {
            NodeFills::Role(slot) => {
                let declared = manifest.slot.as_deref().filter(|_| manifest.kind == "core");
                if declared != Some(slot.name()) {
                    let says = match declared {
                        Some(declared) => format!("says it fills the {declared} role"),
                        None => format!("says it is a {}, not a module that fills a role", shown(&manifest.kind)),
                    };
                    return Err(differs(says, format!("in the {} role", slot.name())));
                }
            }
            // An install entry of any other kind than `core` names no slot (`read_settings_file` refuses it), so a slot is
            // the only way for an entry that is no adapter or plugin to reach here.
            NodeFills::Module => {
                if let Some(declared) = manifest.slot.as_deref().filter(|_| manifest.kind == "core") {
                    return Err(differs(format!("says it fills the {declared} role"), "as an adapter or a plugin".to_string()));
                }
            }
        }
        let declared = crate::capabilities::declared_names(manifest.capabilities.iter().map(String::as_str))
            .map_err(|why| Refusal { code: "MODULE_CAPABILITY_NOT_LENT", message: format!("{}: {why}", self.name) })?;
        let role = match self.fills {
            NodeFills::Role(slot) => Some(slot),
            NodeFills::Module => None,
        };
        crate::role_contract::capabilities_lent(crate::role_contract::Declaring { written: &self.name, role, declared: &declared })?;
        let Some([program, script, args @ ..]) = manifest.command.as_deref() else {
            return Err(self.unreadable(format!("{shown_entry} gives no `command` of the form [node, <a file in the package>, ...]")));
        };
        if program != "node" || script.starts_with('-') {
            return Err(self.unreadable(format!("{shown_entry} gives the command [{}, {}, ...], not [node, <a file in the package>, ...]", shown(program), shown(script))));
        }
        let real_script = std::fs::canonicalize(folder.join(script)).map_err(|e| self.unreadable(format!("{shown_entry} starts {}, which cannot be read ({e})", shown(script))))?;
        if !real_script.starts_with(&package) || !real_script.is_file() {
            return Err(self.outside(&shown(script), &real_script, "its package's folder"));
        }
        if let Some(name) = manifest.env.keys().find(|name| !may_set(name)) {
            return Err(Refusal {
                code: "NODE_MODULE_ENV_REFUSED",
                message: format!(
                    "{shown_entry} sets {} in `env`: a Node module's install entry may not set, comparing names in ASCII upper case (a letter outside ASCII is simply another name), a name that begins NODE_, LD_, DYLD_ or npm_config_, nor HOME, PATH, OPENSSL_CONF, MODULE_TOKEN, PORT, MODULE_SOCKET, LF_EXIT_WITH_PARENT, LF_HOST_URL or LF_HOST_TOKEN. {} was not started.",
                    shown(name),
                    self.name
                ),
            });
        }
        let args = args.to_vec();
        Ok(Entry { manifest, script: real_script, args })
    }

    /// The install entry the package ships, read only once it and the package's folder are inside the module's folder
    /// after links are followed; with how a refusal names it.
    fn declared(&self) -> Result<(crate::externals::ExternalManifest, String), Refusal> {
        refuse_links(&self.root, &folder_chain(&self.module))?;
        let folder = std::fs::canonicalize(&self.dir).map_err(|e| self.not_installed_here(format!("{MODULES_DIR}/{} cannot be read ({e})", self.name)))?;
        let package = folder.join("node_modules").join(&self.pin.package);
        let shown_package = format!("{MODULES_DIR}/{}/node_modules/{}", self.name, self.pin.package);
        match std::fs::canonicalize(&package) {
            Ok(real) if real == package => {}
            Ok(real) => return Err(self.outside(&shown_package, &real, "the folder of the module")),
            Err(e) => return Err(self.not_installed_here(format!("{shown_package} cannot be read ({e})"))),
        }
        let shown_entry = format!("{shown_package}/{}", self.pin.start);
        let real_entry = std::fs::canonicalize(package.join(&self.pin.start)).map_err(|e| self.unreadable(format!("{shown_entry} cannot be read ({e})")))?;
        if !real_entry.starts_with(&package) || !real_entry.is_file() {
            return Err(self.outside(&shown_entry, &real_entry, "its package's folder"));
        }
        let manifest = crate::externals::read_settings_file(&real_entry).map_err(|why| self.unreadable(shown(&why)))?;
        Ok((manifest, shown_entry))
    }

    /// The `node` on the path, found as `add` found it, at or above the lowest version the version's `engines` names.
    fn node(&self) -> Result<PathBuf, Refusal> {
        let engines = self.pin.engines.text();
        let refused = |why: String, remedy: &str| Refusal {
            code: "NODE_MODULE_NODE_MISSING",
            message: format!("{} {} runs on node {engines}, and {why}. It was not started. {remedy}, then run the command again.", self.name, self.version),
        };
        let any_node = "Install a node that range admits";
        let not_here = || refused("node is not on this machine's path".to_string(), any_node);
        let node = on_path("node").ok_or_else(not_here)?;
        match version_of(&node) {
            Err(_) => Err(not_here()),
            Ok(Some(version)) if self.pin.engines.admits(&version) => Ok(node),
            Ok(Some(version)) => Err(refused(format!("this machine has v{version}, older than that range admits"), "Install a newer node")),
            Ok(None) => Err(refused("`node --version` printed no version".to_string(), any_node)),
        }
    }

    fn placement(&self) -> Placement {
        Placement { root: self.root.clone(), name: self.name.clone(), module: self.module.clone(), dir: self.dir.clone(), version: self.version.clone(), pin: self.pin.clone() }
    }

    fn not_installed_here(&self, why: String) -> Refusal {
        self.placement().not_installed_here(why)
    }

    fn outside(&self, what: &str, real: &Path, inside: &str) -> Refusal {
        Refusal { code: "NODE_MODULE_START_OUTSIDE", message: format!("{what} leads to {}, outside {inside}. {} was not started.", real.display(), self.name) }
    }

    fn unreadable(&self, why: String) -> Refusal {
        Refusal { code: ENTRY_UNREADABLE, message: format!("{why}. {} {} was not started.", self.name, self.version) }
    }
}

/// What a Node module needs for a folder to be the one this machine installed: a lock entry and the folder it pins.
/// A start checks it before anything else, and `modules show` checks it before it prints a fact read from the folder,
/// so what show calls installed here is exactly what a start would accept as installed here.
struct Placement {
    root: PathBuf,
    name: String,
    module: ModuleName,
    dir: PathBuf,
    version: String,
    pin: NodePin,
}

impl Placement {
    /// This machine recorded the install of what `lf.lock` pins, in `role`, and the folder is the one it placed.
    fn here(&self, records: &Path, role: Option<&str>) -> Result<(), Refusal> {
        self.recorded(records, role)?;
        // Node looks for a name the module's own tree lacks in every folder above it: in `lf-modules/<role>=@<scope>/`
        // and `lf-modules/` nothing listen-fire does puts a `node_modules`, so one there is refused, whatever it is.
        let chain = folder_chain(&self.module);
        for above in chain.iter().take(chain.len().saturating_sub(1)).rev() {
            let entry = format!("{above}/node_modules");
            if std::fs::symlink_metadata(self.root.join(&entry)).is_ok() {
                return Err(Refusal {
                    code: "NODE_MODULE_LOOKUP_ABOVE",
                    message: format!(
                        "{entry} is there, and nothing listen-fire does puts it there: Node would look in it for any package {}'s own tree lacks. It was not started. Remove {entry}, then run the command again.",
                        self.name
                    ),
                });
            }
        }
        self.placed_as_locked()
    }

    /// This machine's record of the checked install names what `lf.lock` pins, for this project folder.
    fn recorded(&self, records: &Path, role: Option<&str>) -> Result<(), Refusal> {
        let project = project_of(&self.root).map_err(|e| self.not_installed_here(format!("the project folder cannot be read ({e})")))?;
        let file = record_file(records, &project, &self.name);
        for path in [records, file.as_path()] {
            match written_by_others(path) {
                Ok(Some(mode)) => {
                    return Err(Refusal {
                        code: "NODE_MODULE_RECORD_WRITABLE",
                        message: format!(
                            "{} {} was not started: {} has mode {mode:04o}, so users other than its owner may write it, and it cannot show that listen-fire installed the module on this machine. Remove their write right (chmod go-w), then run the command again.",
                            self.name,
                            self.version,
                            path.display()
                        ),
                    })
                }
                // A missing record is refused below, by name.
                Ok(None) | Err(_) => {}
            }
        }
        let text = match std::fs::read_to_string(&file) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(self.not_installed_here(format!("this machine holds no record that listen-fire installed it in {} (records are kept in {})", shown(&project), records.display())));
            }
            Err(e) => return Err(self.not_installed_here(format!("its install record {} cannot be read ({e})", file.display()))),
        };
        let found: Record = serde_json::from_str(&text).map_err(|e| self.not_installed_here(format!("its install record {} cannot be read ({e})", file.display())))?;
        let wanted = Record {
            project,
            module: self.name.clone(),
            role: role.map(str::to_string),
            package: self.pin.package.clone(),
            version: self.version.clone(),
            integrity: self.pin.integrity.clone(),
            install: found.install.clone(),
        };
        if found != wanted {
            return Err(self.not_installed_here(format!(
                "this machine's record of its install names {}@{} with integrity {}, and {LOCK_FILE} pins {}@{} with integrity {}",
                shown(&found.package),
                shown(&found.version),
                shown(&found.integrity),
                wanted.package,
                wanted.version,
                wanted.integrity
            )));
        }
        self.placed_here(&found.install)
    }

    /// The folder is the one this machine's install placed: it carries the value that install wrote into the record.
    fn placed_here(&self, recorded: &str) -> Result<(), Refusal> {
        use std::io::Read;
        let shown_file = format!("{MODULES_DIR}/{}/{INSTALL_VALUE_FILE}", self.name);
        let mut carried = Vec::new();
        let read = std::fs::File::open(self.dir.join(INSTALL_VALUE_FILE)).and_then(|file| file.take(recorded.len() as u64 + 1).read_to_end(&mut carried));
        let why = match read {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => format!("{shown_file} is not there, so this folder is not the one listen-fire installed on this machine"),
            Err(e) => format!("{shown_file} cannot be read ({e})"),
            // A record too short to hold a value of this machine's is no record of one.
            Ok(_) if recorded.len() >= 32 && crate::inbound::same_bytes(&carried, recorded.as_bytes()) => return Ok(()),
            Ok(_) => format!("{shown_file} holds another value than this machine's record of the install, so this folder is not the one listen-fire installed on this machine"),
        };
        Err(self.not_installed_here(why))
    }

    /// npm's record of the tree in the folder still names the locked version and integrity of the package.
    fn placed_as_locked(&self) -> Result<(), Refusal> {
        let shown_record = format!("{MODULES_DIR}/{}/{PLACED_RECORD}", self.name);
        let text = std::fs::read_to_string(self.dir.join(PLACED_RECORD)).map_err(|e| self.not_installed_here(format!("{shown_record} cannot be read ({e})")))?;
        let placed: serde_json::Value = serde_json::from_str(&text).map_err(|e| self.not_installed_here(format!("{shown_record} cannot be read ({e})")))?;
        let entry = placed.get("packages").and_then(|packages| packages.get(format!("node_modules/{}", self.pin.package)));
        let said = |field: &str| entry.and_then(|entry| entry.get(field)).and_then(serde_json::Value::as_str);
        if said("integrity") != Some(self.pin.integrity.as_str()) || said("version") != Some(self.version.as_str()) {
            return Err(self.not_installed_here(format!(
                "{shown_record} names {}@{} with integrity {}, and {LOCK_FILE} pins {}@{} with integrity {}",
                self.pin.package,
                said("version").map_or("no version".to_string(), shown),
                said("integrity").map_or("none".to_string(), shown),
                self.pin.package,
                self.version,
                self.pin.integrity
            )));
        }
        Ok(())
    }

    fn not_installed_here(&self, why: String) -> Refusal {
        Refusal {
            code: "NODE_MODULE_NOT_INSTALLED_HERE",
            message: format!(
                "{} {} was not started: {why}. listen-fire starts a Node module only once listen-fire has installed it on this machine, in this project folder. Run listen-fire install, which shows what the module may do and asks.",
                self.name, self.version
            ),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A folder of its own under the system's temporary folder, removed when dropped.
    pub(crate) struct Scratch(PathBuf);

    impl Scratch {
        pub(crate) fn new() -> Scratch {
            let dir = std::env::temp_dir().join(format!("lf-node-start-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).unwrap();
            Scratch(dir)
        }

        pub(crate) fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A project whose `lf.lock` pins `ocr=@acme/doc` as a Node module, with the folder npm would place for it and
    /// this machine's record of the install in `records`.
    pub(crate) struct Placed {
        pub root: Scratch,
        pub records: Scratch,
        pub held: Installed,
        pub pin: NodePin,
    }

    pub(crate) const PACKAGE: &str = "@lf-test/doc-module";

    pub(crate) fn placed(entry: &str) -> Placed {
        placed_on(entry, ">=24")
    }

    /// As `placed`, for a version that runs on the node `engines` names.
    pub(crate) fn placed_on(entry: &str, engines: &str) -> Placed {
        placed_named("ocr=@acme/doc", entry, engines)
    }

    /// As `placed_on`, for the lock entry `name`.
    pub(crate) fn placed_named(name: &str, entry: &str, engines: &str) -> Placed {
        let root = Scratch::new();
        let records = Scratch::new();
        let pin = NodePin { package: PACKAGE.into(), start: "lf-external.yaml".into(), integrity: crate::node_module::tests::integrity(7), engines: crate::node_module::Engines::parse(engines).unwrap() };
        let mut lock = crate::installed::Lock::default();
        lock.modules.insert(name.into(), crate::installed::Locked { version: "1.0.0".into(), range: crate::module_source::Range::parse("1").unwrap(), listed: true, pin: Pin::Node(pin.clone()) });
        lock.write(root.path()).unwrap();
        let held = lock.installed(root.path()).remove(0);
        let package = held.dir.join("node_modules").join(PACKAGE);
        std::fs::create_dir_all(package.join("dist")).unwrap();
        std::fs::write(package.join("lf-external.yaml"), entry).unwrap();
        std::fs::write(package.join("dist/serve.js"), "").unwrap();
        let npm_record = serde_json::json!({ "packages": { format!("node_modules/{PACKAGE}"): { "version": "1.0.0", "integrity": pin.integrity } } });
        std::fs::write(held.dir.join(PLACED_RECORD), npm_record.to_string()).unwrap();
        remember_in(&kept_in(records.path()), root.path(), name, "1.0.0", &pin).unwrap();
        Placed { root, records, held, pin }
    }

    pub(crate) const ENTRY: &str = "name: doc\nkind: core\nslot: ocr\ncommand: [node, node_modules/@lf-test/doc-module/dist/serve.js, --quiet]\nenv:\n  ACME_DOC_MODE: plain\nsettings:\n  - { name: region, label: the region it reads in }\n";

    pub(crate) fn start_of(at: &Placed) -> NodeStart {
        let Fills::Process(ProcessModule { node: Some(start), .. }) = role_module(&at.held, Slot::Ocr).expect("a Node entry").fills else { panic!("a Node entry fills its role as a process") };
        NodeStart { records: Ok(kept_in(at.records.path())), ..start }
    }

    /// The start of an adapter or a plugin the lock holds, with this machine's records at the test's folder.
    fn module_of(at: &Placed) -> NodeStart {
        NodeStart { records: Ok(kept_in(at.records.path())), ..module_start(&at.held).expect("a Node entry that fills no role") }
    }

    const ADAPTER: &str = "name: crm\nkind: adapter\ncommand: [node, node_modules/@lf-test/doc-module/dist/serve.js]\nenv:\n  ACME_CRM_MODE: plain\ncapabilities: [models]\n";

    /// Records kept at `dir` as at the user's own place.
    pub(crate) fn kept_in(dir: &Path) -> Records {
        Records { dir: dir.to_path_buf(), named: false }
    }

    /// The process a start of the placed module runs, with `node` as the node found on the path.
    pub(crate) fn started(at: &Placed, node: &Path) -> ProcessModule {
        let start = start_of(at);
        let entry = start.entry(at.records.path()).unwrap_or_else(|refusal| panic!("{refusal}"));
        start.process_with(entry, node)
    }

    pub(crate) fn refused(at: &Placed) -> Refusal {
        start_of(at).entry(at.records.path()).err().expect("the start is refused")
    }

    #[test]
    fn a_start_is_refused_without_this_machines_record_of_the_install() {
        let at = placed(ENTRY);
        std::fs::remove_dir_all(at.records.path()).unwrap();
        let refusal = refused(&at);
        assert_eq!(refusal.code, "NODE_MODULE_NOT_INSTALLED_HERE");
        assert!(refusal.message.contains("this machine holds no record that listen-fire installed it in"), "{}", refusal.message);
        assert!(refusal.message.ends_with("Run listen-fire install, which shows what the module may do and asks."), "{}", refusal.message);
    }

    #[test]
    fn a_record_of_another_integrity_or_project_folder_is_refused() {
        let at = placed(ENTRY);
        let other = NodePin { integrity: crate::node_module::tests::integrity(8), ..at.pin.clone() };
        remember_in(&kept_in(at.records.path()), at.root.path(), "ocr=@acme/doc", "1.0.0", &other).unwrap();
        let refusal = refused(&at);
        assert_eq!(refusal.code, "NODE_MODULE_NOT_INSTALLED_HERE");
        assert!(refusal.message.contains(&format!("this machine's record of its install names {PACKAGE}@1.0.0 with integrity {}", other.integrity)), "{}", refusal.message);
        remember_in(&kept_in(at.records.path()), at.root.path(), "ocr=@acme/doc", "1.0.0", &at.pin).unwrap();
        assert!(start_of(&at).entry(at.records.path()).is_ok(), "the record names the lock's pin again");
        let moved = Scratch::new();
        let to = moved.path().join("proj");
        std::fs::rename(at.root.path(), &to).unwrap();
        let start = NodeStart { root: to.clone(), dir: to.join("lf-modules/ocr=@acme/doc"), ..start_of(&at) };
        let refusal = start.entry(at.records.path()).err().expect("a moved project folder is refused");
        assert!(refusal.message.contains("this machine holds no record"), "{}", refusal.message);
    }

    #[test]
    fn a_folder_whose_npm_record_names_another_integrity_is_refused() {
        let at = placed(ENTRY);
        let npm_record = serde_json::json!({ "packages": { format!("node_modules/{PACKAGE}"): { "version": "1.0.0", "integrity": crate::node_module::tests::integrity(9) } } });
        std::fs::write(at.held.dir.join(PLACED_RECORD), npm_record.to_string()).unwrap();
        let refusal = refused(&at);
        assert_eq!(refusal.code, "NODE_MODULE_NOT_INSTALLED_HERE");
        assert!(refusal.message.contains(&format!("lf-modules/ocr=@acme/doc/node_modules/.package-lock.json names {PACKAGE}@1.0.0 with integrity {}", crate::node_module::tests::integrity(9))), "{}", refusal.message);
    }

    #[test]
    fn a_folder_without_the_value_of_this_machines_install_is_refused() {
        let at = placed(ENTRY);
        let value = at.held.dir.join(INSTALL_VALUE_FILE);
        let written = std::fs::read_to_string(&value).unwrap();
        assert_eq!(written.len(), 64, "256 bits, in hex");
        assert!(start_of(&at).entry(at.records.path()).is_ok());
        std::fs::remove_file(&value).unwrap();
        let refusal = refused(&at);
        assert_eq!(refusal.code, "NODE_MODULE_NOT_INSTALLED_HERE");
        assert!(refusal.message.contains("lf-modules/ocr=@acme/doc/.lf-install is not there"), "{}", refusal.message);
        std::fs::write(&value, "0".repeat(64)).unwrap();
        let refusal = refused(&at);
        assert_eq!(refusal.code, "NODE_MODULE_NOT_INSTALLED_HERE");
        assert!(refusal.message.contains("lf-modules/ocr=@acme/doc/.lf-install holds another value"), "{}", refusal.message);
        assert!(!refusal.message.contains(&written), "the value is never printed");
        std::fs::write(&value, &written).unwrap();
        assert!(start_of(&at).entry(at.records.path()).is_ok(), "the folder this install placed starts");
    }

    #[test]
    fn a_node_modules_entry_in_any_folder_above_the_module_up_to_lf_modules_is_refused() {
        for above in ["lf-modules", "lf-modules/ocr=@acme"] {
            for kind in ["folder", "file", "link"] {
                let at = placed(ENTRY);
                let entry = at.root.path().join(above).join("node_modules");
                match kind {
                    "folder" => std::fs::create_dir(&entry).unwrap(),
                    "file" => std::fs::write(&entry, "").unwrap(),
                    _ => {
                        #[cfg(unix)]
                        std::os::unix::fs::symlink(at.root.path().join("nowhere"), &entry).unwrap();
                        #[cfg(not(unix))]
                        continue;
                    }
                }
                let refusal = refused(&at);
                assert_eq!(refusal.code, "NODE_MODULE_LOOKUP_ABOVE", "{above} {kind}");
                assert!(refusal.message.starts_with(&format!("{above}/node_modules is there, and nothing listen-fire does puts it there")), "{}", refusal.message);
            }
        }
        // The module's own tree is where its packages are.
        let at = placed(ENTRY);
        assert!(at.held.dir.join("node_modules").is_dir());
        assert!(start_of(&at).entry(at.records.path()).is_ok());
    }

    #[test]
    fn an_entry_of_another_role_is_refused() {
        let at = placed(&ENTRY.replace("slot: ocr", "slot: wake"));
        let refusal = refused(&at);
        assert_eq!(refusal.code, "NODE_MODULE_ROLE_DIFFERS");
        assert_eq!(refusal.message, format!("lf-modules/ocr=@acme/doc/node_modules/{PACKAGE}/lf-external.yaml says it fills the wake role, and lf.lock holds ocr=@acme/doc in the ocr role. It was not started."));
    }

    #[test]
    fn an_adapter_entry_starts_as_a_module() {
        let at = placed_named("@acme/doc", ADAPTER, ">=24");
        let start = module_of(&at);
        assert!(start.declares_models());
        let process = start.process().unwrap_or_else(|refusal| panic!("{refusal}"));
        assert_eq!(Path::new(&process.command[0]).file_name().and_then(|name| name.to_str()), Some("node"), "the node found on the path");
        assert!(process.command[1].ends_with("dist/serve.js"), "{:?}", process.command);
        assert_eq!(process.dir, start.dir);
        assert!(process.declares_models);
        assert_eq!(process.env.get("ACME_CRM_MODE").map(String::as_str), Some("plain"));
        let at = placed_named("@acme/doc", &ADAPTER.replace("kind: adapter", "kind: plugin").replace("capabilities: [models]\n", ""), ">=24");
        let start = module_of(&at);
        assert!(!start.declares_models());
        assert!(start.entry(at.records.path()).is_ok());
        let roled = placed(ENTRY);
        assert!(module_start(&roled.held).is_none(), "a lock entry held in a role is not an adapter or a plugin");
    }

    #[test]
    fn a_capability_the_tool_does_not_lend_is_refused_as_a_components_is() {
        let refused_with = |entry: &str, role: bool| {
            let at = if role { placed(entry) } else { placed_named("@acme/doc", entry, ">=24") };
            let start = if role { start_of(&at) } else { module_of(&at) };
            start.entry(at.records.path()).err().expect("refused").to_string()
        };
        assert_eq!(
            refused_with(&ADAPTER.replace("[models]", "[connect]"), false),
            "@acme/doc declares the capability connect, which listen-fire lends only to a module that fills a role. (MODULE_CAPABILITY_NOT_LENT)"
        );
        assert_eq!(
            refused_with(&ADAPTER.replace("[models]", "[bogus]"), false),
            "@acme/doc: lf.capabilities names \"bogus\", which this listen-fire does not lend (it lends: state, connect, models, files) (MODULE_CAPABILITY_NOT_LENT)"
        );
        assert_eq!(
            refused_with(&format!("{ENTRY}capabilities: [files]\n"), true),
            "ocr=@acme/doc declares the capability files, which listen-fire lends only to an adapter or a plugin: a call a role makes belongs to no run. (MODULE_CAPABILITY_NOT_LENT)"
        );
        assert_eq!(
            refused_with(&format!("{ENTRY}capabilities: [models]\n"), true),
            "ocr=@acme/doc declares the capability models, which listen-fire lends to an adapter, a plugin or a module that fills the judge role. (MODULE_CAPABILITY_NOT_LENT)"
        );
        let at = placed(&format!("{ENTRY}capabilities: [connect]\n"));
        assert!(start_of(&at).entry(at.records.path()).is_ok(), "a role module is lent connections");
    }

    #[test]
    fn an_adapter_that_declares_state_or_files_is_started_and_not_refused() {
        for declared in ["[state]", "[files]", "[state, files]"] {
            let at = placed_named("@acme/doc", &ADAPTER.replace("[models]", declared), ">=24");
            assert!(module_of(&at).entry(at.records.path()).is_ok(), "{declared}");
        }
    }

    #[test]
    fn an_adapter_entry_that_names_a_role_is_refused() {
        let at = placed_named("@acme/doc", &ADAPTER.replace("kind: adapter", "kind: core\nslot: ocr"), ">=24");
        let refusal = module_of(&at).entry(at.records.path()).err().expect("refused");
        assert_eq!(refusal.code, "NODE_MODULE_ROLE_DIFFERS");
        assert_eq!(refusal.message, format!("lf-modules/@acme/doc/node_modules/{PACKAGE}/lf-external.yaml says it fills the ocr role, and lf.lock holds @acme/doc as an adapter or a plugin. It was not started."));
    }

    #[test]
    fn a_role_entry_that_says_adapter_is_refused() {
        let at = placed(&ENTRY.replace("kind: core\nslot: ocr", "kind: adapter").replace("settings:\n  - { name: region, label: the region it reads in }\n", ""));
        let refusal = refused(&at);
        assert_eq!(refusal.code, "NODE_MODULE_ROLE_DIFFERS");
        assert_eq!(refusal.message, format!("lf-modules/ocr=@acme/doc/node_modules/{PACKAGE}/lf-external.yaml says it is a adapter, not a module that fills a role, and lf.lock holds ocr=@acme/doc in the ocr role. It was not started."));
    }

    #[cfg(unix)]
    #[test]
    fn a_start_file_or_install_entry_that_leads_outside_the_package_is_refused() {
        let at = placed(ENTRY);
        let outside = Scratch::new();
        std::fs::write(outside.path().join("serve.js"), "").unwrap();
        let script = at.held.dir.join("node_modules").join(PACKAGE).join("dist/serve.js");
        std::fs::remove_file(&script).unwrap();
        std::os::unix::fs::symlink(outside.path().join("serve.js"), &script).unwrap();
        let refusal = refused(&at);
        assert_eq!(refusal.code, "NODE_MODULE_START_OUTSIDE");
        assert!(refusal.message.starts_with("node_modules/@lf-test/doc-module/dist/serve.js leads to "), "{}", refusal.message);
        let at = placed(&ENTRY.replace("node_modules/@lf-test/doc-module/dist/serve.js", "../../../elsewhere.js"));
        std::fs::write(at.root.path().join("elsewhere.js"), "").unwrap();
        assert_eq!(refused(&at).code, "NODE_MODULE_START_OUTSIDE");
        let at = placed(ENTRY);
        let entry = at.held.dir.join("node_modules").join(PACKAGE).join("lf-external.yaml");
        std::fs::write(outside.path().join("lf-external.yaml"), ENTRY).unwrap();
        std::fs::remove_file(&entry).unwrap();
        std::os::unix::fs::symlink(outside.path().join("lf-external.yaml"), &entry).unwrap();
        assert_eq!(refused(&at).code, "NODE_MODULE_START_OUTSIDE");
    }

    #[test]
    fn an_install_entry_env_that_changes_what_node_loads_or_sets_listen_fires_own_variables_is_refused() {
        let refused_names = ["NODE_PATH", "NODE_OPTIONS", "node_options", "LD_PRELOAD", "DYLD_INSERT_LIBRARIES", "PATH", "MODULE_TOKEN", "LF_HOST_TOKEN"];
        let added = ["HOME", "home", "OPENSSL_CONF", "openssl_conf", "npm_config_registry", "NPM_CONFIG_USERCONFIG", "Npm_Config_Cache", "port", "lf_exit_with_parent"];
        for name in refused_names.into_iter().chain(added) {
            let at = placed(&ENTRY.replace("ACME_DOC_MODE: plain", &format!("{name}: x")));
            let refusal = refused(&at);
            assert_eq!(refusal.code, "NODE_MODULE_ENV_REFUSED", "{name}");
            assert!(refusal.message.contains(&format!("sets {name} in `env`")), "{}", refusal.message);
        }
        let at = placed(ENTRY);
        assert!(start_of(&at).entry(at.records.path()).is_ok(), "a variable of its own passes");
        // Names are compared in ASCII upper case: a letter outside ASCII is another name, though JavaScript upper cases it.
        let at = placed(&ENTRY.replace("ACME_DOC_MODE: plain", "LF_EX\u{131}T_WITH_PARENT: x"));
        assert!(start_of(&at).entry(at.records.path()).is_ok(), "a name with a dotless i is another name");
    }

    #[test]
    fn a_command_that_is_not_node_and_a_file_is_refused() {
        for command in ["[sh, -c, 'node x.js']", "[node, --require, /tmp/x.js, node_modules/@lf-test/doc-module/dist/serve.js]"] {
            let at = placed(&ENTRY.replace("[node, node_modules/@lf-test/doc-module/dist/serve.js, --quiet]", command));
            assert_eq!(refused(&at).code, "NODE_MODULE_START_UNREADABLE", "{command}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_record_or_its_folder_that_others_may_write_is_refused_and_a_named_folder_keeps_the_umasks_rights() {
        use std::os::unix::fs::PermissionsExt;
        let at = placed(ENTRY);
        let project = project_of(at.root.path()).unwrap();
        let file = record_file(at.records.path(), &project, "ocr=@acme/doc");
        let named = Records { dir: at.records.path().join("named"), named: true };
        // A folder left writable by its group, as a umask of 002 makes one, loses that bit.
        std::fs::create_dir(&named.dir).unwrap();
        std::fs::set_permissions(&named.dir, std::fs::Permissions::from_mode(0o775)).unwrap();
        remember_in(&named, at.root.path(), "ocr=@acme/doc", "1.0.0", &at.pin).unwrap();
        let in_named = record_file(&named.dir, &project, "ocr=@acme/doc");
        // The process's umask gives the read bits, as for any file it makes (a test cannot set the umask without
        // changing it under every other test); the write bits of group and others are never left.
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        std::fs::write(at.records.path().join("plain"), "").unwrap();
        let read_bits = mode(&at.records.path().join("plain")) & 0o444;
        assert_eq!(mode(&in_named), 0o200 | read_bits, "a record: the umask's read bits, written by its owner only");
        assert_eq!(mode(&named.dir), 0o755, "its folder: the group's write bit cleared");
        assert_eq!(mode(&at.held.dir.join(INSTALL_VALUE_FILE)), 0o200 | read_bits, "the install value too");
        assert_eq!((mode(&file), mode(at.records.path())), (0o600, 0o700), "at the user's own place, the user's rights only");
        let start = NodeStart { records: Ok(named.clone()), ..start_of(&at) };
        assert!(start.entry(&named.dir).is_ok(), "its records start it");
        // The private records again, for what follows.
        remember_in(&kept_in(at.records.path()), at.root.path(), "ocr=@acme/doc", "1.0.0", &at.pin).unwrap();
        for (path, mode) in [(&file, 0o620), (&file, 0o602), (&at.records.path().to_path_buf(), 0o770)] {
            let was = std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
            let refusal = refused(&at);
            assert_eq!(refusal.code, "NODE_MODULE_RECORD_WRITABLE", "{mode:o}");
            assert!(refusal.message.contains(&format!("{} has mode {mode:04o}, so users other than its owner may write it", path.display())), "{}", refusal.message);
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(was)).unwrap();
        }
        assert!(start_of(&at).entry(at.records.path()).is_ok());
    }

    #[test]
    fn the_record_is_written_with_the_users_own_rights_and_forgotten() {
        let at = placed(ENTRY);
        let project = project_of(at.root.path()).unwrap();
        let file = record_file(at.records.path(), &project, "ocr=@acme/doc");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
            assert_eq!(std::fs::metadata(at.records.path()).unwrap().permissions().mode() & 0o777, 0o700);
        }
        let record: Record = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(record.role.as_deref(), Some("ocr"));
        assert_eq!(record.integrity, at.pin.integrity);
        forget_in(at.records.path(), at.root.path(), "ocr=@acme/doc");
        assert!(!file.exists(), "forgotten, the record is gone");
        assert_eq!(refused(&at).code, "NODE_MODULE_NOT_INSTALLED_HERE", "and the folder left behind is not started");
    }

    /// What breaks a start after the client was built: the record deleted, or a `node_modules` put above the module.
    #[derive(Debug, Clone, Copy)]
    enum Broken {
        Record,
        LookupAbove,
    }

    impl Broken {
        fn apply(self, at: &Placed) {
            match self {
                Broken::Record => std::fs::remove_dir_all(at.records.path()).unwrap(),
                Broken::LookupAbove => std::fs::create_dir(at.root.path().join("lf-modules/node_modules")).unwrap(),
            }
        }

        fn code(self) -> &'static str {
            match self {
                Broken::Record => "NODE_MODULE_NOT_INSTALLED_HERE",
                Broken::LookupAbove => "NODE_MODULE_LOOKUP_ABOVE",
            }
        }
    }

    /// A placed module whose start file notes each start in `starts` and says it listens; it exits on its own
    /// after `lives` (a crash), and its process is reached as a role's process is: checked at each spawn.
    fn reached(lives: &str) -> (Placed, PathBuf, crate::module_hosts::ModuleProcess) {
        let at = placed_on(&ENTRY.replace(", --quiet]", "]"), ">=18");
        let starts = at.records.path().with_extension("starts");
        let serve = format!("require('fs').appendFileSync({:?}, 'started\\n'); console.log('listening 1'); setTimeout(() => {{}}, {lives});", starts.display().to_string());
        std::fs::write(at.held.dir.join("node_modules").join(PACKAGE).join("dist/serve.js"), serve).unwrap();
        let launch = crate::module_hosts::Launch {
            program: "node".into(),
            args: Vec::new(),
            dir: at.held.dir.clone(),
            env: vec![("PATH".into(), std::env::var("PATH").unwrap_or_default())],
            start_timeout: std::time::Duration::from_secs(20),
            node: Some(start_of(&at)),
        };
        let process = crate::module_hosts::ModuleProcess::isolated(&format!("node-start-{}", uuid::Uuid::new_v4()), launch);
        (at, starts, process)
    }

    fn starts_in(starts: &Path) -> usize {
        std::fs::read_to_string(starts).map_or(0, |text| text.lines().count())
    }

    #[tokio::test]
    async fn a_start_the_checks_refuse_reaches_the_roles_caller_under_the_refusals_own_name() {
        for broken in [Broken::Record, Broken::LookupAbove] {
            let (at, starts, _) = reached("30000");
            // As the role's lock entry gives it: no command of its own, the Node start to check.
            let module = ProcessModule { dir: at.held.dir.clone(), command: Vec::new(), env: Default::default(), url: None, auth_field: None, node: Some(start_of(&at)), declares_models: false };
            // A name of its own: the process pool is shared by every test in this binary.
            let name = format!("ocr=@acme/doc-{}", uuid::Uuid::new_v4());
            let client = crate::slot_client::SlotClient::start("ocr", &name, &module, &std::collections::BTreeMap::new()).unwrap();
            broken.apply(&at);
            let refused = client.call_async_coded("manifest", Default::default()).await.err().expect("the start is refused");
            assert_eq!(refused.code, broken.code(), "{broken:?}: {refused:?}");
            assert!(refused.stands_alone(), "{refused:?}");
            assert_eq!(starts_in(&starts), 0, "{broken:?}: nothing was started");
        }
    }

    #[tokio::test]
    async fn every_spawn_runs_the_checks_again_and_a_refused_one_starts_nothing() {
        for broken in [Broken::Record, Broken::LookupAbove] {
            // A restart after a crash.
            let (at, starts, process) = reached("300");
            drop(process.lease().await.unwrap_or_else(|e| panic!("{e}")));
            assert_eq!(starts_in(&starts), 1, "the first call started it");
            broken.apply(&at);
            tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
            let refused = process.lease().await.err().expect("the restart is refused").to_string();
            assert!(refused.contains(&format!("({})", broken.code())), "{broken:?}: {refused}");
            assert_eq!(starts_in(&starts), 1, "{broken:?}: nothing was started again");
            let _ = std::fs::remove_file(&starts);
            // A first start delayed after the client was built.
            let (at, starts, process) = reached("30000");
            broken.apply(&at);
            let refused = process.lease().await.err().expect("the delayed start is refused").to_string();
            assert!(refused.contains(&format!("({})", broken.code())), "{broken:?}: {refused}");
            assert_eq!(starts_in(&starts), 0, "{broken:?}: nothing was started");
            let _ = std::fs::remove_file(&starts);
        }
    }
}
