//! What `listen-fire modules show` prints of what a module IS, as the modules list states it and as `lf.lock` and the
//! installed folder show it: its kind, what it installs, its size, where it was built, what it reaches and what
//! listen-fire does not limit. Before it is installed the entry comes from the list (read over the network, nothing
//! installed); after, from `lf.lock` and the folder, with no network and no npm.
//!
//! A fact is printed only from the place it is read from: a folder that is not the one `lf.lock` pins shows no fact
//! read from it, and the list's source, revision and key sentence, which `lf.lock` does not record, are not guessed.

use crate::installed::{installed_modules, shown, Reaching, MODULES_DIR};
use crate::json::Js;
use crate::module_name::ModuleName;
use crate::modules_list::{list_base, listing, Listing, Newest, NodeListing, NodeVersion, Purpose, Reading};
use crate::node_install::{fetched_packages, on_disk, read_placed, warning_lines, Declared, Hosts, Machine, NodeInstall, Package, Placed, PlacedAt, Warning, DOES_NOT_LIMIT};
use crate::node_module::NodePin;
use crate::obj;
use crate::project::Project;

/// What `modules show` was asked for besides the module.
#[derive(Debug, Clone, Copy, Default)]
pub struct Flags {
    pub json: bool,
    /// `--packages`: list every package of a Node module.
    pub packages: bool,
}

/// What the list answered for a module no project folder holds.
pub enum Found {
    Shown(String),
    /// The list has no entry by that name.
    NotListed,
    /// The list could not be read: why.
    Unreachable(String),
}

/// A module `lf.lock` pins as a Node module, shown from the lock and its folder: None for any other module.
pub fn locked_node(project: &Project, reference: &str, flags: Flags) -> Result<Option<String>, String> {
    let Ok(name) = ModuleName::parse(reference) else { return Ok(None) };
    let Some(held) = installed_modules(&project.root)?.into_iter().find(|held| held.module == name) else { return Ok(None) };
    let crate::installed::Pin::Node(pin) = &held.locked.pin else { return Ok(None) };
    let version = held.locked.version.clone();
    let written = held.module.written();
    // A folder is read only once a start would take it for the one this machine installed.
    let placed = match crate::node_start::installed_here(&held, pin) {
        Err(refusal) => Err(Unplaced::Refused { code: refusal.code, message: refusal.message }),
        Ok(()) => read_placed(PlacedAt { name: &written, dir: &held.dir, pin, version: &version }).map_err(Unplaced::Unreadable),
    };
    let view = View::Locked { name: written, version, pin: pin.clone(), placed };
    Ok(Some(view.shown(flags, None)))
}

/// The entry the modules list holds for a name no project folder holds, shown as the list states it.
pub async fn from_list(project: &Project, reference: &str, flags: Flags) -> Result<Found, String> {
    let Ok(name) = ModuleName::parse(reference) else { return Ok(Found::NotListed) };
    let base = list_base()?;
    let entry = match listing(Reading { name: &name, base: &base, purpose: Purpose::Showing }).await {
        Ok(entry) => entry,
        Err(refusal) if refusal.code == "MODULE_NOT_LISTED" => return Ok(Found::NotListed),
        Err(refusal) if refusal.code == "MODULES_LIST_UNREACHABLE" => return Ok(Found::Unreachable(refusal.message)),
        Err(refusal) => return Err(refusal.into()),
    };
    let Some(newest) = entry.newest(None) else { return Err(entry.no_version_fits(None, Purpose::Showing).into()) };
    match newest {
        Newest::Node { block, node } => {
            let packages = match flags.packages {
                true => Some(packages_of(project, &entry, block, node)?),
                false => None,
            };
            Ok(Found::Shown(View::Listed { listing: entry.clone(), node: node.clone(), block: block.clone() }.shown(flags, packages)))
        }
        Newest::Component { at, listed } => {
            if flags.packages {
                return Err(not_node(&entry.name, &listed.version.to_string()));
            }
            let reaching = Reaching { hosts: &entry.hosts, any_host: entry.reaches_any_host.as_deref() };
            let version = listed.version.to_string();
            let text = match flags.json {
                true => Js::Obj(obj! {
                    "module" => Js::str(&entry.name),
                    "kind" => Js::str("WebAssembly component"),
                    "runs" => Js::str("component"),
                    "from" => Js::str("the modules list"),
                    "version" => Js::str(&version),
                    "installed" => Js::Bool(false),
                    "installedAs" => Js::Null,
                    "address" => Js::str(at.to_string()),
                    "checksum" => Js::str(&listed.checksum),
                    "reaches" => Js::strings(&entry.hosts),
                    "anyHost" => Js::Bool(entry.reaches_any_host.is_some()),
                    "reachesAnyHost" => entry.reaches_any_host.as_deref().map_or(Js::Null, Js::str),
                })
                .to_json(),
                false => [
                    component_sentence(&entry.name, &version, reaching),
                    format!("  published at {at}, checksum {} (as the modules list records it)", listed.checksum),
                    format!("not installed here: listen-fire add {}", entry.name),
                ]
                .join("\n"),
            };
            Ok(Found::Shown(text))
        }
    }
}

/// `--packages` of something that is not a Node module.
pub fn not_node(name: &str, version: &str) -> String {
    format!("--packages lists the packages of a Node module. {name} {version} is a WebAssembly component, which installs none.")
}

/// What the host does for a component: it lends the hosts the component declares, or any host when the component says
/// why it cannot name them, in the author's words, quoted.
pub(crate) fn component_sentence(name: &str, version: &str, reaching: Reaching<'_>) -> String {
    let own = format!("{name} {version} is a WebAssembly component. listen-fire runs it inside its own process and");
    match reaching.any_host {
        None => format!("{own}\nsends its web requests only to the hosts it declares ({}).", crate::installed::reaches_text(reaching)),
        Some(why) => {
            let names = match reaching.hosts {
                [] => String::new(),
                hosts => format!(" It also names: {}.", hosts.join(", ")),
            };
            format!("{own}\nlets it send web requests to any host. Its author says why: {}{names}", crate::installed::quoted_reason(why))
        }
    }
}

/// The packages the listed version's file pins, fetched by the person's own npm and installed nowhere.
fn packages_of(project: &Project, entry: &Listing, block: &NodeListing, node: &NodeVersion) -> Result<Vec<Package>, String> {
    let version = node.version.to_string();
    let pin = NodePin { package: block.package.clone(), start: block.start.clone(), integrity: node.integrity.clone(), engines: node.engines.clone() };
    let hosts = match entry.reaches_any_host {
        Some(_) => Hosts::Any,
        None => Hosts::Named(&entry.hosts),
    };
    let install = NodeInstall { root: &project.root, name: &entry.name, version: &version, pin: &pin, outcome: "Nothing was installed or changed.", edits_gitignore: false, hosts, listed: node };
    fetched_packages(&install).map_err(String::from)
}

/// A Node module, from the list's entry or from the lock and the folder it pins.
enum View {
    Listed { listing: Listing, node: NodeVersion, block: NodeListing },
    Locked { name: String, version: String, pin: NodePin, placed: Result<Placed, Unplaced> },
}

/// Why no fact is read from a locked module's folder.
enum Unplaced {
    /// A start would refuse it: the start's own refusal.
    Refused { code: &'static str, message: String },
    /// A start would take it for this machine's install, and npm's record in it is not the locked package's.
    Unreadable(String),
}

impl Unplaced {
    fn problem(&self) -> String {
        match self {
            Unplaced::Refused { code, message } => format!("{code}: {message}"),
            Unplaced::Unreadable(why) => why.clone(),
        }
    }
}

impl View {
    fn shown(&self, flags: Flags, packages: Option<Vec<Package>>) -> String {
        // The folder's packages are read whether or not they were asked for; they are printed only when asked.
        let packages = match (&self, packages) {
            (_, Some(listed)) => Some(listed),
            (View::Locked { placed: Ok(placed), .. }, None) => Some(placed.packages.clone()),
            _ => None,
        }
        .filter(|_| flags.packages);
        if flags.json {
            self.to_json(packages.as_deref())
        } else {
            self.to_text(packages.as_deref())
        }
    }

    fn to_text(&self, packages: Option<&[Package]>) -> String {
        let machine = Machine::here();
        let mut lines = match self {
            View::Listed { listing, node, block } => {
                let mut lines = warning_lines(&Warning { name: &listing.name, listing, node }, &machine);
                lines.push(format!("npm package: {}@{}, checksum {} (as the modules list records it)", block.package, node.version, node.integrity));
                lines.push(format!("not installed here: listen-fire add {}", listing.name));
                lines
            }
            View::Locked { name, version, pin, placed } => {
                let here = machine.node.as_ref().map_or("this machine has no node on its path".to_string(), |version| format!("this machine has v{version}"));
                let kind = format!("{name} {version} is a Node module, not a WebAssembly component.");
                let mut lines = match placed {
                    Ok(_) => vec![format!("{kind} Installed here: {MODULES_DIR}/{name}.")],
                    Err(Unplaced::Unreadable(why)) => vec![format!("{kind} Not installed in this folder: {why}. listen-fire install installs it, and shows what it may do before it asks.")],
                    Err(Unplaced::Refused { code, message }) => vec![format!("{kind} Not installed on this machine."), format!("  A start of it would be refused ({code}): {message}")],
                };
                lines.push(format!("  npm package: {}@{version}, checksum {} (lf.lock)", pin.package, pin.integrity));
                if let Ok(placed) = placed {
                    let count = placed.packages.len() as u64;
                    let record = format!("{MODULES_DIR}/{name}/node_modules/.package-lock.json");
                    let pinned = placed.pinned;
                    let against = match count.cmp(&pinned) {
                        std::cmp::Ordering::Equal => String::new(),
                        std::cmp::Ordering::Less => format!(" Its shrinkwrap pins {pinned}, the number the modules list gave: npm leaves out the packages that are not for this system."),
                        std::cmp::Ordering::Greater => format!(" Its shrinkwrap pins {pinned}, the number the modules list gave: the folder holds more than that."),
                    };
                    lines.push(format!(
                        "  Installed here: {count} package{} (the module included), {} on disk, counted from npm's record of what it placed, {record}.{against}",
                        if count == 1 { "" } else { "s" },
                        on_disk(placed.installed_bytes)
                    ));
                }
                lines.push(format!("  It runs as a program of its own, on node {} ({here}).", pin.engines.text()));
                lines.extend(DOES_NOT_LIMIT.iter().map(|line| format!("  {line}")));
                if let Ok(placed) = placed {
                    lines.push(match &placed.reaches {
                        Declared::Any => "  Its package says it may reach any host. listen-fire does not hold it to that.".to_string(),
                        Declared::Named(hosts) if hosts.is_empty() => "  Its package says it reaches no host. listen-fire does not hold it to that.".to_string(),
                        Declared::Named(hosts) => format!("  Its package says it reaches these hosts: {}. listen-fire does not hold it to that.", hosts.iter().map(|host| shown(host)).collect::<Vec<_>>().join(", ")),
                    });
                    lines.push(match placed.install_scripts.as_slice() {
                        [] => "  npm ran none of the packages' install scripts. Its shrinkwrap says: none declares one.".to_string(),
                        scripts => format!(
                            "  npm ran none of the packages' install scripts. Its shrinkwrap says: {} one: {}.",
                            if scripts.len() == 1 { "1 of them declares".to_string() } else { format!("{} of them declare", scripts.len()) },
                            scripts.iter().map(|script| shown(script)).collect::<Vec<_>>().join(", ")
                        ),
                    });
                }
                lines.push("  The modules list states its source, its revision and any key it holds; lf.lock does not record them.".to_string());
                if placed.is_ok() {
                    lines.push(format!("  listen-fire modules show {name} --packages lists every package."));
                }
                lines
            }
        };
        if let Some(packages) = packages {
            lines.push(String::new());
            lines.push(format!("packages ({}, the module included):", packages.len()));
            lines.extend(packages.iter().map(|package| format!("  {}@{}", shown(&package.name), shown(&package.version))));
        }
        lines.join("\n")
    }

    fn to_json(&self, packages: Option<&[Package]>) -> String {
        let strings = |items: &[String]| Js::strings(items);
        let mut facts = match self {
            View::Listed { listing, node, block } => obj! {
                "module" => Js::str(&listing.name),
                "kind" => Js::str("node module"),
                "runs" => Js::str("node"),
                "from" => Js::str("the modules list"),
                "version" => Js::str(node.version.to_string()),
                "installed" => Js::Bool(false),
                "installedAs" => Js::Null,
                "package" => Js::str(&block.package),
                "start" => Js::str(&block.start),
                "integrity" => Js::str(&node.integrity),
                "engines" => Js::str(node.engines.text()),
                "packages" => number(node.packages),
                "installedBytes" => number(node.installed_bytes),
                "installScripts" => strings(&node.install_scripts),
                "source" => Js::str(&node.source),
                "revision" => Js::str(&node.revision),
                "reaches" => strings(&listing.hosts),
                "anyHost" => Js::Bool(listing.reaches_any_host.is_some()),
                "reachesAnyHost" => listing.reaches_any_host.as_deref().map_or(Js::Null, Js::str),
                "holdsKey" => listing.holds_key.as_deref().map_or(Js::Null, Js::str),
                "problem" => Js::Null,
            },
            View::Locked { name, version, pin, placed } => {
                let read = placed.as_ref().ok();
                obj! {
                    "module" => Js::str(name),
                    "kind" => Js::str("node module"),
                    "runs" => Js::str("node"),
                    "from" => Js::str("lf.lock and the installed folder"),
                    "version" => Js::str(version),
                    "installed" => Js::Bool(read.is_some()),
                    "installedAs" => read.map_or(Js::Null, |_| Js::str(name)),
                    "package" => Js::str(&pin.package),
                    "start" => Js::str(&pin.start),
                    "integrity" => Js::str(&pin.integrity),
                    "engines" => Js::str(pin.engines.text()),
                    "packages" => read.map_or(Js::Null, |placed| number(placed.packages.len() as u64)),
                    "pinnedPackages" => read.map_or(Js::Null, |placed| number(placed.pinned)),
                    "installedBytes" => read.map_or(Js::Null, |placed| number(placed.installed_bytes)),
                    "installScripts" => read.map_or(Js::Null, |placed| strings(&placed.install_scripts)),
                    "source" => Js::Null,
                    "revision" => Js::Null,
                    "reaches" => match read.map(|placed| &placed.reaches) {
                        Some(Declared::Named(hosts)) => strings(hosts),
                        _ => Js::Null,
                    },
                    "anyHost" => read.map_or(Js::Null, |placed| Js::Bool(placed.reaches == Declared::Any)),
                    "reachesAnyHost" => Js::Null,
                    "holdsKey" => Js::Null,
                    "problem" => placed.as_ref().err().map_or(Js::Null, |why| Js::str(why.problem())),
                }
            }
        };
        facts.insert("doesNotLimit".into(), Js::Arr(DOES_NOT_LIMIT.iter().map(|line| Js::str(*line)).collect()));
        if let Some(packages) = packages {
            facts.insert("packageList".into(), Js::Arr(packages.iter().map(|package| Js::Obj(obj! { "name" => Js::str(&package.name), "version" => Js::str(&package.version) })).collect()));
        }
        Js::Obj(facts).to_json()
    }
}

fn number(n: u64) -> Js {
    Js::Num(n.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_component_is_said_to_run_inside_listen_fire_and_reach_only_the_hosts_it_declares() {
        let hosts = vec!["api.example".to_string(), "cdn.example".to_string()];
        assert_eq!(
            component_sentence("@acme/weather", "1.2.0", Reaching { hosts: &hosts, any_host: None }),
            "@acme/weather 1.2.0 is a WebAssembly component. listen-fire runs it inside its own process and\nsends its web requests only to the hosts it declares (api.example, cdn.example)."
        );
        assert!(component_sentence("@acme/weather", "1.2.0", Reaching { hosts: &[], any_host: None }).ends_with("declares (nothing)."));
        assert_eq!(
            component_sentence("@acme/relay", "1.0.0", Reaching { hosts: &[], any_host: Some("It calls \"any\" address.") }),
            "@acme/relay 1.0.0 is a WebAssembly component. listen-fire runs it inside its own process and\nlets it send web requests to any host. Its author says why: \"It calls \\\"any\\\" address.\""
        );
    }

    #[test]
    fn a_component_is_not_told_it_has_packages() {
        assert_eq!(not_node("@acme/weather", "1.2.0"), "--packages lists the packages of a Node module. @acme/weather 1.2.0 is a WebAssembly component, which installs none.");
    }
}
