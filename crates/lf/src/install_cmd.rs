//! `listen-fire add`: a module read from its registry entry, what it may reach
//! shown, and on a yes its file fetched, verified, written under `lf-modules/`
//! and pinned in `lf.lock` (docs/contracts/module-lock.md). The steps `install`
//! and `update` share with it live here too.

use std::collections::BTreeSet;
use std::io::{IsTerminal, Write};

use semver::Version;

use crate::capabilities::{Capability, MODELS_LINE};
use crate::connect::external_name_of;
use crate::externals::{settings_file_for, ModuleNames, SettingsFile};
use crate::installed::{self, not_in_lock, protocol_refusal, installed_modules, name_taken, no_checksum, place_module, remove_partials, remove_unlocked, short, unreadable, Installed, Lock, Locked, Pin, RegistryPin, Replacing, ModuleManifest, NameClash, Placing, Refusal, Runs, shown, LOCK_FILE, MODULES_DIR};
use crate::module_name::{role_not_supported, Doing, ModuleName};
use crate::module_source::{pick, range_of, Address, Range};
use crate::modules_list::{list_base, listing, release_is_listed, unlisted, ListedVersion, Listing, Newest, NodeListing, NodeVersion, Purpose, Reading, ReleaseCheck};
use crate::node_install::{self, Machine, NodeInstall, Warning};
use crate::node_module::NodePin;
use crate::project::Project;
use crate::prompt::Prompter;
use crate::registry::{Asked, Client, Entry, FetchFailure, Mismatch, Reference, Wanted};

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

/// Where `add` found the module: through the modules list, or at the address the person gave.
enum Found {
    Listed(Listing),
    Given(Address),
}

impl Found {
    fn listed(&self) -> Option<&Listing> {
        match self {
            Found::Listed(listing) => Some(listing),
            Found::Given(_) => None,
        }
    }
}

/// The list's entry a module's hosts are checked against, and why.
struct HostCheck<'a> {
    listing: &'a Listing,
    purpose: Purpose<'a>,
}

/// A listed module may send requests only to the hosts its entry in the modules list allows, with or without `--yes`.
fn host_check(manifest: &ModuleManifest, check: HostCheck<'_>) -> Result<(), Refusal> {
    let HostCheck { listing, purpose } = check;
    let after = match purpose {
        Purpose::Adding => "Nothing was added. Add a version that fits, or ask the module's author to get the entry changed.".to_string(),
        Purpose::Updating { .. } | Purpose::Installing | Purpose::Showing => format!("{} Ask the module's author to get the entry changed.", purpose.outcome(&manifest.written())),
    };
    // The entry allows any host only with the manifest's own sentence: the entry's field alone allows nothing.
    let any_host = reaches_any_host_of(&manifest.runs);
    if any_host.is_some() && any_host != listing.reaches_any_host.as_deref() {
        return Err(Refusal {
            code: "MODULE_HOST_NOT_LISTED",
            message: format!("{} {} may send requests to any host, and its entry in the modules list does not allow that. {after}", manifest.written(), manifest.version),
        });
    }
    let outside = unlisted(reaches_of(&manifest.runs), listing);
    if outside.is_empty() {
        return Ok(());
    }
    let hosts = |hosts: Vec<&str>| hosts.into_iter().map(shown).collect::<Vec<_>>().join(", ");
    let allowed = match listing.hosts.is_empty() {
        true => "The entry allows no host.".to_string(),
        false => format!("The entry allows: {}.", hosts(listing.hosts.iter().map(String::as_str).collect())),
    };
    Err(Refusal {
        code: "MODULE_HOST_NOT_LISTED",
        message: format!(
            "{} {} may send requests to hosts its entry in the modules list does not allow: {}. {allowed} {after}",
            manifest.written(),
            manifest.version,
            hosts(outside)
        ),
    })
}

pub async fn add(project: &Project, adding: Adding<'_>) -> Result<i32, String> {
    let Adding { asked, yes, prompter, out } = adding;
    let asked = Asked::parse(asked)?;
    let found = match asked.wanted {
        Wanted::Named { name } => Found::Listed(listing(Reading { name: &name, base: &list_base()?, purpose: Purpose::Adding }).await?),
        Wanted::At { address } => {
            if let Some(refusal) = added_by_name(&Lock::read(&project.root)?.unwrap_or_default(), &address) {
                return Err(refusal.into());
            }
            Found::Given(address)
        }
    };
    let asked_name = found.listed().map(|listing| listing.name.clone());
    let mut client = Client::new();
    // A listed module offers only the versions its list records; the registry is never asked which exist.
    let (picked, listed_version, at) = match &found {
        Found::Listed(listing) => match listing.newest(asked.range.as_ref()) {
            Some(Newest::Component { at, listed }) => (listed.version.clone(), Some(listed), at.clone()),
            Some(Newest::Node { block, node }) => {
                let range = asked.range.clone().unwrap_or_else(|| range_of(&node.version));
                return add_node(project, AddingNode { listing, block, node, range, yes, prompter, out }).await;
            }
            None => return Err(listing.no_version_fits(asked.range.as_ref(), Purpose::Adding).into()),
        },
        Found::Given(at) => {
            let tags = client.tags(at).await?;
            let Some(picked) = pick(&tags, asked.range.as_ref()) else {
                return Err(no_such_version(Searched { at, range: asked.range.as_ref().map(Range::text), tags: &tags }).into());
            };
            (picked, None, at.clone())
        }
    };
    let version = picked.to_string();
    let entry = client.entry(Reference { at: &at, reference: &version }).await.map_err(|failure| match failure {
        FetchFailure::Refused(refusal) => refusal,
        FetchFailure::Mismatch(mismatch) => checksum_refusal(&mismatch, ChecksumAbout { name: asked_name.as_deref().unwrap_or(&at.repository), version: &version, named_by: NamedBy::RegistryEntry }),
    })?;
    check_entry(&entry, EntryCheck { at: &at, name: asked_name.as_deref(), version: &version })?;
    // The checksum first: the hosts of a release that was replaced are not what its author released.
    if let (Some(listing), Some(listed)) = (found.listed(), listed_version) {
        release_is_listed(&listing.name, ReleaseCheck { listed, found: &entry.digest, purpose: Purpose::Adding })?;
        host_check(&entry.manifest, HostCheck { listing, purpose: Purpose::Adding })?;
    }
    let locked = locked_from(&entry, Pinning { at: &at, range: asked.range.clone().unwrap_or_else(|| range_of(&picked)), listed: listed_version.is_some() })?;
    let name = entry.manifest.written();
    let external_name = external_name_of(&name);
    let settings = match settings_file_for(project, ModuleNames { name: &name, external_name: &external_name })? {
        SettingsFile::Conflicts(refusal) => return Err(refusal.into()),
        SettingsFile::PointsAt { folder } => Some(folder),
        SettingsFile::Absent => None,
    };
    // Everything up to the question runs without the project lock, so a terminal left at the question blocks no other
    // command. After a yes the lock is taken and `lf.lock` is read again: what another command did meanwhile decides.
    let mut answered = false;
    let mut locked_pass = false;
    loop {
        let held = locked_pass.then(|| installed::lock_modules(&project.root));
        let decision = decide(project, Deciding { name: &name, external_name: &external_name, at: &at, locked: &locked })?;
        match (decision, held) {
            (Decision::Pinned { intact: true }, _) => {
                line(out, &format!("{name} {version} is already installed and pinned in {LOCK_FILE}. Nothing changed."))?;
                return Ok(0);
            }
            (Decision::Pinned { intact: false }, None) => locked_pass = true,
            (Decision::Pinned { intact: false }, Some(_)) => {
                let note = fetch_and_place(project, Fetching { client: &mut client, at: &at, entry: &entry, named_by: NamedBy::RegistryEntry, edits_gitignore: true }).await?;
                line(out, &format!("{name} {version}: installed"))?;
                say_notes(out, note)?;
                return Ok(0);
            }
            (Decision::Add { .. }, None) => {
                for text in reach_lines(&entry, &found, &at) {
                    line(out, &text)?;
                }
                out.flush().map_err(|e| e.to_string())?;
                if should_ask(prompter.is_terminal(), yes) && !prompter.confirm_no("Add it?").await? {
                    line(out, "Nothing was added.")?;
                    return Ok(1);
                }
                answered = true;
                locked_pass = true;
            }
            // The module was pinned or its folder broken when first read, so nothing was shown or asked yet.
            (Decision::Add { .. }, Some(_)) if !answered => locked_pass = false,
            (Decision::Add { mut lock }, Some(_)) => {
                let holding = installed::Holding { name: &name, was: lock.modules.get(&name), becomes: &locked };
                if let Some(text) = installed::forget_state_a_new_holder_would_find(project, holding).map_err(|why| installed::state_not_deleted(&name, &why, "added"))? {
                    line(out, &text)?;
                }
                // A version of a module already pinned replaces it: the state goes first, as `update` does it.
                if let Some(was) = lock.modules.get(&name) {
                    let forgotten = installed::forget_state_a_replacement_drops(project, Replacing { name: &name, was, becomes: &locked }).map_err(|why| installed::state_not_deleted(&name, &why, "added"))?;
                    for text in forgotten {
                        line(out, &text)?;
                    }
                }
                let note = fetch_and_place(project, Fetching { client: &mut client, at: &at, entry: &entry, named_by: NamedBy::RegistryEntry, edits_gitignore: true }).await?;
                let was_node = lock.modules.insert(name.clone(), locked).is_some_and(|was| matches!(was.pin, Pin::Node(_)));
                if let Err(refusal) = lock.write(&project.root) {
                    // The folder is in place by now, so a person still needs to know `.gitignore` was left alone.
                    say_notes(out, note)?;
                    return Err(refusal.into());
                }
                // The Node module the component replaced is no longer installed here.
                if was_node {
                    crate::node_start::forget(&project.root, &name);
                }
                line(out, &format!("added {name} {version} in {MODULES_DIR}/{name} ({LOCK_FILE} pins it)"))?;
                match (entry.manifest.role, settings) {
                    // The last line is the one a person must not miss: the notes come before it.
                    (Some(role), _) => {
                        say_notes(out, note)?;
                        match crate::role_contract::runs(role) {
                            Some(_) => line(out, &format!("next: listen-fire connect {name}"))?,
                            None => line(out, &role_not_supported(&ModuleName::parse(&name)?, Doing::Run).message)?,
                        }
                    }
                    (None, Some(folder)) => {
                        line(out, &format!("externals/{folder} now runs this version, not the one bundled with listen-fire"))?;
                        say_notes(out, note)?;
                    }
                    (None, None) => {
                        line(out, &format!("next: listen-fire connect {name}"))?;
                        say_notes(out, note)?;
                    }
                }
                return Ok(0);
            }
        }
    }
}

/// A version of the other kind is `add`'s to take: it shows what the module now is and asks.
fn kind_changes(name: &str, version: &Version, kind: &str) -> Refusal {
    Refusal {
        code: "UPDATE_KIND_CHANGES",
        message: format!("{name} {version} is {kind}, and the version pinned is not. It was not updated. To take it, run listen-fire add {name}@{version}, which shows what it is and asks."),
    }
}

/// Why `locked` may not take the place of what is pinned under the same name; `None` when it may. The same
/// source may move to another version, and one list entry may change its kind between versions (both come through
/// the list). Anything else would swap what a settings file naming the module runs.
fn pinned_elsewhere(name: &str, pinned: &Locked, locked: &Locked) -> Option<Refusal> {
    let from = match (&pinned.pin, &locked.pin) {
        (Pin::Registry(held), Pin::Registry(coming)) if held.source == coming.source => return None,
        (Pin::Node(held), Pin::Node(coming)) if held.package == coming.package => return None,
        (Pin::Registry(_), Pin::Node(_)) | (Pin::Node(_), Pin::Registry(_)) if pinned.listed && locked.listed => return None,
        (Pin::Registry(held), _) => format!("from {}", held.source),
        (Pin::Node(held), _) => format!("as the npm package {}", held.package),
    };
    let coming = match &locked.pin {
        Pin::Registry(coming) => coming.source.to_string(),
        Pin::Node(coming) => format!("the npm package {}", coming.package),
    };
    Some(Refusal {
        code: "MODULE_SOURCE_DIFFERS",
        message: format!("{name} is already pinned {from}, and {coming} holds a module of the same name. To replace it, run listen-fire remove {name} first."),
    })
}

struct AddingNode<'a, 'p> {
    listing: &'a Listing,
    block: &'a NodeListing,
    node: &'a NodeVersion,
    range: Range,
    yes: bool,
    prompter: &'p mut Prompter,
    out: &'p mut dyn Write,
}

/// `add` of a version the list publishes as an npm package: npm and node checked, the person told and asked, then
/// npm installs it, listen-fire checks what npm placed, and only then is `lf.lock` written.
async fn add_node(project: &Project, adding: AddingNode<'_, '_>) -> Result<i32, String> {
    let AddingNode { listing, block, node, range, yes, prompter, out } = adding;
    let name = listing.name.as_str();
    let pin = NodePin { package: block.package.clone(), start: block.start.clone(), integrity: node.integrity.clone(), engines: node.engines.clone() };
    let locked = Locked { version: node.version.to_string(), range, listed: true, pin: Pin::Node(pin.clone()) };
    let version = &locked.version;
    let external_name = external_name_of(name);
    if let SettingsFile::Conflicts(refusal) = settings_file_for(project, ModuleNames { name, external_name: &external_name })? {
        return Err(refusal.into());
    }
    let outcome = "Nothing was added.";
    let installing = NodeInstall { root: &project.root, name, version, pin: &pin, outcome, edits_gitignore: true, hosts: hosts_of(listing), listed: node };
    lock_refusals(project, NodeAdding { name, external_name: &external_name, locked: &locked })?;
    line(out, &format!("{name} {version}, the npm package {}@{version}", pin.package))?;
    line(out, &format!("{name} is in the modules list."))?;
    out.flush().map_err(|e| e.to_string())?;
    match warn_and_ask(prompter, Asking { warning: Warning { name, listing, node }, question: "Add it?", yes }).await? {
        Consent::Given => {}
        Consent::Declined => {
            line(out, outcome)?;
            return Ok(1);
        }
        Consent::Unanswerable(why) => return Err(not_consented(NotConsented { name, version, outcome, why }).into()),
    }
    let _modules = installed::lock_modules(&project.root);
    // Read again under the project lock: another command may have changed lf.lock meanwhile.
    lock_refusals(project, NodeAdding { name, external_name: &external_name, locked: &locked })?;
    let mut lock = Lock::read(&project.root)?.unwrap_or_default();
    // What is replaced, its folder, state and lock entry, goes only once the new install has passed every check;
    // the old folder stays aside until lf.lock pins the new one, and the old state goes last.
    let staged = install_node(installing)?;
    let swapped = staged.swap()?;
    let replaced: Vec<(String, Locked)> = lock.modules.insert(name.to_string(), locked.clone()).map(|was| (name.to_string(), was)).into_iter().collect();
    if let Err(refusal) = lock.write(&project.root) {
        return Err(put_back(refusal, swapped).into());
    }
    // lf.lock and the folder now both hold the new version, whatever is printed or fails after. The state a replaced
    // component kept is owned by no entry now: it is collected last, and a failure there is said, not undone.
    let note = swapped.keep();
    line(out, &format!("added {name} {version} in {MODULES_DIR}/{name} ({LOCK_FILE} pins it)"))?;
    for text in installed::unowned_state_lines(project, installed::Collecting { lock: &lock, replaced: &replaced }) {
        line(out, &text)?;
    }
    say_notes(out, note)?;
    Ok(0)
}

/// A step after the swap failed: the module's old folder takes its place again, and the refusal says so.
fn put_back(refusal: Refusal, swapped: node_install::Swapped) -> Refusal {
    Refusal { code: refusal.code, message: format!("{} {}", refusal.message, swapped.put_back()) }
}

struct NodeAdding<'a> {
    name: &'a str,
    external_name: &'a str,
    locked: &'a Locked,
}

/// The refusals `lf.lock` as it stands decides for a Node module. A folder already in `lf-modules/` is never
/// taken as the module: a project can ship one, so the checked install runs every time (npm's cache keeps it quick).
fn lock_refusals(project: &Project, adding: NodeAdding<'_>) -> Result<(), String> {
    let NodeAdding { name, external_name, locked } = adding;
    let lock = Lock::read(&project.root)?.unwrap_or_default();
    if let Some(refusal) = lock.modules.get(name).and_then(|pinned| pinned_elsewhere(name, pinned, locked)) {
        return Err(refusal.into());
    }
    if let Some(other) = lock.modules.keys().find(|other| other.as_str() != name && external_name_of(other) == external_name) {
        return Err(name_taken(NameClash { name, external_name, other }).into());
    }
    Ok(())
}

/// What stands for the person's agreement to install a Node module: an answer typed at a terminal, or `--yes`.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Consent {
    Given,
    /// They answered anything but yes.
    Declined,
    /// Not asked, and no `--yes`.
    Unanswerable(Unasked),
}

/// Why the Node question was not asked.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Unasked {
    /// The input is not a terminal: piped input is never taken as an answer to this question.
    NoTerminal,
    /// The error stream, where the warning and the question go, is not a terminal: whoever types at the input
    /// would answer a question they were not shown, below a warning they were not shown.
    WarningUnseen,
}

struct Asking<'a> {
    warning: Warning<'a>,
    /// `Add it?` or `Install it?`
    question: &'a str,
    yes: bool,
}

/// The warning goes to the error stream every time, `--yes` or not, so a script that sends the ordinary output
/// elsewhere still shows it; then the person answers. It comes before any npm command, `npm --version` included.
async fn warn_and_ask(prompter: &mut Prompter, asking: Asking<'_>) -> Result<Consent, String> {
    for text in node_install::warning_lines(&asking.warning, &Machine::here()) {
        eprintln!("{text}");
    }
    node_consent(prompter, Answering { question: asking.question, yes: asking.yes, warning_seen: std::io::stderr().is_terminal() }).await
}

struct Answering<'a> {
    question: &'a str,
    yes: bool,
    /// Whether the error stream, where the warning and the question are written, is a terminal.
    warning_seen: bool,
}

/// The question is asked only when a person can both see it and answer it: the input and the error stream are
/// terminals.
async fn node_consent(prompter: &mut Prompter, answering: Answering<'_>) -> Result<Consent, String> {
    let Answering { question, yes, warning_seen } = answering;
    match (yes, prompter.is_terminal(), warning_seen) {
        (true, _, _) => Ok(Consent::Given),
        (false, true, true) => Ok(match prompter.confirm_no_below_a_warning(question).await? {
            true => Consent::Given,
            false => Consent::Declined,
        }),
        (false, true, false) => Ok(Consent::Unanswerable(Unasked::WarningUnseen)),
        (false, false, _) => Ok(Consent::Unanswerable(Unasked::NoTerminal)),
    }
}

struct NotConsented<'a> {
    name: &'a str,
    version: &'a str,
    outcome: &'a str,
    why: Unasked,
}

fn not_consented(refused: NotConsented<'_>) -> Refusal {
    let NotConsented { name, version, outcome, why } = refused;
    let remedy = match why {
        Unasked::NoTerminal => "Run the command at a terminal and answer, or add --yes.",
        Unasked::WarningUnseen => "Its warning could not be shown: the error stream, where the warning and the question are written, is not a terminal. Run the command with the error stream at the terminal and answer, or add --yes, which consents.",
    };
    Refusal { code: "NODE_MODULE_NOT_CONSENTED", message: format!("{name} {version} is a Node module: listen-fire does not limit what it does on this machine. {outcome} {remedy}") }
}

/// The npm step, run only once the person agreed. The checked install is not yet in place.
fn install_node(install: NodeInstall<'_>) -> Result<node_install::Staged, Refusal> {
    let npm = node_install::find_npm(&install)?;
    node_install::check_node(&install)?;
    node_install::stage(&npm, &install)
}

/// The hosts a list entry says its Node module reaches: any, when it holds the any host sentence.
fn hosts_of(listing: &Listing) -> node_install::Hosts<'_> {
    match listing.reaches_any_host {
        Some(_) => node_install::Hosts::Any,
        None => node_install::Hosts::Named(&listing.hosts),
    }
}

/// What `update` knows of a module before it moves any: a component is read as it is reached; a Node module is
/// planned first.
enum Planned<'a> {
    Component(&'a RegistryPin),
    Node(Result<NodeUpdate, Refusal>),
}

/// What `update` does with a Node module, decided before anything is installed, so that every question is
/// asked, and a refusal for want of one made, while the project is still as it was.
enum NodeUpdate {
    Stays(Updated),
    Moves { listing: Listing, node: NodeVersion, pin: NodePin },
}

/// `update` of a Node module: the newest Node version its list entry holds in the lock's range.
async fn plan_node_update(module: &Installed, pin: &NodePin) -> Result<NodeUpdate, Refusal> {
    let Installed { name, locked, .. } = module;
    let purpose = Purpose::Updating { held: &locked.version };
    let listing = listing(Reading { name: &module.module, base: &list_base()?, purpose }).await?;
    if let Some(block) = listing.node.as_ref().filter(|block| block.package != pin.package) {
        return Err(Refusal {
            code: "MODULE_SOURCE_DIFFERS",
            message: format!(
                "The modules list now names the npm package {} for {name}, but {LOCK_FILE} pins {}. It was not updated. To move to it, run listen-fire remove {name}, then listen-fire add {name}.",
                block.package, pin.package
            ),
        });
    }
    holds_pin(&listing, HeldPin { name, version: &locked.version, pin, outcome: &purpose.outcome(name) })?;
    let (block, node) = match listing.newest(Some(&locked.range)) {
        Some(Newest::Node { block, node }) => (block, node),
        Some(Newest::Component { listed, .. }) => return Err(kind_changes(name, &listed.version, "a WebAssembly component")),
        None => return Err(listing.no_version_fits(Some(&locked.range), purpose)),
    };
    // `Lock::read` proved it a version.
    let held = Version::parse(&locked.version).map_err(|_| unreadable(format!("{name} has a \"version\" that is not a version ({})", shown(&locked.version))))?;
    match node.version.cmp(&held) {
        std::cmp::Ordering::Less => return Ok(NodeUpdate::Stays(Updated::Withdrawn { newest: node.version.clone() })),
        std::cmp::Ordering::Equal => return Ok(NodeUpdate::Stays(Updated::Newest)),
        std::cmp::Ordering::Greater => {}
    }
    let pin = NodePin { package: block.package.clone(), start: block.start.clone(), integrity: node.integrity.clone(), engines: node.engines.clone() };
    let node = node.clone();
    Ok(NodeUpdate::Moves { listing, node, pin })
}

struct MovingNode<'a> {
    module: &'a Installed,
    listing: &'a Listing,
    node: &'a NodeVersion,
    pin: NodePin,
    dry_run: bool,
}

/// The new version installed with npm and checked; the old folder stays aside until `update` has written lf.lock.
fn move_node(project: &Project, moving: MovingNode<'_>) -> Result<Updated, Refusal> {
    let MovingNode { module, listing, node, pin, dry_run } = moving;
    let Installed { name, locked, .. } = module;
    let to = node.version.to_string();
    let kept = Purpose::Updating { held: &locked.version }.outcome(name);
    let swapped = match dry_run {
        true => None,
        false => Some(install_node(NodeInstall { root: &project.root, name, version: &to, pin: &pin, outcome: &kept, edits_gitignore: true, hosts: hosts_of(listing), listed: node })?.swap()?),
    };
    let updated = Locked { version: to.clone(), range: locked.range.clone(), listed: true, pin: Pin::Node(pin) };
    Ok(Updated::Moved { to, locked: updated, note: None, forgotten: None, reason: None, unlent: None, swapped })
}

struct HeldPin<'a> {
    name: &'a str,
    version: &'a str,
    pin: &'a NodePin,
    outcome: &'a str,
}

/// A Node lock entry is installed only as the modules list holds it, field for field: `listed: true` in a lock
/// written by hand buys nothing. The version as the list holds it is returned, for its facts.
fn holds_pin<'l>(listing: &'l Listing, held: HeldPin<'_>) -> Result<&'l NodeVersion, Refusal> {
    let HeldPin { name, version, pin, outcome } = held;
    let holds = listing
        .node
        .as_ref()
        .filter(|block| block.package == pin.package && block.start == pin.start)
        .and_then(|block| block.versions.iter().find(|listed| listed.version.to_string() == version && listed.integrity == pin.integrity && listed.engines == pin.engines));
    holds.ok_or_else(|| Refusal {
        code: "MODULE_NOT_LISTED",
        message: format!(
            "{name} {version} is pinned in {LOCK_FILE} as the npm package {} with integrity {}, and the modules list does not hold that version with that integrity. {outcome} A Node module is installed only as the modules list holds it: run listen-fire add {name} to take a version it holds.",
            pin.package, pin.integrity
        ),
    })
}

enum Decision {
    /// `lf.lock` already holds this entry; `intact` is whether its folder verifies.
    Pinned { intact: bool },
    /// The entry is to be added to `lock`, as read.
    Add { lock: Lock },
}

struct Deciding<'a> {
    name: &'a str,
    external_name: &'a str,
    at: &'a Address,
    locked: &'a Locked,
}

/// What `lf.lock` as it stands now says about adding the module: the refusals that depend on it, or the entry already held.
fn decide(project: &Project, deciding: Deciding<'_>) -> Result<Decision, String> {
    let Deciding { name, external_name, at, locked } = deciding;
    let lock = Lock::read(&project.root)?.unwrap_or_default();
    // Taking another source's module under a pinned name would swap what a settings file naming it runs.
    if let Some(refusal) = lock.modules.get(name).and_then(|pinned| pinned_elsewhere(name, pinned, locked)) {
        return Err(refusal.into());
    }
    // Read again under the project lock: another command may have added the module by name meanwhile.
    if let Some(refusal) = added_by_name(&lock, at).filter(|_| !locked.listed) {
        return Err(refusal.into());
    }
    if let Some(other) = lock.modules.keys().find(|other| other.as_str() != name && external_name_of(other) == external_name) {
        return Err(name_taken(NameClash { name, external_name, other }).into());
    }
    if lock.modules.get(name) == Some(locked) {
        let intact = installed_modules(&project.root)?.into_iter().find(|installed| installed.name == name).is_some_and(|installed| installed.verify().is_ok());
        return Ok(Decision::Pinned { intact });
    }
    Ok(Decision::Add { lock })
}

/// A module added by name stays under the list's checks: taking it by its address would rewrite its lock
/// entry without them, and could take a version the list does not hold.
fn added_by_name(lock: &Lock, at: &Address) -> Option<Refusal> {
    let (name, _) = lock.modules.iter().find(|(_, pinned)| pinned.listed && pinned.registry().is_some_and(|registry| &registry.source == at))?;
    let name = shown(name);
    Some(Refusal {
        code: "MODULE_ADDED_BY_NAME",
        message: format!(
            "{name} was added from the modules list, which checks every version of it. Nothing was added. To take it from its address instead, remove it first: listen-fire remove {name}"
        ),
    })
}

pub struct Installing<'a> {
    /// For a build: the lock file is never written, and one this program would write differently is refused.
    pub frozen: bool,
    /// Consent to install every Node module the lock pins.
    pub yes: bool,
    pub prompter: &'a mut Prompter,
    pub out: &'a mut dyn Write,
}

/// One module `install` places, in the lock's order.
enum Step<'a> {
    Component { module: &'a Installed, registry: &'a RegistryPin },
    /// A Node module the person agreed to, with the list entry that holds its pin.
    Node { module: &'a Installed, pin: &'a NodePin, listing: Listing, node: NodeVersion },
}

/// Makes `lf-modules/` match `lf.lock`: what verifies is left, the rest is fetched by the pinned digest,
/// and folders the lock does not name are removed.
pub async fn install(project: &Project, installing: Installing<'_>) -> Result<i32, String> {
    let Installing { frozen, yes, prompter, out } = installing;
    let Some(read) = Lock::read_with_text(&project.root)? else {
        return Err(lock_missing(project).into());
    };
    let canonical = read.is_canonical();
    // A format 1 lock that differs from what would be written only in its number is installed as it says, and left as it is.
    let as_read = read.is_canonical_in_its_format();
    let lock = read.lock;
    if frozen && !as_read {
        return Err(Refusal {
            code: "LOCK_WOULD_CHANGE",
            message: format!("{LOCK_FILE} would change: it is not in the form this listen-fire writes. install --frozen changes nothing. Run listen-fire install, check the change, and commit {LOCK_FILE}."),
        }
        .into());
    }
    let pinned = lock.installed(&project.root);
    // A lock this host cannot run is refused whole, before any request, whatever is on disk.
    for module in &pinned {
        module.check_protocol()?;
    }
    // Every Node module is agreed to before anything is placed, so a no, or no one to ask, leaves the project as it
    // was. Each run asks again: nothing a project can ship (the lock, a folder) stands for the person's consent.
    let mut steps = Vec::with_capacity(pinned.len());
    for module in &pinned {
        let Installed { name, locked, .. } = module;
        let pin = match &locked.pin {
            Pin::Registry(registry) => {
                steps.push(Step::Component { module, registry });
                continue;
            }
            Pin::Node(pin) => pin,
        };
        let listing = listing(Reading { name: &module.module, base: &list_base()?, purpose: Purpose::Installing }).await?;
        let node = holds_pin(&listing, HeldPin { name, version: &locked.version, pin, outcome: &format!("{LOCK_FILE} is unchanged.") })?;
        let outcome = "Nothing was installed.";
        match warn_and_ask(prompter, Asking { warning: Warning { name, listing: &listing, node }, question: "Install it?", yes }).await? {
            Consent::Given => {}
            Consent::Declined => {
                line(out, outcome)?;
                return Ok(1);
            }
            Consent::Unanswerable(why) => return Err(not_consented(NotConsented { name, version: &locked.version, outcome, why }).into()),
        }
        let node = node.clone();
        steps.push(Step::Node { module, pin, listing, node });
    }
    let mut client = Client::new();
    let mut notes = BTreeSet::new();
    // The notes are printed whether or not a later step fails: the modules placed so far are on disk either way.
    let installed = async {
        for step in &steps {
            let (module, registry) = match step {
                Step::Component { module, registry } => (*module, *registry),
                // Never "already installed": a folder this run did not check may be one a project shipped.
                Step::Node { module, pin, listing, node } => {
                    let Installed { name, locked, .. } = module;
                    let kept = format!("{LOCK_FILE} is unchanged.");
                    let installing = NodeInstall { root: &project.root, name, version: &locked.version, pin, outcome: &kept, edits_gitignore: !frozen, hosts: hosts_of(listing), listed: node };
                    // lf.lock already pins what was checked: the old folder can go at once.
                    notes.extend(install_node(installing)?.swap()?.keep());
                    line(out, &format!("{name} {}: installed", locked.version))?;
                    continue;
                }
            };
            let Installed { name, locked, .. } = module;
            let at = &registry.source;
            if module.verify().is_ok() {
                line(out, &format!("{name} {}: already installed", locked.version))?;
                continue;
            }
            let entry = client.entry(Reference { at, reference: &registry.digest }).await.map_err(|failure| match failure {
                FetchFailure::Refused(refusal) => refusal,
                FetchFailure::Mismatch(mismatch) => checksum_refusal(&mismatch, ChecksumAbout { name, version: &locked.version, named_by: NamedBy::LockFile }),
            })?;
            entry_matches_lock(module, registry, &entry)?;
            notes.extend(fetch_and_place(project, Fetching { client: &mut client, at, entry: &entry, named_by: NamedBy::LockFile, edits_gitignore: !frozen }).await?);
            line(out, &format!("{name} {}: installed", locked.version))?;
        }
        let keep: BTreeSet<String> = lock.modules.keys().cloned().collect();
        for name in remove_unlocked(&project.root, &keep)? {
            line(out, &format!("removed {MODULES_DIR}/{}", shown(&name)))?;
        }
        // install replaces no entry of lf.lock.
        for text in installed::unowned_state_lines(project, installed::Collecting { lock: &lock, replaced: &[] }) {
            line(out, &text)?;
        }
        if !canonical && !frozen {
            lock.write(&project.root)?;
        }
        Ok::<(), String>(())
    }
    .await;
    say_notes(out, notes)?;
    installed?;
    Ok(0)
}

/// Each line saying `.gitignore` was left alone, once: every module placed in one command meets the same file.
fn say_notes(out: &mut dyn Write, notes: impl IntoIterator<Item = String>) -> Result<(), String> {
    notes.into_iter().collect::<BTreeSet<String>>().iter().try_for_each(|note| line(out, note))
}

pub struct Updating<'a> {
    /// The one module to update; `None` is every module in the lock.
    pub only: Option<&'a str>,
    pub dry_run: bool,
    /// Consent to install a new version of a Node module.
    pub yes: bool,
    pub prompter: &'a mut Prompter,
    pub out: &'a mut dyn Write,
}

/// Moves each module, or the one named, to the newest version inside the range its lock entry allows.
/// A module that cannot move prints why and stays as it is; the others go on, and the exit is 1.
pub async fn update(project: &Project, updating: Updating<'_>) -> Result<i32, String> {
    let Updating { only, dry_run, yes, prompter, out } = updating;
    let Some(mut lock) = Lock::read(&project.root)? else {
        return Err(match only {
            Some(name) => not_in_lock(name, &Lock::default()),
            None => lock_missing(project),
        }
        .into());
    };
    if let Some(name) = only.filter(|name| !lock.modules.contains_key(*name)) {
        return Err(not_in_lock(name, &lock).into());
    }
    let pinned: Vec<Installed> = lock.installed(&project.root).into_iter().filter(|module| only.is_none_or(|name| module.name == name)).collect();
    let mut client = Client::new();
    let mut moved = false;
    let mut stopped = false;
    let mut notes = BTreeSet::new();
    // What the loop says is held until `lf.lock` is written, so the screen never claims a change that was not saved.
    let mut said: Vec<Said> = Vec::new();
    let mut swaps = Vec::new();
    let mut replaced = Vec::new();
    // Each Node module that would move is agreed to before any module moves, so a no, or no one to ask, leaves
    // every module as it was.
    let mut planned = Vec::with_capacity(pinned.len());
    for module in &pinned {
        let pin = match &module.locked.pin {
            Pin::Registry(registry) => {
                planned.push(Planned::Component(registry));
                continue;
            }
            Pin::Node(pin) => pin,
        };
        let plan = plan_node_update(module, pin).await;
        if let (Ok(NodeUpdate::Moves { listing, node, .. }), false) = (&plan, dry_run) {
            let outcome = "Nothing was updated.";
            match warn_and_ask(prompter, Asking { warning: Warning { name: &module.name, listing, node }, question: "Install it?", yes }).await? {
                Consent::Given => {}
                Consent::Declined => {
                    line(out, outcome)?;
                    return Ok(1);
                }
                Consent::Unanswerable(why) => return Err(not_consented(NotConsented { name: &module.name, version: &node.version.to_string(), outcome, why }).into()),
            }
        }
        planned.push(Planned::Node(plan));
    }
    for (module, plan) in pinned.iter().zip(planned) {
        let range = module.locked.range.text();
        let updated = match plan {
            Planned::Node(plan) => plan.and_then(|plan| match plan {
                NodeUpdate::Stays(updated) => Ok(updated),
                NodeUpdate::Moves { listing, node, pin } => move_node(project, MovingNode { module, listing: &listing, node: &node, pin, dry_run }),
            }),
            Planned::Component(registry) => update_one(project, UpdateOne { client: &mut client, module, registry, dry_run }).await,
        };
        match updated {
            Ok(Updated::Newest) => said.push(Said::plain(format!("{}: {}, the newest in {range}", module.name, module.locked.version))),
            Ok(Updated::Withdrawn { newest }) => {
                let holder = if module.locked.listed { "the modules list's" } else { "the registry's" };
                said.push(Said::plain(format!("{}: {}, and {holder} newest in {range} is {newest}. Left as it is.", module.name, module.locked.version)))
            }
            Ok(Updated::Moved { to, locked, note, forgotten, reason, unlent, swapped }) => {
                notes.extend(note);
                swaps.extend(swapped);
                said.extend(forgotten.map(Said::plain));
                said.extend(reason.map(Said::plain));
                said.extend(unlent.map(Said::plain));
                let from = &module.locked.version;
                if dry_run {
                    said.push(Said::plain(format!("{}: would go from {from} to {to}", module.name)));
                } else {
                    said.push(Said::change(format!("{}: {from} to {to}", module.name)));
                    replaced.extend(lock.modules.insert(module.name.clone(), locked).map(|was| (module.name.clone(), was)));
                    moved = true;
                }
            }
            Err(refusal) => {
                said.push(Said::plain(refusal.to_string()));
                stopped = true;
            }
        }
    }
    let written = if moved { lock.write(&project.root) } else { Ok(()) };
    // A Node module's new folder is kept only once lf.lock pins it; otherwise its old one is put back, and said so.
    let swapped: Vec<String> = match written {
        Ok(()) => {
            notes.extend(swaps.into_iter().flat_map(node_install::Swapped::keep));
            Vec::new()
        }
        Err(_) => swaps.into_iter().map(node_install::Swapped::put_back).collect(),
    };
    for said in said.iter().filter(|said| !said.claims_change || written.is_ok()) {
        line(out, &said.text)?;
    }
    for text in swapped {
        line(out, &text)?;
    }
    if written.is_ok() && !dry_run {
        for text in installed::unowned_state_lines(project, installed::Collecting { lock: &lock, replaced: &replaced }) {
            line(out, &text)?;
        }
    }
    say_notes(out, notes)?;
    written?;
    Ok(i32::from(stopped))
}

/// A line `update` will print, and whether it says a module moved, which is only true once `lf.lock` holds it.
struct Said {
    text: String,
    claims_change: bool,
}

impl Said {
    fn plain(text: String) -> Self {
        Said { text, claims_change: false }
    }

    fn change(text: String) -> Self {
        Said { text, claims_change: true }
    }
}

fn lock_missing(project: &Project) -> Refusal {
    Refusal { code: "LOCK_MISSING", message: format!("there is no {LOCK_FILE} in {}. Add a module first: listen-fire add <module>", project.root.display()) }
}

enum Updated {
    /// The newest in the range is the version held.
    Newest,
    /// The newest in the range is older than the version held: the registry or the list withdrew the held one.
    Withdrawn { newest: Version },
    /// `locked` is the entry to keep once the module's folder holds the new version;
    /// `note` the line saying `.gitignore` was left alone, when it was;
    /// `forgotten` the line saying the state the old version kept was deleted, when it was;
    /// `reason` the line giving both sentences, when each version declares one and they differ;
    /// `unlent` the line saying a credential's address is no longer lent, when the new version names no address field.
    /// `swapped` a Node module's new folder in place, its old one aside until `lf.lock` is written.
    Moved { to: String, locked: Locked, note: Option<String>, forgotten: Option<String>, reason: Option<String>, unlent: Option<String>, swapped: Option<node_install::Swapped> },
}

struct UpdateOne<'a> {
    client: &'a mut Client,
    module: &'a Installed,
    registry: &'a RegistryPin,
    dry_run: bool,
}

async fn update_one(project: &Project, one: UpdateOne<'_>) -> Result<Updated, Refusal> {
    let UpdateOne { client, module, registry, dry_run } = one;
    let Installed { name, locked, .. } = module;
    let at = &registry.source;
    let range = &locked.range;
    let purpose = Purpose::Updating { held: &locked.version };
    // A module added by name moves only to versions its list records, from the address the lock holds.
    let listed = match locked.listed {
        true => Some(listed_in_range(&module.module, Listed { at, range, purpose }).await?),
        false => None,
    };
    let picked = match &listed {
        Some((_, version)) => version.version.clone(),
        None => {
            let tags = client.tags(at).await?;
            let Some(picked) = pick(&tags, Some(range)) else {
                return Err(no_such_version(Searched { at, range: Some(range.text()), tags: &tags }));
            };
            picked
        }
    };
    // `Lock::read` proved it a version.
    let held = Version::parse(&locked.version).map_err(|_| unreadable(format!("{name} has a \"version\" that is not a version ({})", shown(&locked.version))))?;
    // The registry withdrawing the locked version, or its successors, is no reason to go back.
    match picked.cmp(&held) {
        std::cmp::Ordering::Less => return Ok(Updated::Withdrawn { newest: picked }),
        std::cmp::Ordering::Equal => return Ok(Updated::Newest),
        std::cmp::Ordering::Greater => {}
    }
    let version = picked.to_string();
    let entry = client.entry(Reference { at, reference: &version }).await.map_err(|failure| match failure {
        FetchFailure::Refused(refusal) => refusal,
        FetchFailure::Mismatch(mismatch) => checksum_refusal(&mismatch, ChecksumAbout { name, version: &version, named_by: NamedBy::RegistryEntry }),
    })?;
    check_entry(&entry, EntryCheck { at, name: Some(name), version: &version })?;
    // The checksum first: the hosts of a release that was replaced are not what its author released.
    if let Some((listing, listed)) = &listed {
        release_is_listed(name, ReleaseCheck { listed, found: &entry.digest, purpose })?;
        host_check(&entry.manifest, HostCheck { listing, purpose })?;
    }
    let held_manifest = ModuleManifest::parse(&registry.manifest).map_err(|why| unreadable(format!("the manifest for {name} is not a module manifest: {why}")))?;
    // `add` of a name goes through the list, so a module added by its address is taken again by its address.
    let asked = match locked.listed {
        true => name.to_string(),
        false => at.to_string(),
    };
    if reaches_any_host_of(&entry.manifest.runs).is_some() && reaches_any_host_of(&held_manifest.runs).is_none() {
        return Err(Refusal {
            code: "UPDATE_NEW_HOSTS",
            message: format!(
                "{name} {version} may send requests to any host; {} could not. It was not updated. To take it, run listen-fire add {asked}@{version}, which shows what it may reach and asks.",
                locked.version
            ),
        });
    }
    // A credential's address is reached once its field is named, so another field, or one newly named, is what `add` shows.
    let (held_field, new_field) = (address_field_of(&held_manifest.runs), address_field_of(&entry.manifest.runs));
    if let Some(new) = new_field
        && Some(new) != held_field
    {
        let could = match held_field {
            None => format!("{} lent it none", locked.version),
            Some(field) => format!("{} was lent the one in \"{field}\"", locked.version),
        };
        return Err(Refusal {
            code: "UPDATE_NEW_HOSTS",
            message: format!(
                "{name} {version} may send requests to the address in its credential field \"{new}\"; {could}. It was not updated. To take it, run listen-fire add {asked}@{version}, which shows what it may reach and asks."
            ),
        });
    }
    let known = reaches_of(&held_manifest.runs);
    let new_hosts: Vec<&str> = reaches_of(&entry.manifest.runs).iter().map(String::as_str).filter(|host| !known.iter().any(|k| k == host)).collect();
    if !new_hosts.is_empty() {
        return Err(Refusal {
            code: "UPDATE_NEW_HOSTS",
            message: format!(
                "{name} {version} may send requests to hosts {} could not: {}. It was not updated. To take it, run listen-fire add {asked}@{version}, which shows what it may reach and asks.",
                locked.version,
                new_hosts.join(", ")
            ),
        });
    }
    let updated = locked_from(&entry, Pinning { at, range: locked.range.clone(), listed: locked.listed })?;
    // The state goes before the other version takes the module's place, so a failure leaves the module as it was.
    let forgotten = match dry_run {
        true => None,
        false => installed::forget_state_a_replacement_drops(project, Replacing { name, was: locked, becomes: &updated }).map_err(|why| installed::state_not_deleted(name, &why, "changed"))?,
    };
    let note = match dry_run {
        true => None,
        false => fetch_and_place(project, Fetching { client, at, entry: &entry, named_by: NamedBy::RegistryEntry, edits_gitignore: true }).await?,
    };
    // The reach is any host before and after, so nothing new is granted; the sentence is for a person who wants to know why it changed.
    let reason = match (reaches_any_host_of(&held_manifest.runs), reaches_any_host_of(&entry.manifest.runs)) {
        (Some(was), Some(now)) if was != now => Some(format!(
            "{name}: {version} gives another reason than {} for sending requests to any host. {} said: {} {version} says: {}",
            locked.version,
            locked.version,
            installed::quoted_reason(was),
            installed::quoted_reason(now)
        )),
        _ => None,
    };
    // A version that names no address field reaches less, so it is taken; the person who typed the address is told it is no longer lent.
    let unlent = match (address_field_of(&held_manifest.runs), address_field_of(&entry.manifest.runs)) {
        (Some(field), None) => Some(format!("{name} {version} no longer reaches the address in its credential field \"{}\"; {} did.", installed::escaped(field), locked.version)),
        _ => None,
    };
    Ok(Updated::Moved { to: version, locked: updated, note, forgotten, reason, unlent, swapped: None })
}

struct Listed<'a> {
    at: &'a Address,
    range: &'a Range,
    purpose: Purpose<'a>,
}

/// The entry `update` reads for a module added by name, and the newest version it lists in the lock's range.
async fn listed_in_range(module: &ModuleName, wanted: Listed<'_>) -> Result<(Listing, ListedVersion), Refusal> {
    let Listed { at, range, purpose } = wanted;
    let name = module.written();
    let listing = listing(Reading { name: module, base: &list_base()?, purpose }).await?;
    if let Some(published) = listing.component.as_ref().filter(|published| &published.address != at) {
        return Err(Refusal {
            code: "MODULE_SOURCE_DIFFERS",
            message: format!(
                "The modules list now names {} for {name}, but {LOCK_FILE} pins it from {at}. It was not updated. To move to the new address, run listen-fire remove {name}, then listen-fire add {name}.",
                published.address
            ),
        });
    }
    let newest = match listing.newest(Some(range)) {
        Some(Newest::Component { listed, .. }) => listed.clone(),
        Some(Newest::Node { node, .. }) => return Err(kind_changes(&name, &node.version, "a Node module")),
        None => return Err(listing.no_version_fits(Some(range), purpose)),
    };
    Ok((listing, newest))
}

struct Pinning<'a> {
    at: &'a Address,
    range: Range,
    /// Whether the version came through the modules list.
    listed: bool,
}

/// The lock entry for a module version as its registry entry holds it. `check_entry` has proved the
/// entry's manifest names the version, so the version is the one the entry was read by.
fn locked_from(entry: &Entry, pinning: Pinning<'_>) -> Result<Locked, Refusal> {
    let Pinning { at, range, listed } = pinning;
    let version = &entry.manifest.version;
    let manifest = serde_json::from_str(&entry.manifest_text).map_err(|_| Refusal {
        code: "MODULE_ENTRY_UNREADABLE",
        message: format!("{at} {version} is not a listen-fire module: its module manifest is not JSON."),
    })?;
    Ok(Locked { version: version.clone(), range, listed, pin: Pin::Registry(RegistryPin { source: at.clone(), digest: entry.digest.clone(), checksum: entry.component.clone(), manifest }) })
}

/// The entry the lock's digest names must be the module the lock records, down to its file.
fn entry_matches_lock(module: &Installed, registry: &RegistryPin, entry: &Entry) -> Result<(), Refusal> {
    let Installed { name, locked, .. } = module;
    let at = &registry.source;
    let held: serde_json::Value = serde_json::from_str(&entry.manifest_text).map_err(|_| unreadable(format!("{at} holds a manifest for {name} that is not JSON")))?;
    if held != registry.manifest {
        return Err(unreadable(format!("{LOCK_FILE}'s manifest for {name} is not the one {at} holds at {}", registry.digest)));
    }
    check_entry(entry, EntryCheck { at, name: Some(name), version: &locked.version })?;
    // `check_entry` lets only a component through: `Lock::read` gave it a checksum, and an entry that runs as one names its file.
    let Some(pinned) = registry.checksum.as_deref() else {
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
        Runs::Component { reaches, .. } | Runs::Remote { reaches, .. } => reaches.as_slice(),
        Runs::Mcp { .. } => &[],
    }
}

/// The credential field whose address the module's user lends it, when its manifest names one.
fn address_field_of(runs: &Runs) -> Option<&str> {
    match runs {
        Runs::Component { address_field, .. } => address_field.as_deref(),
        Runs::Remote { .. } | Runs::Mcp { .. } => None,
    }
}

/// The module's sentence of why it cannot name its hosts, when its manifest says so.
fn reaches_any_host_of(runs: &Runs) -> Option<&str> {
    match runs {
        Runs::Component { reaches_any_host, .. } => reaches_any_host.as_deref(),
        Runs::Remote { .. } | Runs::Mcp { .. } => None,
    }
}

/// What a person reads before anything is fetched: the module, where from, how it was found, and every host it may reach.
fn reach_lines(entry: &Entry, found: &Found, at: &Address) -> Vec<String> {
    let manifest = &entry.manifest;
    let hosts = installed::request_lines(installed::Reaching { hosts: reaches_of(&manifest.runs), any_host: reaches_any_host_of(&manifest.runs) });
    let how = match found {
        Found::Listed(listing) => format!("{} is in the modules list, published at {at}.", listing.name),
        Found::Given(_) => "You gave its address, so it is not from the modules list.".to_string(),
    };
    let fills = manifest.role.map(|role| format!("It fills the {} role.", role.name()));
    let connects = match &manifest.runs {
        Runs::Component { capabilities, .. } => capabilities.contains(&Capability::Connect),
        Runs::Remote { .. } | Runs::Mcp { .. } => false,
    };
    let asks_models = match &manifest.runs {
        Runs::Component { capabilities, .. } => capabilities.contains(&Capability::Models),
        Runs::Remote { .. } | Runs::Mcp { .. } => false,
    };
    let mut lines = vec![format!("{} {}, from {at}", manifest.written(), manifest.version)];
    lines.extend(fills);
    lines.extend([
        how,
        "It runs inside listen-fire as a WebAssembly module.".to_string(),
    ]);
    lines.extend(hosts);
    lines.push(installed::address_line(address_field_of(&manifest.runs)));
    if connects {
        lines.push("It may open connections, only to addresses you give it in its settings.".to_string());
    }
    if asks_models {
        lines.push(MODELS_LINE.to_string());
    }
    lines
}

struct Searched<'a> {
    at: &'a Address,
    /// What the person asked for; `None` is the newest release.
    range: Option<&'a str>,
    /// Every tag the registry listed.
    tags: &'a [String],
}

fn no_such_version(searched: Searched<'_>) -> Refusal {
    let Searched { at, range, tags } = searched;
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
    let written = manifest.written();
    // The registry reads an entry without judging its scope, so that the refusal is this one.
    ModuleName::parse(&written)?.installable()?;
    if let Some(name) = check.name.filter(|name| *name != written) {
        return Err(Refusal { code: "MODULE_NAME_MISMATCH", message: format!("{} holds {written}, not {name}.", check.at) });
    }
    if manifest.version != check.version {
        return Err(Refusal {
            code: "MODULE_ENTRY_UNREADABLE",
            message: format!("{} {} is not a listen-fire module: its manifest says version {}.", check.at, check.version, shown(&manifest.version)),
        });
    }
    let not_installable = |kind: &str| Refusal {
        code: "MODULE_KIND_NOT_INSTALLABLE",
        message: format!("{} {} {kind}. This release of listen-fire cannot install that kind of module yet.", manifest.written(), manifest.version),
    };
    match manifest.runs {
        Runs::Component { .. } => {}
        Runs::Remote { .. } => return Err(not_installable("runs on a remote server (runs: remote)")),
        Runs::Mcp { .. } => return Err(not_installable("is settings for an MCP server (runs: mcp)")),
    }
    protocol_refusal(manifest).map_or(Ok(()), Err)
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
/// The lock is the caller's to write, after this; so is printing the line `place_module` gives.
pub(crate) async fn fetch_and_place(project: &Project, fetching: Fetching<'_>) -> Result<Option<String>, Refusal> {
    let Fetching { client, at, entry, named_by, edits_gitignore } = fetching;
    let manifest = &entry.manifest;
    let wasm = match &entry.component {
        Some(digest) => Some(client.file(Reference { at, reference: digest }).await.map_err(|failure| match failure {
            FetchFailure::Refused(refusal) => refusal,
            FetchFailure::Mismatch(mismatch) => checksum_refusal(&mismatch, ChecksumAbout { name: &manifest.written(), version: &manifest.version, named_by }),
        })?),
        None => None,
    };
    #[cfg(feature = "wasm")]
    if let (Some(bytes), Runs::Component { capabilities, .. }) = (&wasm, &manifest.runs) {
        crate::role_contract::component_agrees(bytes, crate::role_contract::Declaring { written: &manifest.written(), role: manifest.role, declared: capabilities })?;
    }
    let note = place_module(&project.root, Placing { name: &manifest.written(), manifest_text: entry.manifest_text.as_bytes(), wasm: wasm.as_deref(), edits_gitignore })?;
    // The module is whole by now; a leftover partial folder is only clutter, so failing to sweep it must not fail the add.
    let _ = remove_partials(&project.root);
    Ok(note)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "wasm")]
    use crate::role_contract::{component_agrees, Declaring};
    use crate::installed::{ModuleManifest, SPEAKS_MAJOR};
    use crate::protocol::SPEAKS_MINOR;

    #[cfg(feature = "wasm")]
    fn built_fixture(name: &str) -> Vec<u8> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../packages/module-kit/__test__/fixtures/{name}/{name}.wasm"));
        std::fs::read(&path).unwrap_or_else(|e| panic!("{} is not built: {e}", path.display()))
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn a_component_that_imports_the_handle_is_refused_at_install_when_the_manifest_declares_nothing() {
        let refused = component_agrees(&built_fixture("keeper"), Declaring { written: "@acme/keeper", role: None, declared: &[] }).unwrap_err();
        assert_eq!(refused.code, "MODULE_CAPABILITIES_MISMATCH");
        assert!(refused.message.contains("declares capabilities [] in its package, but its component imports [state]"), "{}", refused.message);
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn a_component_that_imports_nothing_is_refused_at_install_when_the_manifest_declares_state() {
        let refused = component_agrees(&built_fixture("reacher"), Declaring { written: "@acme/reacher", role: None, declared: &[crate::capabilities::Capability::State] }).unwrap_err();
        assert_eq!(refused.code, "MODULE_CAPABILITIES_MISMATCH");
        assert!(refused.message.contains("declares capabilities [state] in its package, but its component imports []"), "{}", refused.message);
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn a_component_that_agrees_with_its_manifest_is_placed_and_bytes_that_are_no_component_are_left_to_the_load() {
        assert!(component_agrees(&built_fixture("keeper"), Declaring { written: "@acme/keeper", role: None, declared: &[crate::capabilities::Capability::State] }).is_ok());
        assert!(component_agrees(&built_fixture("reacher"), Declaring { written: "@acme/reacher", role: None, declared: &[] }).is_ok());
        assert!(component_agrees(b"\0asm airtable component bytes", Declaring { written: "@acme/airtable", role: None, declared: &[crate::capabilities::Capability::State] }).is_ok());
    }

    #[cfg(feature = "wasm")]
    fn hello_fixture() -> Vec<u8> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../module-component/tests/fixture/hello/hello.wasm");
        std::fs::read(&path).unwrap_or_else(|e| panic!("{} is not built (node crates/module-component/tests/fixture/hello/build.mjs): {e}", path.display()))
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn a_module_that_fills_a_role_is_refused_when_its_file_offers_the_adapter_contract() {
        let refused = component_agrees(&hello_fixture(), Declaring { written: "limiter=@lf/postgres", role: Some(crate::core::Slot::Limiter), declared: &[] }).unwrap_err();
        assert_eq!(refused.code, "MODULE_CONTRACT_MISMATCH");
        assert_eq!(
            refused.message,
            "limiter=@lf/postgres says it fills the limiter role, but its file offers the adapter contract (lf:module/adapter@0.1.0). A module that fills a role offers that role's contract instead."
        );
        assert!(component_agrees(&hello_fixture(), Declaring { written: "@lf/postgres", role: None, declared: &[] }).is_ok());
        assert!(component_agrees(b"\0asm not a component", Declaring { written: "limiter=@lf/postgres", role: Some(crate::core::Slot::Limiter), declared: &[] }).is_ok());
    }

    #[cfg(feature = "wasm")]
    fn role_probe() -> Vec<u8> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../module-component/tests/fixture/role-probe/role-probe.wasm");
        std::fs::read(&path).unwrap_or_else(|e| panic!("{} is not built (node crates/module-component/tests/fixture/role-probe/build.mjs): {e}", path.display()))
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn a_limiter_module_agrees_when_its_manifest_says_the_role_its_file_offers_and_the_connection_it_imports() {
        use crate::capabilities::Capability;
        use crate::core::Slot;
        let probe = role_probe();
        assert_eq!(component_agrees(&probe, Declaring { written: "limiter=@lf/probe", role: Some(Slot::Limiter), declared: &[Capability::Connect] }), Ok(()));
        let undeclared = component_agrees(&probe, Declaring { written: "limiter=@lf/probe", role: Some(Slot::Limiter), declared: &[] }).unwrap_err();
        assert_eq!(undeclared.code, "MODULE_CAPABILITIES_MISMATCH");
        assert!(undeclared.message.contains("declares capabilities [] in its package, but its component imports [connect]"), "{}", undeclared.message);
        let other_role = component_agrees(&probe, Declaring { written: "models=@lf/probe", role: Some(Slot::Models), declared: &[Capability::Connect] }).unwrap_err();
        assert_eq!(other_role.code, "MODULE_CONTRACT_MISMATCH");
        assert_eq!(other_role.message, "models=@lf/probe says it fills the models role, but its file offers the limiter role's contract (lf:module/limiter@0.1.0).");
        let no_role = component_agrees(&probe, Declaring { written: "@lf/probe", role: None, declared: &[Capability::Connect] }).unwrap_err();
        assert_eq!(no_role.code, "MODULE_CONTRACT_MISMATCH");
        assert_eq!(
            no_role.message,
            "@lf/probe says it is an adapter or a plugin, but its file offers the limiter role's contract (lf:module/limiter@0.1.0). Its package's lf.role says which role a module fills."
        );
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn an_adapter_that_declares_connect_is_refused_because_only_a_role_module_is_lent_connections() {
        let refused = component_agrees(&hello_fixture(), Declaring { written: "@lf/hello", role: None, declared: &[crate::capabilities::Capability::Connect] }).unwrap_err();
        assert_eq!(refused.code, "MODULE_CAPABILITY_NOT_LENT");
        assert_eq!(refused.message, "@lf/hello declares the capability connect, which listen-fire lends only to a module that fills a role.");
    }

    #[test]
    fn add_asks_only_on_a_terminal_without_yes() {
        assert!(should_ask(true, false));
        assert!(!should_ask(true, true));
        assert!(!should_ask(false, false));
        assert!(!should_ask(false, true));
    }

    #[tokio::test]
    async fn a_node_module_needs_a_terminal_answer_or_yes() {
        let answered = |input: &'static str, terminal: bool, yes: bool| async move { node_consent(&mut Prompter::from_lines(input, terminal), Answering { question: "Add it?", yes, warning_seen: true }).await.unwrap() };
        assert_eq!(answered("y\n", true, false).await, Consent::Given);
        assert_eq!(answered("yes\n", true, false).await, Consent::Given);
        assert_eq!(answered("n\n", true, false).await, Consent::Declined);
        assert_eq!(answered("\n", true, false).await, Consent::Declined, "enter is no");
        assert_eq!(answered("", true, false).await, Consent::Declined, "a terminal closed before the answer is no");
        assert_eq!(answered("y\n", false, false).await, Consent::Unanswerable(Unasked::NoTerminal), "piped input is never an answer to this question");
        assert_eq!(answered("", false, true).await, Consent::Given);
        assert_eq!(answered("n\n", true, true).await, Consent::Given, "--yes is the answer, and nothing is asked");
        let unseen = |input: &'static str, yes: bool| async move { node_consent(&mut Prompter::from_lines(input, true), Answering { question: "Add it?", yes, warning_seen: false }).await.unwrap() };
        assert_eq!(unseen("y\n", false).await, Consent::Unanswerable(Unasked::WarningUnseen), "a yes typed below a question nobody could see is no answer");
        assert_eq!(unseen("", true).await, Consent::Given, "--yes consents wherever the warning goes");
        let refused = not_consented(NotConsented { name: "ocr=@lf/gcp-document-ai", version: "0.13.0", outcome: "Nothing was added.", why: Unasked::NoTerminal });
        assert_eq!(refused.code, "NODE_MODULE_NOT_CONSENTED");
        assert_eq!(
            refused.to_string(),
            "ocr=@lf/gcp-document-ai 0.13.0 is a Node module: listen-fire does not limit what it does on this machine. Nothing was added. Run the command at a terminal and answer, or add --yes. (NODE_MODULE_NOT_CONSENTED)"
        );
        let unseen = not_consented(NotConsented { name: "ocr=@lf/gcp-document-ai", version: "0.13.0", outcome: "Nothing was added.", why: Unasked::WarningUnseen });
        assert_eq!(
            unseen.to_string(),
            "ocr=@lf/gcp-document-ai 0.13.0 is a Node module: listen-fire does not limit what it does on this machine. Nothing was added. Its warning could not be shown: the error stream, where the warning and the question are written, is not a terminal. Run the command with the error stream at the terminal and answer, or add --yes, which consents. (NODE_MODULE_NOT_CONSENTED)"
        );
    }

    fn address() -> Address {
        Address { registry: "ghcr.io".into(), repository: "acme/crm".into() }
    }

    #[test]
    fn no_such_version_says_what_the_registry_does_hold() {
        let tags = |names: &[&str]| names.iter().map(|t| t.to_string()).collect::<Vec<_>>();
        let said = |range, names: &[&str]| no_such_version(Searched { at: &address(), range, tags: &tags(names) }).message;
        assert_eq!(said(None, &["1.0.0-rc.1", "latest", "0.9.0-beta"]), "ghcr.io/acme/crm has no released version yet (its newest is 1.0.0-rc.1). Name a version to add a prerelease.");
        assert_eq!(said(None, &["latest"]), "ghcr.io/acme/crm has no versions.");
        assert_eq!(said(None, &[]), "ghcr.io/acme/crm has no versions.");
        assert_eq!(said(Some("2"), &["1.0.0"]), "ghcr.io/acme/crm has no version matching 2 (its newest is 1.0.0).");
        assert_eq!(said(Some("2"), &[]), "ghcr.io/acme/crm has no version matching 2 (it has no versions).");
    }

    fn entry_refusal(protocol: u64, minor: u64) -> Option<Refusal> {
        let manifest = ModuleManifest::parse(&serde_json::json!({"name": "@acme/crm", "version": "1.0.0", "protocol": protocol, "protocolMinor": minor, "runs": "component"})).unwrap();
        let entry = Entry { digest: format!("sha256:{}", "a".repeat(64)), manifest, manifest_text: String::new(), component: None };
        check_entry(&entry, EntryCheck { at: &address(), name: None, version: "1.0.0" }).err()
    }

    #[test]
    fn a_protocol_this_listen_fire_does_not_speak_says_which_way_to_go() {
        assert_eq!(entry_refusal(SPEAKS_MAJOR, SPEAKS_MINOR), None);
        let older = entry_refusal(1, 4).unwrap();
        assert_eq!(older.code, "MODULE_PROTOCOL_UNSPOKEN");
        assert_eq!(older.message, format!("@acme/crm 1.0.0 needs adapter protocol 1.4. This listen-fire speaks 2.0 to 2.{SPEAKS_MINOR}. Add a later version of @acme/crm."));
        let newer_minor = entry_refusal(SPEAKS_MAJOR, SPEAKS_MINOR + 1).unwrap();
        assert_eq!(
            newer_minor.message,
            format!("@acme/crm 1.0.0 needs adapter protocol 2.{}. This listen-fire speaks 2.0 to 2.{SPEAKS_MINOR}. Upgrade listen-fire, or add an earlier version of @acme/crm.", SPEAKS_MINOR + 1)
        );
        assert!(entry_refusal(3, 0).unwrap().message.ends_with("Upgrade listen-fire, or add an earlier version of @acme/crm."));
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

    /// The one entry of a lock holding `@lf/airtable`, as `install` reads it.
    fn lock_entry() -> Installed {
        let root = std::env::temp_dir().join(format!("lf-install-cmd-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let locked = Locked {
            version: "0.14.1".into(),
            range: crate::module_source::Range::parse("0.14").unwrap(),
            listed: false,
            pin: crate::installed::Pin::Registry(crate::installed::RegistryPin {
                source: Address::parse("ghcr.io/listen-fire/modules/airtable").unwrap(),
                digest: format!("sha256:{}", "a".repeat(64)),
                checksum: Some(format!("sha256:{}", "b".repeat(64))),
                manifest: airtable_manifest(),
            }),
        };
        let mut lock = Lock::default();
        lock.modules.insert("@lf/airtable".into(), locked);
        lock.write(&root).unwrap();
        installed_modules(&root).unwrap().remove(0)
    }

    #[test]
    fn an_entry_holding_another_manifest_is_named_with_the_lock_as_its_subject() {
        let module = lock_entry();
        let mut held = airtable_manifest();
        held["tested"] = true.into();
        let entry = Entry {
            digest: module.locked.registry_pin().digest.clone(),
            manifest: ModuleManifest::parse(&held).unwrap(),
            manifest_text: held.to_string(),
            component: module.locked.registry_pin().checksum.clone(),
        };
        let refused = entry_matches_lock(&module, module.locked.registry_pin(), &entry).unwrap_err();
        assert_eq!(
            refused.to_string(),
            format!(
                "lf.lock cannot be read: lf.lock's manifest for @lf/airtable is not the one ghcr.io/listen-fire/modules/airtable holds at sha256:{}. Restore it from version control, or remove it and add the modules again. (LOCK_UNREADABLE)",
                "a".repeat(64)
            )
        );
        let same = Entry { manifest: ModuleManifest::parse(&airtable_manifest()).unwrap(), manifest_text: airtable_manifest().to_string(), ..entry };
        assert!(entry_matches_lock(&module, module.locked.registry_pin(), &same).is_ok());
    }

    #[test]
    fn only_a_module_added_by_name_from_that_address_refuses_its_address() {
        let entry = |source: &str, listed: bool| Locked {
            version: "1.0.0".into(),
            range: crate::module_source::Range::parse("1").unwrap(),
            listed: listed,
            pin: crate::installed::Pin::Registry(crate::installed::RegistryPin {
                source: Address::parse(source).unwrap(),
                digest: format!("sha256:{}", "a".repeat(64)),
                checksum: Some(format!("sha256:{}", "b".repeat(64))),
                manifest: serde_json::json!({}),
            }),
        };
        let lock = |source: &str, listed: bool| {
            let mut lock = Lock::default();
            lock.modules.insert("@acme/crm".into(), entry(source, listed));
            lock
        };
        let refused = added_by_name(&lock("ghcr.io/acme/crm", true), &address()).expect("refused");
        assert_eq!(refused.code, "MODULE_ADDED_BY_NAME");
        assert_eq!(
            refused.message,
            "@acme/crm was added from the modules list, which checks every version of it. Nothing was added. To take it from its address instead, remove it first: listen-fire remove @acme/crm"
        );
        assert_eq!(added_by_name(&lock("ghcr.io/acme/crm", false), &address()), None);
        assert_eq!(added_by_name(&lock("ghcr.io/acme/other", true), &address()), None);
        assert_eq!(added_by_name(&Lock::default(), &address()), None);
    }

    fn manifest_of(fields: serde_json::Value) -> ModuleManifest {
        ModuleManifest::parse_unvetted(&fields).unwrap()
    }

    fn entry_of(manifest: ModuleManifest) -> Entry {
        Entry { digest: format!("sha256:{}", "a".repeat(64)), manifest, manifest_text: String::new(), component: None }
    }

    #[test]
    fn an_entry_is_compared_with_the_written_form_asked_for() {
        let pg = entry_of(manifest_of(serde_json::json!({"name": "@lf/postgres", "role": "limiter", "version": "1.0.0", "protocol": 2, "runs": "component"})));
        let check = |name| check_entry(&pg, EntryCheck { at: &address(), name: Some(name), version: "1.0.0" });
        assert_eq!(check("limiter=@lf/postgres"), Ok(()));
        let refused = check("@lf/postgres").unwrap_err();
        assert_eq!((refused.code, refused.message.as_str()), ("MODULE_NAME_MISMATCH", "ghcr.io/acme/crm holds limiter=@lf/postgres, not @lf/postgres."));
        let refused = check("store=@lf/postgres").unwrap_err();
        assert_eq!(refused.message, "ghcr.io/acme/crm holds limiter=@lf/postgres, not store=@lf/postgres.");
        let plain = entry_of(manifest_of(serde_json::json!({"name": "@lf/postgres", "version": "1.0.0", "protocol": 2, "runs": "component"})));
        let refused = check_entry(&plain, EntryCheck { at: &address(), name: Some("limiter=@lf/postgres"), version: "1.0.0" }).unwrap_err();
        assert_eq!(refused.message, "ghcr.io/acme/crm holds @lf/postgres, not limiter=@lf/postgres.");
    }

    #[test]
    fn an_entry_under_builtin_is_refused_whichever_way_it_was_asked_for() {
        let builtin = entry_of(manifest_of(serde_json::json!({"name": "@builtin/x", "version": "1.0.0", "protocol": 2, "runs": "component"})));
        for name in [None, Some("@builtin/x")] {
            let refused = check_entry(&builtin, EntryCheck { at: &address(), name, version: "1.0.0" }).unwrap_err();
            assert_eq!(refused.code, "MODULE_NAME_RESERVED", "{name:?}");
        }
    }

    #[test]
    fn a_role_module_is_told_to_be_unrunnable_and_has_the_role_in_what_a_person_reads() {
        let pg = entry_of(manifest_of(serde_json::json!({"name": "@lf/postgres", "role": "limiter", "version": "1.0.0", "protocol": 2, "runs": "component"})));
        let lines = reach_lines(&pg, &Found::Given(address()), &address());
        assert_eq!(lines[0], "limiter=@lf/postgres 1.0.0, from ghcr.io/acme/crm");
        assert_eq!(lines[1], "It fills the limiter role.");
        let plain = entry_of(manifest_of(serde_json::json!({"name": "@lf/postgres", "version": "1.0.0", "protocol": 2, "runs": "component"})));
        assert_eq!(reach_lines(&plain, &Found::Given(address()), &address())[0], "@lf/postgres 1.0.0, from ghcr.io/acme/crm");
        assert!(!reach_lines(&plain, &Found::Given(address()), &address()).iter().any(|text| text.contains("fills the")));
    }

    #[test]
    fn add_shows_the_credential_field_whose_address_a_module_may_reach() {
        let named = entry_of(manifest_of(serde_json::json!({"name": "@acme/mcp", "version": "1.0.0", "protocol": 2, "runs": "component", "addressField": "url"})));
        let lines = reach_lines(&named, &Found::Given(address()), &address());
        assert_eq!(
            lines[3..],
            [
                "It may send requests to no host of its own.".to_string(),
                "It may also send requests to the address you give in its credential field \"url\", over that address's own scheme and port, in the calls made with that credential, and to an address you give at listen-fire connect --base-url.".to_string()
            ]
        );
        let none = entry_of(manifest_of(serde_json::json!({"name": "@acme/mcp", "version": "1.0.0", "protocol": 2, "runs": "component"})));
        assert_eq!(reach_lines(&none, &Found::Given(address()), &address()).last().unwrap(), "It may also send requests to an address you give at listen-fire connect --base-url.");
    }

    #[test]
    fn a_listed_module_reaches_any_host_only_when_its_entry_holds_the_same_sentence() {
        let why = "Its files are on hosts its documentation does not name.";
        let manifest = |extra: serde_json::Value| {
            let mut raw = serde_json::json!({"name": "@acme/crm", "version": "1.0.0", "protocol": 2, "runs": "component", "reaches": ["api.crm.example"]});
            raw.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            manifest_of(raw)
        };
        let listing = |reaches_any_host: Option<&str>| Listing {
            name: "@acme/crm".into(),
            hosts: vec!["api.crm.example".into()],
            reaches_any_host: reaches_any_host.map(str::to_string),
            holds_key: None,
            component: Some(crate::modules_list::Published { address: address(), versions: vec![] }),
            node: None,
        };
        let check = |manifest: &ModuleManifest, listing: &Listing| host_check(manifest, HostCheck { listing, purpose: Purpose::Adding });
        let any = manifest(serde_json::json!({"reachesAnyHost": why}));
        assert_eq!(check(&any, &listing(Some(why))), Ok(()));
        for entry in [None, Some("Another sentence.")] {
            let refused = check(&any, &listing(entry)).unwrap_err();
            assert_eq!(
                (refused.code, refused.message.as_str()),
                ("MODULE_HOST_NOT_LISTED", "@acme/crm 1.0.0 may send requests to any host, and its entry in the modules list does not allow that. Nothing was added. Add a version that fits, or ask the module's author to get the entry changed."),
                "{entry:?}"
            );
        }
        assert_eq!(check(&manifest(serde_json::json!({})), &listing(Some(why))), Ok(()), "the entry's field alone allows nothing more");
        let named_elsewhere = manifest(serde_json::json!({"reachesAnyHost": why, "reaches": ["api.crm.example", "other.example"]}));
        assert_eq!(check(&named_elsewhere, &listing(Some(why))).unwrap_err().code, "MODULE_HOST_NOT_LISTED", "a host it names is still held to the entry's hosts");
        let lines = reach_lines(&entry_of(any), &Found::Given(address()), &address());
        assert_eq!(lines[3..6], [format!("It may send requests to any host. The module says why: \"{why}\""), "It names: api.crm.example".to_string(), "It may also send requests to an address you give at listen-fire connect --base-url.".to_string()]);
    }

    #[test]
    fn a_module_that_declares_connect_says_it_may_open_connections_before_it_is_added() {
        const CONNECTIONS: &str = "It may open connections, only to addresses you give it in its settings.";
        let connects = entry_of(manifest_of(
            serde_json::json!({"name": "@lf/postgres", "role": "limiter", "version": "1.0.0", "protocol": 2, "runs": "component", "capabilities": ["connect"]}),
        ));
        let lines = reach_lines(&connects, &Found::Given(address()), &address());
        assert_eq!(lines[1], "It fills the limiter role.");
        assert_eq!(lines.iter().filter(|text| text.as_str() == CONNECTIONS).count(), 1, "{lines:#?}");
        let quiet = entry_of(manifest_of(serde_json::json!({"name": "@lf/postgres", "role": "limiter", "version": "1.0.0", "protocol": 2, "runs": "component"})));
        assert!(!reach_lines(&quiet, &Found::Given(address()), &address()).iter().any(|text| text == CONNECTIONS));
    }

    #[test]
    fn a_module_that_declares_models_says_it_may_ask_the_models_role_before_it_is_added() {
        let asks = entry_of(manifest_of(serde_json::json!({"name": "@acme/asker", "kind": "plugin", "version": "1.0.0", "protocol": 2, "runs": "component", "capabilities": ["models"]})));
        let lines = reach_lines(&asks, &Found::Given(address()), &address());
        assert_eq!(lines.iter().filter(|text| text.as_str() == MODELS_LINE).count(), 1, "{lines:#?}");
        let quiet = entry_of(manifest_of(serde_json::json!({"name": "@acme/asker", "kind": "plugin", "version": "1.0.0", "protocol": 2, "runs": "component"})));
        assert!(!reach_lines(&quiet, &Found::Given(address()), &address()).iter().any(|text| text == MODELS_LINE));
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

    #[test]
    fn a_lock_entry_that_changes_from_node_to_component_replaces_the_folder() {
        let node = Locked {
            version: "1.0.0".into(),
            range: Range::parse("1").unwrap(),
            listed: true,
            pin: Pin::Node(NodePin {
                package: "@lf-test/doc-module".into(),
                start: "lf-external.yaml".into(),
                integrity: crate::node_module::tests::integrity(1),
                engines: crate::node_module::Engines::parse(">=24").unwrap(),
            }),
        };
        let manifest = serde_json::json!({"name": "@acme/doc", "version": "2.0.0", "protocol": 2, "runs": "component"});
        let component = |listed: bool| Locked {
            version: "2.0.0".into(),
            range: Range::parse("2").unwrap(),
            listed,
            pin: Pin::Registry(RegistryPin { source: address(), digest: format!("sha256:{}", "a".repeat(64)), checksum: Some(format!("sha256:{}", "b".repeat(64))), manifest: manifest.clone() }),
        };
        // One list entry may change its kind between versions; a module from an address may not take a listed Node module's place.
        assert_eq!(pinned_elsewhere("@acme/doc", &node, &component(true)), None);
        assert_eq!(pinned_elsewhere("@acme/doc", &component(true), &node), None);
        let refused = pinned_elsewhere("@acme/doc", &node, &component(false)).unwrap();
        assert_eq!(refused.code, "MODULE_SOURCE_DIFFERS");
        assert_eq!(refused.message, "@acme/doc is already pinned as the npm package @lf-test/doc-module, and ghcr.io/acme/crm holds a module of the same name. To replace it, run listen-fire remove @acme/doc first.");
        let root = std::env::temp_dir().join(format!("lf-kind-change-{}", uuid::Uuid::new_v4()));
        let folder = root.join("lf-modules/@acme/doc");
        std::fs::create_dir_all(folder.join("node_modules/@lf-test/doc-module")).unwrap();
        std::fs::write(folder.join("package-lock.json"), b"{}").unwrap();
        std::fs::write(folder.join("node_modules/@lf-test/doc-module/index.js"), b"").unwrap();
        let mut lock = Lock::default();
        lock.modules.insert("@acme/doc".into(), node);
        lock.write(&root).unwrap();
        place_module(&root, Placing { name: "@acme/doc", manifest_text: manifest.to_string().as_bytes(), wasm: Some(b"\0asm"), edits_gitignore: false }).unwrap();
        lock.modules.insert("@acme/doc".into(), component(true));
        lock.write(&root).unwrap();
        let mut held: Vec<String> = std::fs::read_dir(&folder).unwrap().map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned()).collect();
        held.sort();
        assert_eq!(held, ["lf-module.json", "module.wasm"], "the folder never holds both kinds");
        let written = std::fs::read_to_string(root.join(LOCK_FILE)).unwrap();
        assert!(!written.contains("\"node\"") && written.contains("\"digest\""), "the lock entry is written whole: {written}");
        assert_eq!(Lock::read(&root).unwrap().unwrap().modules["@acme/doc"], component(true));
    }
}
