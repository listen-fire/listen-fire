//! Installing a Node module from the modules list: the person's own npm puts the package, with the
//! packages its shrinkwrap names, into `lf-modules/<written name>/`, and listen-fire checks the result
//! before anything else reads the folder. npm runs no install scripts, so nothing from the package has
//! run when the check is made; on any refusal the folder is removed and `lf.lock` is not written.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use semver::Version;
use serde_json::Value;

use crate::installed::{folder_chain, refuse_links, remove_partials, shown, Refusal, MODULES_DIR};
use crate::module_name::ModuleName;
use crate::node_module::NodePin;

/// npm 10 is the oldest that reads a published shrinkwrap and `--omit=dev` as this module relies on; Node 24 ships 11.
const OLDEST_NPM: u64 = 10;
const SHRINKWRAP: &str = "npm-shrinkwrap.json";
const NPM_LOCK: &str = "package-lock.json";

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
}

/// The npm this machine runs: `LF_NPM`, else `npm` on the path. Asked its version before anything is written.
pub fn find_npm(install: &NodeInstall<'_>) -> Result<PathBuf, Refusal> {
    let program = std::env::var_os("LF_NPM").filter(|named| !named.is_empty()).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("npm"));
    let missing = |why: String| Refusal {
        code: "NODE_MODULE_NPM_MISSING",
        message: format!("{} {} is a Node module, which listen-fire installs with npm {OLDEST_NPM} or later, and {why}. {}", install.name, install.version, install.outcome),
    };
    let said = version_of(&program).map_err(|_| missing(format!("{} is not on this machine (LF_NPM names another npm)", shown(&program.display().to_string()))))?;
    match said.as_ref().map(|version| version.major) {
        Some(major) if major >= OLDEST_NPM => Ok(program),
        _ => Err(missing(format!("`npm --version` says {}", said.map_or("no version".to_string(), |version| version.to_string())))),
    }
}

/// The Node on the path, the one the host starts the module with, must be in the version's `engines`.
pub fn check_node(install: &NodeInstall<'_>) -> Result<(), Refusal> {
    let engines = install.pin.engines.text();
    let refused = |why: String| Refusal {
        code: "NODE_MODULE_NODE_MISSING",
        message: format!("{} {} runs on node {engines}, and {why}. Install a node in that range, then run the command again. {}", install.name, install.version, install.outcome),
    };
    match version_of(Path::new("node")) {
        Err(_) => Err(refused("node is not on this machine's path".to_string())),
        Ok(Some(version)) if install.pin.engines.holds(&version) => Ok(()),
        Ok(Some(version)) => Err(refused(format!("this machine has v{version}"))),
        Ok(None) => Err(refused("`node --version` printed no version".to_string())),
    }
}

/// A program's `--version`, read as a version with or without a leading `v`; `Err` when it does not start.
fn version_of(program: &Path) -> Result<Option<Version>, std::io::Error> {
    let out = Command::new(program).arg("--version").stdin(Stdio::null()).stderr(Stdio::null()).output()?;
    let text = String::from_utf8_lossy(&out.stdout);
    Ok(out.status.success().then(|| Version::parse(text.trim().trim_start_matches('v')).ok()).flatten())
}

/// npm installs the pinned version into a folder beside the module's place, the result is checked, and
/// only then does the folder take the module's place, replacing whatever was there, a component included.
/// Returns the line saying `.gitignore` was left alone, when it was.
pub fn install(npm: &Path, install: &NodeInstall<'_>) -> Result<Option<String>, Refusal> {
    let module = ModuleName::parse(install.name)?;
    refuse_links(install.root, &folder_chain(&module))?;
    let base = install.root.join(MODULES_DIR);
    let partial = base.join(format!(".partial-{}", uuid::Uuid::new_v4()));
    let placed = (|| {
        std::fs::create_dir_all(&partial).map_err(|e| not_written(install, &e))?;
        // npm takes the nearest folder with a package.json as the project, so the person's own is never touched.
        std::fs::write(partial.join("package.json"), b"{\"private\": true}\n").map_err(|e| not_written(install, &e))?;
        run_npm(npm, &partial, install)?;
        check_installed(&partial, install)?;
        let (scope, folder) = module.folder();
        let target = base.join(scope).join(folder);
        if let Some(scope) = target.parent() {
            std::fs::create_dir_all(scope).map_err(|e| not_written(install, &e))?;
        }
        match std::fs::remove_dir_all(&target) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(not_written(install, &e)),
        }
        std::fs::rename(&partial, &target).map_err(|e| not_written(install, &e))
    })();
    if placed.is_err() {
        let _ = std::fs::remove_dir_all(&partial);
    }
    placed?;
    let _ = remove_partials(install.root);
    if !install.edits_gitignore {
        return Ok(None);
    }
    match crate::init::ensure_ignored(install.root, &[&format!("{MODULES_DIR}/")]) {
        crate::init::Ignoring::Added(_) => Ok(None),
        crate::init::Ignoring::LeftAlone(note) => Ok(Some(note)),
    }
}

fn not_written(install: &NodeInstall<'_>, e: &std::io::Error) -> Refusal {
    Refusal { code: "MODULE_NOT_WRITTEN", message: format!("{} could not be written to {MODULES_DIR}/: {e}. {}", install.name, install.outcome) }
}

/// npm's own output goes to the error stream, so a script's ordinary output stays listen-fire's.
fn run_npm(npm: &Path, folder: &Path, install: &NodeInstall<'_>) -> Result<(), Refusal> {
    let wanted = format!("{}@{}", install.pin.package, install.version);
    let status = Command::new(npm)
        .args(["install", "--ignore-scripts", "--omit=dev", "--save-exact", "--no-audit", "--no-fund", &wanted])
        .current_dir(folder)
        .stdin(Stdio::null())
        .stdout(std::io::stderr())
        .stderr(std::io::stderr())
        .status();
    let why = match status {
        Ok(status) if status.success() => return Ok(()),
        Ok(status) => match status.code() {
            Some(code) => format!("npm stopped with exit code {code}; its output is above"),
            None => "npm was stopped before it finished".to_string(),
        },
        Err(e) => format!("npm did not start: {e}"),
    };
    Err(Refusal { code: "NODE_MODULE_NOT_FETCHED", message: format!("{wanted} could not be installed: {why}. {}", install.outcome) })
}

/// The package npm placed is the file the list reviewed (npm's integrity of it), and it ships the shrinkwrap that fixes every package below it.
fn check_installed(folder: &Path, install: &NodeInstall<'_>) -> Result<(), Refusal> {
    let package = &install.pin.package;
    let found = installed_integrity(folder, package);
    if found.as_deref() != Some(install.pin.integrity.as_str()) {
        return Err(Refusal {
            code: "NODE_MODULE_INTEGRITY_MISMATCH",
            message: format!(
                "npm installed {package}@{} with integrity {}, but the modules list records {}. Nothing from it ran. Find out why the registry's copy differs before you trust it. {}",
                install.version,
                found.as_deref().map_or_else(|| "none".to_string(), shown),
                install.pin.integrity,
                install.outcome
            ),
        });
    }
    if !shrinkwrap_held(folder, package) {
        return Err(Refusal {
            code: "NODE_MODULE_SHRINKWRAP_MISSING",
            message: format!(
                "{package}@{} holds no {SHRINKWRAP}, so the packages under it are not fixed by its version. Nothing from it ran. Tell the module's author. {}",
                install.version, install.outcome
            ),
        });
    }
    Ok(())
}

/// The integrity npm's lock records for the top package, as npm wrote it after checking the file.
fn installed_integrity(folder: &Path, package: &str) -> Option<String> {
    let text = std::fs::read_to_string(folder.join(NPM_LOCK)).ok()?;
    let lock: Value = serde_json::from_str(&text).ok()?;
    lock.get("packages")?.get(format!("node_modules/{package}"))?.get("integrity")?.as_str().map(str::to_string)
}

fn shrinkwrap_held(folder: &Path, package: &str) -> bool {
    std::fs::symlink_metadata(folder.join("node_modules").join(package).join(SHRINKWRAP)).is_ok_and(|meta| meta.is_file())
}

/// Whether the module's folder still holds what the lock pins: npm's lock names the pinned integrity and the shrinkwrap is there.
/// The files below are not hashed again.
pub fn intact(root: &Path, name: &str, pin: &NodePin) -> bool {
    let Ok(module) = ModuleName::parse(name) else { return false };
    let (scope, folder) = module.folder();
    let dir = root.join(MODULES_DIR).join(scope).join(folder);
    let real = |path: &Path| std::fs::symlink_metadata(path).is_ok_and(|meta| !meta.file_type().is_symlink());
    real(&root.join(MODULES_DIR)) && real(&dir) && installed_integrity(&dir, &pin.package).as_deref() == Some(pin.integrity.as_str()) && shrinkwrap_held(&dir, &pin.package)
}
