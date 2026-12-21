//! Installing a Node module from the modules list. The person's own npm fetches the package's file into a
//! staging folder beside the module's place; listen-fire hashes the file itself against the list's integrity and
//! reads the package's name, version and shrinkwrap inside it; then npm installs from that file. Only then may the
//! folder take the module's place. npm runs no install scripts, so nothing from the package has run when the
//! checks are made; on any refusal the staging folder is removed and `lf.lock` is not written.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use base64::Engine as _;
use semver::Version;
use serde_json::{Map, Value};
use sha2::{Digest, Sha512};

use crate::installed::{folder_chain, refuse_links, remove_partials, shown, Refusal, MODULES_DIR};
use crate::module_name::ModuleName;
use crate::node_module::NodePin;

/// npm 10 is the oldest that reads a published shrinkwrap and `--omit=dev` as this module relies on; Node 24 ships 11.
const OLDEST_NPM: u64 = 10;
const SHRINKWRAP: &str = "npm-shrinkwrap.json";
const PACKAGE_JSON: &str = "package.json";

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

/// The Node on the path, the one the host starts the module with, must be in the version's `engines`.
pub fn check_node(install: &NodeInstall<'_>) -> Result<(), Refusal> {
    let engines = install.pin.engines.text();
    let refused = |why: String| Refusal {
        code: "NODE_MODULE_NODE_MISSING",
        message: format!("{} {} runs on node {engines}, and {why}. Install a node in that range, then run the command again. {}", install.name, install.version, install.outcome),
    };
    let not_here = || refused("node is not on this machine's path".to_string());
    let node = on_path("node").ok_or_else(not_here)?;
    match version_of(&node) {
        Err(_) => Err(not_here()),
        Ok(Some(version)) if install.pin.engines.holds(&version) => Ok(()),
        Ok(Some(version)) => Err(refused(format!("this machine has v{version}"))),
        Ok(None) => Err(refused("`node --version` printed no version".to_string())),
    }
}

/// A program in a folder the path names by its full path: an entry such as `.` or `node_modules/.bin` would let
/// the folder the command runs in, the project, choose the program.
fn on_path(program: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).filter(|folder| folder.is_absolute()).map(|folder| folder.join(program)).find(|candidate| candidate.is_file())
}

/// A program's `--version`, read as a version with or without a leading `v`; `Err` when it does not start. It runs
/// outside the project, so no project file is read for it.
fn version_of(program: &Path) -> Result<Option<Version>, std::io::Error> {
    let out = Command::new(program).arg("--version").current_dir(std::env::temp_dir()).stdin(Stdio::null()).stderr(Stdio::null()).output()?;
    let text = String::from_utf8_lossy(&out.stdout);
    Ok(out.status.success().then(|| Version::parse(text.trim().trim_start_matches('v')).ok()).flatten())
}

/// A checked install waiting beside the module's place. Dropped without `place`, its folder is removed.
pub struct Staged {
    folder: PathBuf,
    root: PathBuf,
    name: String,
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
    /// folder is moved aside first and put back if the move fails, so a failure leaves the earlier install.
    /// Returns the line saying `.gitignore` was left alone, when it was.
    pub fn place(mut self) -> Result<Option<String>, Refusal> {
        let not_written = |e: std::io::Error| Refusal { code: "MODULE_NOT_WRITTEN", message: format!("{} could not be written to {MODULES_DIR}/: {e}. {}", self.name, self.outcome) };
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
            if had {
                let _ = std::fs::rename(&aside, &target);
            }
            return Err(not_written(e));
        }
        self.placed = true;
        let _ = remove_partials(&self.root);
        if !self.edits_gitignore {
            return Ok(None);
        }
        match crate::init::ensure_ignored(&self.root, &[&format!("{MODULES_DIR}/")]) {
            crate::init::Ignoring::Added(_) => Ok(None),
            crate::init::Ignoring::LeftAlone(note) => Ok(Some(note)),
        }
    }
}

/// npm fetches the pinned version's file into a fresh folder beside the module's place, listen-fire checks it,
/// and npm installs from that file. The folder is not yet the module's: `Staged::place` does that.
pub fn stage(npm: &Path, install: &NodeInstall<'_>) -> Result<Staged, Refusal> {
    let not_written = |e: std::io::Error| Refusal { code: "MODULE_NOT_WRITTEN", message: format!("{} could not be written to {MODULES_DIR}/: {e}. {}", install.name, install.outcome) };
    let module = ModuleName::parse(install.name)?;
    refuse_links(install.root, &folder_chain(&module))?;
    let base = install.root.join(MODULES_DIR);
    std::fs::create_dir_all(&base).map_err(not_written)?;
    let made = base.join(format!(".partial-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&made).map_err(not_written)?;
    let staged = Staged { folder: made, root: install.root.to_path_buf(), name: install.name.to_string(), outcome: install.outcome.to_string(), edits_gitignore: install.edits_gitignore, placed: false };
    // npm names the packages it records by their real path: a folder reached through a link reads to it as a link.
    let folder = std::fs::canonicalize(&staged.folder).map_err(not_written)?;
    let file = fetch(npm, &folder, install)?;
    let bytes = std::fs::read(folder.join(&file)).map_err(not_written)?;
    check_bytes(&bytes, install)?;
    Tarball::read(&bytes, install)?;
    // npm takes the nearest folder with a package.json as the project, so the person's own is never touched.
    std::fs::write(folder.join(PACKAGE_JSON), b"{\"private\": true}\n").map_err(not_written)?;
    let file = folder.join(&file).to_string_lossy().into_owned();
    let status = npm_in(npm, &folder, &["install", "--ignore-scripts", "--omit=dev", "--save-exact", "--no-audit", "--no-fund", &file]).stdout(std::io::stderr()).stderr(std::io::stderr()).status();
    if let Err(why) = finished(status.map(|status| status.code())) {
        return Err(not_fetched(install, &why));
    }
    Ok(staged)
}

fn npm_in(npm: &Path, folder: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(npm);
    command.args(args).current_dir(folder).stdin(Stdio::null());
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
fn npm_json(npm: &Path, folder: &Path, args: &[&str], install: &NodeInstall<'_>) -> Result<Value, Refusal> {
    let out = npm_in(npm, folder, args).stdout(Stdio::piped()).stderr(std::io::stderr()).output().map_err(|e| not_fetched(install, &format!("npm did not start: {e}")))?;
    finished(Ok(out.status.code())).map_err(|why| not_fetched(install, &why))?;
    serde_json::from_slice(&out.stdout).map_err(|_| not_fetched(install, &format!("`npm {}` printed no JSON", args[0])))
}

/// `npm pack` fetches the package's file into `folder` without unpacking it; returns its file name.
fn fetch(npm: &Path, folder: &Path, install: &NodeInstall<'_>) -> Result<String, Refusal> {
    let spec = wanted(install);
    let destination = folder.to_string_lossy();
    let answer = npm_json(npm, folder, &["pack", &spec, "--pack-destination", &destination, "--json", "--ignore-scripts"], install)?;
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
}

impl Tarball {
    fn read(bytes: &[u8], install: &NodeInstall<'_>) -> Result<Tarball, Refusal> {
        let unreadable = |why: String| Refusal {
            code: "NODE_MODULE_PACKAGE_DIFFERS",
            message: format!("The file npm fetched for {} could not be read: {why}. Nothing from it was installed. {}", wanted(install), install.outcome),
        };
        let files = files_in(bytes, &[PACKAGE_JSON, SHRINKWRAP]).map_err(unreadable)?;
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
        Ok(Tarball { package, shrinkwrap })
    }
}

/// The files `wanted` names inside an npm package file: a gzipped tar whose first path part npm strips. When a
/// name appears twice the last one is kept, as unpacking leaves it.
fn files_in(tarball: &[u8], wanted: &[&str]) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let mut tar = Vec::new();
    flate2::read::GzDecoder::new(tarball).read_to_end(&mut tar).map_err(|e| format!("it is not a gzipped file ({e})"))?;
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes.split(|b| *b == 0).next().unwrap_or_default()).into_owned();
    let mut found = BTreeMap::new();
    let mut long_name: Option<String> = None;
    let mut at = 0;
    while let Some(header) = tar.get(at..at + 512) {
        if header.iter().all(|b| *b == 0) {
            break;
        }
        let size = usize::from_str_radix(text(&header[124..136]).trim(), 8).map_err(|_| "a tar entry's size is not a number".to_string())?;
        let body = tar.get(at + 512..at + 512 + size).ok_or("a tar entry runs past the end of the file")?;
        let name = long_name.take().unwrap_or_else(|| match (&header[257..262] == b"ustar", text(&header[345..500])) {
            (true, prefix) if !prefix.is_empty() => format!("{prefix}/{}", text(&header[0..100])),
            _ => text(&header[0..100]),
        });
        match header[156] {
            b'x' => long_name = pax_path(body),
            b'L' => long_name = Some(text(body)),
            b'0' | 0 => {
                if let Some(file) = name.split_once('/').map(|(_, file)| file).filter(|file| wanted.contains(file)) {
                    found.insert(file.to_string(), body.to_vec());
                }
            }
            _ => {}
        }
        at += 512 + size.div_ceil(512) * 512;
    }
    Ok(found)
}

/// The `path` record of a pax extended header: lines of `<length> <key>=<value>`.
fn pax_path(body: &[u8]) -> Option<String> {
    String::from_utf8_lossy(body).lines().filter_map(|line| line.split_once(' ')).find_map(|(_, record)| record.strip_prefix("path=").map(str::to_string))
}


/// Whether the module's folder still holds what the lock pins: npm's lock names the pinned integrity and the shrinkwrap is there.
/// The files below are not hashed again.
pub fn intact(root: &Path, name: &str, pin: &NodePin) -> bool {
    let Ok(module) = ModuleName::parse(name) else { return false };
    let (scope, folder) = module.folder();
    let dir = root.join(MODULES_DIR).join(scope).join(folder);
    let real = |path: &Path| std::fs::symlink_metadata(path).is_ok_and(|meta| !meta.file_type().is_symlink());
    let recorded = std::fs::read(dir.join("package-lock.json")).ok().and_then(|text| serde_json::from_slice::<Value>(&text).ok());
    let integrity = recorded.as_ref().and_then(|lock| lock.get("packages")?.get(format!("node_modules/{}", pin.package))?.get("integrity")?.as_str());
    let shrinkwrap = std::fs::symlink_metadata(dir.join("node_modules").join(&pin.package).join(SHRINKWRAP)).is_ok_and(|meta| meta.is_file());
    real(&root.join(MODULES_DIR)) && real(&dir) && integrity == Some(pin.integrity.as_str()) && shrinkwrap
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_inside_a_package_file_is_read_whatever_its_first_folder_and_the_last_copy_wins() {
        let mut tar = Vec::new();
        for (name, body) in [("package/package.json", "one"), ("other/npm-shrinkwrap.json", "sw"), ("package/package.json", "two"), ("package/lib/package.json", "deep")] {
            let mut header = [0u8; 512];
            header[..name.len()].copy_from_slice(name.as_bytes());
            header[124..135].copy_from_slice(format!("{:011o}", body.len()).as_bytes());
            header[156] = b'0';
            tar.extend_from_slice(&header);
            tar.extend_from_slice(body.as_bytes());
            tar.resize(tar.len().div_ceil(512) * 512, 0);
        }
        tar.extend_from_slice(&[0u8; 1024]);
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        std::io::Write::write_all(&mut gz, &tar).unwrap();
        let found = files_in(&gz.finish().unwrap(), &[PACKAGE_JSON, SHRINKWRAP]).unwrap();
        assert_eq!(found.get(PACKAGE_JSON).map(Vec::as_slice), Some(&b"two"[..]));
        assert_eq!(found.get(SHRINKWRAP).map(Vec::as_slice), Some(&b"sw"[..]));
        assert_eq!(found.len(), 2);
    }
}
