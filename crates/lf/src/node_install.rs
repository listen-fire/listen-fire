//! Installing a Node module from the modules list. The person's own npm fetches the package's file into a
//! staging folder beside the module's place; listen-fire hashes the file itself against the list's integrity and
//! reads the shrinkwrap inside it; it writes the staging folder's npm lock from that shrinkwrap, so `npm ci`
//! installs exactly the pinned tree; then it compares what npm installed with the shrinkwrap. Only then may the
//! folder take the module's place. npm runs no install scripts, so nothing from the package has run when the
//! checks are made; on any refusal the staging folder is removed and `lf.lock` is not written.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use base64::Engine as _;
use semver::Version;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha512};

use crate::capabilities::{Capability, Form};
use crate::installed::{folder_chain, quoted, refuse_links, remove_partials, shown, Refusal, MODULES_DIR};
use crate::module_name::ModuleName;
use crate::modules_list::{Listing, NodeVersion};
use crate::node_module::{is_integrity, is_package_name, on_path, version_of, NodePin};

/// npm 10 is the oldest that reads a published shrinkwrap and `--omit=dev` as this module relies on; Node 24 ships 11.
const OLDEST_NPM: u64 = 10;
const SHRINKWRAP: &str = "npm-shrinkwrap.json";
const PACKAGE_JSON: &str = "package.json";
/// npm needs the staging folder's own package to have a name to read the lock written for it.
const STAGING_NAME: &str = "lf-node-module";
/// npm's record of the tree it placed, written after it placed it.
const PLACED_RECORD: &str = "node_modules/.package-lock.json";

/// What is being installed, and what to say did not happen when it is refused.
pub struct NodeInstall<'a> {
    pub root: &'a Path,
    pub name: &'a str,
    pub version: &'a str,
    pub pin: &'a NodePin,
    /// "Nothing was added.", or what `update` and `install` keep.
    pub outcome: &'a str,
    /// Whether `lf-modules/` is listed in `.gitignore` afterwards (`install --frozen` leaves it).
    pub edits_gitignore: bool,
    /// The hosts the list entry says the module reaches, which its own `lfNode` block must say too.
    pub hosts: Hosts<'a>,
    /// The list entry's facts of this version: its count of packages and its install scripts are held to the
    /// package's shrinkwrap.
    pub listed: &'a NodeVersion,
}

/// The hosts a list entry says a Node module reaches.
#[derive(Debug, Clone, Copy)]
pub enum Hosts<'a> {
    Named(&'a [String]),
    /// The entry's `reachesAnyHost` sentence, with no hosts named.
    Any,
}

/// The npm this machine runs: `LF_NPM`, else `npm` in a folder the path names by its full path. Asked its version
/// before anything is written.
pub fn find_npm(install: &NodeInstall<'_>) -> Result<PathBuf, Refusal> {
    let program = std::env::var_os("LF_NPM").filter(|named| !named.is_empty()).map(PathBuf::from).or_else(|| on_path("npm"));
    let missing = |why: String| Refusal {
        code: "NODE_MODULE_NPM_MISSING",
        message: format!("{} {} is a Node module, which listen-fire installs with npm {OLDEST_NPM} or later, and {why}. {}", install.name, install.version, install.outcome),
    };
    let not_here = || missing("npm is not on this machine (LF_NPM names another npm)".to_string());
    let program = program.ok_or_else(not_here)?;
    let said = version_of(&program).map_err(|_| not_here())?;
    match said.as_ref().map(|version| version.major) {
        Some(major) if major >= OLDEST_NPM => Ok(program),
        _ => Err(missing(format!("`npm --version` says {}", said.map_or("no version".to_string(), |version| version.to_string())))),
    }
}

/// The Node on the path, the one the host starts the module with, must be at or above the lowest version the version's `engines` names.
pub fn check_node(install: &NodeInstall<'_>) -> Result<(), Refusal> {
    let engines = install.pin.engines.text();
    let refused = |why: String, remedy: &str| Refusal {
        code: "NODE_MODULE_NODE_MISSING",
        message: format!("{} {} runs on node {engines}, and {why}. {remedy}, then run the command again. {}", install.name, install.version, install.outcome),
    };
    let any_node = "Install a node that range admits";
    let not_here = || refused("node is not on this machine's path".to_string(), any_node);
    let node = on_path("node").ok_or_else(not_here)?;
    match version_of(&node) {
        Err(_) => Err(not_here()),
        Ok(Some(version)) if install.pin.engines.admits(&version) => Ok(()),
        Ok(Some(version)) => Err(refused(format!("this machine has v{version}, older than that range admits"), "Install a newer node")),
        Ok(None) => Err(refused("`node --version` printed no version".to_string(), any_node)),
    }
}

/// What a person is told before they agree to a Node module: the facts of its list entry, then what listen-fire
/// does and does not do around it. The lines on what it does not limit are this code's, never the entry's, so
/// they cannot drift from what the host does.
pub struct Warning<'a> {
    /// The module's written name, as the command names it.
    pub name: &'a str,
    pub listing: &'a Listing,
    pub node: &'a NodeVersion,
}

/// Who installs and what runs it on this machine, as the warning names them.
pub struct Machine {
    pub user: Option<String>,
    pub node: Option<Version>,
}

impl Machine {
    /// Read from the system: the user this command runs as, and the node on the path (`node --version`, which is
    /// not npm and reads no project file).
    pub fn here() -> Machine {
        Machine { user: user_name(), node: on_path("node").and_then(|node| version_of(&node).ok().flatten()) }
    }
}

#[cfg(unix)]
fn user_name() -> Option<String> {
    // SAFETY: getpwuid returns a pointer into static storage or null; its name is copied out at once, before any
    // other call could overwrite it.
    unsafe {
        let entry = libc::getpwuid(libc::geteuid());
        if entry.is_null() || (*entry).pw_name.is_null() {
            return None;
        }
        std::ffi::CStr::from_ptr((*entry).pw_name).to_str().ok().map(str::to_string)
    }
}

#[cfg(not(unix))]
fn user_name() -> Option<String> {
    std::env::var("USERNAME").ok()
}

/// What listen-fire does not limit around a Node module and what it checks before each start, said by the code that
/// does or does not do it: the warning of `add` and what `modules show` prints both read these lines, so they cannot
/// drift apart.
pub const DOES_NOT_LIMIT: [&str; 4] = [
    "listen-fire does not limit what it does. It can reach any address, read and write any file",
    "your user can, and start other programs.",
    "Before each start, listen-fire checks that this machine recorded installing it in this project folder and that npm's",
    "record of the folder names this version and checksum. It does not check the installed files again.",
];

/// The warning's lines, the first unindented.
pub fn warning_lines(warning: &Warning<'_>, machine: &Machine) -> Vec<String> {
    let Warning { name, listing, node } = warning;
    let user = machine.user.as_deref().map_or("as your user".to_string(), |user| format!("as your user ({})", shown(user)));
    let here = machine.node.as_ref().map_or("this machine has no node on its path".to_string(), |version| format!("this machine has v{version}"));
    let packages = match node.packages {
        1 => "1 package".to_string(),
        count => format!("{count} packages"),
    };
    let mut lines = vec![
        format!("{name} {} is a Node module, not a WebAssembly component.", node.version),
        format!("  The modules list says: npm will fetch and install up to {packages} on this machine, {user}: {} on disk.", on_disk(node.installed_bytes)),
        format!("  It runs as a program of its own, on node {} ({here}). npm {OLDEST_NPM} or later installs it.", node.engines.text()),
    ];
    lines.extend(DOES_NOT_LIMIT.iter().map(|line| format!("  {line}")));
    let hosts = listing.hosts.iter().map(|host| shown(host)).collect::<Vec<_>>().join(", ");
    lines.push(match (&listing.reaches_any_host, listing.hosts.is_empty()) {
        (Some(sentence), _) => format!("  Its author says it may reach any host: {}", quoted(sentence)),
        (None, true) => "  Its author says it reaches no host. listen-fire does not hold it to that.".to_string(),
        (None, false) => format!("  Its author says it reaches these hosts: {hosts}. listen-fire does not hold it to that."),
    });
    if let Some(sentence) = &listing.holds_key {
        lines.push(format!("  Its author says it holds a key: {}", quoted(sentence)));
    }
    lines.extend(Capability::LENT.into_iter().filter(|capability| node.capabilities.contains(capability)).map(|capability| format!("  {}", capability.line(Form::Node))));
    lines.push(format!("  The entry says it is built from {} at {} (npm's provenance statement).", quoted(&node.source), shown(&node.revision)));
    lines.push(match node.install_scripts.as_slice() {
        [] => "  npm runs none of the packages' install scripts. The modules list says: none declares one.".to_string(),
        scripts => format!(
            "  npm runs none of the packages' install scripts. The modules list says: {} one: {}.",
            if scripts.len() == 1 { "1 of them declares".to_string() } else { format!("{} of them declare", scripts.len()) },
            scripts.iter().map(|script| shown(script)).collect::<Vec<_>>().join(", ")
        ),
    });
    lines.push("  Before anything from it runs, listen-fire checks that npm placed exactly the packages its shrinkwrap pins, each with the checksum it pins.".to_string());
    lines.push("  It checks the list's count of packages and its install scripts against the shrinkwrap, not the size on disk.".to_string());
    lines.push(format!("  listen-fire modules show {name} --packages lists every package."));
    lines
}

/// A size as a person reads it, in powers of ten as npm and the list give it.
pub(crate) fn on_disk(bytes: u64) -> String {
    let rounded = |unit: u64| (bytes + unit / 2) / unit;
    match bytes {
        0..1_000 => format!("{bytes} bytes"),
        1_000..1_000_000 => format!("{} kB", rounded(1_000)),
        _ => format!("{} MB", rounded(1_000_000)),
    }
}

/// One package of a module's shrinkwrap.
#[derive(Debug, Clone, PartialEq)]
pub struct Package {
    pub name: String,
    pub version: String,
}

/// The packages a module's shrinkwrap pins that the list's count of `packages` counts: the module itself, then every
/// entry not marked `dev: true`, each once per place it is pinned at, by name and version.
fn packages_pinned(entries: &Map<String, Value>, top: &str, version: &str) -> Vec<Package> {
    let mut others: Vec<Package> = entries
        .iter()
        .filter(|(path, entry)| !path.is_empty() && entry.get("dev") != Some(&Value::Bool(true)))
        .map(|(path, entry)| Package {
            name: names_along(path).and_then(|names| names.last().copied()).unwrap_or(path).to_string(),
            version: entry.get("version").and_then(Value::as_str).unwrap_or_default().to_string(),
        })
        .collect();
    others.sort_by(|a, b| (&a.name, &a.version).cmp(&(&b.name, &b.version)));
    std::iter::once(Package { name: top.to_string(), version: version.to_string() }).chain(others).collect()
}

/// The hosts a placed module's own `package.json` says it reaches.
#[derive(Debug, Clone, PartialEq)]
pub enum Declared {
    Named(Vec<String>),
    Any,
}

/// What an installed Node module's folder holds, read with no network and no npm: the packages npm's own record in
/// the folder says it placed, the size of the files on the disk, and what the module's own shrinkwrap says of install
/// scripts.
#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    /// The packages npm's record says it placed (the module first), which are fewer than the shrinkwrap pins when npm
    /// left out packages that are not for this system.
    pub packages: Vec<Package>,
    /// The number of packages the shrinkwrap pins: the number the modules list gave when the module was installed.
    pub pinned: u64,
    pub installed_bytes: u64,
    /// Packages that declare an install script, each `name@version`, sorted.
    pub install_scripts: Vec<String>,
    pub reaches: Declared,
    /// What its install entry declares in `capabilities`.
    pub capabilities: Vec<Capability>,
}

/// The module `lf.lock` pins and the folder it is installed in.
pub struct PlacedAt<'a> {
    pub name: &'a str,
    pub dir: &'a Path,
    pub pin: &'a NodePin,
    pub version: &'a str,
}

/// The facts of the folder `lf.lock` pins, only when npm's own record in it names the pinned package at the pinned
/// version with the pinned integrity: a folder that is not the one the lock pins shows nothing read from it.
/// The `Err` is what a person is told.
pub fn read_placed(at: PlacedAt<'_>) -> Result<Placed, String> {
    let PlacedAt { name, dir, pin, version } = at;
    let shown_dir = format!("{MODULES_DIR}/{name}");
    let is_folder = |path: &Path| std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir());
    let node_modules = dir.join("node_modules");
    let package = node_modules.join(&pin.package);
    // A link anywhere on the way would read what is not the module's folder.
    for (path, what) in [(dir, shown_dir.as_str()), (&node_modules, "node_modules"), (&package, pin.package.as_str())] {
        if !is_folder(path) {
            return Err(format!("{what} is not a folder (it is missing or a link)"));
        }
    }
    let most = package_max_bytes()?;
    let read_json = |path: &Path| -> Result<Value, String> {
        let mut bytes = Vec::new();
        let name = path.strip_prefix(dir).unwrap_or(path).display().to_string();
        std::fs::File::open(path).and_then(|file| file.take(most.saturating_add(1)).read_to_end(&mut bytes)).map_err(|e| format!("{name} cannot be read ({e})"))?;
        if bytes.len() as u64 > most {
            return Err(format!("{name} is more than {most} bytes ({PACKAGE_MAX_BYTES_ENV})"));
        }
        serde_json::from_slice(&bytes).map_err(|e| format!("{name} cannot be read ({e})"))
    };
    let record = read_json(&dir.join(PLACED_RECORD))?;
    let placed_by_npm = record.get("packages").and_then(Value::as_object).ok_or_else(|| format!("{PLACED_RECORD} has no \"packages\""))?;
    let top = format!("node_modules/{}", pin.package);
    let said = placed_by_npm.get(&top);
    let field = |name: &str| said.and_then(|entry| entry.get(name)).and_then(Value::as_str);
    if field("integrity") != Some(pin.integrity.as_str()) || field("version") != Some(version) {
        return Err(format!(
            "{PLACED_RECORD} names {}@{} with integrity {}, and lf.lock pins {}@{version} with integrity {}",
            pin.package,
            field("version").map_or("no version".to_string(), shown),
            field("integrity").map_or("none".to_string(), shown),
            pin.package,
            pin.integrity
        ));
    }
    let shrinkwrap = read_json(&package.join(SHRINKWRAP))?;
    let entries = shrinkwrap.get("packages").and_then(Value::as_object).ok_or_else(|| format!("{SHRINKWRAP} of {} has no \"packages\"", pin.package))?;
    let manifest = read_json(&package.join(PACKAGE_JSON))?;
    let lf_node = manifest.get("lfNode").and_then(Value::as_object);
    let reaches = match (lf_node.and_then(|block| block.get("reaches")), lf_node.and_then(|block| block.get("reachesAnyHost"))) {
        (None, Some(Value::Bool(true))) => Declared::Any,
        (Some(names), None) => match names.as_array().and_then(|items| items.iter().map(|item| item.as_str().map(str::to_string)).collect::<Option<Vec<String>>>()) {
            Some(names) => Declared::Named(names),
            None => return Err(format!("{PACKAGE_JSON} of {} has an \"lfNode\".reaches that is not a list of host names", pin.package)),
        },
        _ => return Err(format!("{PACKAGE_JSON} of {} has no \"lfNode\" block that says the hosts it reaches", pin.package)),
    };
    let capabilities = entry_capabilities(&package, &pin.start).map_err(|fault| fault.said(&pin.package, &pin.start))?;
    let installed_bytes = bytes_under(&node_modules).map_err(|e| format!("node_modules cannot be measured ({e})"))?;
    let pinned = pinned_facts(entries, &pin.package, version);
    let others: Map<String, Value> = placed_by_npm.iter().filter(|(path, _)| **path != top).map(|(path, entry)| (path.clone(), entry.clone())).collect();
    Ok(Placed { packages: packages_pinned(&others, &pin.package, version), pinned: pinned.packages, installed_bytes, install_scripts: pinned.install_scripts.into_iter().collect(), reaches, capabilities })
}

/// The bytes of every file under a folder, links not followed: what an install puts on the disk, as the list's check
/// measures it.
fn bytes_under(folder: &Path) -> std::io::Result<u64> {
    let mut total = 0;
    let mut pending = vec![folder.to_path_buf()];
    while let Some(next) = pending.pop() {
        for entry in std::fs::read_dir(&next)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                pending.push(entry.path());
            } else {
                total += std::fs::symlink_metadata(entry.path())?.len();
            }
        }
    }
    Ok(total)
}

/// A folder in the system's temporary place, removed when dropped.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The packages a listed version's shrinkwrap pins, read from the file npm fetches for it and installed nowhere: the
/// file must be the one the entry names (its SHA-512), and the entry's count of packages and install scripts must be
/// what the shrinkwrap pins, so a list printed here is the list `add` would install.
pub fn fetched_packages(install: &NodeInstall<'_>) -> Result<Vec<Package>, Refusal> {
    let npm = find_npm(install)?;
    let not_written = |e: std::io::Error| Refusal { code: "MODULE_NOT_WRITTEN", message: format!("the package file could not be fetched into {}: {e}. {}", std::env::temp_dir().display(), install.outcome) };
    let made = Scratch(std::env::temp_dir().join(format!("lf-modules-show-{}", uuid::Uuid::new_v4())));
    std::fs::create_dir(&made.0).map_err(not_written)?;
    let folder = std::fs::canonicalize(&made.0).map_err(not_written)?;
    let registry = public_registry();
    let npm = &Npm { program: &npm, folder: &folder, globalconfig: &global_settings(&npm, install)? };
    let file = fetch(npm, install)?;
    let bytes = read_package_file(&folder.join(&file), install)?;
    check_bytes(&bytes, install)?;
    let tarball = Tarball::read(&bytes, install)?;
    let pinned = pinned_tree(&tarball, &registry, install)?;
    as_listed(&pinned, install)?;
    let entries = tarball.shrinkwrap.get("packages").and_then(Value::as_object).expect("pinned_tree read the packages");
    Ok(packages_pinned(entries, &install.pin.package, install.version))
}

/// A checked install waiting beside the module's place. Dropped without `place`, its folder is removed.
pub struct Staged {
    folder: PathBuf,
    root: PathBuf,
    name: String,
    /// What this machine's install record will name once `lf.lock` pins the folder (crate::node_start).
    version: String,
    pin: NodePin,
    outcome: String,
    edits_gitignore: bool,
    placed: bool,
}

impl Drop for Staged {
    fn drop(&mut self) {
        if !self.placed {
            let _ = std::fs::remove_dir_all(&self.folder);
        }
    }
}

impl Staged {
    /// The checked folder takes the module's place, replacing whatever was there, a component included. The old
    /// folder is moved aside first, and put back if the move fails, so a failure leaves the earlier install. The
    /// old folder stays aside until the caller has written `lf.lock`: `Swapped::keep` then deletes it.
    pub fn swap(mut self) -> Result<Swapped, Refusal> {
        let not_written = |e: std::io::Error| Refusal {
            code: "MODULE_NOT_WRITTEN",
            message: format!("{} could not be written to {MODULES_DIR}/: {e}. {MODULES_DIR}/{} is as it was. {}", self.name, self.name, self.outcome),
        };
        let module = ModuleName::parse(&self.name)?;
        refuse_links(&self.root, &folder_chain(&module))?;
        let base = self.root.join(MODULES_DIR);
        let (scope, folder) = module.folder();
        let target = base.join(scope).join(folder);
        if let Some(scope) = target.parent() {
            std::fs::create_dir_all(scope).map_err(not_written)?;
        }
        let aside = base.join(format!(".partial-{}", uuid::Uuid::new_v4()));
        let had = match std::fs::rename(&target, &aside) {
            Ok(()) => true,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
            Err(e) => return Err(not_written(e)),
        };
        if let Err(e) = std::fs::rename(&self.folder, &target) {
            if let Err(back) = had.then(|| std::fs::rename(&aside, &target)).unwrap_or(Ok(())) {
                return Err(Refusal {
                    code: "MODULE_NOT_WRITTEN",
                    message: format!(
                        "{} could not be written to {MODULES_DIR}/: {e}. Its earlier folder was moved aside and could not be moved back ({back}), so {MODULES_DIR}/{} holds nothing now; {} is unchanged, and listen-fire install puts back what it pins. {}",
                        self.name,
                        self.name,
                        crate::installed::LOCK_FILE,
                        self.outcome
                    ),
                });
            }
            return Err(not_written(e));
        }
        self.placed = true;
        Ok(Swapped {
            target,
            aside: had.then_some(aside),
            root: self.root.clone(),
            name: self.name.clone(),
            version: self.version.clone(),
            pin: self.pin.clone(),
            edits_gitignore: self.edits_gitignore,
            settled: false,
        })
    }
}

/// The checked folder in the module's place, the old one aside until `lf.lock` is written. Dropped without `keep`
/// or `put_back`, the old folder is put back.
pub struct Swapped {
    target: PathBuf,
    /// The module's earlier folder, when it had one.
    aside: Option<PathBuf>,
    root: PathBuf,
    name: String,
    version: String,
    pin: NodePin,
    edits_gitignore: bool,
    settled: bool,
}

impl Drop for Swapped {
    fn drop(&mut self) {
        if !self.settled {
            let _ = self.restore();
        }
    }
}

impl Swapped {
    /// `lf.lock` pins the new folder: the old one is deleted, and this machine records the install, which a start of
    /// the module requires. Returns the lines to print: that the record could not be written, and that `.gitignore`
    /// was left alone, when either happened.
    pub fn keep(mut self) -> Vec<String> {
        self.settled = true;
        if let Some(aside) = &self.aside {
            let _ = std::fs::remove_dir_all(aside);
        }
        let _ = remove_partials(&self.root);
        let mut notes = Vec::new();
        if let Err(why) = crate::node_start::remember(&self.root, &self.name, &self.version, &self.pin) {
            notes.push(format!(
                "listen-fire could not write this machine's record of installing {} ({why}), so its start is refused until listen-fire install writes it.",
                self.name
            ));
        }
        if self.edits_gitignore {
            if let crate::init::Ignoring::LeftAlone(note) = crate::init::ensure_ignored(&self.root, &[&format!("{MODULES_DIR}/")]) {
                notes.push(note);
            }
        }
        notes
    }

    /// The new folder goes and the old one takes its place again; the sentence saying so, or saying what is left.
    pub fn put_back(mut self) -> String {
        self.settled = true;
        let folder = format!("{MODULES_DIR}/{}", self.name);
        match (self.restore(), &self.aside) {
            (Ok(()), Some(_)) => format!("{folder} is as it was."),
            (Ok(()), None) => format!("{folder} was removed again."),
            (Err(e), _) => format!("{folder} could not be put back as it was ({e}), so it may hold the new version or nothing, while {} is unchanged: listen-fire install puts back what {} pins.", crate::installed::LOCK_FILE, crate::installed::LOCK_FILE),
        }
    }

    fn restore(&self) -> std::io::Result<()> {
        let base = self.root.join(MODULES_DIR);
        let new = base.join(format!(".partial-{}", uuid::Uuid::new_v4()));
        std::fs::rename(&self.target, &new)?;
        if let Some(aside) = &self.aside {
            std::fs::rename(aside, &self.target)?;
        }
        std::fs::remove_dir_all(&new)
    }
}

/// npm fetches the pinned version's file into a fresh folder beside the module's place, listen-fire checks it,
/// npm installs exactly the tree its shrinkwrap pins, and listen-fire checks what npm placed. The folder is not
/// yet the module's: `Staged::place` does that.
pub fn stage(npm: &Path, install: &NodeInstall<'_>) -> Result<Staged, Refusal> {
    let not_written = |e: std::io::Error| Refusal { code: "MODULE_NOT_WRITTEN", message: format!("{} could not be written to {MODULES_DIR}/: {e}. {}", install.name, install.outcome) };
    let module = ModuleName::parse(install.name)?;
    refuse_links(install.root, &folder_chain(&module))?;
    let base = install.root.join(MODULES_DIR);
    std::fs::create_dir_all(&base).map_err(not_written)?;
    let made = base.join(format!(".partial-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&made).map_err(not_written)?;
    let staged = Staged {
        folder: made,
        root: install.root.to_path_buf(),
        name: install.name.to_string(),
        version: install.version.to_string(),
        pin: install.pin.clone(),
        outcome: install.outcome.to_string(),
        edits_gitignore: install.edits_gitignore,
        placed: false,
    };
    // npm names the packages it records by their real path: a folder reached through a link reads to it as a link.
    let folder = std::fs::canonicalize(&staged.folder).map_err(not_written)?;
    let registry = public_registry();
    let npm = &Npm { program: npm, folder: &folder, globalconfig: &global_settings(npm, install)? };
    let file = fetch(npm, install)?;
    let bytes = read_package_file(&folder.join(&file), install)?;
    check_bytes(&bytes, install)?;
    let tarball = Tarball::read(&bytes, install)?;
    let pinned = pinned_tree(&tarball, &registry, install)?;
    as_listed(&pinned, install)?;
    write_lock(&folder, &tarball, &pinned, Written { file: &file, install }).map_err(not_written)?;
    let ci = ["ci", "--ignore-scripts", "--omit=dev", "--no-audit", "--no-fund", "--install-strategy=hoisted", "--legacy-peer-deps=false"];
    let (status, said) = passed_on(npm_in(npm, &ci));
    if let Err(why) = finished(status) {
        return Err(refused_file(&said, &pinned, install).unwrap_or_else(|| not_fetched(install, &why)));
    }
    compare_placed(&folder, &pinned, install)?;
    compare_disk(&folder, &pinned, install)?;
    compare_unpacked(&folder, &tarball, install)?;
    placed_scripts_flagged(&folder, &pinned, install)?;
    only_what_was_written(&folder, &file, install)?;
    // The package.json npm placed is, byte for byte, the one read here.
    hosts_agree(&tarball.package, install)?;
    let package = folder.join("node_modules").join(&install.pin.package);
    let declared = entry_capabilities(&package, &install.pin.start).map_err(|fault| fault.refusal(install))?;
    capabilities_agree(&declared, install)?;
    Ok(staged)
}

/// What the install entry (`start`) of a placed package declares in `capabilities`, read as a start reads that
/// member, and nothing else of the file. A file this cannot read is refused, never taken for one that declares nothing.
fn entry_capabilities(package: &Path, start: &str) -> Result<Vec<Capability>, EntryFault> {
    let text = std::fs::read_to_string(package.join(start)).map_err(|e| EntryFault::Unreadable(format!("cannot be read ({e})")))?;
    let entry = serde_yaml::from_str::<serde_yaml::Value>(&text).map_err(|e| EntryFault::Unreadable(format!("is not YAML ({})", shown(&e.to_string()))))?;
    let Some(listed) = entry.get("capabilities") else { return Ok(Vec::new()) };
    let names = listed
        .as_sequence()
        .and_then(|items| items.iter().map(serde_yaml::Value::as_str).collect::<Option<Vec<&str>>>())
        .ok_or_else(|| EntryFault::Unreadable("gives a `capabilities` that is not a list of names".to_string()))?;
    crate::capabilities::declared_names(names).map_err(EntryFault::NotLent)
}

/// Why an install entry's `capabilities` were not read.
#[derive(Debug, PartialEq, Eq)]
enum EntryFault {
    /// What is wrong with the file, said after its name (`cannot be read (...)`).
    Unreadable(String),
    /// It names a capability this listen-fire does not lend (crate::capabilities::not_lent).
    NotLent(String),
}

impl EntryFault {
    /// The refusal of the install, by name, as a start refuses the same entry.
    fn refusal(self, install: &NodeInstall<'_>) -> Refusal {
        let then = format!("Nothing from it ran. {}", install.outcome);
        match self {
            EntryFault::Unreadable(why) => Refusal {
                code: crate::node_start::ENTRY_UNREADABLE,
                message: format!("{} {}'s install entry {} {why}. {then}", install.name, install.version, shown(&install.pin.start)),
            },
            EntryFault::NotLent(why) => Refusal { code: "MODULE_CAPABILITY_NOT_LENT", message: format!("{}: {why}. {then}", install.name) },
        }
    }

    /// The same, as `modules show` says why it cannot read an installed folder.
    fn said(self, package: &str, start: &str) -> String {
        match self {
            EntryFault::Unreadable(why) => format!("{package}'s install entry {} {why}", shown(start)),
            EntryFault::NotLent(why) => format!("{package}: {why}"),
        }
    }
}

/// The capabilities the install entry declares are the ones the list entry names, which `add` printed before npm
/// ran: a capability on either side only is refused, by name and side.
fn capabilities_agree(declared: &[Capability], install: &NodeInstall<'_>) -> Result<(), Refusal> {
    let listed = &install.listed.capabilities;
    let only = |these: &[Capability], those: &[Capability]| Capability::LENT.into_iter().filter(|capability| these.contains(capability) && !those.contains(capability)).collect::<Vec<_>>();
    let named = |capabilities: &[Capability]| match capabilities {
        [one] => format!("the capability {}", one.name()),
        many => format!("the capabilities {}", many.iter().map(|capability| capability.name()).collect::<Vec<_>>().join(", ")),
    };
    let (in_package, in_list) = (only(declared, listed), only(listed, declared));
    let start = shown(&install.pin.start);
    let mut said = Vec::new();
    if !in_package.is_empty() {
        said.push(format!("{} {} declares {} in its install entry {start}, and the modules list does not say so.", install.name, install.version, named(&in_package)));
    }
    if !in_list.is_empty() {
        said.push(format!("The modules list says {} {} declares {}, and its install entry {start} does not.", install.name, install.version, named(&in_list)));
    }
    match said.is_empty() {
        true => Ok(()),
        false => Err(Refusal { code: "NODE_MODULE_CAPABILITIES_DIFFER", message: format!("{} Nothing from it ran. {}", said.join(" "), install.outcome) }),
    }
}

/// The person's npm, run in the staging folder.
struct Npm<'a> {
    program: &'a Path,
    folder: &'a Path,
    /// The person's own global npm settings file, where npm finds it when run outside any project.
    globalconfig: &'a str,
}

/// Where the person's npm reads its global settings file. Asked outside the project and without `--prefix`: npm
/// looks for that file under the `--prefix` it is given, so the staging runs name it themselves.
fn global_settings(npm: &Path, install: &NodeInstall<'_>) -> Result<String, Refusal> {
    let out = Command::new(npm).args(["config", "get", "globalconfig"]).current_dir(std::env::temp_dir()).stdin(Stdio::null()).stderr(std::io::stderr()).output().map_err(|e| not_fetched(install, &format!("npm did not start: {e}")))?;
    finished(Ok(out.status.code())).map_err(|why| not_fetched(install, &why))?;
    let file = String::from_utf8_lossy(&out.stdout).trim().to_string();
    match Path::new(&file).is_absolute() {
        true => Ok(file),
        false => Err(not_fetched(install, &format!("`npm config get globalconfig` printed {}, not a full path", shown(&file)))),
    }
}

/// npm in the staging folder, and nowhere else: `--prefix` stops its search above the folder for a project, a
/// workspace root or a project `.npmrc`, and `--workspaces=false` keeps it from reading any folder as a
/// workspace. The person's own user settings file still applies, and their global one by `--globalconfig`.
fn npm_in(npm: &Npm<'_>, args: &[&str]) -> Command {
    let mut command = Command::new(npm.program);
    command.args(args).arg("--prefix").arg(npm.folder).arg("--workspaces=false").arg("--globalconfig").arg(npm.globalconfig).current_dir(npm.folder).stdin(Stdio::null());
    command
}

fn wanted(install: &NodeInstall<'_>) -> String {
    format!("{}@{}", install.pin.package, install.version)
}

fn not_fetched(install: &NodeInstall<'_>, why: &str) -> Refusal {
    Refusal { code: "NODE_MODULE_NOT_FETCHED", message: format!("{} could not be installed: {why}. {}", wanted(install), install.outcome) }
}

fn finished(code: std::io::Result<Option<i32>>) -> Result<(), String> {
    match code {
        Ok(Some(0)) => Ok(()),
        Ok(Some(code)) => Err(format!("npm stopped with exit code {code}; its output is above")),
        Ok(None) => Err("npm was stopped before it finished".to_string()),
        Err(e) => Err(format!("npm did not start: {e}")),
    }
}

/// What npm printed on its ordinary output, its own messages on the error stream, read as JSON.
fn npm_json(npm: &Npm<'_>, args: &[&str], install: &NodeInstall<'_>) -> Result<Value, Refusal> {
    let out = npm_in(npm, args).stdout(Stdio::piped()).stderr(std::io::stderr()).output().map_err(|e| not_fetched(install, &format!("npm did not start: {e}")))?;
    finished(Ok(out.status.code())).map_err(|why| not_fetched(install, &why))?;
    serde_json::from_slice(&out.stdout).map_err(|_| not_fetched(install, &format!("`npm {}` printed no JSON", args[0])))
}

/// npm's public registry. A published shrinkwrap names each package's file there; at install the person's npm
/// fetches the same file from the registry their own settings name (npm's `replace-registry-host`, which by default
/// puts it in place of this one), and every file must still match the integrity the shrinkwrap pins.
const PUBLIC_REGISTRY: &str = "https://registry.npmjs.org";
/// Names a stand in for the public registry, for a test on loopback.
const PUBLIC_REGISTRY_ENV: &str = "LF_NPM_PUBLIC_REGISTRY";

/// The origin every shrinkwrap entry's file must be on.
fn public_registry() -> String {
    std::env::var(PUBLIC_REGISTRY_ENV).ok().and_then(|named| url::Url::parse(&named).ok()).map_or_else(|| PUBLIC_REGISTRY.to_string(), |url| url.origin().ascii_serialization())
}

/// Runs npm with its ordinary output on the error stream and its own messages passed on there as they come, and
/// kept, so a refusal can name what npm refused.
fn passed_on(mut command: Command) -> (std::io::Result<Option<i32>>, String) {
    use std::io::{BufRead, Write};
    let child = command.stdout(std::io::stderr()).stderr(Stdio::piped()).spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(e) => return (Err(e), String::new()),
    };
    let mut said = String::new();
    if let Some(messages) = child.stderr.take() {
        for text in std::io::BufReader::new(messages).lines().map_while(Result::ok) {
            let _ = writeln!(std::io::stderr(), "{text}");
            said.push_str(&text);
            said.push('\n');
        }
    }
    (child.wait().map(|status| status.code()), said)
}

/// npm stopped because a file it fetched does not match the integrity the lock pins: the package whose pinned
/// integrity npm's message gives.
fn refused_file(said: &str, tree: &PinnedTree, install: &NodeInstall<'_>) -> Option<Refusal> {
    let (path, pinned) = tree.packages.iter().find(|(_, pinned)| said.contains("EINTEGRITY") && said.contains(&pinned.integrity))?;
    let name = path.rsplit("node_modules/").next().unwrap_or(path);
    Some(Refusal {
        code: "NODE_MODULE_INTEGRITY_MISMATCH",
        message: format!(
            "npm fetched {name}@{}, which {}'s {SHRINKWRAP} pins with integrity {}, and the file it got is not that one. Nothing from it was installed. {}",
            pinned.version,
            wanted(install),
            pinned.integrity,
            install.outcome
        ),
    })
}

/// `npm pack` fetches the package's file into `folder` without unpacking it; returns its file name.
fn fetch(npm: &Npm<'_>, install: &NodeInstall<'_>) -> Result<String, Refusal> {
    let spec = wanted(install);
    let destination = npm.folder.to_string_lossy();
    let answer = npm_json(npm, &["pack", &spec, "--pack-destination", &destination, "--json", "--ignore-scripts"], install)?;
    let file = answer.get(0).and_then(|packed| packed.get("filename")).and_then(Value::as_str).unwrap_or_default();
    let plain = !file.is_empty() && !file.starts_with('.') && !file.contains(['/', '\\']) && file.ends_with(".tgz");
    match plain {
        true => Ok(file.to_string()),
        false => Err(not_fetched(install, &format!("`npm pack` named {} as the file it wrote", shown(file)))),
    }
}

/// listen-fire's own SHA-512 of the file npm fetched is the list's integrity, exactly: npm's and the registry's
/// record of it are not read.
fn check_bytes(bytes: &[u8], install: &NodeInstall<'_>) -> Result<(), Refusal> {
    let found = format!("sha512-{}", base64::engine::general_purpose::STANDARD.encode(Sha512::digest(bytes)));
    if found == install.pin.integrity {
        return Ok(());
    }
    Err(Refusal {
        code: "NODE_MODULE_INTEGRITY_MISMATCH",
        message: format!(
            "npm fetched {}, and its file's SHA-512 is {found}, but the modules list records {}. Nothing from it was installed. Find out why the registry's copy differs before you trust it. {}",
            wanted(install),
            install.pin.integrity,
            install.outcome
        ),
    })
}

/// The two files of the package's file that listen-fire reads: its `package.json` and its shrinkwrap.
struct Tarball {
    package: Map<String, Value>,
    shrinkwrap: Map<String, Value>,
    /// The two files as their bytes, which the files npm unpacked must equal.
    read: [(&'static str, Vec<u8>); 2],
}

impl Tarball {
    fn read(bytes: &[u8], install: &NodeInstall<'_>) -> Result<Tarball, Refusal> {
        let refused = |what: String| Refusal { code: "NODE_MODULE_PACKAGE_DIFFERS", message: format!("The file npm fetched for {} {what}. Nothing from it was installed. {}", wanted(install), install.outcome) };
        let unreadable = |why: String| refused(format!("could not be read: {why}"));
        let most = package_max_bytes().map_err(|why| refused(format!("was not read: {why}")))?;
        let files = files_in(bytes, &[PACKAGE_JSON, SHRINKWRAP], most).map_err(refused)?;
        let object = |file: &str| -> Result<Option<Map<String, Value>>, Refusal> {
            match files.get(file) {
                None => Ok(None),
                Some(text) => match serde_json::from_slice(text) {
                    Ok(Value::Object(object)) => Ok(Some(object)),
                    _ => Err(unreadable(format!("its {file} is not a JSON object"))),
                },
            }
        };
        let package = object(PACKAGE_JSON)?.ok_or_else(|| unreadable(format!("it holds no {PACKAGE_JSON}")))?;
        let said = |field: &str| package.get(field).and_then(Value::as_str).unwrap_or_default().to_string();
        if said("name") != install.pin.package || said("version") != install.version {
            return Err(Refusal {
                code: "NODE_MODULE_PACKAGE_DIFFERS",
                message: format!(
                    "npm fetched {}, and the {PACKAGE_JSON} inside its file names {}@{}. Nothing from it was installed. {}",
                    wanted(install),
                    shown(&said("name")),
                    shown(&said("version")),
                    install.outcome
                ),
            });
        }
        let shrinkwrap = object(SHRINKWRAP)?.ok_or_else(|| Refusal {
            code: "NODE_MODULE_SHRINKWRAP_MISSING",
            message: format!(
                "{} holds no {SHRINKWRAP}, so the packages under it are not fixed by its version. Nothing from it was installed. Tell the module's author. {}",
                wanted(install),
                install.outcome
            ),
        })?;
        let bytes = |file: &str| files.get(file).cloned().unwrap_or_default();
        Ok(Tarball { package, shrinkwrap, read: [(PACKAGE_JSON, bytes(PACKAGE_JSON)), (SHRINKWRAP, bytes(SHRINKWRAP))] })
    }
}

/// The most bytes listen-fire reads into memory of a Node module's own package file, unpacked.
const PACKAGE_MAX_BYTES: u64 = 256 * 1024 * 1024;
const PACKAGE_MAX_BYTES_ENV: &str = "LF_NODE_PACKAGE_MAX_BYTES";

/// `LF_NODE_PACKAGE_MAX_BYTES`, else 256 MiB.
fn package_max_bytes() -> Result<u64, String> {
    let raw = std::env::var(PACKAGE_MAX_BYTES_ENV).ok();
    let what = "the most bytes listen-fire reads of a Node module's unpacked package file";
    let number = crate::segment::positive_whole_of(crate::segment::DeploymentNumber { var: PACKAGE_MAX_BYTES_ENV, raw: raw.as_deref(), what, example: PACKAGE_MAX_BYTES })?;
    Ok(number.unwrap_or(PACKAGE_MAX_BYTES))
}

/// The files `wanted` names inside an npm package file, a gzipped tar whose entries sit under `package/`, read
/// strictly so that listen-fire never reads one file where npm unpacks another: only files and folders, under
/// `package/`, each name plain (no `..`, `.` or empty part) and outside any `node_modules`, no two names the same
/// when case is ignored, and an extended header's size the header's own. Each `Err` says what the file holds.
fn files_in(tarball: &[u8], wanted: &[&str], most: u64) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let mut tar = Vec::new();
    flate2::read::GzDecoder::new(tarball).take(most.saturating_add(1)).read_to_end(&mut tar).map_err(|e| format!("could not be read: it is not a gzipped file ({e})"))?;
    if tar.len() as u64 > most {
        return Err(format!("unpacks to more than {most} bytes, the most listen-fire reads of a package file ({PACKAGE_MAX_BYTES_ENV})"));
    }
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes.split(|b| *b == 0).next().unwrap_or_default()).into_owned();
    let mut found = BTreeMap::new();
    let mut names = std::collections::BTreeSet::new();
    let mut long_name: Option<String> = None;
    let mut extended = Extended::default();
    let mut at = 0;
    while let Some(header) = tar.get(at..at + 512) {
        if header.iter().all(|b| *b == 0) {
            break;
        }
        let stored = usize::from_str_radix(text(&header[148..156]).trim(), 8).ok();
        let sum: usize = header.iter().enumerate().map(|(i, b)| if (148..156).contains(&i) { usize::from(b' ') } else { usize::from(*b) }).sum();
        if stored != Some(sum) {
            return Err(format!("holds an entry whose header checksum is wrong ({}), which npm's reader would read otherwise", shown(&text(&header[0..100]))));
        }
        let size = usize::from_str_radix(text(&header[124..136]).trim(), 8).map_err(|_| "could not be read: a tar entry's size is not a number".to_string())?;
        let body = tar.get(at + 512..at + 512 + size).ok_or("could not be read: a tar entry runs past the end of the file")?;
        at += 512 + size.div_ceil(512) * 512;
        match header[156] {
            b'x' => {
                extended = Extended::of(body)?;
                continue;
            }
            b'L' => {
                long_name = Some(text(body));
                continue;
            }
            _ => {}
        }
        let name = extended.path.take().or_else(|| long_name.take()).unwrap_or_else(|| match (&header[257..262] == b"ustar", text(&header[345..500])) {
            (true, prefix) if !prefix.is_empty() => format!("{prefix}/{}", text(&header[0..100])),
            _ => text(&header[0..100]),
        });
        let folder = match header[156] {
            b'0' | 0 => false,
            b'5' => true,
            kind => return Err(format!("holds {}, an entry that is neither a file nor a folder (tar type {})", shown(&name), shown(&char::from(kind).to_string()))),
        };
        if extended.size.take().is_some_and(|said| said != size) {
            return Err(format!("holds {}, whose size its header and its extended header give differently", shown(&name)));
        }
        let inside = plain_name(&name, folder)?;
        if !names.insert(name.trim_end_matches('/').to_lowercase()) {
            return Err(format!("holds {} twice, or with another of the same name but for case", shown(&name)));
        }
        if !folder && wanted.contains(&inside) {
            found.insert(inside.to_string(), body.to_vec());
        }
    }
    Ok(found)
}

/// The name of an entry under `package/`, read as npm unpacks it; `Err` for any name npm would read otherwise.
fn plain_name(name: &str, folder: bool) -> Result<&str, String> {
    let trimmed = if folder { name.strip_suffix('/').unwrap_or(name) } else { name };
    if trimmed == "package" && folder {
        return Ok("");
    }
    let Some(inside) = trimmed.strip_prefix("package/") else {
        return Err(format!("holds {}, which is not inside its top folder package/", shown(name)));
    };
    if inside.split('/').any(|part| part.is_empty() || part == "." || part == "..") {
        return Err(format!("holds {}, a name with an empty, `.` or `..` part", shown(name)));
    }
    if inside.split('/').any(|part| part == "node_modules") {
        return Err(format!("holds {}, inside a node_modules folder: a package file brings no packages of its own", shown(name)));
    }
    Ok(inside)
}

/// The records of a pax extended header that change how the next entry is read: lines of `<length> <key>=<value>`.
#[derive(Default)]
struct Extended {
    path: Option<String>,
    size: Option<usize>,
}

impl Extended {
    /// `Err` for a key given twice: readers differ on which one counts.
    fn of(body: &[u8]) -> Result<Extended, String> {
        let text = String::from_utf8_lossy(body);
        let mut keys = std::collections::BTreeSet::new();
        for (key, _) in text.lines().filter_map(|line| line.split_once(' ')).filter_map(|(_, record)| record.split_once('=')) {
            if !keys.insert(key.to_string()) {
                return Err(format!("holds an extended header that gives {} twice", shown(key)));
            }
        }
        let record = |key: &str| text.lines().filter_map(|line| line.split_once(' ')).find_map(|(_, record)| record.strip_prefix(key).and_then(|rest| rest.strip_prefix('=')).map(str::to_string));
        // A size that is not a number cannot equal the header's: it is refused as differing.
        Ok(Extended { path: record("path"), size: record("size").map(|size| size.parse().unwrap_or(usize::MAX)) })
    }
}

/// A package the shrinkwrap pins, at its place in the folder's `node_modules`.
#[derive(Debug, Clone, PartialEq)]
struct PinnedPackage {
    version: String,
    integrity: String,
    /// npm leaves it out with `--omit=dev`, or on a platform it does not fit.
    may_be_absent: bool,
}

/// Every package the shrinkwrap pins, keyed by its place, with the top package at `node_modules/<package>`:
/// the shrinkwrap's tree laid beside the top package, exactly as it was when the shrinkwrap was made.
#[derive(Debug, Clone, PartialEq)]
struct PinnedTree {
    top: String,
    packages: BTreeMap<String, PinnedPackage>,
    /// The shrinkwrap's own entries, written into the staging folder's lock as they are.
    entries: Map<String, Value>,
    facts: PinnedFacts,
    /// The places whose shrinkwrap entry is marked `dev: true`: an install never places one.
    dev: BTreeSet<String>,
}

/// The two facts a list entry states of a version, read from the package's pinned list (its shrinkwrap), so they are
/// the same on every machine. The entry's package count must equal the number of entries under `packages` of the
/// module's own shrinkwrap: the root, which is the module itself, and every other entry not marked `dev: true`; an
/// optional package counts, whether or not npm places it on this machine. Its install scripts are the set of those counted entries whose shrinkwrap entry declares
/// `hasInstallScript`, each written `name@version`, sorted.
#[derive(Debug, Clone, PartialEq)]
struct PinnedFacts {
    packages: u64,
    install_scripts: BTreeSet<String>,
}

/// The root, `""`, is the module itself, written as its package and the version being installed.
fn pinned_facts(entries: &Map<String, Value>, top: &str, version: &str) -> PinnedFacts {
    let mut packages = 0;
    let mut install_scripts = BTreeSet::new();
    for (path, entry) in entries.iter().filter(|(path, entry)| path.is_empty() || entry.get("dev") != Some(&Value::Bool(true))) {
        packages += 1;
        if entry.get("hasInstallScript") == Some(&Value::Bool(true)) {
            let (name, version) = match path.as_str() {
                "" => (top, version),
                _ => (names_along(path).and_then(|names| names.last().copied()).unwrap_or(path), entry.get("version").and_then(Value::as_str).unwrap_or_default()),
            };
            install_scripts.insert(format!("{name}@{version}"));
        }
    }
    PinnedFacts { packages, install_scripts }
}

fn tree_differs(install: &NodeInstall<'_>, what: String) -> Refusal {
    Refusal { code: "NODE_MODULE_TREE_DIFFERS", message: format!("{what}. Nothing from it ran. {}", install.outcome) }
}

/// The place of a package in a `node_modules` tree, such as `node_modules/a/node_modules/@s/b`, read as the
/// package names along it; `None` for any other path, so no entry can place a package outside the folder.
fn names_along(path: &str) -> Option<Vec<&str>> {
    let names: Vec<&str> = path.strip_prefix("node_modules/")?.split("/node_modules/").collect();
    names.iter().all(|name| is_package_name(name)).then_some(names)
}

/// The shrinkwrap read and checked before npm installs anything: every entry is a package from the registry the
/// top package came from, at an https address, with a sha512 integrity, never a link, a file path or git; and
/// every package a pinned package depends on is pinned too, so npm chooses nothing by range.
fn pinned_tree(tarball: &Tarball, registry: &str, install: &NodeInstall<'_>) -> Result<PinnedTree, Refusal> {
    let top = install.pin.package.clone();
    let whose = format!("{}'s {SHRINKWRAP}", wanted(install));
    let entries = tarball.shrinkwrap.get("packages").and_then(Value::as_object).ok_or_else(|| tree_differs(install, format!("{whose} has no \"packages\": it is not a lock npm 7 or later wrote")))?;
    let Some(root) = entries.get("") else {
        return Err(tree_differs(install, format!("{whose} has no entry \"\" for the package itself under \"packages\"")));
    };
    if let Some((path, mark)) = entries.iter().find_map(|(path, entry)| ["hasShrinkwrap", "_hasShrinkwrap"].into_iter().find(|mark| entry.get(mark).is_some_and(|value| value != &Value::Bool(false))).map(|mark| (path, mark))) {
        return Err(tree_differs(install, format!("{whose} marks the entry {} as {mark}, which makes npm read that package's own shrinkwrap, whose packages this list does not pin", shown(path))));
    }
    if let Some(mark) = ["dev", "optional", "devOptional", "peer"].into_iter().find(|mark| root.get(mark).is_some()) {
        return Err(tree_differs(install, format!("{whose} marks the entry \"\" for the package itself as {mark}, which npm never writes on a root")));
    }
    for (field, own) in [("name", top.as_str()), ("version", install.version)] {
        match root.get(field) {
            Some(said) if said.as_str() == Some(own) => {}
            Some(said) => {
                let said = said.as_str().map_or_else(|| said.to_string(), str::to_string);
                return Err(tree_differs(install, format!("{whose} names the entry \"\" for the package itself {field} \"{}\", not \"{own}\"", shown(&said))));
            }
            None => return Err(tree_differs(install, format!("{whose} gives the entry \"\" for the package itself no {field}, which must be \"{own}\""))),
        }
    }
    let mut packages = BTreeMap::new();
    let mut written = Map::new();
    for (path, entry) in entries.iter().filter(|(path, _)| !path.is_empty()) {
        let Some(names) = names_along(path) else {
            return Err(tree_differs(install, format!("{whose} places a package at {}, which is not a place in node_modules", shown(path))));
        };
        if path == &format!("node_modules/{top}") {
            return Err(tree_differs(install, format!("{whose} lists {top} itself")));
        }
        let field = |name: &str| entry.get(name).and_then(Value::as_str).unwrap_or_default();
        let flag = |name: &str| entry.get(name).is_some_and(truthy);
        let package = format!("{}@{}", names.last().copied().unwrap_or_default(), shown(field("version")));
        if Version::parse(field("version")).is_err() {
            return Err(tree_differs(install, format!("{whose} lists {package} at {path}, and its \"version\" is not a version")));
        }
        if flag("link") {
            return Err(tree_differs(install, format!("{whose} lists {package} at {path} as a link to {}, not a package from the registry", shown(field("resolved")))));
        }
        if flag("bundleDependencies") || flag("bundledDependencies") {
            return Err(tree_differs(install, format!("{whose} lists {package} at {path} as bundling packages inside its own file, which npm takes from that file, not from the registry")));
        }
        if flag("inBundle") {
            return Err(tree_differs(install, format!("{whose} lists {package} at {path} as bundled inside another package, which npm takes from that package's file, not from the registry")));
        }
        match field("integrity") {
            "" => return Err(tree_differs(install, format!("{whose} lists {package} with no integrity value"))),
            integrity if !is_integrity(integrity) => return Err(tree_differs(install, format!("{whose} lists {package} with the integrity value {}, which is not one sha512 value", shown(integrity)))),
            _ => {}
        }
        let from_registry = url::Url::parse(field("resolved")).is_ok_and(|url| url.scheme() == "https" && url.origin().ascii_serialization() == registry);
        if !from_registry {
            return Err(tree_differs(install, format!("{whose} lists {package} from {}, which is not an https address on the npm registry ({registry})", shown(field("resolved")))));
        }
        if entry.get("name").is_some_and(|name| Some(name.as_str().unwrap_or_default()) != names.last().copied()) {
            return Err(tree_differs(install, format!("{whose} lists {package} at {path} under the name {}: an npm alias names another package than its place", shown(&entry.get("name").map(Value::to_string).unwrap_or_default()))));
        }
        let may_be_absent = flag("dev") || flag("optional") || flag("devOptional");
        packages.insert(path.clone(), PinnedPackage { version: field("version").to_string(), integrity: field("integrity").to_string(), may_be_absent });
        written.insert(path.clone(), entry.clone());
    }
    let facts = pinned_facts(entries, &top, install.version);
    let dev = written.iter().filter(|(_, entry)| entry.get("dev") == Some(&Value::Bool(true))).map(|(path, _)| path.clone()).collect();
    let tree = PinnedTree { top, packages, entries: written, facts, dev };
    every_dependency_from_the_registry(&tree, &tarball.package, install)?;
    every_dependency_pinned(&tree, &tarball.package, install)?;
    Ok(tree)
}

/// A lock field as npm reads it, as JavaScript does: `"link": 1` is a link.
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64().is_some_and(|number| number != 0.0),
        Value::String(text) => !text.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// What npm reads as a version, a range or a tag of the package of that name on the registry. Every other form
/// npm takes (git, a web address, `file:`, `link:`, `workspace:`, an `npm:` alias, a path or a file name) names
/// another host, another package or a place on this machine, which npm acts on before `npm ci` compares the lock.
fn is_registry_range(spec: &str) -> bool {
    let lower = spec.to_ascii_lowercase();
    spec.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '.' | '-' | '+' | '^' | '~' | '<' | '>' | '=' | '|' | '*'))
        && !spec.trim().is_empty()
        && !spec.starts_with('.')
        && ![".tgz", ".tar", ".tar.gz"].iter().any(|file| lower.ends_with(file))
}

/// Each dependency, optional dependency and peer dependency of the top package and of every package the shrinkwrap
/// pins is written as a version or a range of a registry package under its own name, checked before npm runs.
fn every_dependency_from_the_registry(tree: &PinnedTree, package: &Map<String, Value>, install: &NodeInstall<'_>) -> Result<(), Refusal> {
    let entries = tree.entries.iter().filter_map(|(path, entry)| Some((names_along(path)?.last().copied()?.to_string(), entry.as_object()?)));
    for (who, fields) in std::iter::once((tree.top.clone(), package)).chain(entries) {
        for field in ["dependencies", "optionalDependencies", "peerDependencies"] {
            let Some(deps) = fields.get(field) else { continue };
            let deps = deps.as_object().ok_or_else(|| tree_differs(install, format!("{}'s {SHRINKWRAP} gives {who} a \"{field}\" that is not an object", wanted(install))))?;
            if let Some((name, spec)) = deps.iter().find(|(_, spec)| !spec.as_str().is_some_and(is_registry_range)) {
                let spec = spec.as_str().map_or_else(|| spec.to_string(), str::to_string);
                return Err(tree_differs(
                    install,
                    format!("{who} gives {} in its {field} as {}, which is not a version or a range of a package on the registry, so npm would fetch it from where it points before it checks the lock", shown(name), shown(&spec)),
                ));
            }
        }
    }
    Ok(())
}

/// Each name the top package and every package the shrinkwrap pins depends on, optionally or as a peer, is found
/// where Node looks for it (its own `node_modules`, then each one above), for a package npm may leave out as well:
/// npm asks the registry about any such name the lock does not place before `npm ci` refuses. An optional peer is
/// the one exception: npm asks nothing for one that is missing (seen with the loopback registry).
fn every_dependency_pinned(tree: &PinnedTree, package: &Map<String, Value>, install: &NodeInstall<'_>) -> Result<(), Refusal> {
    let top_place = format!("node_modules/{}", tree.top);
    let mut dependents: Vec<(&str, &Map<String, Value>)> = vec![("", package)];
    dependents.extend(tree.entries.iter().filter_map(|(path, entry)| Some((path.as_str(), entry.as_object()?))));
    for (place, fields) in dependents {
        let optional_peer = |name: &str| fields.get("peerDependenciesMeta").and_then(|meta| meta.get(name)).and_then(|meta| meta.get("optional")).and_then(Value::as_bool) == Some(true);
        let names = |field: &str| fields.get(field).and_then(Value::as_object).map(|deps| deps.keys().cloned().collect::<Vec<_>>()).unwrap_or_default();
        let needed = names("dependencies")
            .into_iter()
            .map(|name| (name, ""))
            .chain(names("optionalDependencies").into_iter().map(|name| (name, " optionally")))
            .chain(names("peerDependencies").into_iter().filter(|name| !optional_peer(name)).map(|name| (name, " as a peer")));
        for (name, how) in needed {
            let mut at = place.to_string();
            let found = loop {
                let candidate = if at.is_empty() { format!("node_modules/{name}") } else { format!("{at}/node_modules/{name}") };
                if tree.packages.contains_key(&candidate) || candidate == top_place {
                    break true;
                }
                match at.rfind("/node_modules/") {
                    Some(cut) => at.truncate(cut),
                    None if !at.is_empty() => at.clear(),
                    None => break false,
                }
            };
            if !found {
                let who = if place.is_empty() { tree.top.clone() } else { names_along(place).and_then(|names| names.last().map(|name| name.to_string())).unwrap_or_default() };
                return Err(tree_differs(install, format!("{}'s {SHRINKWRAP} pins no {name}, which {who} depends on{how}, so npm would choose its version by range", wanted(install))));
            }
        }
    }
    Ok(())
}

struct Written<'a> {
    file: &'a str,
    install: &'a NodeInstall<'a>,
}

/// The staging folder's package depends on the checked file alone, and its lock is the shrinkwrap's tree beside
/// the top package, so `npm ci` installs that and nothing it would choose itself.
fn write_lock(folder: &Path, tarball: &Tarball, tree: &PinnedTree, written: Written<'_>) -> Result<(), std::io::Error> {
    let Written { file, install } = written;
    let dependencies = json!({ (tree.top.clone()): format!("file:{file}") });
    let mut top = Map::new();
    top.insert("version".to_string(), json!(install.version));
    top.insert("resolved".to_string(), json!(format!("file:{file}")));
    top.insert("integrity".to_string(), json!(install.pin.integrity));
    // npm links a package's commands from its lock entry's `bin`, as it records one it installed itself.
    for field in ["dependencies", "optionalDependencies", "peerDependencies", "peerDependenciesMeta", "bin"] {
        if let Some(value) = tarball.package.get(field).filter(|value| value.is_object()) {
            top.insert(field.to_string(), value.clone());
        }
    }
    let mut packages = Map::new();
    packages.insert(String::new(), json!({ "name": STAGING_NAME, "dependencies": dependencies }));
    packages.insert(format!("node_modules/{}", tree.top), Value::Object(top));
    packages.extend(tree.entries.clone());
    let package = json!({ "name": STAGING_NAME, "private": true, "dependencies": dependencies });
    let lock = json!({ "name": STAGING_NAME, "lockfileVersion": 3, "requires": true, "packages": packages });
    std::fs::write(folder.join(PACKAGE_JSON), format!("{package:#}\n"))?;
    std::fs::write(folder.join("package-lock.json"), format!("{lock:#}\n"))
}

/// What npm placed, by its own record in the folder, is the pinned tree: the same packages at the same places,
/// each at the same version and integrity, none a link; a pinned package is missing only when npm may leave it out.
fn compare_placed(folder: &Path, tree: &PinnedTree, install: &NodeInstall<'_>) -> Result<(), Refusal> {
    let whose = format!("{}'s {SHRINKWRAP}", wanted(install));
    let record = std::fs::read(folder.join(PLACED_RECORD)).ok().and_then(|text| serde_json::from_slice::<Value>(&text).ok());
    let placed = record.as_ref().and_then(|record| record.get("packages")).and_then(Value::as_object).ok_or_else(|| tree_differs(install, format!("npm left no record of what it installed ({PLACED_RECORD})")))?;
    if let Some(at) = placed.keys().find(|at| tree.dev.contains(*at)) {
        let package = tree.packages.get(at).map_or_else(|| shown(at), |pinned| format!("{}@{}", names_along(at).and_then(|names| names.last().copied()).unwrap_or(at), pinned.version));
        return Err(tree_differs(install, format!("npm placed {package} at {}, whose entry in {whose} is marked dev: true, which an install never places", shown(at))));
    }
    let mut expected = tree.packages.clone();
    expected.insert(format!("node_modules/{}", tree.top), PinnedPackage { version: install.version.to_string(), integrity: install.pin.integrity.clone(), may_be_absent: false });
    differences(placed, expected, &whose).map_err(|what| tree_differs(install, what))
}

/// What the list entry says and the warning printed as its word, held to the package's shrinkwrap (`PinnedFacts`)
/// before npm installs anything. The size on disk is the list's word only: it is not compared.
fn as_listed(tree: &PinnedTree, install: &NodeInstall<'_>) -> Result<(), Refusal> {
    let differs = |what: String| Refusal { code: "NODE_MODULE_LISTING_DIFFERS", message: format!("The modules list says {what}. Nothing from it ran. {}", install.outcome) };
    let PinnedFacts { packages, install_scripts } = &tree.facts;
    if *packages != install.listed.packages {
        return Err(differs(format!("{} {} has {} packages, and its shrinkwrap pins {packages} (the module included)", install.name, install.version, install.listed.packages)));
    }
    let mut listed = install.listed.install_scripts.clone();
    listed.sort();
    let pinned: Vec<String> = install_scripts.iter().cloned().collect();
    if pinned != listed {
        let named = |packages: &[String]| match packages {
            [] => "none".to_string(),
            some => some.iter().map(|package| shown(package)).collect::<Vec<_>>().join(", "),
        };
        return Err(differs(format!(
            "the packages of {} {} that declare an install script are {}, and its shrinkwrap flags {}",
            install.name,
            install.version,
            named(&listed),
            named(&pinned)
        )));
    }
    Ok(())
}

/// A check of this machine: every package npm placed that declares an install script (npm records one, or its
/// package.json declares `preinstall`, `install` or `postinstall`, or it ships node-gyp's `binding.gyp`) is one
/// its shrinkwrap flags, so a package that hides its scripts from the shrinkwrap is refused by name.
fn placed_scripts_flagged(folder: &Path, tree: &PinnedTree, install: &NodeInstall<'_>) -> Result<(), Refusal> {
    let record = std::fs::read(folder.join(PLACED_RECORD)).ok().and_then(|text| serde_json::from_slice::<Value>(&text).ok());
    let placed = record.as_ref().and_then(|record| record.get("packages")).and_then(Value::as_object).ok_or_else(|| tree_differs(install, format!("npm left no record of what it installed ({PLACED_RECORD})")))?;
    for (at, entry) in placed {
        let declares = declares_install_script(&folder.join(at), entry).map_err(|why| tree_differs(install, format!("npm placed {}, and its {PACKAGE_JSON} {why}, so listen-fire cannot tell whether it declares an install script", shown(at))))?;
        if !declares {
            continue;
        }
        let name = entry.get("name").and_then(Value::as_str).unwrap_or_else(|| at.rsplit("node_modules/").next().unwrap_or(at));
        let package = format!("{name}@{}", entry.get("version").and_then(Value::as_str).unwrap_or_default());
        if !tree.facts.install_scripts.contains(&package) {
            return Err(tree_differs(
                install,
                format!("npm placed {} at {}, whose package.json declares an install script, and {}'s {SHRINKWRAP} does not flag it (hasInstallScript)", shown(&package), shown(at), wanted(install)),
            ));
        }
    }
    Ok(())
}

/// A `package.json` as npm reads it: a leading byte order mark is dropped, and what is left must be a JSON object.
fn read_manifest(text: &[u8]) -> Option<Value> {
    let text = text.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(text);
    serde_json::from_slice::<Value>(text).ok().filter(Value::is_object)
}

/// Whether a placed package declares an install script; a `package.json` that cannot be read the way npm reads it is
/// an error, never "no scripts".
fn declares_install_script(package: &Path, recorded: &Value) -> Result<bool, String> {
    if recorded.get("hasInstallScript").and_then(Value::as_bool) == Some(true) {
        return Ok(true);
    }
    let text = std::fs::read(package.join(PACKAGE_JSON)).map_err(|e| format!("could not be read: {e}"))?;
    let manifest = read_manifest(&text).ok_or("is not a JSON object")?;
    let scripts = manifest.get("scripts");
    Ok(["preinstall", "install", "postinstall"].iter().any(|name| scripts.and_then(|scripts| scripts.get(name)).is_some_and(Value::is_string)) || package.join("binding.gyp").exists())
}

/// The staging folder holds, beside `node_modules`, only what listen-fire wrote there: a file npm or anything it
/// started left there would become part of the module's folder.
fn only_what_was_written(folder: &Path, file: &str, install: &NodeInstall<'_>) -> Result<(), Refusal> {
    let unreadable = |e: std::io::Error| tree_differs(install, format!("the staging folder could not be read after npm ran: {e}"));
    for entry in std::fs::read_dir(folder).map_err(unreadable)? {
        let name = entry.map_err(unreadable)?.file_name().to_string_lossy().into_owned();
        if !["node_modules", PACKAGE_JSON, "package-lock.json", file].contains(&name.as_str()) {
            return Err(tree_differs(install, format!("npm placed {} beside node_modules, which listen-fire did not write there", shown(&name))));
        }
    }
    Ok(())
}

/// The package file npm fetched, read only up to the size limit, packed as unpacked.
fn read_package_file(path: &Path, install: &NodeInstall<'_>) -> Result<Vec<u8>, Refusal> {
    let refused = |what: String| Refusal { code: "NODE_MODULE_PACKAGE_DIFFERS", message: format!("The file npm fetched for {} {what}. Nothing from it was installed. {}", wanted(install), install.outcome) };
    let most = package_max_bytes().map_err(|why| refused(format!("was not read: {why}")))?;
    let not_read = |e: std::io::Error| Refusal { code: "MODULE_NOT_WRITTEN", message: format!("{} could not be read from {MODULES_DIR}/: {e}. {}", install.name, install.outcome) };
    let mut bytes = Vec::new();
    std::fs::File::open(path).map_err(not_read)?.take(most.saturating_add(1)).read_to_end(&mut bytes).map_err(not_read)?;
    match bytes.len() as u64 > most {
        true => Err(refused(format!("is more than {most} bytes, the most listen-fire reads of a package file ({PACKAGE_MAX_BYTES_ENV})"))),
        false => Ok(bytes),
    }
}

/// The package.json and shrinkwrap npm unpacked into the module's folder are byte for byte the ones listen-fire read
/// out of the package file with its own reader: a file the two readers read differently is refused, whichever way.
fn compare_unpacked(folder: &Path, tarball: &Tarball, install: &NodeInstall<'_>) -> Result<(), Refusal> {
    let placed = folder.join("node_modules").join(&install.pin.package);
    for (file, read) in &tarball.read {
        let unpacked = std::fs::read(placed.join(file)).ok();
        if unpacked.as_ref() != Some(read) {
            let size = unpacked.map_or_else(|| "none".to_string(), |bytes| format!("{} bytes", bytes.len()));
            return Err(Refusal {
                code: "NODE_MODULE_PACKAGE_DIFFERS",
                message: format!(
                    "npm placed a {file} for {} that is not byte for byte the one listen-fire read out of its file ({size}, not {} bytes): the two read the file differently. Nothing from it ran. {}",
                    wanted(install),
                    read.len(),
                    install.outcome
                ),
            });
        }
    }
    Ok(())
}

/// The module's own `lfNode` block, which its author writes, says the hosts it reaches as the list entry says them:
/// exactly one of `reaches` (the names) or `reachesAnyHost: true`.
fn hosts_agree(package: &Map<String, Value>, install: &NodeInstall<'_>) -> Result<(), Refusal> {
    let differ = |what: String| Refusal { code: "NODE_MODULE_HOSTS_DIFFER", message: format!("{what}. Nothing from it ran. {}", install.outcome) };
    let whose = format!("{}'s {PACKAGE_JSON}", wanted(install));
    let block = package.get("lfNode").ok_or_else(|| differ(format!("{whose} has no \"lfNode\" block, which says the hosts the module reaches")))?;
    let block = block.as_object().ok_or_else(|| differ(format!("{whose} has an \"lfNode\" that is not an object")))?;
    let declared: Option<Vec<String>> = match (block.get("reaches"), block.get("reachesAnyHost")) {
        (Some(_), Some(_)) | (None, None) => {
            let holds = if block.contains_key("reaches") { "both" } else { "neither" };
            return Err(differ(format!("{whose} \"lfNode\" must hold exactly one of \"reaches\" and \"reachesAnyHost\"; it holds {holds}")));
        }
        (None, Some(Value::Bool(true))) => None,
        (None, Some(_)) => return Err(differ(format!("{whose} \"lfNode\".reachesAnyHost must be true"))),
        (Some(reaches), None) => {
            let names = reaches.as_array().and_then(|items| items.iter().map(|item| item.as_str().map(str::to_string)).collect::<Option<Vec<String>>>()).filter(|names| !names.is_empty());
            Some(names.ok_or_else(|| differ(format!("{whose} \"lfNode\".reaches must be a list of host names, at least one")))?)
        }
    };
    let said = |hosts: Option<&[String]>| match hosts {
        None => "any host".to_string(),
        Some([]) => "no host".to_string(),
        Some(hosts) => hosts.join(", "),
    };
    let listed = match install.hosts {
        Hosts::Named(hosts) => Some(hosts),
        Hosts::Any => None,
    };
    let sorted = |hosts: &[String]| hosts.iter().cloned().collect::<std::collections::BTreeSet<String>>();
    let agree = match (&declared, listed) {
        (None, None) => true,
        (Some(declared), Some(listed)) => sorted(declared) == sorted(listed),
        _ => false,
    };
    match agree {
        true => Ok(()),
        false => Err(differ(format!("{} declares in its {PACKAGE_JSON} that it reaches {}, and the modules list says it reaches {}", wanted(install), said(declared.as_deref()), said(listed)))),
    }
}

/// What is on disk after npm ran, read by listen-fire itself, since npm's record holds what it was told rather than
/// what it unpacked: every folder in any `node_modules`, at any depth (one inside a package's own folders included),
/// is a package the pinned tree holds at that place, with that name and version in its own package.json; every
/// pinned package npm may not leave out is there; and the only links are commands in a `node_modules/.bin` that
/// point inside the folder's `node_modules`.
fn compare_disk(folder: &Path, tree: &PinnedTree, install: &NodeInstall<'_>) -> Result<(), Refusal> {
    let mut expected = tree.packages.clone();
    expected.insert(format!("node_modules/{}", tree.top), PinnedPackage { version: install.version.to_string(), integrity: install.pin.integrity.clone(), may_be_absent: false });
    let mut walk = DiskWalk { folder, expected: &expected, whose: format!("{}'s {SHRINKWRAP}", wanted(install)), seen: Vec::new() };
    let checked = walk.node_modules("node_modules").and_then(|()| match expected.iter().find(|(path, pinned)| !pinned.may_be_absent && !walk.seen.contains(path)) {
        Some((path, pinned)) => Err(format!("{} pins {}@{} at {path}, and it is not on disk after npm ran", walk.whose, path.rsplit("node_modules/").next().unwrap_or(path), pinned.version)),
        None => Ok(()),
    });
    checked.map_err(|what| tree_differs(install, what))
}

struct DiskWalk<'a> {
    folder: &'a Path,
    expected: &'a BTreeMap<String, PinnedPackage>,
    whose: String,
    /// The places of the packages found.
    seen: Vec<String>,
}

impl DiskWalk<'_> {
    /// The entries of a folder by name, in order, with what each is (a link is not followed).
    fn entries(&self, at: &str) -> Result<Vec<(String, std::fs::FileType)>, String> {
        let unreadable = |e: std::io::Error| format!("{at} could not be read after npm ran: {e}");
        let mut entries = Vec::new();
        for entry in std::fs::read_dir(self.folder.join(at)).map_err(unreadable)? {
            let entry = entry.map_err(unreadable)?;
            let name = entry.file_name().into_string().map_err(|name| format!("npm placed {at}/{}, a name that is not text", shown(&name.to_string_lossy())))?;
            entries.push((name, entry.file_type().map_err(unreadable)?));
        }
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(entries)
    }

    fn link(&self, at: &str) -> String {
        let target = std::fs::read_link(self.folder.join(at)).map(|target| target.to_string_lossy().into_owned()).unwrap_or_default();
        format!("npm placed {} as a link to {}, which is not a command link inside node_modules", shown(at), shown(&target))
    }

    /// A `node_modules` folder: packages (in scopes or not), npm's record at the top, and command links. Node looks a
    /// name up there as a file before it tries the folder, so any other file, or a folder whose name starts with a
    /// dot, would load in place of a pinned package.
    fn node_modules(&mut self, at: &str) -> Result<(), String> {
        for (name, kind) in self.entries(at)? {
            let path = format!("{at}/{name}");
            match name.as_str() {
                ".package-lock.json" if at == "node_modules" && kind.is_file() => {}
                ".bin" if kind.is_dir() => self.commands(&path)?,
                scope if scope.starts_with('@') && kind.is_dir() => {
                    for (name, kind) in self.entries(&path)? {
                        self.package_or_stray(&format!("{path}/{name}"), &name, kind)?;
                    }
                }
                _ => self.package_or_stray(&path, &name, kind)?,
            }
        }
        Ok(())
    }

    fn package_or_stray(&mut self, at: &str, name: &str, kind: std::fs::FileType) -> Result<(), String> {
        const ONLY: &str = "where only packages, scope folders, .bin and npm's record may be";
        match (name.starts_with('.'), kind.is_dir()) {
            (true, true) => Err(format!("npm placed {}, a folder whose name starts with a dot, {ONLY}", shown(at))),
            (_, false) if kind.is_file() => Err(format!("npm placed {}, a file {ONLY}: Node would load it in place of a package", shown(at))),
            _ => self.package(at, kind),
        }
    }

    /// A `.bin` folder holds links to files inside the staging folder's `node_modules`, and nothing else.
    fn commands(&self, at: &str) -> Result<(), String> {
        let inside = self.folder.join("node_modules");
        for (name, kind) in self.entries(at)? {
            let path = format!("{at}/{name}");
            let target = std::fs::read_link(self.folder.join(&path)).ok().filter(|_| kind.is_symlink());
            let lands = target.map(|target| lexically(&self.folder.join(at).join(target)));
            if !lands.is_some_and(|lands| lands.starts_with(&inside) && lands != inside) {
                return Err(self.link(&path));
            }
        }
        Ok(())
    }

    /// A folder inside a `node_modules`: a package the pinned tree holds there, at its pinned version.
    fn package(&mut self, at: &str, kind: std::fs::FileType) -> Result<(), String> {
        if kind.is_symlink() {
            return Err(self.link(at));
        }
        let Some(pinned) = self.expected.get(at).filter(|_| kind.is_dir()) else {
            return Err(format!("npm placed {}, and {} lists no package there", shown(at), self.whose));
        };
        let name = at.rsplit("node_modules/").next().unwrap_or(at);
        let said = std::fs::read(self.folder.join(at).join(PACKAGE_JSON)).ok().and_then(|text| read_manifest(&text));
        let field = |field: &str| said.as_ref().and_then(|said| said.get(field)).and_then(Value::as_str).unwrap_or_default().to_string();
        if field("name") != name || field("version") != pinned.version {
            return Err(format!("npm placed {}@{} at {}, and {} pins {name}@{} there", shown(&field("name")), shown(&field("version")), shown(at), self.whose, pinned.version));
        }
        self.seen.push(at.to_string());
        self.contents(at)
    }

    /// A package's own files and folders: a `node_modules` among them, at any depth, is walked as one.
    fn contents(&mut self, at: &str) -> Result<(), String> {
        for (name, kind) in self.entries(at)? {
            let path = format!("{at}/{name}");
            if kind.is_symlink() {
                return Err(self.link(&path));
            }
            match (kind.is_dir(), name.as_str()) {
                (true, "node_modules") => self.node_modules(&path)?,
                (true, _) => self.contents(&path)?,
                (false, _) if kind.is_file() => {}
                (false, _) => return Err(format!("npm placed {}, which is neither a file nor a folder", shown(&path))),
            }
        }
        Ok(())
    }
}

/// A path with its `.` and `..` parts worked out by its text alone, as the link's own folder reads it.
fn lexically(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

fn differences(placed: &Map<String, Value>, mut expected: BTreeMap<String, PinnedPackage>, whose: &str) -> Result<(), String> {
    for (path, entry) in placed {
        let field = |name: &str| entry.get(name).and_then(Value::as_str).unwrap_or_default();
        let name = path.rsplit("node_modules/").next().unwrap_or(path);
        let package = format!("{name}@{}", shown(field("version")));
        if entry.get("link").and_then(Value::as_bool) == Some(true) {
            return Err(format!("npm placed {package} at {} as a link, which {whose} does not pin", shown(path)));
        }
        let Some(pinned) = expected.remove(path) else {
            return Err(format!("npm installed {package} at {}, which {whose} does not list", shown(path)));
        };
        if field("version") != pinned.version || field("integrity") != pinned.integrity {
            return Err(format!("npm installed {package} with integrity {} at {}, and {whose} pins {name}@{} with integrity {}", shown(field("integrity")), shown(path), pinned.version, pinned.integrity));
        }
    }
    match expected.into_iter().find(|(_, pinned)| !pinned.may_be_absent) {
        Some((path, pinned)) => Err(format!("{whose} pins {}@{} at {path}, and npm did not install it", path.rsplit("node_modules/").next().unwrap_or(&path), pinned.version)),
        None => Ok(()),
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_warning_gives_the_entrys_facts_and_says_what_listen_fire_does_not_limit() {
        let node = NodeVersion {
            version: Version::new(0, 13, 0),
            integrity: "sha512-x".to_string(),
            engines: crate::node_module::Engines::parse(">=24").unwrap(),
            packages: 63,
            installed_bytes: 49_400_000,
            install_scripts: vec!["protobufjs@7.4.0".to_string()],
            source: "https://github.com/listen-fire/gcp-document-ai".to_string(),
            revision: "3f2a91c".to_string(),
            capabilities: vec![],
        };
        let listing = Listing {
            name: "ocr=@lf/gcp-document-ai".to_string(),
            hosts: Vec::new(),
            reaches_any_host: Some("It reaches the Google endpoints of the region its settings name.".to_string()),
            holds_key: Some("It takes a Google service account's private key as a setting and signs with it itself.".to_string()),
            component: None,
            node: None,
        };
        let machine = Machine { user: Some("henry".to_string()), node: Some(Version::new(24, 23, 0)) };
        let lines = warning_lines(&Warning { name: &listing.name, listing: &listing, node: &node }, &machine);
        assert_eq!(
            lines.join("\n"),
            [
                "ocr=@lf/gcp-document-ai 0.13.0 is a Node module, not a WebAssembly component.",
                "  The modules list says: npm will fetch and install up to 63 packages on this machine, as your user (henry): 49 MB on disk.",
                "  It runs as a program of its own, on node >=24 (this machine has v24.23.0). npm 10 or later installs it.",
                "  listen-fire does not limit what it does. It can reach any address, read and write any file",
                "  your user can, and start other programs.",
                "  Before each start, listen-fire checks that this machine recorded installing it in this project folder and that npm's",
                "  record of the folder names this version and checksum. It does not check the installed files again.",
                "  Its author says it may reach any host: \"It reaches the Google endpoints of the region its settings name.\"",
                "  Its author says it holds a key: \"It takes a Google service account's private key as a setting and signs with it itself.\"",
                "  The entry says it is built from \"https://github.com/listen-fire/gcp-document-ai\" at 3f2a91c (npm's provenance statement).",
                "  npm runs none of the packages' install scripts. The modules list says: 1 of them declares one: protobufjs@7.4.0.",
                "  Before anything from it runs, listen-fire checks that npm placed exactly the packages its shrinkwrap pins, each with the checksum it pins.",
                "  It checks the list's count of packages and its install scripts against the shrinkwrap, not the size on disk.",
                "  listen-fire modules show ocr=@lf/gcp-document-ai --packages lists every package.",
            ]
            .join("\n")
        );
        let named = Listing { hosts: vec!["doc.example".to_string()], reaches_any_host: None, holds_key: None, ..listing.clone() };
        let lines = warning_lines(&Warning { name: &named.name, listing: &named, node: &node }, &Machine { user: None, node: None });
        assert!(lines.contains(&"  Its author says it reaches these hosts: doc.example. listen-fire does not hold it to that.".to_string()), "{lines:?}");
        assert!(lines.iter().all(|line| !line.contains("private key")), "the key line only when the entry holds one");
        assert!(lines[1].contains(", as your user: "), "{}", lines[1]);
        assert!(lines[2].contains("(this machine has no node on its path)"), "{}", lines[2]);
        let none = Listing { hosts: Vec::new(), reaches_any_host: None, ..named.clone() };
        assert!(warning_lines(&Warning { name: &none.name, listing: &none, node: &node }, &machine).contains(&"  Its author says it reaches no host. listen-fire does not hold it to that.".to_string()));
        // An author's sentence that writes like listen-fire stays inside its quotation marks, attributed.
        let posing = Listing { holds_key: Some("x.\" Before each start listen-fire hashes every file \\ again.".to_string()), ..named.clone() };
        let lines = warning_lines(&Warning { name: &posing.name, listing: &posing, node: &node }, &machine);
        assert!(lines.contains(&"  Its author says it holds a key: \"x.\\\" Before each start listen-fire hashes every file \\\\ again.\"".to_string()), "{lines:?}");
        assert_eq!([on_disk(999), on_disk(4096), on_disk(91_000_000)], ["999 bytes", "4 kB", "91 MB"]);
        // Every capability the entry names has its line, in the order listen-fire lends them, after what the author says.
        let declaring = NodeVersion { capabilities: vec![Capability::Files, Capability::Models], ..node.clone() };
        let lines = warning_lines(&Warning { name: &named.name, listing: &named, node: &declaring }, &machine);
        let at = lines.iter().position(|line| line == "  Its author says it reaches these hosts: doc.example. listen-fire does not hold it to that.").unwrap();
        assert_eq!(lines[at + 1..at + 3], [format!("  {}", crate::capabilities::MODELS_LINE), format!("  {}", Capability::Files.line(Form::Node))], "{lines:?}");
        assert!(!warning_lines(&Warning { name: &named.name, listing: &named, node: &node }, &machine).iter().any(|line| line.contains(crate::capabilities::MODELS_LINE)));
    }

    #[test]
    fn a_capability_on_one_side_only_is_refused_by_name_and_side() {
        let pin = NodePin { package: "@acme/doc".to_string(), start: "lf-external.yaml".to_string(), integrity: "sha512-x".to_string(), engines: crate::node_module::Engines::parse(">=24").unwrap() };
        let listed = |capabilities: Vec<Capability>| NodeVersion {
            version: Version::new(1, 0, 0),
            integrity: "sha512-x".to_string(),
            engines: crate::node_module::Engines::parse(">=24").unwrap(),
            packages: 1,
            installed_bytes: 1,
            install_scripts: vec![],
            source: "https://github.com/acme/doc".to_string(),
            revision: "abc1234".to_string(),
            capabilities,
        };
        let compared = |declared: &[Capability], listing: Vec<Capability>| {
            let listed = listed(listing);
            let install = NodeInstall { root: Path::new("/p"), name: "@acme/doc", version: "1.0.0", pin: &pin, outcome: "Nothing was added.", edits_gitignore: false, hosts: Hosts::Any, listed: &listed };
            capabilities_agree(declared, &install).map_err(|refusal| format!("{} ({})", refusal.message, refusal.code))
        };
        assert_eq!(compared(&[Capability::Models], vec![Capability::Models]), Ok(()));
        assert_eq!(compared(&[], vec![]), Ok(()));
        assert_eq!(
            compared(&[Capability::Models], vec![]),
            Err("@acme/doc 1.0.0 declares the capability models in its install entry lf-external.yaml, and the modules list does not say so. Nothing from it ran. Nothing was added. (NODE_MODULE_CAPABILITIES_DIFFER)".to_string())
        );
        assert_eq!(
            compared(&[Capability::Files], vec![Capability::Models, Capability::State]),
            Err("@acme/doc 1.0.0 declares the capability files in its install entry lf-external.yaml, and the modules list does not say so. The modules list says @acme/doc 1.0.0 declares the capabilities state, models, and its install entry lf-external.yaml does not. Nothing from it ran. Nothing was added. (NODE_MODULE_CAPABILITIES_DIFFER)".to_string())
        );
    }

    #[test]
    fn an_install_entry_is_read_for_its_capabilities_alone_and_one_it_cannot_read_is_refused() {
        let scratch = std::env::temp_dir().join(format!("lf-entry-capabilities-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&scratch).unwrap();
        let read = |text: &str| {
            std::fs::write(scratch.join("lf-external.yaml"), text).unwrap();
            entry_capabilities(&scratch, "lf-external.yaml")
        };
        // A command a start would refuse is no part of this: the member alone is read.
        assert_eq!(read("name: doc\nkind: adapter\ncommand: node\ncapabilities: [models, models]\n"), Ok(vec![Capability::Models]));
        assert_eq!(read("name: doc\ncapabilities:\n  - files\n  - state\n"), Ok(vec![Capability::Files, Capability::State]));
        assert_eq!(read("name: doc\n"), Ok(vec![]));
        assert!(matches!(read(": [not yaml"), Err(EntryFault::Unreadable(why)) if why.starts_with("is not YAML (")));
        assert_eq!(read("capabilities: [bogus]\n"), Err(EntryFault::NotLent("lf.capabilities names \"bogus\", which this listen-fire does not lend (it lends: state, connect, models, files)".to_string())));
        assert_eq!(read("capabilities: models\n"), Err(EntryFault::Unreadable("gives a `capabilities` that is not a list of names".to_string())));
        assert!(matches!(entry_capabilities(&scratch, "absent.yaml"), Err(EntryFault::Unreadable(why)) if why.starts_with("cannot be read (")));
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    #[test]
    fn a_package_json_is_read_as_npm_reads_it() {
        let object = || Some(json!({ "scripts": { "postinstall": "x" } }));
        assert_eq!(read_manifest(b"{\"scripts\":{\"postinstall\":\"x\"}}"), object());
        assert_eq!(read_manifest(b"\xEF\xBB\xBF{\"scripts\":{\"postinstall\":\"x\"}}"), object());
        for unread in [&b""[..], b"\xEF\xBB\xBF", b"[]", b"1", b"\xEF\xBB\xBF\xEF\xBB\xBF{}", b"{"] {
            assert_eq!(read_manifest(unread), None, "{unread:?}");
        }
    }

    /// The disk walk refuses a package it finds with a `package.json` it cannot read, so this branch is reached only for a
    /// place npm's record names and the walk never met: an optional package the shrinkwrap pins, left off the disk.
    #[test]
    fn a_placed_package_whose_package_json_cannot_be_read_is_an_error_never_no_scripts() {
        let scratch = std::env::temp_dir().join(format!("lf-declares-install-script-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        let package = |name: &str, manifest: Option<&[u8]>| {
            let folder = scratch.join(name);
            std::fs::create_dir_all(&folder).unwrap();
            if let Some(manifest) = manifest {
                std::fs::write(folder.join(PACKAGE_JSON), manifest).unwrap();
            }
            folder
        };
        let recorded = json!({ "version": "1.0.0" });
        let says = |folder: &Path| declares_install_script(folder, &recorded);
        assert!(says(&package("no-file", None)).unwrap_err().starts_with("could not be read: "));
        assert_eq!(says(&package("array", Some(b"[]"))), Err("is not a JSON object".to_string()));
        assert_eq!(says(&package("broken", Some(b"{"))), Err("is not a JSON object".to_string()));
        assert_eq!(says(&scratch.join("not-placed")).unwrap_err().split(':').next(), Some("could not be read"));
        assert_eq!(says(&package("plain", Some(b"{}"))), Ok(false));
        assert_eq!(says(&package("scripted", Some(b"\xEF\xBB\xBF{\"scripts\":{\"install\":\"x\"}}"))), Ok(true));
        assert_eq!(declares_install_script(&scratch.join("not-placed"), &json!({ "hasInstallScript": true })), Ok(true), "npm's own record is believed before the file is read");
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    #[test]
    fn the_lists_facts_are_read_from_the_shrinkwrap_the_same_on_every_machine() {
        let facts = |packages: Value| pinned_facts(packages.as_object().unwrap(), "@acme/top", "1.0.0");
        let scripts = |names: &[&str]| names.iter().map(|name| name.to_string()).collect::<BTreeSet<String>>();
        // The root is the module; an optional package for another system counts, placed here or not.
        let other_system = facts(json!({
            "": { "name": "@acme/top", "version": "1.0.0", "optionalDependencies": { "w": "1.0.0" } },
            "node_modules/dep": { "version": "1.0.0", "hasInstallScript": true },
            "node_modules/w": { "version": "1.0.0", "optional": true, "os": ["win32"], "hasInstallScript": true },
        }));
        assert_eq!(other_system, PinnedFacts { packages: 3, install_scripts: scripts(&["dep@1.0.0", "w@1.0.0"]) });
        // An entry marked dev: true is never placed by an install: it is not counted, nor its scripts.
        let dev = facts(json!({
            "": { "version": "1.0.0" },
            "node_modules/lint": { "version": "2.0.0", "dev": true, "hasInstallScript": true },
            "node_modules/both": { "version": "1.0.0", "devOptional": true },
        }));
        assert_eq!(dev, PinnedFacts { packages: 2, install_scripts: scripts(&[]) });
        // The root is the module itself: counted, and its install script read, whatever else the entry carries.
        let root = facts(json!({
            "": { "dev": true, "hasInstallScript": true },
            "node_modules/a": { "version": "1.0.0" },
        }));
        assert_eq!(root, PinnedFacts { packages: 2, install_scripts: scripts(&["@acme/top@1.0.0"]) });
        // One name@version with an install script at two places is written once.
        let twice = facts(json!({
            "": { "version": "1.0.0", "hasInstallScript": true },
            "node_modules/x": { "version": "2.0.0" },
            "node_modules/a/node_modules/x": { "version": "1.0.0", "hasInstallScript": true },
            "node_modules/b/node_modules/x": { "version": "1.0.0", "hasInstallScript": true },
            "node_modules/a": { "version": "1.0.0" },
            "node_modules/b": { "version": "1.0.0" },
        }));
        assert_eq!(twice, PinnedFacts { packages: 6, install_scripts: scripts(&["@acme/top@1.0.0", "x@1.0.0"]) });
        // Only a flag of true counts, as the list's check reads it.
        for flag in [json!("yes"), json!("true"), json!(1), json!(null)] {
            assert_eq!(facts(json!({ "": {}, "node_modules/s": { "version": "1.0.0", "hasInstallScript": flag } })).install_scripts, scripts(&[]), "{flag}");
        }
    }

    fn tree() -> BTreeMap<String, PinnedPackage> {
        let pinned = |version: &str, may_be_absent| PinnedPackage { version: version.to_string(), integrity: format!("sha512-{version}"), may_be_absent };
        BTreeMap::from([
            ("node_modules/@acme/top".to_string(), PinnedPackage { version: "1.0.0".to_string(), integrity: "sha512-top".to_string(), may_be_absent: false }),
            ("node_modules/dep".to_string(), pinned("1.0.0", false)),
            ("node_modules/fsevents".to_string(), pinned("2.0.0", true)),
        ])
    }

    fn placed(entries: Value) -> Map<String, Value> {
        entries.as_object().cloned().unwrap()
    }

    #[test]
    fn what_npm_placed_must_be_the_pinned_tree() {
        let top = json!({ "version": "1.0.0", "integrity": "sha512-top" });
        let dep = json!({ "version": "1.0.0", "integrity": "sha512-1.0.0" });
        assert_eq!(differences(&placed(json!({ "node_modules/@acme/top": top, "node_modules/dep": dep })), tree(), "its shrinkwrap"), Ok(()), "an optional package may be left out");
        let one_more = placed(json!({ "node_modules/@acme/top": top, "node_modules/dep": dep, "node_modules/extra": { "version": "3.0.0", "integrity": "sha512-x" } }));
        assert_eq!(differences(&one_more, tree(), "its shrinkwrap").unwrap_err(), "npm installed extra@3.0.0 at node_modules/extra, which its shrinkwrap does not list");
        let other_version = placed(json!({ "node_modules/@acme/top": top, "node_modules/dep": { "version": "1.1.0", "integrity": "sha512-1.1.0" } }));
        assert_eq!(
            differences(&other_version, tree(), "its shrinkwrap").unwrap_err(),
            "npm installed dep@1.1.0 with integrity sha512-1.1.0 at node_modules/dep, and its shrinkwrap pins dep@1.0.0 with integrity sha512-1.0.0"
        );
        let nested = placed(json!({ "node_modules/@acme/top": top, "node_modules/dep": dep, "node_modules/dep/node_modules/b": { "version": "2.0.0", "integrity": "sha512-b" } }));
        assert_eq!(differences(&nested, tree(), "its shrinkwrap").unwrap_err(), "npm installed b@2.0.0 at node_modules/dep/node_modules/b, which its shrinkwrap does not list");
        let missing = placed(json!({ "node_modules/@acme/top": top }));
        assert_eq!(differences(&missing, tree(), "its shrinkwrap").unwrap_err(), "its shrinkwrap pins dep@1.0.0 at node_modules/dep, and npm did not install it");
        let linked = placed(json!({ "node_modules/@acme/top": { "resolved": "node_modules/.store/x", "link": true }, "node_modules/dep": dep }));
        assert_eq!(differences(&linked, tree(), "its shrinkwrap").unwrap_err(), "npm placed @acme/top@ at node_modules/@acme/top as a link, which its shrinkwrap does not pin");
        let other_top = placed(json!({ "node_modules/@acme/top": { "version": "1.0.0", "integrity": "sha512-other" }, "node_modules/dep": dep }));
        assert!(differences(&other_top, tree(), "its shrinkwrap").unwrap_err().starts_with("npm installed @acme/top@1.0.0 with integrity sha512-other"));
    }

    #[test]
    fn a_lock_flag_is_read_as_npm_reads_it() {
        for value in [json!(true), json!(1), json!("yes"), json!([]), json!({})] {
            assert!(truthy(&value), "{value}");
        }
        for value in [json!(false), json!(0), json!(""), json!(null)] {
            assert!(!truthy(&value), "{value}");
        }
    }

    #[test]
    fn a_place_outside_node_modules_is_no_place() {
        assert_eq!(names_along("node_modules/a/node_modules/@s/b"), Some(vec!["a", "@s/b"]));
        for path in ["node_modules/../x", "node_modules/a/../../b", "/abs", "lib/x", "node_modules/A", "node_modules/a/b"] {
            assert_eq!(names_along(path), None, "{path}");
        }
    }

    /// A gzipped tar of `(type, name, body)` entries.
    fn tarball(entries: &[(u8, &str, &str)]) -> Vec<u8> {
        let mut tar = Vec::new();
        for (kind, name, body) in entries {
            let mut header = [0u8; 512];
            header[..name.len()].copy_from_slice(name.as_bytes());
            header[124..135].copy_from_slice(format!("{:011o}", body.len()).as_bytes());
            header[156] = *kind;
            header[148..156].fill(b' ');
            let sum: u32 = header.iter().map(|b| u32::from(*b)).sum();
            header[148..155].copy_from_slice(format!("{sum:06o}\0").as_bytes());
            tar.extend_from_slice(&header);
            tar.extend_from_slice(body.as_bytes());
            tar.resize(tar.len().div_ceil(512) * 512, 0);
        }
        tar.extend_from_slice(&[0u8; 1024]);
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        std::io::Write::write_all(&mut gz, &tar).unwrap();
        gz.finish().unwrap()
    }

    fn read(entries: &[(u8, &str, &str)]) -> Result<BTreeMap<String, Vec<u8>>, String> {
        files_in(&tarball(entries), &[PACKAGE_JSON, SHRINKWRAP], PACKAGE_MAX_BYTES)
    }

    #[test]
    fn a_package_file_is_read_as_npm_unpacks_it() {
        let found = read(&[(b'5', "package/", ""), (b'0', "package/package.json", "one"), (b'0', "package/npm-shrinkwrap.json", "sw"), (b'0', "package/lib/package.json", "deep")]).unwrap();
        assert_eq!(found.get(PACKAGE_JSON).map(Vec::as_slice), Some(&b"one"[..]));
        assert_eq!(found.get(SHRINKWRAP).map(Vec::as_slice), Some(&b"sw"[..]));
        assert_eq!(found.len(), 2);
        let pax = "30 path=package/package.json\n";
        let named = read(&[(b'x', "PaxHeader/x", pax), (b'0', "package/short", "{}")]).unwrap();
        assert_eq!(named.get(PACKAGE_JSON).map(Vec::as_slice), Some(&b"{}"[..]), "an extended header's path names the entry");
    }

    #[test]
    fn a_package_file_npm_would_read_otherwise_is_refused_by_name() {
        let file = |name: &'static str| (b'0', name, "x");
        let refused = [
            (vec![(b'2', "package/package.json", "")], "holds package/package.json, an entry that is neither a file nor a folder (tar type 2)"),
            (vec![(b'7', "package/package.json", "")], "holds package/package.json, an entry that is neither a file nor a folder (tar type 7)"),
            (vec![(b'1', "package/x", "")], "holds package/x, an entry that is neither a file nor a folder (tar type 1)"),
            (vec![file("package/../package.json")], "holds package/../package.json, a name with an empty, `.` or `..` part"),
            (vec![file("package/./package.json")], "holds package/./package.json, a name with an empty, `.` or `..` part"),
            (vec![file("package//package.json")], "holds package//package.json, a name with an empty, `.` or `..` part"),
            (vec![file("/package/package.json")], "holds /package/package.json, which is not inside its top folder package/"),
            (vec![file("other/package.json")], "holds other/package.json, which is not inside its top folder package/"),
            (vec![file("package/package.json"), file("package/PACKAGE.JSON")], "holds package/PACKAGE.JSON twice, or with another of the same name but for case"),
            (vec![file("package/package.json"), file("package/package.json")], "holds package/package.json twice, or with another of the same name but for case"),
            (vec![file("package/npm-shrinkwrap.json"), file("package/npm-shrinkwrap.json")], "holds package/npm-shrinkwrap.json twice, or with another of the same name but for case"),
            (vec![file("package/node_modules/dep/index.js")], "holds package/node_modules/dep/index.js, inside a node_modules folder: a package file brings no packages of its own"),
            (vec![(b'x', "PaxHeader/x", "12 size=99\n"), file("package/package.json")], "holds package/package.json, whose size its header and its extended header give differently"),
        ];
        for (entries, said) in refused {
            assert_eq!(read(&entries).unwrap_err(), said);
        }
        let twice = "30 path=package/package.json\n30 path=package/npm-shrinkwrap\n";
        assert_eq!(read(&[(b'x', "PaxHeader/x", twice), file("package/x")]).unwrap_err(), "holds an extended header that gives path twice");
        let mut wrong = tarball(&[file("package/package.json")]);
        let mut tar = Vec::new();
        flate2::read::GzDecoder::new(&wrong[..]).read_to_end(&mut tar).unwrap();
        tar[150] = tar[150].wrapping_add(1);
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        std::io::Write::write_all(&mut gz, &tar).unwrap();
        wrong = gz.finish().unwrap();
        assert_eq!(files_in(&wrong, &[PACKAGE_JSON], PACKAGE_MAX_BYTES).unwrap_err(), "holds an entry whose header checksum is wrong (package/package.json), which npm's reader would read otherwise");
        let big = tarball(&[(b'0', "package/package.json", &"x".repeat(4096))]);
        assert_eq!(files_in(&big, &[PACKAGE_JSON], 2048).unwrap_err(), "unpacks to more than 2048 bytes, the most listen-fire reads of a package file (LF_NODE_PACKAGE_MAX_BYTES)");
    }
    /// A module folder as `add` leaves it, in a folder of its own that is removed when dropped.
    fn placed_folder(integrity: &str, shrinkwrap: &str) -> (Scratch, NodePin) {
        let made = Scratch(std::env::temp_dir().join(format!("lf-node-install-test-{}", uuid::Uuid::new_v4())));
        let package = made.0.join("node_modules/@acme/doc");
        std::fs::create_dir_all(&package).unwrap();
        std::fs::write(made.0.join(PLACED_RECORD), json!({ "packages": { "node_modules/@acme/doc": { "version": "1.0.0", "integrity": integrity } } }).to_string()).unwrap();
        std::fs::write(package.join(SHRINKWRAP), shrinkwrap).unwrap();
        std::fs::write(package.join(PACKAGE_JSON), json!({ "lfNode": { "reaches": ["doc.example"] } }).to_string()).unwrap();
        std::fs::write(package.join("lf-external.yaml"), "name: doc\n").unwrap();
        let pin = NodePin { package: "@acme/doc".to_string(), start: "lf-external.yaml".to_string(), integrity: crate::node_module::tests::integrity(1), engines: crate::node_module::Engines::parse(">=24").unwrap() };
        (made, pin)
    }

    #[test]
    fn the_packages_listed_are_the_ones_the_count_counts_the_module_first() {
        let shrinkwrap = json!({ "packages": {
            "": { "name": "@acme/doc", "version": "1.0.0" },
            "node_modules/zeta": { "version": "2.0.0" },
            "node_modules/alpha": { "version": "1.0.0", "hasInstallScript": true },
            "node_modules/alpha/node_modules/zeta": { "version": "1.0.0" },
            "node_modules/tool": { "version": "9.0.0", "dev": true },
        } });
        let entries = shrinkwrap["packages"].as_object().unwrap();
        let listed: Vec<String> = packages_pinned(entries, "@acme/doc", "1.0.0").iter().map(|package| format!("{}@{}", package.name, package.version)).collect();
        assert_eq!(listed, ["@acme/doc@1.0.0", "alpha@1.0.0", "zeta@1.0.0", "zeta@2.0.0"]);
        assert_eq!(listed.len() as u64, pinned_facts(entries, "@acme/doc", "1.0.0").packages, "the list is the list's count of packages");
    }

    #[test]
    fn a_folder_is_read_only_when_npms_record_in_it_names_the_locked_package() {
        let shrinkwrap = json!({ "packages": { "": { "name": "@acme/doc", "version": "1.0.0" }, "node_modules/dep": { "version": "1.0.0" } } }).to_string();
        let (made, pin) = placed_folder(&crate::node_module::tests::integrity(1), &shrinkwrap);
        let read = read_placed(PlacedAt { name: "@acme/doc", dir: &made.0, pin: &pin, version: "1.0.0" }).unwrap();
        // npm's record in the folder names only the module; the shrinkwrap pins one package more.
        assert_eq!(read.packages.len(), 1);
        assert_eq!(read.pinned, 2);
        assert_eq!(read.reaches, Declared::Named(vec!["doc.example".to_string()]));
        assert!(read.installed_bytes > 0);
        let (other, pin) = placed_folder(&crate::node_module::tests::integrity(2), &shrinkwrap);
        let refused = read_placed(PlacedAt { name: "@acme/doc", dir: &other.0, pin: &pin, version: "1.0.0" }).unwrap_err();
        assert!(refused.starts_with("node_modules/.package-lock.json names @acme/doc@1.0.0 with integrity "), "{refused}");
        assert!(refused.contains("and lf.lock pins @acme/doc@1.0.0 with integrity"), "{refused}");
        let gone = read_placed(PlacedAt { name: "@acme/doc", dir: &other.0.join("missing"), pin: &pin, version: "1.0.0" }).unwrap_err();
        assert_eq!(gone, "lf-modules/@acme/doc is not a folder (it is missing or a link)");
    }

    #[test]
    #[cfg(unix)]
    fn the_size_counts_every_file_and_a_link_as_itself_not_what_it_leads_to() {
        let made = Scratch(std::env::temp_dir().join(format!("lf-node-install-test-{}", uuid::Uuid::new_v4())));
        std::fs::create_dir_all(made.0.join("a/b")).unwrap();
        std::fs::write(made.0.join("a/one"), [0u8; 10]).unwrap();
        std::fs::write(made.0.join("a/b/two"), [0u8; 5]).unwrap();
        let outside = made.0.join("outside");
        std::fs::write(&outside, [0u8; 1000]).unwrap();
        std::os::unix::fs::symlink(&outside, made.0.join("a/link")).unwrap();
        std::os::unix::fs::symlink(&made.0, made.0.join("a/loop")).unwrap();
        let link = std::fs::symlink_metadata(made.0.join("a/link")).unwrap().len();
        let looped = std::fs::symlink_metadata(made.0.join("a/loop")).unwrap().len();
        assert_eq!(bytes_under(&made.0.join("a")).unwrap(), 15 + link + looped);
    }
}
