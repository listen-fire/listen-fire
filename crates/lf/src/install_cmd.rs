//! `listen-fire add`: a module read from its registry entry, what it may reach
//! shown, and on a yes its file fetched, verified, written under `lf-modules/`
//! and pinned in `lf.lock` (docs/contracts/module-lock.md). The steps `install`
//! and `update` share with it live here too.

use std::collections::BTreeSet;
use std::io::Write;
use std::path::Path;

use semver::Version;

use crate::connect::external_name_of;
use crate::externals::{settings_file_for, ModuleNames, SettingsFile};
use crate::installed::{installed_modules, place_module, remove_partials, remove_unlocked, Installed, Lock, Locked, ModuleManifest, Placing, Refusal, Runs, shown, LOCK_FILE, MODULES_DIR};
use crate::project::Project;
use crate::prompt::Prompter;
use crate::protocol::SPEAKS_MINOR;
use crate::registry::{is_digest, lf_address, pick, range_of, Address, Asked, Client, Entry, FetchFailure, Mismatch, Range, Reference, Wanted};

/// The adapter protocol's major this program speaks; a module needing another is refused before its file is fetched.
const SPEAKS_MAJOR: u64 = 2;

pub struct Adding<'a> {
    /// What the person typed: `@lf/airtable`, `@lf/airtable@0.14`, `ghcr.io/acme/crm@1`.
    pub asked: &'a str,
    pub yes: bool,
    pub prompter: &'a mut Prompter,
    pub out: &'a mut dyn Write,
}

/// Only a person at a terminal can answer; piped input or `--yes` proceeds after the lines are printed.
fn should_ask(terminal: bool, yes: bool) -> bool {
    terminal && !yes
}

fn line(out: &mut dyn Write, text: &str) -> Result<(), String> {
    writeln!(out, "{text}").map_err(|e| e.to_string())
}

/// `LF_REGISTRY_BASE`, where `@lf/` names map; empty is unset.
fn registry_base() -> Option<String> {
    std::env::var("LF_REGISTRY_BASE").ok().filter(|base| !base.is_empty())
}

pub async fn add(project: &Project, adding: Adding<'_>) -> Result<i32, String> {
    let Adding { asked, yes, prompter, out } = adding;
    let asked = Asked::parse(asked)?;
    let base = registry_base();
    let (at, asked_name) = match asked.wanted {
        Wanted::Lf { name } => (lf_address(&name, base.as_deref())?, Some(name)),
        Wanted::At { address } => (address, None),
    };
    let mut client = Client::new();
    let tags = client.tags(&at).await?;
    let Some(picked) = pick(&tags, asked.range.as_ref()) else {
        return Err(no_such_version(&at, asked.range.as_ref().map(|r| r.text()), &tags).into());
    };
    let version = picked.to_string();
    let entry = client.entry(Reference { at: &at, reference: &version }).await.map_err(|failure| match failure {
        FetchFailure::Refused(refusal) => refusal,
        FetchFailure::Mismatch(mismatch) => checksum_refusal(&mismatch, ChecksumAbout { name: asked_name.as_deref().unwrap_or(&at.repository), version: &version, named_by: NamedBy::RegistryEntry }),
    })?;
    check_entry(&entry, EntryCheck { at: &at, name: asked_name.as_deref(), version: &version })?;
    if asked_name.is_none() {
        check_name_is_not_reserved(&entry.manifest.name, &at, base.as_deref())?;
    }
    let name = entry.manifest.name.clone();
    let external_name = external_name_of(&name);
    let settings = match settings_file_for(project, ModuleNames { name: &name, external_name: &external_name })? {
        SettingsFile::Conflicts(refusal) => return Err(refusal.into()),
        SettingsFile::PointsAt { folder } => Some(folder),
        SettingsFile::Absent => None,
    };
    let mut lock = Lock::read(&project.root)?.unwrap_or_default();
    if let Some(other) = lock.modules.keys().find(|other| **other != name && external_name_of(other) == external_name) {
        return Err(Refusal {
            code: "MODULE_NAME_TAKEN",
            message: format!("{name} would be connected as \"{external_name}\", a name {other} already has in this project. Remove one of them first."),
        }
        .into());
    }
    let locked = Locked {
        version: version.clone(),
        range: asked.range.as_ref().map_or_else(|| range_of(&picked), |range| range.text().to_string()),
        source: at.to_string(),
        digest: entry.digest.clone(),
        checksum: entry.component.clone(),
        manifest: serde_json::from_str(&entry.manifest_text).map_err(|_| Refusal {
            code: "MODULE_ENTRY_UNREADABLE",
            message: format!("{at} {version} is not a listen-fire module: its module manifest is not JSON."),
        })?,
    };
    if lock.modules.get(&name) == Some(&locked) {
        let intact = installed_modules(&project.root)?.into_iter().find(|installed| installed.name == name).is_some_and(|installed| installed.verify().is_ok());
        if intact {
            line(out, &format!("{name} {version} is already installed and pinned in {LOCK_FILE}. Nothing changed."))?;
        } else {
            fetch_and_place(project, Fetching { client: &mut client, at: &at, entry: &entry, named_by: NamedBy::RegistryEntry, edits_gitignore: true }).await?;
            line(out, &format!("{name} {version}: installed"))?;
        }
        return Ok(0);
    }
    for text in reach_lines(&entry, &at) {
        line(out, &text)?;
    }
    out.flush().map_err(|e| e.to_string())?;
    if should_ask(prompter.is_terminal(), yes) && !prompter.confirm_no("Add it?").await? {
        line(out, "Nothing was added.")?;
        return Ok(1);
    }
    fetch_and_place(project, Fetching { client: &mut client, at: &at, entry: &entry, named_by: NamedBy::RegistryEntry, edits_gitignore: true }).await?;
    lock.modules.insert(name.clone(), locked);
    lock.write(&project.root)?;
    line(out, &format!("added {name} {version} in {MODULES_DIR}/{name} ({LOCK_FILE} pins it)"))?;
    match settings {
        Some(folder) => line(out, &format!("externals/{folder} now runs this version, not the one bundled with listen-fire")),
        None => line(out, &format!("next: listen-fire connect {name}")),
    }?;
    Ok(0)
}

pub struct Installing<'a> {
    /// For a build: the lock file is never written, and one this program would write differently is refused.
    pub frozen: bool,
    pub out: &'a mut dyn Write,
}

/// Makes `lf-modules/` match `lf.lock`: what verifies is left, the rest is fetched by the pinned digest,
/// and folders the lock does not name are removed.
pub async fn install(project: &Project, installing: Installing<'_>) -> Result<i32, String> {
    let Installing { frozen, out } = installing;
    let Some(lock) = Lock::read(&project.root)? else {
        return Err(Refusal {
            code: "LOCK_MISSING",
            message: format!("there is no {LOCK_FILE} in {}. Add a module first: listen-fire add <module>", project.root.display()),
        }
        .into());
    };
    let canonical = Lock::is_canonical(&project.root)?;
    if frozen && !canonical {
        return Err(Refusal {
            code: "LOCK_WOULD_CHANGE",
            message: format!("{LOCK_FILE} would change: it is not in the form this listen-fire writes. install --frozen changes nothing. Run listen-fire install, check the change, and commit {LOCK_FILE}."),
        }
        .into());
    }
    let pinned = pinned_modules(&project.root)?;
    let mut client = Client::new();
    for (module, at) in &pinned {
        let Installed { name, locked, .. } = module;
        if module.verify().is_ok() {
            line(out, &format!("{name} {}: already installed", locked.version))?;
            continue;
        }
        let entry = client.entry(Reference { at, reference: &locked.digest }).await.map_err(|failure| match failure {
            FetchFailure::Refused(refusal) => refusal,
            FetchFailure::Mismatch(mismatch) => checksum_refusal(&mismatch, ChecksumAbout { name, version: &locked.version, named_by: NamedBy::LockFile }),
        })?;
        entry_matches_lock(module, &entry, at)?;
        fetch_and_place(project, Fetching { client: &mut client, at, entry: &entry, named_by: NamedBy::LockFile, edits_gitignore: !frozen }).await?;
        line(out, &format!("{name} {}: installed", locked.version))?;
    }
    let keep: BTreeSet<String> = lock.modules.keys().cloned().collect();
    for name in remove_unlocked(&project.root, &keep)? {
        line(out, &format!("removed {MODULES_DIR}/{name}"))?;
    }
    if !canonical {
        lock.write(&project.root)?;
    }
    Ok(0)
}

pub struct Updating<'a> {
    /// The one module to update; `None` is every module in the lock.
    pub only: Option<&'a str>,
    pub dry_run: bool,
    pub out: &'a mut dyn Write,
}

/// Moves each module, or the one named, to the newest version inside the range its lock entry allows.
/// A module that cannot move prints why and stays as it is; the others go on, and the exit is 1.
pub async fn update(project: &Project, updating: Updating<'_>) -> Result<i32, String> {
    let Updating { only, dry_run, out } = updating;
    let Some(mut lock) = Lock::read(&project.root)? else {
        return Err(match only {
            Some(name) => not_in_lock(name),
            None => Refusal {
                code: "LOCK_MISSING",
                message: format!("there is no {LOCK_FILE} in {}. Add a module first: listen-fire add <module>", project.root.display()),
            },
        }
        .into());
    };
    if let Some(name) = only.filter(|name| !lock.modules.contains_key(*name)) {
        return Err(not_in_lock(name).into());
    }
    // Each entry is checked, its range too, before the first request.
    let pinned = pinned_modules(&project.root)?
        .into_iter()
        .filter(|(module, _)| only.is_none_or(|name| module.name == name))
        .map(|(module, at)| {
            let range = Range::parse(&module.locked.range)
                .map_err(|_| lock_unreadable(format!("{} has a \"range\" that is not a version range ({})", module.name, shown(&module.locked.range))))?;
            Ok((module, at, range))
        })
        .collect::<Result<Vec<_>, Refusal>>()?;
    let mut client = Client::new();
    let mut moved = false;
    let mut stopped = false;
    for (module, at, range) in &pinned {
        match update_one(project, &mut client, UpdateOne { module, at, range, dry_run }).await {
            Ok(Updated::Newest) => line(out, &format!("{}: {}, the newest in {}", module.name, module.locked.version, range.text()))?,
            Ok(Updated::Moved { to, locked }) => {
                let from = &module.locked.version;
                if dry_run {
                    line(out, &format!("{}: would go from {from} to {to}", module.name))?;
                } else {
                    line(out, &format!("{}: {from} to {to}", module.name))?;
                    lock.modules.insert(module.name.clone(), locked);
                    moved = true;
                }
            }
            Err(refusal) => {
                line(out, &refusal.to_string())?;
                stopped = true;
            }
        }
    }
    if moved {
        lock.write(&project.root)?;
    }
    Ok(i32::from(stopped))
}

fn not_in_lock(name: &str) -> Refusal {
    Refusal { code: "MODULE_NOT_IN_LOCK", message: format!("{} is not in {LOCK_FILE}.", shown(name)) }
}

enum Updated {
    Newest,
    /// `locked` is the entry to keep once the module's folder holds the new version.
    Moved { to: String, locked: Locked },
}

struct UpdateOne<'a> {
    module: &'a Installed,
    at: &'a Address,
    range: &'a Range,
    dry_run: bool,
}

async fn update_one(project: &Project, client: &mut Client, one: UpdateOne<'_>) -> Result<Updated, Refusal> {
    let UpdateOne { module, at, range, dry_run } = one;
    let Installed { name, locked, .. } = module;
    let tags = client.tags(at).await?;
    let Some(picked) = pick(&tags, Some(range)) else {
        return Err(no_such_version(at, Some(range.text()), &tags));
    };
    // A version in `check_lock_entry`'s sense: proven by `pinned_source`.
    let held = Version::parse(&locked.version).map_err(|_| lock_unreadable(format!("{name} has a \"version\" that is not a version ({})", shown(&locked.version))))?;
    // The registry withdrawing the locked version's successors is no reason to go back.
    if picked <= held {
        return Ok(Updated::Newest);
    }
    let version = picked.to_string();
    let entry = client.entry(Reference { at, reference: &version }).await.map_err(|failure| match failure {
        FetchFailure::Refused(refusal) => refusal,
        FetchFailure::Mismatch(mismatch) => checksum_refusal(&mismatch, ChecksumAbout { name, version: &version, named_by: NamedBy::RegistryEntry }),
    })?;
    check_entry(&entry, EntryCheck { at, name: Some(name), version: &version })?;
    let held_manifest = ModuleManifest::parse(&locked.manifest).map_err(|why| lock_unreadable(format!("the manifest for {name} is not a module manifest: {why}")))?;
    let known = reaches_of(&held_manifest.runs);
    let new_hosts: Vec<&str> = reaches_of(&entry.manifest.runs).iter().map(String::as_str).filter(|host| !known.iter().any(|k| k == host)).collect();
    if !new_hosts.is_empty() {
        return Err(Refusal {
            code: "UPDATE_NEW_HOSTS",
            message: format!(
                "{name} {version} may send requests to hosts {} could not: {}. It was not updated. To take it, run listen-fire add {name}@{version}, which shows what it may reach and asks.",
                locked.version,
                new_hosts.join(", ")
            ),
        });
    }
    let manifest = serde_json::from_str(&entry.manifest_text).map_err(|_| Refusal {
        code: "MODULE_ENTRY_UNREADABLE",
        message: format!("{at} {version} is not a listen-fire module: its module manifest is not JSON."),
    })?;
    let updated = Locked { version: version.clone(), digest: entry.digest.clone(), checksum: entry.component.clone(), manifest, ..locked.clone() };
    if !dry_run {
        fetch_and_place(project, Fetching { client, at, entry: &entry, named_by: NamedBy::RegistryEntry, edits_gitignore: true }).await?;
    }
    Ok(Updated::Moved { to: version, locked: updated })
}

/// Every lock entry with the address it names, all checked before the first request: the lock's text
/// becomes URLs, paths and output, and it arrives in pull requests.
fn pinned_modules(root: &Path) -> Result<Vec<(Installed, Address)>, Refusal> {
    let base = registry_base();
    installed_modules(root)?
        .into_iter()
        .map(|module| {
            let at = pinned_source(&module)?;
            check_name_is_not_reserved(&module.name, &at, base.as_deref())?;
            check_lock_entry(&module)?;
            Ok((module, at))
        })
        .collect()
}

fn lock_unreadable(what: String) -> Refusal {
    Refusal { code: "LOCK_UNREADABLE", message: format!("{LOCK_FILE} cannot be read: {what}. Restore it from version control, or remove it and add the modules again.") }
}

/// The registry address a lock entry names, once its source, version, digest and checksum are known to be what they claim.
fn pinned_source(module: &Installed) -> Result<Address, Refusal> {
    let Installed { name, locked, .. } = module;
    let at = Address::parse(&locked.source).map_err(|_| lock_unreadable(format!("{name} has a \"source\" that is not a registry address ({})", shown(&locked.source))))?;
    if Version::parse(&locked.version).is_err() {
        return Err(lock_unreadable(format!("{name} has a \"version\" that is not a version ({})", shown(&locked.version))));
    }
    if !is_digest(&locked.digest) {
        return Err(lock_unreadable(format!("{name} has a \"digest\" that is not a sha256 digest ({})", shown(&locked.digest))));
    }
    if let Some(checksum) = locked.checksum.as_deref().filter(|checksum| !is_digest(checksum)) {
        return Err(lock_unreadable(format!("{name} has a \"checksum\" that is not a sha256 digest ({})", shown(checksum))));
    }
    Ok(at)
}

fn no_checksum(name: &str) -> Refusal {
    lock_unreadable(format!("{name} runs as a component but has no \"checksum\""))
}

/// A lock entry agrees with itself: its manifest is a module manifest of the entry's own name and version,
/// and a component has a checksum to hold its file to. Run after `pinned_source`, so the version is proven.
fn check_lock_entry(module: &Installed) -> Result<(), Refusal> {
    let Installed { name, locked, .. } = module;
    let manifest = ModuleManifest::parse(&locked.manifest).map_err(|why| lock_unreadable(format!("the manifest for {name} is not a module manifest: {why}")))?;
    if manifest.name != *name {
        return Err(lock_unreadable(format!("the manifest for {name} names {}", manifest.name)));
    }
    if manifest.version != locked.version {
        return Err(lock_unreadable(format!("the manifest for {name} says version {}, not {}", shown(&manifest.version), locked.version)));
    }
    let has_file = match manifest.runs {
        Runs::Component { .. } => true,
        Runs::Remote { .. } | Runs::Mcp { .. } => false,
    };
    if has_file && locked.checksum.is_none() {
        return Err(no_checksum(name));
    }
    Ok(())
}

/// The entry the lock's digest names must be the module the lock records, down to its file.
fn entry_matches_lock(module: &Installed, entry: &Entry, at: &Address) -> Result<(), Refusal> {
    let Installed { name, locked, .. } = module;
    let held: serde_json::Value = serde_json::from_str(&entry.manifest_text).map_err(|_| lock_unreadable(format!("{at} holds a manifest for {name} that is not JSON")))?;
    if held != locked.manifest {
        return Err(lock_unreadable(format!("{LOCK_FILE}'s manifest for {name} is not the one {at} holds at {}", locked.digest)));
    }
    check_entry(entry, EntryCheck { at, name: Some(name), version: &locked.version })?;
    // `check_entry` lets only a component through: `check_lock_entry` gave it a checksum, and an entry that runs as one names its file.
    let Some(pinned) = locked.checksum.as_deref() else {
        return Err(no_checksum(name));
    };
    let Some(received) = entry.component.as_deref() else {
        return Err(Refusal {
            code: "MODULE_ENTRY_UNREADABLE",
            message: format!("{at} {} is not a listen-fire module: its module manifest says runs: component, but it holds no WebAssembly file.", locked.version),
        });
    };
    if pinned != received {
        return Err(checksum_refusal(
            &Mismatch { expected: pinned.to_string(), received: received.to_string() },
            ChecksumAbout { name, version: &locked.version, named_by: NamedBy::LockFile },
        ));
    }
    Ok(())
}

fn reaches_of(runs: &Runs) -> &[String] {
    match runs {
        Runs::Component { reaches } | Runs::Remote { reaches, .. } => reaches.as_slice(),
        Runs::Mcp { .. } => &[],
    }
}

/// What a person reads before anything is fetched: the module, where from, and every host it may reach.
fn reach_lines(entry: &Entry, at: &Address) -> Vec<String> {
    let manifest = &entry.manifest;
    let reaches = reaches_of(&manifest.runs);
    let hosts = if reaches.is_empty() { "It may send requests to no host of its own.".to_string() } else { format!("It may send requests to: {}", reaches.join(", ")) };
    vec![
        format!("{} {}, from {at}", manifest.name, manifest.version),
        "It runs inside listen-fire as a WebAssembly module.".to_string(),
        hosts,
        "It may also send requests to any address you give it when you connect it.".to_string(),
    ]
}

/// A module added by its address may not call itself `@lf/<name>` unless that address is where `@lf/<name>` comes from:
/// a settings file naming `@lf/<name>` would otherwise run whatever a stranger's registry sent.
fn check_name_is_not_reserved(name: &str, at: &Address, base: Option<&str>) -> Result<(), Refusal> {
    if !name.starts_with("@lf/") {
        return Ok(());
    }
    let mapped = lf_address(name, base)?;
    if mapped == *at {
        return Ok(());
    }
    Err(Refusal {
        code: "MODULE_NAME_RESERVED",
        message: format!("{at} holds a module that calls itself {name}. Names under @lf/ come only from {mapped}, so it was not added."),
    })
}

fn no_such_version(at: &Address, range: Option<&str>, tags: &[String]) -> Refusal {
    let newest = tags.iter().filter_map(|tag| Version::parse(tag).ok()).max();
    let message = match (range, newest) {
        (Some(range), Some(newest)) => format!("{at} has no version matching {range} (its newest is {newest})."),
        (Some(range), None) => format!("{at} has no version matching {range} (it has no versions)."),
        // With no range, a release would have been picked: what is left is prereleases or tags that are not versions.
        (None, Some(newest)) => format!("{at} has no released version yet (its newest is {newest}). Name a version to add a prerelease."),
        (None, None) => format!("{at} has no versions."),
    };
    Refusal { code: "MODULE_NO_SUCH_VERSION", message }
}

pub(crate) struct EntryCheck<'a> {
    /// Where the entry was read: the refusals name it.
    pub at: &'a Address,
    /// The name the module was asked for by; `None` when asked for by its address, whose entry names it.
    pub name: Option<&'a str>,
    /// The tag the entry was read by.
    pub version: &'a str,
}

/// What `add` and `update` refuse in an entry, all before its file is fetched.
pub(crate) fn check_entry(entry: &Entry, check: EntryCheck<'_>) -> Result<(), Refusal> {
    let manifest = &entry.manifest;
    if let Some(name) = check.name.filter(|name| *name != manifest.name) {
        return Err(Refusal { code: "MODULE_NAME_MISMATCH", message: format!("{} holds {}, not {name}.", check.at, manifest.name) });
    }
    if manifest.version != check.version {
        return Err(Refusal {
            code: "MODULE_ENTRY_UNREADABLE",
            message: format!("{} {} is not a listen-fire module: its manifest says version {}.", check.at, check.version, shown(&manifest.version)),
        });
    }
    let not_installable = |kind: &str| Refusal {
        code: "MODULE_KIND_NOT_INSTALLABLE",
        message: format!("{} {} {kind}. This release of listen-fire cannot install that kind of module yet.", manifest.name, manifest.version),
    };
    match manifest.runs {
        Runs::Component { .. } => {}
        Runs::Remote { .. } => return Err(not_installable("runs on a remote server (runs: remote)")),
        Runs::Mcp { .. } => return Err(not_installable("is settings for an MCP server (runs: mcp)")),
    }
    if manifest.protocol != Some(SPEAKS_MAJOR) || manifest.protocol_minor > SPEAKS_MINOR {
        return Err(Refusal {
            code: "MODULE_PROTOCOL_UNSPOKEN",
            message: format!(
                "{name} {version} needs adapter protocol {major}.{minor}. This listen-fire speaks {SPEAKS_MAJOR}.0 to {SPEAKS_MAJOR}.{SPEAKS_MINOR}. Upgrade listen-fire, or add an earlier version of {name}.",
                name = manifest.name,
                version = manifest.version,
                major = manifest.protocol.unwrap_or(0),
                minor = manifest.protocol_minor,
            ),
        });
    }
    Ok(())
}

/// Who named the checksum the fetched bytes failed to match.
pub(crate) enum NamedBy {
    /// `install` fetches by what the lock pins.
    LockFile,
    RegistryEntry,
}

pub(crate) struct ChecksumAbout<'a> {
    pub name: &'a str,
    pub version: &'a str,
    pub named_by: NamedBy,
}

fn short(checksum: &str) -> &str {
    let hex = checksum.strip_prefix("sha256:").unwrap_or(checksum);
    hex.get(..12).unwrap_or(hex)
}

pub(crate) fn checksum_refusal(mismatch: &Mismatch, about: ChecksumAbout<'_>) -> Refusal {
    let party = match about.named_by {
        NamedBy::LockFile => LOCK_FILE,
        NamedBy::RegistryEntry => "its registry entry",
    };
    Refusal {
        code: "REGISTRY_CHECKSUM_MISMATCH",
        message: format!(
            "the registry sent {} {} with checksum sha256:{}, but {party} names sha256:{}. Nothing was installed. Find out why the registry's copy changed before you trust it.",
            about.name,
            about.version,
            short(&mismatch.received),
            short(&mismatch.expected)
        ),
    }
}

pub(crate) struct Fetching<'a> {
    pub client: &'a mut Client,
    pub at: &'a Address,
    pub entry: &'a Entry,
    pub named_by: NamedBy,
    /// `Placing::edits_gitignore`.
    pub edits_gitignore: bool,
}

/// Fetches the entry's file, checked against its digest, and writes the module's folder whole.
/// The lock is the caller's to write, after this.
pub(crate) async fn fetch_and_place(project: &Project, fetching: Fetching<'_>) -> Result<(), Refusal> {
    let Fetching { client, at, entry, named_by, edits_gitignore } = fetching;
    let manifest = &entry.manifest;
    let wasm = match &entry.component {
        Some(digest) => Some(client.file(Reference { at, reference: digest }).await.map_err(|failure| match failure {
            FetchFailure::Refused(refusal) => refusal,
            FetchFailure::Mismatch(mismatch) => checksum_refusal(&mismatch, ChecksumAbout { name: &manifest.name, version: &manifest.version, named_by }),
        })?),
        None => None,
    };
    place_module(&project.root, Placing { name: &manifest.name, manifest_text: entry.manifest_text.as_bytes(), wasm: wasm.as_deref(), edits_gitignore })?;
    // The module is whole by now; a leftover partial folder is only clutter, so failing to sweep it must not fail the add.
    let _ = remove_partials(&project.root);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::installed::ModuleManifest;

    #[test]
    fn add_asks_only_on_a_terminal_without_yes() {
        assert!(should_ask(true, false));
        assert!(!should_ask(true, true));
        assert!(!should_ask(false, false));
        assert!(!should_ask(false, true));
    }

    fn address() -> Address {
        Address { registry: "ghcr.io".into(), repository: "acme/crm".into() }
    }

    #[test]
    fn no_such_version_says_what_the_registry_does_hold() {
        let tags = |names: &[&str]| names.iter().map(|t| t.to_string()).collect::<Vec<_>>();
        let said = |range, names: &[&str]| no_such_version(&address(), range, &tags(names)).message;
        assert_eq!(said(None, &["1.0.0-rc.1", "latest", "0.9.0-beta"]), "ghcr.io/acme/crm has no released version yet (its newest is 1.0.0-rc.1). Name a version to add a prerelease.");
        assert_eq!(said(None, &["latest"]), "ghcr.io/acme/crm has no versions.");
        assert_eq!(said(None, &[]), "ghcr.io/acme/crm has no versions.");
        assert_eq!(said(Some("2"), &["1.0.0"]), "ghcr.io/acme/crm has no version matching 2 (its newest is 1.0.0).");
        assert_eq!(said(Some("2"), &[]), "ghcr.io/acme/crm has no version matching 2 (it has no versions).");
    }

    #[test]
    fn a_name_under_lf_comes_only_from_where_lf_names_map_to() {
        let mapped = lf_address("@lf/airtable", Some("ghcr.io/listen-fire/modules")).unwrap();
        assert!(check_name_is_not_reserved("@lf/airtable", &mapped, Some("ghcr.io/listen-fire/modules")).is_ok());
        assert!(check_name_is_not_reserved("@acme/crm", &address(), None).is_ok());
        let refused = check_name_is_not_reserved("@lf/airtable", &address(), Some("ghcr.io/listen-fire/modules")).unwrap_err();
        assert_eq!(refused.code, "MODULE_NAME_RESERVED");
        assert_eq!(
            refused.message,
            "ghcr.io/acme/crm holds a module that calls itself @lf/airtable. Names under @lf/ come only from ghcr.io/listen-fire/modules/airtable, so it was not added."
        );
    }

    #[test]
    fn a_checksum_mismatch_names_who_named_the_checksum() {
        let mismatch = Mismatch { expected: format!("sha256:{}", "a".repeat(64)), received: format!("sha256:{}", "b".repeat(64)) };
        let about = |named_by| ChecksumAbout { name: "@lf/airtable", version: "0.14.1", named_by };
        let by_lock = checksum_refusal(&mismatch, about(NamedBy::LockFile));
        assert_eq!(by_lock.code, "REGISTRY_CHECKSUM_MISMATCH");
        assert_eq!(
            by_lock.message,
            "the registry sent @lf/airtable 0.14.1 with checksum sha256:bbbbbbbbbbbb, but lf.lock names sha256:aaaaaaaaaaaa. Nothing was installed. Find out why the registry's copy changed before you trust it."
        );
        assert!(checksum_refusal(&mismatch, about(NamedBy::RegistryEntry)).message.contains("but its registry entry names sha256:aaaaaaaaaaaa"));
    }

    fn airtable_manifest() -> serde_json::Value {
        serde_json::json!({"name": "@lf/airtable", "version": "0.14.1", "protocol": 2, "protocolMinor": 0, "runs": "component", "reaches": ["api.airtable.com"]})
    }

    /// The one entry of a lock holding `@lf/airtable`, changed by `edit`, as `install` reads it.
    fn lock_entry(edit: impl FnOnce(&mut Locked)) -> Installed {
        let root = std::env::temp_dir().join(format!("lf-install-cmd-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let mut locked = Locked {
            version: "0.14.1".into(),
            range: "0.14".into(),
            source: "ghcr.io/listen-fire/modules/airtable".into(),
            digest: format!("sha256:{}", "a".repeat(64)),
            checksum: Some(format!("sha256:{}", "b".repeat(64))),
            manifest: airtable_manifest(),
        };
        edit(&mut locked);
        let mut lock = Lock::default();
        lock.modules.insert("@lf/airtable".into(), locked);
        lock.write(&root).unwrap();
        installed_modules(&root).unwrap().remove(0)
    }

    fn unreadable_because(edit: impl FnOnce(&mut Locked)) -> String {
        let refused = check_lock_entry(&lock_entry(edit)).unwrap_err();
        assert_eq!(refused.code, "LOCK_UNREADABLE");
        let what = refused.message.strip_prefix("lf.lock cannot be read: ").unwrap();
        what.strip_suffix(". Restore it from version control, or remove it and add the modules again.").unwrap().to_string()
    }

    #[test]
    fn a_lock_entry_must_agree_with_itself() {
        assert!(check_lock_entry(&lock_entry(|_| {})).is_ok());
        assert_eq!(unreadable_because(|locked| locked.checksum = None), "@lf/airtable runs as a component but has no \"checksum\"");
        assert_eq!(unreadable_because(|locked| locked.manifest["name"] = "@lf/other".into()), "the manifest for @lf/airtable names @lf/other");
        assert_eq!(unreadable_because(|locked| locked.manifest["version"] = "0.14.2".into()), "the manifest for @lf/airtable says version 0.14.2, not 0.14.1");
        assert_eq!(
            unreadable_because(|locked| locked.manifest["version"] = "x\n\u{1b}[2K".into()),
            "the manifest for @lf/airtable says version x\\u{a}\\u{1b}[2K, not 0.14.1"
        );
        assert!(unreadable_because(|locked| locked.manifest["runs"] = "process".into()).starts_with("the manifest for @lf/airtable is not a module manifest: "));
        let mcp = serde_json::json!({"name": "@lf/airtable", "version": "0.14.1", "runs": "mcp", "url": "https://x.example/mcp"});
        assert!(check_lock_entry(&lock_entry(|locked| {
            locked.manifest = mcp;
            locked.checksum = None;
        }))
        .is_ok());
    }

    #[test]
    fn an_entry_holding_another_manifest_is_named_with_the_lock_as_its_subject() {
        let module = lock_entry(|_| {});
        let mut held = airtable_manifest();
        held["tested"] = true.into();
        let entry = Entry {
            digest: module.locked.digest.clone(),
            manifest: ModuleManifest::parse(&held).unwrap(),
            manifest_text: held.to_string(),
            component: module.locked.checksum.clone(),
        };
        let at = Address::parse(&module.locked.source).unwrap();
        let refused = entry_matches_lock(&module, &entry, &at).unwrap_err();
        assert_eq!(
            refused.to_string(),
            format!(
                "lf.lock cannot be read: lf.lock's manifest for @lf/airtable is not the one ghcr.io/listen-fire/modules/airtable holds at sha256:{}. Restore it from version control, or remove it and add the modules again. (LOCK_UNREADABLE)",
                "a".repeat(64)
            )
        );
        let same = Entry { manifest: ModuleManifest::parse(&airtable_manifest()).unwrap(), manifest_text: airtable_manifest().to_string(), ..entry };
        assert!(entry_matches_lock(&module, &same, &at).is_ok());
    }

    #[test]
    fn a_manifest_version_that_is_not_the_tag_is_escaped() {
        let manifest = ModuleManifest::parse(&serde_json::json!({"name": "@acme/crm", "version": "x\nadded @lf/airtable 9.9.9", "protocol": 2, "runs": "component"})).unwrap();
        let entry = Entry { digest: "sha256:aa".into(), manifest, manifest_text: String::new(), component: None };
        let refused = check_entry(&entry, EntryCheck { at: &address(), name: None, version: "1.0.0" }).unwrap_err();
        assert_eq!(refused.code, "MODULE_ENTRY_UNREADABLE");
        assert!(refused.message.contains("its manifest says version x\\u{a}added @lf/airtable 9.9.9."), "{}", refused.message);
        assert!(!refused.message.contains('\n'));
    }
}
