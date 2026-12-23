//! The project's pinned modules, as data: a module's manifest and `lf.lock`
//! (docs/contracts/module-lock.md). Nothing here fetches or starts a module.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::capabilities::{declared_names, Capability};
use crate::core::Slot;
use crate::module_name::{is_scope_folder, ModuleName};
use crate::http_out::hex;
use crate::module_source::{is_digest, Address, Range};
use crate::node_module::{is_install_entry, is_integrity, is_package_name, Engines, NodePin};
use crate::protocol::SPEAKS_MINOR;

pub const LOCK_FILE: &str = "lf.lock";
pub const LOCK_PARTIAL_FILE: &str = "lf.lock.partial";
pub const MODULES_DIR: &str = "lf-modules";
pub const MANIFEST_FILE: &str = "lf-module.json";
pub const COMPONENT_FILE: &str = "module.wasm";
/// What a writer writes. A reader also reads format 1, which holds no key in the written role form.
pub const LOCK_VERSION: u64 = 2;
/// The adapter protocol's major this program speaks; a module needing another is refused before its file is fetched.
pub const SPEAKS_MAJOR: u64 = 2;

/// A refusal with the stable name tests and `check` match on.
#[derive(Debug, Clone, PartialEq)]
pub struct Refusal {
    pub code: &'static str,
    pub message: String,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.message, self.code)
    }
}

/// Text someone else chose, as it is safe to print: control characters, line and paragraph
/// separators, bidirectional controls and characters that print as nothing are escaped, so it
/// cannot forge or hide a line of output. Nothing is cut: a sentence of listen-fire's own that
/// embeds such text must reach its end. A superset of what `shown` escapes: the characters the
/// module-lock contract's escape rule leaves as written are escaped here too.
pub fn escaped(text: &str) -> String {
    escape_where(text, |c| escaped_by_the_contract(c) || prints_as_nothing(c))
}

fn escape_where(text: &str, hidden: impl Fn(char) -> bool) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if hidden(c) {
            out.push_str(&format!("\\u{{{:x}}}", c as u32));
        } else {
            out.push(c);
        }
    }
    out
}

/// The characters the module-lock contract's escape rule writes as `\u{..}`; the runtime keeps its own copy of it.
fn escaped_by_the_contract(c: char) -> bool {
    c.is_control() || matches!(c, '\u{061C}' | '\u{200B}'..='\u{200F}' | '\u{2028}' | '\u{2029}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}')
}

/// Characters the contract leaves as written that still take no place on a line or draw nothing:
/// the soft hyphen, fillers, variation selectors and tags.
fn prints_as_nothing(c: char) -> bool {
    matches!(
        c,
        '\u{AD}'
            | '\u{34F}'
            | '\u{115F}'..='\u{1160}'
            | '\u{17B4}'..='\u{17B5}'
            | '\u{180E}'
            | '\u{206A}'..='\u{206F}'
            | '\u{3164}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{FFA0}'
            | '\u{E0000}'..='\u{E007F}'
    )
}

/// Text a registry chose, escaped as the module-lock contract says. Cut at 120 characters because a refusal names a value, not the whole of it.
pub fn shown(text: &str) -> String {
    shown_up_to(text, 120)
}

/// `shown`, cut at `most` characters instead.
pub fn shown_up_to(text: &str, most: usize) -> String {
    let mut rest = text.chars();
    let kept: String = rest.by_ref().take(most).collect();
    let mut out = escape_where(&kept, escaped_by_the_contract);
    if rest.next().is_some() {
        out.push('…');
    }
    out
}

impl From<Refusal> for String {
    fn from(r: Refusal) -> String {
        r.to_string()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModuleManifest {
    pub name: String,
    /// Absent for an adapter or a plugin.
    pub role: Option<Slot>,
    pub version: String,
    pub protocol: Option<u64>,
    pub protocol_minor: u64,
    pub runs: Runs,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Runs {
    /// `reaches_any_host`: the module's sentence of why it cannot name the hosts it reaches; when
    /// present, its requests may go to any host over HTTPS on the default port. `address_field`: the
    /// credential field whose address (its scheme, host and port) its user lends it (`addressField`).
    Component { reaches: Vec<String>, reaches_any_host: Option<String>, address_field: Option<String>, capabilities: Vec<Capability> },
    Remote { url: String, reaches: Vec<String> },
    Mcp { url: String },
}

fn string_field(raw: &Map<String, Value>, key: &str) -> Result<String, String> {
    match raw.get(key) {
        Some(Value::String(s)) => Ok(s.clone()),
        Some(_) => Err(format!("the manifest's \"{key}\" must be a string")),
        None => Err(format!("the manifest has no \"{key}\"")),
    }
}

/// The one form a request is matched against (`Reaches::allow` in module-component compares the
/// request's host to each item whole): a plain DNS name. Also what keeps an entry from putting
/// anything else in the line `add` prints before the question.
pub(crate) fn is_host_name(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 253
        && text.split('.').all(|label| {
            !label.is_empty() && label.len() <= 63 && !label.starts_with('-') && !label.ends_with('-') && label.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
}

fn reaches_field(raw: &Map<String, Value>) -> Result<Vec<String>, String> {
    match raw.get("reaches") {
        None => Ok(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| match item {
                Value::String(s) if is_host_name(s) => Ok(s.clone()),
                Value::String(s) => Err(format!("the manifest's \"reaches\" lists \"{}\", which is not a host name (lower case letters, digits, \"-\", dots)", shown(s))),
                _ => Err("the manifest's \"reaches\" must list host names".to_string()),
            })
            .collect(),
        Some(_) => Err("the manifest's \"reaches\" must be a list of host names".to_string()),
    }
}

/// The most characters (Unicode scalar values, as Rust's `chars` and JavaScript's `[...text]` count
/// them) of `reachesAnyHost`: one sentence, which `add` prints whole before its question. Not an
/// operator's number: it is the package format's, the same in every reader and in the modules list.
pub(crate) const REACHES_ANY_HOST_MOST_CHARACTERS: usize = 300;

/// Why a package's or a manifest's `reachesAnyHost` is refused: anything but text of 1 to
/// `REACHES_ANY_HOST_MOST_CHARACTERS` characters, `true` and `false` included.
pub(crate) const REACHES_ANY_HOST_NOT_A_SENTENCE: &str = "lf.reachesAnyHost must be a sentence that says why this module cannot name its hosts";

/// White space as every reader counts it: what Rust trims plus the byte order mark, which JavaScript
/// trims and Rust does not (JavaScript leaves the next-line mark, which Rust trims; the union is refused).
fn is_blank(c: char) -> bool {
    c.is_whitespace() || c == '\u{FEFF}'
}

/// The one rule for `reachesAnyHost`, in every reader: `text` is the field's value when it is text,
/// None when it is any other value. Its absence is the caller's: absent means the module names every
/// host it reaches. Text that is only white space says nothing, so it is refused as the empty text is.
pub(crate) fn reaches_any_host_sentence(text: Option<&str>) -> Result<String, String> {
    match text {
        Some(text) if (1..=REACHES_ANY_HOST_MOST_CHARACTERS).contains(&text.chars().count()) && !text.chars().all(is_blank) => Ok(text.to_owned()),
        _ => Err(REACHES_ANY_HOST_NOT_A_SENTENCE.to_owned()),
    }
}

/// What a module's package says it reaches: the hosts it names, and its sentence of why it cannot
/// name them all, when it says so.
pub(crate) struct Reaching<'a> {
    pub hosts: &'a [String],
    pub any_host: Option<&'a str>,
}

/// A module's reason for reaching any host, in quotation marks as its author's, whole up to the length the list and the package may give it.
pub(crate) fn quoted_reason(why: &str) -> String {
    quoted_up_to(why, REACHES_ANY_HOST_MOST_CHARACTERS)
}

/// Text the list entry's author wrote, inside quotation marks: a `"` or backslash in it escaped, then what `shown`
/// escapes, so it cannot end the quotation early or pass for a line of listen-fire's own.
pub(crate) fn quoted(text: &str) -> String {
    quoted_up_to(text, 120)
}

/// `quoted`, cut at `most` characters instead.
pub(crate) fn quoted_up_to(text: &str, most: usize) -> String {
    // The escapes this adds to a quote or backslash are not the author's characters, so they do not count towards the cut.
    let added = text.chars().filter(|c| matches!(c, '"' | '\\')).count();
    format!("\"{}\"", shown_up_to(&text.replace('\\', "\\\\").replace('"', "\\\""), most + added))
}

/// What the host does for a component: it lends the hosts the component declares, or any host when the component says
/// why it cannot name them, in the author's words, quoted.
pub(crate) fn component_sentence(name: &str, version: &str, reaching: Reaching<'_>) -> String {
    let own = format!("{name} {version} is a WebAssembly component. listen-fire runs it inside its own process and");
    match reaching.any_host {
        None => format!("{own}\nsends its web requests only to the hosts it declares ({}).", reaches_text(reaching)),
        Some(why) => {
            let names = match reaching.hosts {
                [] => String::new(),
                hosts => format!(" It also names: {}.", hosts.join(", ")),
            };
            format!("{own}\nlets it send web requests to any host. Its author says why: {}{names}", quoted_reason(why))
        }
    }
}

/// What a person reads of the hosts a module may reach before it is added or published. The
/// module's sentence is escaped, not cut: the readers hold it to `REACHES_ANY_HOST_MOST_CHARACTERS`.
pub(crate) fn request_lines(reaching: Reaching<'_>) -> Vec<String> {
    let Reaching { hosts, any_host } = reaching;
    match (any_host, hosts) {
        (None, []) => vec!["It may send requests to no host of its own.".to_string()],
        (None, hosts) => vec![format!("It may send requests to: {}", hosts.join(", "))],
        (Some(why), []) => vec![format!("It may send requests to any host. The module says why: {}", quoted_reason(why))],
        (Some(why), hosts) => vec![format!("It may send requests to any host. The module says why: {}", quoted_reason(why)), format!("It names: {}", hosts.join(", "))],
    }
}

/// What `listen-fire modules` says a module reaches, after "reaches: ".
pub(crate) fn reaches_text(reaching: Reaching<'_>) -> String {
    let Reaching { hosts, any_host } = reaching;
    match (any_host, hosts) {
        (None, []) => "nothing".to_string(),
        (None, hosts) => hosts.join(", "),
        (Some(why), []) => format!("any host ({})", quoted_reason(why)),
        (Some(why), hosts) => format!("any host ({}); names {}", quoted_reason(why), hosts.join(", ")),
    }
}

/// Why a package's or a manifest's `addressField` is refused when it is not a field name at all.
pub(crate) const ADDRESS_FIELD_NOT_A_NAME: &str = "lf.addressField must be the name of one of the module's credential fields: letters, digits and _";

/// The one rule for `addressField`, in every reader: `text` is the field's value when it is text, None
/// when it is any other value. A field the host reads as its own is refused, so that what a person
/// types there cannot also move a token or a host setting.
pub(crate) fn address_field_name(text: Option<&str>) -> Result<String, String> {
    let Some(name) = text.filter(|name| !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')) else {
        return Err(ADDRESS_FIELD_NOT_A_NAME.to_owned());
    };
    if crate::oauth2::is_read_by_the_host(name) {
        return Err(format!("lf.addressField must name a credential field of the module's own, not \"{name}\", which listen-fire reads"));
    }
    Ok(name.to_owned())
}

/// Why a module that fills a role is refused an `addressField`: its address is its install's.
pub(crate) const ADDRESS_FIELD_OF_A_ROLE: &str = "lf.addressField names an adapter's credential field; a module that fills a role is lent the address given at listen-fire connect --base-url";

/// What the line `add` prints says the module may reach beyond its hosts: the address in its
/// credential field, or the one given at `connect --base-url`.
pub(crate) fn address_line(address_field: Option<&str>) -> String {
    match address_field {
        Some(field) => format!("It may also send requests to the address you give in its credential field \"{field}\", over that address's own scheme and port, in the calls made with that credential, and to an address you give at listen-fire connect --base-url."),
        None => "It may also send requests to an address you give at listen-fire connect --base-url.".to_string(),
    }
}

fn address_field_field(raw: &Map<String, Value>) -> Result<Option<String>, String> {
    raw.get("addressField")
        .map(|value| address_field_name(value.as_str()).map_err(|why| format!("the manifest's {}", why.strip_prefix("lf.").unwrap_or(&why))))
        .transpose()
}

fn reaches_any_host_field(raw: &Map<String, Value>) -> Result<Option<String>, String> {
    raw.get("reachesAnyHost")
        .map(|value| reaches_any_host_sentence(value.as_str()).map_err(|why| format!("the manifest's {}", why.strip_prefix("lf.").unwrap_or(&why))))
        .transpose()
}

fn capabilities_field(raw: &Map<String, Value>) -> Result<Vec<Capability>, String> {
    let wrong = || "the manifest's \"capabilities\" must be a list of names".to_string();
    match raw.get("capabilities") {
        None => Ok(Vec::new()),
        Some(Value::Array(items)) => {
            let names = items.iter().map(|item| item.as_str().ok_or_else(wrong)).collect::<Result<Vec<_>, _>>()?;
            declared_names(names).map_err(|why| format!("the manifest's {}", why.strip_prefix("lf.").unwrap_or(&why)))
        }
        Some(_) => Err(wrong()),
    }
}

/// Whether every number in `value`, at any depth, is digits only and fits in 64 bits. serde_json reads
/// every other number (a fraction, an exponent, a sign, one past 64 bits) as a float or a negative integer.
fn holds_only_whole_numbers(value: &Value) -> bool {
    match value {
        Value::Number(n) => n.is_u64(),
        Value::Array(items) => items.iter().all(holds_only_whole_numbers),
        Value::Object(fields) => fields.values().all(holds_only_whole_numbers),
        Value::Null | Value::Bool(_) | Value::String(_) => true,
    }
}

impl ModuleManifest {
    pub fn parse(raw: &Value) -> Result<ModuleManifest, String> {
        let manifest = Self::parse_unvetted(raw)?;
        if let Ok(name) = ModuleName::parse(&manifest.name) {
            name.installable().map_err(|refusal| refusal.message)?;
        }
        Ok(manifest)
    }

    /// Whether the name may be published, added or installed is left to the caller: a registry entry
    /// is read before `check_entry` judges it, so that the refusal says `MODULE_NAME_RESERVED`.
    pub(crate) fn parse_unvetted(raw: &Value) -> Result<ModuleManifest, String> {
        let raw = raw.as_object().ok_or("the manifest must be a JSON object")?;
        // Unknown fields too: a second reader that held such a number could read another value than this one.
        if let Some(key) = raw.iter().find_map(|(key, value)| (!holds_only_whole_numbers(value)).then_some(key)) {
            return Err(format!("the manifest's \"{}\" holds a number that is not a whole number", shown(key)));
        }
        let name = string_field(raw, "name")?;
        ModuleName::parse(&name).ok().filter(|parsed| parsed.role.is_none()).ok_or_else(|| {
            format!("the manifest's \"name\" is \"{}\", which is not a module name (@scope/name, in lower case letters, digits, \"-\", \"_\" and \".\")", shown(&name))
        })?;
        let role = match raw.get("role") {
            None => None,
            Some(Value::String(word)) => Some(Slot::of(word).ok_or_else(|| {
                let roles: Vec<&str> = Slot::ALL.iter().map(|slot| slot.name()).collect();
                format!("the manifest's \"role\" is \"{}\", which is not a role ({})", shown(word), roles.join(", "))
            })?),
            Some(_) => return Err("the manifest's \"role\" must be a string".into()),
        };
        let version = string_field(raw, "version")?;
        let protocol = match raw.get("protocol") {
            None => None,
            Some(v) => Some(
                v.as_u64()
                    .ok_or("the manifest's \"protocol\" must be a whole number")?,
            ),
        };
        let protocol_minor = match raw.get("protocolMinor") {
            None => 0,
            Some(v) => v
                .as_u64()
                .ok_or("the manifest's \"protocolMinor\" must be a whole number")?,
        };
        let runs = match string_field(raw, "runs")?.as_str() {
            "component" => Runs::Component {
                reaches: reaches_field(raw)?,
                reaches_any_host: reaches_any_host_field(raw)?,
                address_field: address_field_field(raw)?,
                capabilities: capabilities_field(raw)?,
            },
            "remote" => Runs::Remote {
                url: string_field(raw, "url")?,
                reaches: reaches_field(raw)?,
            },
            "mcp" => Runs::Mcp { url: string_field(raw, "url")? },
            other => {
                return Err(format!(
                    "the manifest says it runs as \"{}\", which this listen-fire does not know (component, remote or mcp)",
                    shown(other)
                ));
            }
        };
        match (&runs, protocol) {
            (Runs::Component { .. } | Runs::Remote { .. }, None) => {
                return Err("the manifest has no \"protocol\", which a component or remote module needs".into());
            }
            _ => {}
        }
        if let (Some(_), Runs::Component { address_field: Some(_), .. }) = (role, &runs) {
            return Err(format!("the manifest's {}", ADDRESS_FIELD_OF_A_ROLE.strip_prefix("lf.").unwrap_or(ADDRESS_FIELD_OF_A_ROLE)));
        }
        Ok(ModuleManifest { name, role, version, protocol, protocol_minor, runs })
    }

    /// The lock key and the folder name: the role is never read back out of `name`.
    pub fn written(&self) -> String {
        let name = ModuleName::parse(&self.name).expect("a manifest's name is a module name once it is read");
        ModuleName { role: self.role, ..name }.written()
    }
}

/// `@scope/name`, each part lower case letters, digits, `-`, `_` and `.`,
/// starting and ending with a letter or a digit: the name becomes a folder.
/// A written role form (`limiter=@lf/postgres`) is not a plain module name.
pub fn is_module_name(name: &str) -> bool {
    crate::module_name::ModuleName::parse(name).is_ok_and(|parsed| parsed.role.is_none())
}

pub use crate::module_name::is_name_part;

/// One `lf.lock` entry, every field proven what it claims when read (`Lock::read`).
#[derive(Debug, Clone, PartialEq)]
pub struct Locked {
    pub version: String,
    pub range: Range,
    /// Added by name through the modules list, so `update` reads the list for it. Written only when true.
    pub listed: bool,
    pub pin: Pin,
}

/// What pins the module's files, by the kind it was published as.
#[derive(Debug, Clone, PartialEq)]
pub enum Pin {
    /// An entry in a container registry: a component, or the settings of a remote or MCP server.
    Registry(RegistryPin),
    /// An npm package that runs as a Node process.
    Node(NodePin),
}

#[derive(Debug, Clone, PartialEq)]
pub struct RegistryPin {
    pub source: Address,
    pub digest: String,
    pub checksum: Option<String>,
    /// Kept as the registry held it, so a field a later release adds survives a rewrite.
    pub manifest: Value,
}

#[cfg(test)]
impl Locked {
    /// The registry entry of a test's own component.
    pub fn registry_pin(&self) -> &RegistryPin {
        self.registry().expect("the test's entry is a registry entry")
    }

    pub fn registry_pin_mut(&mut self) -> &mut RegistryPin {
        match &mut self.pin {
            Pin::Registry(registry) => registry,
            Pin::Node(_) => panic!("the test's entry is a registry entry"),
        }
    }

    /// The same entry pinning another file and manifest.
    pub fn with_file(mut self, checksum: Option<String>, manifest: Value) -> Locked {
        let registry = self.registry_pin_mut();
        registry.checksum = checksum;
        registry.manifest = manifest;
        self
    }
}

impl Locked {
    /// The registry entry the module was fetched from; `None` for a Node module.
    pub fn registry(&self) -> Option<&RegistryPin> {
        match &self.pin {
            Pin::Registry(registry) => Some(registry),
            Pin::Node(_) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Lock {
    pub modules: BTreeMap<String, Locked>,
}

pub fn no_checksum(name: &str) -> Refusal {
    unreadable(format!("{name} runs as a component but has no \"checksum\""))
}

pub fn unreadable(what: impl fmt::Display) -> Refusal {
    Refusal {
        code: "LOCK_UNREADABLE",
        message: format!(
            "{LOCK_FILE} cannot be read: {what}. Restore it from version control, or remove it and add the modules again."
        ),
    }
}

/// A field this release does not know is refused rather than ignored: the next write would drop it.
/// When a new field needs a new `lockVersion`: docs/contracts/module-lock.md. Fields inside `manifest` are kept whole instead.
const LOCK_FIELDS: &[&str] = &["lockVersion", "modules"];
const ENTRY_FIELDS: &[&str] = &["checksum", "digest", "listed", "manifest", "node", "range", "source", "version"];
/// The fields of a registry entry, none of which a Node module's entry holds: npm's `integrity` pins its files.
const REGISTRY_FIELDS: &[&str] = &["checksum", "digest", "manifest", "source"];
const NODE_FIELDS: &[&str] = &["engines", "integrity", "package", "start"];

fn unknown_field(field: &str) -> Refusal {
    Refusal {
        code: "LOCK_FIELD_UNKNOWN",
        message: format!(
            "{LOCK_FILE} has a field this listen-fire does not know: {}. A newer listen-fire wrote it. Upgrade listen-fire, then run the command again.",
            shown(field)
        ),
    }
}

/// One lock entry's fields, as the file holds them, for the module `name`.
struct EntryFields<'a> {
    name: &'a str,
    fields: &'a Map<String, Value>,
}

impl EntryFields<'_> {
    fn text(&self, key: &str) -> Result<String, Refusal> {
        let name = self.name;
        match self.fields.get(key) {
            Some(Value::String(s)) => Ok(s.clone()),
            Some(_) => Err(unreadable(format!("{name} has a \"{key}\" that is not text"))),
            None => Err(unreadable(format!("{name} has no \"{key}\""))),
        }
    }
}

impl Locked {
    /// `name` is already known to be a module name. What is refused is named, and text from the file
    /// goes through `shown`: a lock file arrives in pull requests, and every command reads it.
    fn parse(name: &str, raw: &Value) -> Result<Locked, Refusal> {
        let entry = raw
            .as_object()
            .ok_or_else(|| unreadable(format!("{name} is not an object")))?;
        if let Some(key) = entry.keys().find(|key| !ENTRY_FIELDS.contains(&key.as_str())) {
            return Err(unknown_field(&format!("modules.{name}.{key}")));
        }
        let fields = EntryFields { name, fields: entry };
        let version = fields.text("version")?;
        let held = semver::Version::parse(&version).map_err(|_| unreadable(format!("{name} has a \"version\" that is not a version ({})", shown(&version))))?;
        if let Some(node) = entry.get("node") {
            if let Some(registry) = REGISTRY_FIELDS.iter().find(|field| entry.contains_key(**field)) {
                return Err(unreadable(format!("{name} has both \"node\" and \"{registry}\": a Node module is pinned by its npm integrity, never by a registry entry")));
            }
            let pin = node_pin(name, node)?;
            let (listed, range) = listed_and_range(&fields, &held)?;
            // A Node module comes only through the list: nothing else names its package and checksum.
            if !listed {
                return Err(unreadable(format!("{name} runs as a Node module but is not \"listed\": a Node module is added only through the modules list")));
            }
            return Ok(Locked { version, range, listed, pin: Pin::Node(pin) });
        }
        let source = fields.text("source")?;
        let source = Address::parse(&source).map_err(|_| unreadable(format!("{name} has a \"source\" that is not a registry address ({})", shown(&source))))?;
        let digest = fields.text("digest")?;
        if !is_digest(&digest) {
            return Err(unreadable(format!("{name} has a \"digest\" that is not a sha256 digest ({})", shown(&digest))));
        }
        let checksum = match entry.get("checksum") {
            None => None,
            Some(Value::String(s)) if is_digest(s) => Some(s.clone()),
            Some(Value::String(s)) => return Err(unreadable(format!("{name} has a \"checksum\" that is not a sha256 digest ({})", shown(s)))),
            Some(_) => return Err(unreadable(format!("{name} has a \"checksum\" that is not text"))),
        };
        let (listed, range) = listed_and_range(&fields, &held)?;
        let manifest = match entry.get("manifest") {
            Some(m) if m.is_object() => m.clone(),
            Some(_) => return Err(unreadable(format!("{name} has a \"manifest\" that is not an object"))),
            None => return Err(unreadable(format!("{name} has no \"manifest\""))),
        };
        let parsed = ModuleManifest::parse(&manifest).map_err(|why| unreadable(format!("the manifest for {name} is not a module manifest: {why}")))?;
        if parsed.written() != name {
            return Err(unreadable(format!("the manifest for {name} names {}", parsed.written())));
        }
        if parsed.version != version {
            return Err(unreadable(format!("the manifest for {name} says version {}, not {version}", shown(&parsed.version))));
        }
        let has_file = match parsed.runs {
            Runs::Component { .. } => true,
            Runs::Remote { .. } | Runs::Mcp { .. } => false,
        };
        if has_file && checksum.is_none() {
            return Err(no_checksum(name));
        }
        Ok(Locked { version, range, listed, pin: Pin::Registry(RegistryPin { source, digest, checksum, manifest }) })
    }

    fn to_value(&self) -> Value {
        let mut entry = Map::new();
        match &self.pin {
            Pin::Registry(RegistryPin { source, digest, checksum, manifest }) => {
                if let Some(checksum) = checksum {
                    entry.insert("checksum".into(), Value::String(checksum.clone()));
                }
                entry.insert("digest".into(), Value::String(digest.clone()));
                entry.insert("manifest".into(), manifest.clone());
                entry.insert("source".into(), Value::String(source.to_string()));
            }
            Pin::Node(NodePin { package, start, integrity, engines }) => {
                let node: Map<String, Value> = [("engines", engines.text()), ("integrity", integrity.as_str()), ("package", package.as_str()), ("start", start.as_str())]
                    .into_iter()
                    .map(|(key, value)| (key.to_string(), Value::String(value.to_string())))
                    .collect();
                entry.insert("node".into(), Value::Object(node));
            }
        }
        if self.listed {
            entry.insert("listed".into(), Value::Bool(true));
        }
        entry.insert("range".into(), Value::String(self.range.text().to_string()));
        entry.insert("version".into(), Value::String(self.version.clone()));
        Value::Object(entry)
    }
}

/// `listed` and `range`, read alike for every kind.
fn listed_and_range(fields: &EntryFields<'_>, held: &semver::Version) -> Result<(bool, Range), Refusal> {
    let name = fields.name;
    let listed = match fields.fields.get("listed") {
        None => false,
        Some(Value::Bool(listed)) => *listed,
        Some(_) => return Err(unreadable(format!("{name} has a \"listed\" that is not true or false"))),
    };
    let range = fields.text("range")?;
    let range = Range::parse(&range).map_err(|_| unreadable(format!("{name} has a \"range\" that is not a version range ({})", shown(&range))))?;
    if !range.holds(held) {
        return Err(unreadable(format!("{name} has the \"range\" {}, which does not hold its \"version\" {held}", range.text())));
    }
    Ok((listed, range))
}

/// A lock entry's `node` block: each field is checked as the list's entry was, since a lock arrives in pull requests too.
fn node_pin(name: &str, node: &Value) -> Result<NodePin, Refusal> {
    let Value::Object(node) = node else {
        return Err(unreadable(format!("{name} has a \"node\" that is not an object")));
    };
    if let Some(key) = node.keys().find(|key| !NODE_FIELDS.contains(&key.as_str())) {
        return Err(unknown_field(&format!("modules.{name}.node.{key}")));
    }
    let text = |key: &str| match node.get(key) {
        Some(Value::String(s)) => Ok(s.clone()),
        Some(_) => Err(unreadable(format!("{name} has a \"node.{key}\" that is not text"))),
        None => Err(unreadable(format!("{name} has no \"node.{key}\""))),
    };
    let package = text("package")?;
    if !is_package_name(&package) {
        return Err(unreadable(format!("{name} has a \"node.package\" that is not an npm package name ({})", shown(&package))));
    }
    let start = text("start")?;
    if !is_install_entry(&start) {
        return Err(unreadable(format!("{name} has a \"node.start\" that is not the name of a file in the package ({})", shown(&start))));
    }
    let integrity = text("integrity")?;
    if !is_integrity(&integrity) {
        return Err(unreadable(format!("{name} has a \"node.integrity\" that is not npm's sha512 integrity ({})", shown(&integrity))));
    }
    let engines = text("engines")?;
    let engines = Engines::parse(&engines).ok_or_else(|| unreadable(format!("{name} has a \"node.engines\" that is not a Node version range ({})", shown(&engines))))?;
    Ok(NodePin { package, start, integrity, engines })
}

/// A lock as read, with the text it was read from, so a check of its form needs no second read.
pub struct ReadLock {
    pub lock: Lock,
    text: String,
    format: u64,
}

impl ReadLock {
    /// Whether the file's bytes are what this program would write for it, line endings aside:
    /// a checkout on Windows may hold `\r\n`.
    pub fn is_canonical(&self) -> bool {
        self.text.replace("\r\n", "\n") == self.lock.to_text()
    }

    /// Whether the file is what this program would write for it but for the format number it holds.
    /// `install --frozen` accepts that and leaves the file alone; only a command that writes moves it to the newest format.
    pub fn is_canonical_in_its_format(&self) -> bool {
        let written = self.lock.to_text();
        let in_its_format = written.replacen(&format!("\"lockVersion\": {LOCK_VERSION}"), &format!("\"lockVersion\": {}", self.format), 1);
        self.text.replace("\r\n", "\n") == in_its_format
    }
}

impl Lock {
    pub fn read(root: &Path) -> Result<Option<Lock>, Refusal> {
        Ok(Lock::read_with_text(root)?.map(|read| read.lock))
    }

    pub fn read_with_text(root: &Path) -> Result<Option<ReadLock>, Refusal> {
        let path = root.join(LOCK_FILE);
        // Through a link, a project cloned from a stranger could have every writer read a lock from anywhere.
        match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(unreadable(format!("it is a link, and listen-fire reads {LOCK_FILE} only as a real file")));
            }
            // A FIFO would wait forever for a writer, and a device could read without end.
            Ok(meta) if !meta.is_file() => return Err(unreadable("it is not a regular file")),
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(unreadable(e)),
        }
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(unreadable(e)),
        };
        let (lock, format) = Lock::parse_with_format(&text)?;
        Ok(Some(ReadLock { lock, text, format }))
    }

    fn parse(text: &str) -> Result<Lock, Refusal> {
        Ok(Lock::parse_with_format(text)?.0)
    }

    fn parse_with_format(text: &str) -> Result<(Lock, u64), Refusal> {
        let raw: Value = serde_json::from_str(text).map_err(|e| unreadable(format!("it is not JSON ({e})")))?;
        let top = raw
            .as_object()
            .ok_or_else(|| unreadable("it is not a JSON object"))?;
        let format = top
            .get("lockVersion")
            .and_then(Value::as_u64)
            .ok_or_else(|| unreadable("it has no whole number \"lockVersion\""))?;
        if !matches!(format, 1 | LOCK_VERSION) {
            return Err(Refusal {
                code: "LOCK_FORMAT_UNKNOWN",
                message: format!("{LOCK_FILE} is lock format {format}, which this listen-fire cannot read (it reads formats 1 and 2). Upgrade listen-fire."),
            });
        }
        if let Some(key) = top.keys().find(|key| !LOCK_FIELDS.contains(&key.as_str())) {
            return Err(unknown_field(key));
        }
        let entries = top
            .get("modules")
            .and_then(Value::as_object)
            .ok_or_else(|| unreadable("it has no \"modules\" object"))?;
        let mut modules = BTreeMap::new();
        for (name, entry) in entries {
            let parsed = ModuleName::parse(name).map_err(|_| unreadable(format!("\"{}\" is not a module name", shown(name))))?;
            if parsed.role.is_some() && format == 1 {
                return Err(unreadable(format!("\"{name}\" fills a role, which lock format 1 cannot hold")));
            }
            parsed.installable().map_err(|refusal| unreadable(refusal.message.trim_end_matches('.')))?;
            modules.insert(name.clone(), Locked::parse(name, entry)?);
        }
        Ok((Lock { modules }, format))
    }

    /// Keys sort because serde_json's maps do (its `preserve_order` is off).
    pub fn to_text(&self) -> String {
        let modules: Map<String, Value> = self
            .modules
            .iter()
            .map(|(name, locked)| (name.clone(), locked.to_value()))
            .collect();
        let mut top = Map::new();
        top.insert("lockVersion".into(), Value::from(LOCK_VERSION));
        top.insert("modules".into(), Value::Object(modules));
        let mut text = serde_json::to_string_pretty(&Value::Object(top))
            .expect("a JSON value built from strings and numbers always serialises");
        text.push('\n');
        text
    }

    /// A reader only ever sees a whole `lf.lock`: the text goes to a partial
    /// file beside it, which is renamed into place.
    pub fn write(&self, root: &Path) -> Result<(), Refusal> {
        use std::io::Write as _;
        let not_written = |e: std::io::Error| Refusal { code: "LOCK_NOT_WRITTEN", message: format!("{LOCK_FILE} could not be written: {e}.") };
        let partial = root.join(LOCK_PARTIAL_FILE);
        // A cloned project may ship the partial file's name as a link to a file elsewhere. Removing
        // takes the link itself, and creating only a new file never follows one.
        match std::fs::remove_file(&partial) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(not_written(e)),
        }
        let written = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&partial)
            .and_then(|mut file| {
                file.write_all(self.to_text().as_bytes())?;
                file.sync_all()
            })
            // Renaming over `lf.lock` replaces a link there rather than writing through it.
            .and_then(|()| std::fs::rename(&partial, root.join(LOCK_FILE)));
        if written.is_err() {
            let _ = std::fs::remove_file(&partial);
        }
        written.map_err(not_written)
    }

}

/// One lock entry and where its folder is, before anything is checked.
#[derive(Debug, Clone, PartialEq)]
pub struct Installed {
    pub name: String,
    pub module: ModuleName,
    pub external_name: String,
    pub dir: PathBuf,
    pub locked: Locked,
    root: PathBuf,
    /// The file of the module `modules test` is testing, read from the folder it was given instead of from `lf-modules/`
    /// (crate::externals::kit_role_module); None for a lock entry.
    kit_file: Option<PathBuf>,
}

/// What a module needs to start, once its folder matches the lock.
#[derive(Clone, PartialEq)]
pub struct Ready {
    /// Where the file was read from. Loading it again from here would run bytes nobody checked.
    pub wasm: PathBuf,
    pub reaches: Vec<String>,
    /// Why the module cannot name its hosts, when its manifest says so (`reachesAnyHost`).
    pub reaches_any_host: Option<String>,
    /// The credential field whose address its user lends it (`addressField`).
    pub address_field: Option<String>,
    pub capabilities: Vec<Capability>,
    pub checked: Checked,
}

/// A module's file as `verify` read it: the bytes it hashed, and their checksum.
#[derive(Clone, PartialEq)]
pub struct Checked {
    pub bytes: Vec<u8>,
    pub checksum: String,
}

// Printing a module's whole file would bury whatever was being debugged.
impl fmt::Debug for Checked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Checked").field("bytes", &format_args!("{} bytes", self.bytes.len())).field("checksum", &self.checksum).finish()
    }
}

impl fmt::Debug for Ready {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ready").field("wasm", &self.wasm).field("reaches", &self.reaches).field("reaches_any_host", &self.reaches_any_host).field("address_field", &self.address_field).field("capabilities", &self.capabilities).field("checked", &self.checked).finish()
    }
}

pub(crate) fn module_dir(root: &Path, module: &ModuleName) -> PathBuf {
    let (scope, folder) = module.folder();
    root.join(MODULES_DIR).join(scope).join(folder)
}

/// One per lock entry, not verified; empty when the project has no lock. In the project `modules test` made for a module that
/// fills a role, that module too, read from its folder.
pub fn installed_modules(root: &Path) -> Result<Vec<Installed>, Refusal> {
    let mut held = Lock::read(root)?.map(|lock| lock.installed(root)).unwrap_or_default();
    if let Some(tested) = crate::externals::kit_role_module(root)? {
        held.retain(|locked| locked.module != tested.module);
        held.push(tested);
    }
    Ok(held)
}

impl Installed {
    /// The module `modules test` is testing, as its folder states it. Nothing pins its file: what is tested is what the folder
    /// holds when a command reads it. The folder states no protocol, so its manifest is given the one this host speaks; the
    /// module's own manifest answer is still held to this host's range as it is read (crate::slot_client::role_answer).
    #[cfg(feature = "kit")]
    pub fn of_kit_folder(root: &Path, module: &crate::publish_cmd::ModuleFolder) -> Result<Installed, Refusal> {
        let stated = crate::publish_cmd::Stated { protocol: SPEAKS_MAJOR, protocol_minor: SPEAKS_MINOR, named: crate::publish_cmd::Named::RoleAndName };
        let text = crate::publish_cmd::manifest_text(crate::publish_cmd::ManifestParts { module, stated: &stated })?;
        let manifest: Value = serde_json::from_str(&text).map_err(|e| unreadable(format!("the manifest made from {}: {e}", module.folder.display())))?;
        let parsed = ModuleName::parse(&module.written())?;
        let version = module.version.to_string();
        let locked = Locked {
            range: Range::parse(&version).map_err(unreadable)?,
            version,
            listed: false,
            pin: Pin::Registry(RegistryPin {
                source: Address { registry: "the folder modules test was given".into(), repository: module.folder.display().to_string() },
                digest: String::new(),
                checksum: None,
                manifest,
            }),
        };
        Ok(Installed { name: parsed.written(), external_name: parsed.entry_name(), dir: module.folder.clone(), module: parsed, locked, root: root.to_path_buf(), kit_file: Some(module.wasm.clone()) })
    }

    /// Where the host writes each request it withholds from this module, when it is the module `modules test` is testing,
    /// read from its folder in the project the kit made: it is then lent only the origin of its `base_url_override`. None for a
    /// lock entry, so every other project lends a module what it always has.
    pub fn kit_withheld_log(&self) -> Option<PathBuf> {
        self.kit_file.as_ref().map(|_| self.root.join(crate::externals::KIT_WITHHELD_LOG))
    }

    /// The file the folder holds now, with what the manifest made from the folder declares.
    fn kit_ready(&self, wasm: &Path) -> Result<Ready, Refusal> {
        let bytes = std::fs::read(wasm).map_err(|e| not_readable(&wasm.display().to_string(), e))?;
        let Some(registry) = self.locked.registry() else {
            return Err(unreadable(format!("the folder of {} does not hold a component", self.name)));
        };
        let manifest = ModuleManifest::parse(&registry.manifest).map_err(|why| unreadable(format!("the manifest for {} is not a module manifest: {why}", self.name)))?;
        let Runs::Component { reaches, reaches_any_host, address_field, capabilities } = manifest.runs else {
            return Err(unreadable(format!("the manifest for {} does not run a component", self.name)));
        };
        let checksum = checksum_of(&bytes);
        Ok(Ready { wasm: wasm.to_path_buf(), reaches, reaches_any_host, address_field, capabilities, checked: Checked { bytes, checksum } })
    }
}

impl Lock {
    /// One per entry of a lock already read, so a command that holds the lock need not read the file again.
    pub fn installed(&self, root: &Path) -> Vec<Installed> {
        self.modules
            .iter()
            .map(|(name, locked)| {
                // `Lock::parse` refuses a key that does not parse, and a command inserts only a manifest's written form.
                let module = ModuleName::parse(name).expect("a lock key is a module name");
                Installed {
                    external_name: module.entry_name(),
                    dir: module_dir(root, &module),
                    name: name.clone(),
                    module,
                    locked: locked.clone(),
                    root: root.to_path_buf(),
                    kit_file: None,
                }
            })
            .collect()
    }
}

fn not_readable(path: &str, e: impl fmt::Display) -> Refusal {
    Refusal { code: "MODULE_NOT_READABLE", message: format!("{path} cannot be read: {e}.") }
}

fn linked(path: &str) -> Refusal {
    Refusal {
        code: "MODULE_FOLDER_LINKED",
        message: format!("{path} is a link. listen-fire reads and writes modules only in real folders under {MODULES_DIR}/. Remove the link, then run listen-fire install."),
    }
}

/// What a module's folder is reached through, relative to the project, outermost first.
pub(crate) fn folder_chain(module: &ModuleName) -> Vec<String> {
    let (scope, folder) = module.folder();
    vec![MODULES_DIR.to_string(), format!("{MODULES_DIR}/{scope}"), format!("{MODULES_DIR}/{scope}/{folder}")]
}

/// What a path on the way to a module's files must be before a reader opens it.
#[derive(Clone, Copy)]
enum MustBe {
    Folder,
    File,
    /// A writer replaces or removes what is there; it opens no file through the path.
    Anything,
}

/// Refuses a link at any of `relative` (paths under the project, outermost first). Through one, a
/// project cloned from a stranger could have listen-fire read, replace or delete a folder anywhere.
pub(crate) fn refuse_links(root: &Path, relative: &[String]) -> Result<(), Refusal> {
    let anything: Vec<_> = relative.iter().map(|path| (path.clone(), MustBe::Anything)).collect();
    refuse_links_and_kinds(root, &anything)
}

/// Refuses a link, as `refuse_links` does, and anything that is not what it must be. A reader that
/// opened a FIFO would wait forever for a writer, and one that opened a device could read without end.
fn refuse_links_and_kinds(root: &Path, relative: &[(String, MustBe)]) -> Result<(), Refusal> {
    for (path, must_be) in relative {
        match std::fs::symlink_metadata(root.join(path)) {
            Ok(meta) if meta.file_type().is_symlink() => return Err(linked(path)),
            Ok(meta) => match must_be {
                MustBe::Folder if !meta.is_dir() => return Err(not_readable(path, "it is not a folder")),
                MustBe::File if !meta.is_file() => return Err(not_readable(path, "it is not a regular file")),
                MustBe::Folder | MustBe::File | MustBe::Anything => {}
            },
            // Nothing below a path that is not there (or cannot be looked at) can be reached either;
            // whatever reads or writes it next says why it cannot.
            Err(_) => return Ok(()),
        }
    }
    Ok(())
}

fn checksum_of(bytes: &[u8]) -> String {
    format!("sha256:{}", hex(&Sha256::digest(bytes)))
}

/// The first 12 characters of a checksum's hex, enough to tell two apart in a message.
pub fn short(checksum: &str) -> &str {
    let hex = checksum.strip_prefix("sha256:").unwrap_or(checksum);
    hex.get(..12).unwrap_or(hex)
}

/// Whether this host speaks the protocol the module needs. A different question from whether the folder
/// matches the lock: a lock can pin a module that verifies and still needs a newer host.
pub fn protocol_refusal(manifest: &ModuleManifest) -> Option<Refusal> {
    match manifest.runs {
        Runs::Component { .. } | Runs::Remote { .. } => {}
        Runs::Mcp { .. } => return None,
    }
    let major = manifest.protocol.unwrap_or(0);
    let remedy = match major.cmp(&SPEAKS_MAJOR) {
        std::cmp::Ordering::Less => format!("Add a later version of {}.", manifest.name),
        std::cmp::Ordering::Equal if manifest.protocol_minor <= SPEAKS_MINOR => return None,
        std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => format!("Upgrade listen-fire, or add an earlier version of {}.", manifest.name),
    };
    Some(Refusal {
        code: "MODULE_PROTOCOL_UNSPOKEN",
        message: format!(
            "{name} {version} needs adapter protocol {major}.{minor}. This listen-fire speaks {SPEAKS_MAJOR}.0 to {SPEAKS_MAJOR}.{SPEAKS_MINOR}. {remedy}",
            name = manifest.name,
            version = manifest.version,
            minor = manifest.protocol_minor,
        ),
    })
}

impl Installed {
    /// The project folder whose `lf.lock` holds it.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// A Node module is not loaded as a component: the refusal of every path that would.
    pub fn node_not_started(&self) -> Refusal {
        Refusal {
            code: "MODULE_KIND_NOT_INSTALLABLE",
            message: format!("{} {} runs as a Node process (runs: node). This release of listen-fire cannot start that kind of module yet.", self.name, self.locked.version),
        }
    }

    /// Whether this host speaks the protocol the lock's manifest needs. Reads the lock only, so it holds whether or not the folder is there.
    pub fn check_protocol(&self) -> Result<(), Refusal> {
        // A Node module speaks the protocol of the process it starts, which is asked when it starts.
        let Some(registry) = self.locked.registry() else { return Ok(()) };
        let manifest = ModuleManifest::parse(&registry.manifest).map_err(|why| unreadable(format!("the manifest for {} is not a module manifest: {why}", self.name)))?;
        protocol_refusal(&manifest).map_or(Ok(()), Err)
    }

    /// Checks the folder against the lock with no network.
    pub fn verify(&self) -> Result<Ready, Refusal> {
        if let Some(wasm) = &self.kit_file {
            return self.kit_ready(wasm);
        }
        let Some(registry) = self.locked.registry() else { return Err(self.node_not_started()) };
        let not_installed = || Refusal {
            code: "MODULE_NOT_INSTALLED",
            message: format!(
                "{} is pinned in {LOCK_FILE} but is not in {MODULES_DIR}/. Run listen-fire install to fetch it.",
                self.name
            ),
        };
        let manifest_shown = format!("{MODULES_DIR}/{}/{MANIFEST_FILE}", self.name);
        let mut through: Vec<_> = folder_chain(&self.module).into_iter().map(|path| (path, MustBe::Folder)).collect();
        through.push((manifest_shown.clone(), MustBe::File));
        refuse_links_and_kinds(&self.root, &through)?;
        let manifest_path = self.dir.join(MANIFEST_FILE);
        let on_disk = match std::fs::read(&manifest_path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(not_installed()),
            Err(e) => return Err(not_readable(&manifest_shown, e)),
        };
        let manifest_mismatch = || Refusal {
            code: "MODULE_MANIFEST_MISMATCH",
            message: format!(
                "{MODULES_DIR}/{}/{MANIFEST_FILE} is not the manifest {LOCK_FILE} pins. Run listen-fire install to fetch it again.",
                self.name
            ),
        };
        let parsed: Value = serde_json::from_slice(&on_disk).map_err(|_| manifest_mismatch())?;
        if parsed != registry.manifest {
            return Err(manifest_mismatch());
        }
        // `Lock::read` proved the entry agrees with itself; what is left is a kind this release does not install.
        let manifest = ModuleManifest::parse(&registry.manifest).map_err(|why| unreadable(format!("the manifest for {} is not a module manifest: {why}", self.name)))?;
        let not_installable = |kind: &str| Refusal {
            code: "MODULE_KIND_NOT_INSTALLABLE",
            message: format!("{} {} {kind}. This release of listen-fire cannot install that kind of module yet.", self.name, self.locked.version),
        };
        let (reaches, reaches_any_host, address_field, capabilities) = match manifest.runs {
            Runs::Component { reaches, reaches_any_host, address_field, capabilities } => (reaches, reaches_any_host, address_field, capabilities),
            Runs::Remote { .. } => return Err(not_installable("runs on a remote server (runs: remote)")),
            Runs::Mcp { .. } => return Err(not_installable("is settings for an MCP server (runs: mcp)")),
        };
        let pinned = registry.checksum.as_deref().ok_or_else(|| no_checksum(&self.name))?;
        let wasm_shown = format!("{MODULES_DIR}/{}/{COMPONENT_FILE}", self.name);
        refuse_links_and_kinds(&self.root, &[(wasm_shown.clone(), MustBe::File)])?;
        let wasm = self.dir.join(COMPONENT_FILE);
        let bytes = match std::fs::read(&wasm) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(not_installed()),
            Err(e) => return Err(not_readable(&wasm_shown, e)),
        };
        let found = checksum_of(&bytes);
        if found != pinned {
            return Err(Refusal {
                code: "MODULE_CHECKSUM_MISMATCH",
                message: format!(
                    "{MODULES_DIR}/{}/{COMPONENT_FILE} is not the file {LOCK_FILE} pins ({LOCK_FILE}: sha256:{}, the file: sha256:{}). Run listen-fire install to fetch it again.",
                    self.name,
                    short(pinned),
                    short(&found)
                ),
            });
        }
        Ok(Ready { wasm, reaches, reaches_any_host, address_field, capabilities, checked: Checked { bytes, checksum: found } })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub refusal: Refusal,
    pub severity: Severity,
}

fn is_partial(name: &str) -> bool {
    name.starts_with(".partial-")
}

/// The `<scope folder>/<name>` of every folder under `lf-modules/`, a top folder that
/// `is_scope_folder` does not take ignored. A symbolic link is never a module folder, and `lf-modules` itself
/// being one is refused, so nothing that walks this list can reach outside the
/// project through one.
fn folders_on_disk(root: &Path) -> Result<Vec<String>, Refusal> {
    refuse_links(root, &[MODULES_DIR.to_string()])?;
    let base = root.join(MODULES_DIR);
    let mut found = Vec::new();
    for scope in real_folders(&base, &format!("{MODULES_DIR}/"))? {
        if !is_scope_folder(&scope) {
            continue;
        }
        for short in real_folders(&base.join(&scope), &format!("{MODULES_DIR}/{}/", shown(&scope)))? {
            found.push(format!("{scope}/{short}"));
        }
    }
    Ok(found)
}

/// Names of the folders directly inside `dir` (links excluded), sorted; none
/// when `dir` does not exist.
fn real_folders(dir: &Path, shown: &str) -> Result<Vec<String>, Refusal> {
    let mut names = Vec::new();
    for (name, kind) in entries(dir, shown)? {
        if kind.is_dir() {
            names.push(name);
        }
    }
    Ok(names)
}

/// Entries of a folder with their own file type (a link is not followed),
/// sorted; none when the folder does not exist.
fn entries(dir: &Path, shown: &str) -> Result<Vec<(String, std::fs::FileType)>, Refusal> {
    let reader = match std::fs::read_dir(dir) {
        Ok(reader) => reader,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(not_readable(shown, e)),
    };
    let mut found = Vec::new();
    for entry in reader {
        let entry = entry.map_err(|e| not_readable(shown, e))?;
        let kind = entry.file_type().map_err(|e| not_readable(shown, e))?;
        found.push((entry.file_name().to_string_lossy().into_owned(), kind));
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(found)
}

pub struct NameClash<'a> {
    pub name: &'a str,
    pub external_name: &'a str,
    /// The module that already has `external_name`.
    pub other: &'a str,
}

pub fn name_taken(clash: NameClash<'_>) -> Refusal {
    let NameClash { name, external_name, other } = clash;
    Refusal {
        code: "MODULE_NAME_TAKEN",
        message: format!("{name} would be connected as \"{external_name}\", a name {other} already has in this project. Remove one of them first."),
    }
}

/// A refusal for each module whose connection name an earlier module in the lock already has.
fn name_clashes(modules: &[Installed]) -> Vec<Refusal> {
    let mut first_with: BTreeMap<&str, &str> = BTreeMap::new();
    let mut clashes = Vec::new();
    for module in modules {
        match first_with.get(module.external_name.as_str()) {
            Some(other) => clashes.push(name_taken(NameClash { name: &module.name, external_name: &module.external_name, other })),
            None => {
                first_with.insert(&module.external_name, &module.name);
            }
        }
    }
    clashes
}

/// Held while a command changes the project's modules, so that two commands cannot each read
/// `lf.lock` and then each write it without the other's entry. It is the operating system's own
/// file lock, so a command that is killed leaves nothing behind. None when the lock could not be
/// made: a cache folder that cannot be written must never stop an install, but the command says so.
#[must_use = "the lock is held until this is dropped"]
pub struct ModulesLock {
    _held: Option<std::fs::File>,
}

const WAITING: &str = "Another listen-fire command is changing this project's modules. Waiting for it to finish.";

/// Waits, with no time limit, until no other command is changing the modules of the project at `root`.
pub fn lock_modules(root: &Path) -> ModulesLock {
    match cache_folder().and_then(|cache| lock_modules_in(&cache, root)) {
        Ok(file) => ModulesLock { _held: Some(file) },
        Err(why) => {
            // `add` can ask for the lock twice in one command; the person needs to read this once.
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| eprintln!("{}", no_lock_line(&why)));
            ModulesLock { _held: None }
        }
    }
}

fn no_lock_line(why: &str) -> String {
    format!("listen-fire cannot keep other commands out of this project's modules while this one runs, because {why}.")
}

fn cache_folder() -> Result<PathBuf, String> {
    crate::externals::cache_dir().ok_or_else(|| "no cache folder is set to keep its lock in (LF_CACHE_DIR, XDG_CACHE_HOME and HOME are all unset)".to_string())
}

/// Kept in the cache, not in the project, so nothing new appears in a project. Named by the
/// project's canonical path, so `.` and its absolute path are one project.
fn lock_path(cache: &Path, root: &Path) -> PathBuf {
    let project = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let digest = Sha256::digest(project.as_os_str().as_encoded_bytes());
    cache.join("registry").join("locks").join(format!("{}.lock", hex(&digest)))
}

/// The held lock file, or why it could not be held.
fn lock_modules_in(cache: &Path, root: &Path) -> Result<std::fs::File, String> {
    use std::fs::{create_dir_all, OpenOptions, TryLockError};
    let path = lock_path(cache, root);
    let file = path
        .parent()
        .map(create_dir_all)
        .transpose()
        .and_then(|_| OpenOptions::new().create(true).truncate(false).write(true).open(&path))
        .map_err(|e| format!("its lock file in the cache folder cannot be opened: {}", shown(&e.to_string())))?;
    let refused = |e: std::io::Error| format!("the file system refuses to lock its lock file: {}", shown(&e.to_string()));
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => {
            eprintln!("{WAITING}");
            file.lock().map_err(refused)?;
            Ok(file)
        }
        Err(TryLockError::Error(e)) => Err(refused(e)),
    }
}

/// What follows the checker's own "unknown adapter" diagnostic when the name could be a
/// module from the registry. A hint, not a finding: it is true whether or not the name is.
pub fn add_hint(adapter: &str, module: &str) -> String {
    format!("If {} is a module from the registry, run listen-fire add {}.", shown(adapter), shown(module))
}

/// What `check` asks of one lock entry: its folder matches the lock, this host speaks its protocol, and its file
/// offers the contract its manifest says (a file the lock pins may still have been edited around by hand).
fn checked(module: &Installed) -> Result<(), Refusal> {
    // A Node adapter or plugin is not a file to verify: it gets the checks a start makes, and nothing starts.
    if let Some(start) = crate::node_start::module_start(module) {
        return start.process().map(|_| ());
    }
    let ready = module.verify()?;
    module.check_protocol()?;
    #[cfg(feature = "wasm")]
    // The check a run makes as it loads the module, so check and run refuse the same lock.
    crate::role_contract::component_agrees(&ready.checked.bytes, crate::role_contract::Declaring { written: &module.module.written(), role: module.module.role, declared: &ready.capabilities })?;
    #[cfg(not(feature = "wasm"))]
    let _ = ready;
    Ok(())
}

/// Every lock entry verified, plus a warning for each folder the lock does not name.
pub fn check_installed(root: &Path) -> Vec<Finding> {
    let error = |refusal| Finding { refusal, severity: Severity::Error };
    let modules = match installed_modules(root) {
        Ok(modules) => modules,
        Err(refusal) => return vec![error(refusal)],
    };
    let mut findings: Vec<Finding> = modules.iter().filter_map(|m| checked(m).err()).map(error).collect();
    findings.extend(name_clashes(&modules).into_iter().map(error));
    let locked: BTreeSet<&str> = modules.iter().map(|m| m.name.as_str()).collect();
    let on_disk = match folders_on_disk(root) {
        Ok(on_disk) => on_disk,
        Err(refusal) => {
            findings.push(error(refusal));
            return findings;
        }
    };
    for name in on_disk {
        if !locked.contains(name.as_str()) {
            findings.push(Finding {
                refusal: Refusal {
                    code: "MODULE_NOT_LOCKED",
                    message: format!("{MODULES_DIR}/{} is not in {LOCK_FILE}, so nothing uses it. listen-fire install removes it.", shown(&name)),
                },
                severity: Severity::Warning,
            });
        }
    }
    findings
}

pub struct Placing<'a> {
    pub name: &'a str,
    pub manifest_text: &'a [u8],
    pub wasm: Option<&'a [u8]>,
    /// Whether `.gitignore` is made to list `lf-modules/`: only a command that may change the
    /// project's files does it, so `install --frozen` leaves `.gitignore` alone.
    pub edits_gitignore: bool,
}

fn io_error<'a>(what: &'a str, path: &'a Path) -> impl Fn(std::io::Error) -> String + 'a {
    move |e| format!("cannot {what} {}: {e}", path.display())
}

/// Writes the module's folder beside its place as `.partial-<random>`, then
/// swaps it in, so a reader never sees half a module. Gives the line to print
/// when `.gitignore` was left alone (`init::ensure_ignored`).
pub fn place_module(root: &Path, placing: Placing<'_>) -> Result<Option<String>, Refusal> {
    let module = ModuleName::parse(placing.name)?;
    refuse_links(root, &folder_chain(&module))?;
    let not_written = |error: String| Refusal {
        code: "MODULE_NOT_WRITTEN",
        message: format!("{} could not be written to {MODULES_DIR}/: {error}.", placing.name),
    };
    let base = root.join(MODULES_DIR);
    let partial = base.join(format!(".partial-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&partial).map_err(io_error("create", &partial)).map_err(not_written)?;
    let written = (|| {
        let manifest = partial.join(MANIFEST_FILE);
        std::fs::write(&manifest, placing.manifest_text).map_err(io_error("write", &manifest))?;
        if let Some(wasm) = placing.wasm {
            let file = partial.join(COMPONENT_FILE);
            std::fs::write(&file, wasm).map_err(io_error("write", &file))?;
        }
        let target = module_dir(root, &module);
        if let Some(scope) = target.parent() {
            std::fs::create_dir_all(scope).map_err(io_error("create", scope))?;
        }
        match std::fs::remove_dir_all(&target) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(io_error("replace", &target)(e)),
        }
        std::fs::rename(&partial, &target).map_err(io_error("move into place", &target))
    })();
    if written.is_err() {
        let _ = std::fs::remove_dir_all(&partial);
    }
    written.map_err(not_written)?;
    if !placing.edits_gitignore {
        return Ok(None);
    }
    match crate::init::ensure_ignored(root, &[&format!("{MODULES_DIR}/")]) {
        crate::init::Ignoring::Added(_) => Ok(None),
        crate::init::Ignoring::LeftAlone(note) => Ok(Some(note)),
    }
}

fn not_removed(what: &str, e: std::io::Error) -> Refusal {
    Refusal { code: "MODULE_NOT_REMOVED", message: format!("{what} could not be removed: {e}.") }
}

/// Removes every `lf-modules/.partial-*` folder and nothing else.
pub fn remove_partials(root: &Path) -> Result<(), Refusal> {
    refuse_links(root, &[MODULES_DIR.to_string()])?;
    let base = root.join(MODULES_DIR);
    for (name, kind) in entries(&base, &format!("{MODULES_DIR}/"))? {
        if is_partial(&name) {
            let path = base.join(&name);
            let removed = if kind.is_dir() { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
            removed.map_err(|e| not_removed(&format!("{MODULES_DIR}/{}", shown(&name)), e))?;
        }
    }
    Ok(())
}

/// Removes every module folder `keep` does not name, and every `.partial-*`
/// folder. Returns the module names removed.
pub fn remove_unlocked(root: &Path, keep: &BTreeSet<String>) -> Result<Vec<String>, Refusal> {
    remove_partials(root)?;
    let mut removed = Vec::new();
    for name in folders_on_disk(root)? {
        if keep.contains(&name) {
            continue;
        }
        remove_module_folder(&root.join(MODULES_DIR).join(&name)).map_err(|e| not_removed(&format!("{MODULES_DIR}/{}", shown(&name)), e))?;
        removed.push(name);
    }
    Ok(removed)
}

/// Removes a module's folder, and its scope folder when that is left empty.
fn remove_module_folder(dir: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    if let Some(scope) = dir.parent() {
        // `remove_dir` only succeeds on an empty folder, which is the point.
        let _ = std::fs::remove_dir(scope);
    }
    Ok(())
}

/// A module asked for by a written form the lock does not hold. A lock key that is the same name
/// under another role is named, since a person who left the role off, or put the wrong one, meant it.
pub fn not_in_lock(name: &str, lock: &Lock) -> Refusal {
    let asked = ModuleName::parse(name).ok();
    let others: Vec<&str> = lock
        .modules
        .keys()
        .map(String::as_str)
        .filter(|key| asked.as_ref().is_some_and(|asked| *key != name && ModuleName::parse(key).is_ok_and(|held| held.name() == asked.name())))
        .collect();
    let held = match others.as_slice() {
        [] => String::new(),
        [one] => format!(" ({one} is)"),
        many => format!(" ({} are)", many.join(", ")),
    };
    Refusal { code: "MODULE_NOT_IN_LOCK", message: format!("{} is not in {LOCK_FILE}{held}.", shown(name)) }
}

pub fn remove_module(root: &Path, name: &str) -> Result<Locked, Refusal> {
    let mut lock = Lock::read(root)?.unwrap_or_default();
    let Some(removed) = lock.modules.remove(name) else {
        return Err(not_in_lock(name, &lock));
    };
    let module = ModuleName::parse(name)?;
    refuse_links(root, &folder_chain(&module))?;
    // The lock goes first: a crash after it leaves an unlocked folder, which
    // `check` warns about and `install` removes.
    lock.write(root)?;
    if let Pin::Node(_) = removed.pin {
        crate::node_start::forget(root, name);
    }
    remove_module_folder(&module_dir(root, &module)).map_err(|e| Refusal { code: "MODULE_NOT_REMOVED", message: format!("{name} could not be removed: {e}.") })?;
    Ok(removed)
}

/// Whether the locked module declares that it keeps state. A module that fills a role is lent none, and a
/// module the lock cannot remove is refused here, before anything of it is deleted.
fn keeps_state(root: &Path, name: &str) -> Result<bool, Refusal> {
    let lock = Lock::read(root)?.unwrap_or_default();
    let Some(locked) = lock.modules.get(name) else {
        return Err(not_in_lock(name, &lock));
    };
    let module = ModuleName::parse(name)?;
    refuse_links(root, &folder_chain(&module))?;
    declares_state(name, locked)
}

/// What the lock reader has already checked of the manifest decides, so a manifest that is not one is refused rather than read as declaring nothing.
fn declares_state(name: &str, locked: &Locked) -> Result<bool, Refusal> {
    if ModuleName::parse(name)?.role.is_some() {
        return Ok(false);
    }
    // A Node process keeps what it keeps itself: the host lends it no state.
    let Some(registry) = locked.registry() else { return Ok(false) };
    let manifest = ModuleManifest::parse(&registry.manifest).map_err(|why| unreadable(format!("the manifest for {name} is not a module manifest: {why}")))?;
    Ok(match manifest.runs {
        Runs::Component { capabilities, .. } => capabilities.contains(&Capability::State),
        Runs::Remote { .. } | Runs::Mcp { .. } => false,
    })
}

pub fn state_not_deleted(name: &str, why: &str, left: &str) -> Refusal {
    Refusal { code: "MODULE_STATE_NOT_DELETED", message: format!("{name}'s module state could not be deleted ({why}). Nothing was {left}.") }
}

/// A module's entry in the lock is about to be replaced by another version's.
pub struct Replacing<'a> {
    pub name: &'a str,
    pub was: &'a Locked,
    pub becomes: &'a Locked,
}

/// A module that stops declaring state has the state it kept deleted before the other version takes its place:
/// nothing finds it under this name later. A version that keeps declaring it leaves the state to the module.
/// Err is the reason it could not be deleted; the caller changes nothing then.
pub fn forget_state_a_replacement_drops(project: &crate::project::Project, replacing: Replacing<'_>) -> Result<Option<String>, String> {
    let Replacing { name, was, becomes } = replacing;
    if declares_state(name, was)? && !declares_state(name, becomes)? {
        return forget_module_state(project, name);
    }
    Ok(None)
}

/// What a command leaves in `lf.lock`, and the entries it replaced or removed there, as they were.
pub struct Collecting<'a> {
    pub lock: &'a Lock,
    pub replaced: &'a [(String, Locked)],
}

impl Collecting<'_> {
    /// The names whose replaced entry kept state that no entry of the lock owns now.
    fn dropped(&self) -> Result<Vec<&str>, String> {
        let mut dropped = Vec::new();
        for (name, was) in self.replaced {
            let owned = match self.lock.modules.get(name) {
                Some(locked) => declares_state(name, locked)?,
                None => false,
            };
            if declares_state(name, was)? && !owned {
                dropped.push(name.as_str());
            }
        }
        Ok(dropped)
    }
}

/// Module state is kept under the module's written name alone, so state that no entry of the lock owns (no entry by
/// that name, or one that declares no state: a Node module, or a component that keeps none) is deleted, as garbage,
/// before anything is lent to a module of that name again. A crash between a lock write and a deletion leaves such
/// state. A state file is always collected. A Postgres store is connected to only when this command replaced an entry
/// that kept state no entry owns now: a plain `install` on a fresh clone makes no database connection. The lines
/// saying what was deleted are returned.
#[cfg(feature = "wasm")]
pub fn collect_unowned_state(project: &crate::project::Project, collecting: &Collecting<'_>) -> Result<Vec<String>, String> {
    use crate::backend::StoreSpec;
    let spec = StoreSpec::of_command(None, project, None, &crate::connect::process_env())?;
    let opened = match &spec {
        StoreSpec::Module { .. } => None,
        StoreSpec::Postgres { .. } if collecting.dropped()?.is_empty() => None,
        StoreSpec::Sqlite(_) | StoreSpec::Postgres { .. } => crate::module_state::ModuleStateStore::open_to_delete(&spec)?,
    };
    let Some(store) = opened else { return Ok(Vec::new()) };
    let kept: BTreeSet<String> = store.states()?.into_iter().map(|state| state.module).collect();
    let mut said = Vec::new();
    for name in kept {
        let owned = match collecting.lock.modules.get(&name) {
            Some(locked) => declares_state(&name, locked)?,
            None => false,
        };
        if owned {
            continue;
        }
        let deleted = store.delete_module(&name)?;
        let counted = |count: u64, one: &str, many: &str| format!("{count} {}", if count == 1 { one } else { many });
        if deleted.anything() {
            said.push(format!("deleted {} kept by {name} ({})", counted(deleted.states, "state", "states"), counted(deleted.keys, "key", "keys")));
        }
    }
    Ok(said)
}

/// `collect_unowned_state` as lines a command prints after its own work is done: a failure there leaves the state
/// where it is, lent to no module, and says so; the work it follows stands.
pub fn unowned_state_lines(project: &crate::project::Project, collecting: Collecting<'_>) -> Vec<String> {
    collect_unowned_state(project, &collecting).unwrap_or_else(|why| {
        let what = match collecting.dropped() {
            Ok(names) if !names.is_empty() => format!("The module state {} kept", names.join(", ")),
            _ => format!("The module state that no entry of {LOCK_FILE} owns"),
        };
        vec![format!("{what} could not be deleted ({why}). listen-fire lends it to no module; the next listen-fire install, add or update deletes it (with a Postgres store, the next add or update that replaces a module that kept state).")]
    })
}

/// A module that is about to be pinned under a name, and what was pinned there.
pub struct Holding<'a> {
    pub name: &'a str,
    pub was: Option<&'a Locked>,
    pub becomes: &'a Locked,
}

/// A module that declares state, taking a name whose pin declared none (a Node module, a component that keeps
/// none, or no pin), finds no state under that name: what is there was kept for another module, and is deleted
/// first. Err is the reason it could not be; the caller adds nothing then.
pub fn forget_state_a_new_holder_would_find(project: &crate::project::Project, holding: Holding<'_>) -> Result<Option<String>, String> {
    let Holding { name, was, becomes } = holding;
    let owned = match was {
        Some(was) => declares_state(name, was)?,
        None => false,
    };
    if declares_state(name, becomes)? && !owned {
        return forget_module_state(project, name);
    }
    Ok(None)
}

/// A build without the module runtime lends no state to any module, so it has nothing to collect: the full build's
/// next `install`, `add` or `update` collects it before it lends any.
#[cfg(not(feature = "wasm"))]
pub fn collect_unowned_state(_project: &crate::project::Project, _collecting: &Collecting<'_>) -> Result<Vec<String>, String> {
    Ok(Vec::new())
}

/// The module's states are deleted from the project's store, and the line saying so is returned. None when
/// nothing was deleted: a store module keeps no module state, and a database without its tables holds none.
#[cfg(feature = "wasm")]
pub(crate) fn forget_module_state(project: &crate::project::Project, name: &str) -> Result<Option<String>, String> {
    use crate::backend::StoreSpec;
    let spec = StoreSpec::of_command(None, project, None, &crate::connect::process_env())?;
    let opened = match &spec {
        StoreSpec::Module { .. } => None,
        StoreSpec::Sqlite(_) | StoreSpec::Postgres { .. } => crate::module_state::ModuleStateStore::open_to_delete(&spec)?,
    };
    let Some(store) = opened else { return Ok(None) };
    let deleted = store.delete_module(name)?;
    let counted = |count: u64, one: &str, many: &str| format!("{count} {}", if count == 1 { one } else { many });
    Ok(deleted.anything().then(|| format!("deleted {} kept by {name} ({})", counted(deleted.states, "state", "states"), counted(deleted.keys, "key", "keys"))))
}

/// A build without the module runtime cannot open what another build kept, so it refuses rather than leave it for a module added later.
#[cfg(not(feature = "wasm"))]
pub(crate) fn forget_module_state(_project: &crate::project::Project, _name: &str) -> Result<Option<String>, String> {
    Err("this listen-fire was built without the `wasm` feature, so it has no module runtime and cannot delete the module's state; a listen-fire with the module runtime (the full build) removes it".into())
}

pub struct Removing<'a> {
    pub name: &'a str,
    pub out: &'a mut dyn std::io::Write,
}

/// `listen-fire remove`: the module's folder and lock entry go; credentials are not touched.
/// A settings file that still names the module is said so, since it now runs another file.
pub fn remove_command(project: &crate::project::Project, removing: Removing<'_>) -> Result<i32, String> {
    let Removing { name, out } = removing;
    let mut say = |text: String| writeln!(out, "{text}").map_err(|e| e.to_string());
    // The state goes before the module: a module added again under this name must never find this one's data.
    if keeps_state(&project.root, name)? {
        if let Some(deleted) = forget_module_state(project, name).map_err(|why| state_not_deleted(name, &why, "removed"))? {
            say(deleted)?;
        }
    }
    let removed = remove_module(&project.root, name)?;
    say(format!("removed {name} {} from {MODULES_DIR}/ and {LOCK_FILE}", removed.version))?;
    // The module is gone by now, so not knowing what used it is said rather than failing the command.
    let externals = match crate::externals::scan_externals(project) {
        Ok(externals) => externals,
        Err(e) => {
            say(format!("The project's settings files could not be read, so listen-fire cannot say what used {name}: {e}."))?;
            return Ok(0);
        }
    };
    for external in externals.iter().filter(|external| external.points_at(name)) {
        let folder = shown(&external.folder());
        say(if crate::externals::ships_component(&project.root, name) {
            format!("externals/{folder} still names {name}, so it runs the version bundled with this listen-fire")
        } else {
            format!("externals/{folder} still names {name}, and this listen-fire bundles no such module: add it again, or delete externals/{folder}")
        })?;
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn temp_project() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("lf-installed-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn digest_of(c: char) -> String {
        format!("sha256:{}", c.to_string().repeat(64))
    }

    fn airtable() -> Locked {
        Locked {
            version: "0.14.0".into(),
            range: Range::parse("0.14").unwrap(),
            listed: false,
            pin: Pin::Registry(RegistryPin {
                source: Address::parse("ghcr.io/listen-fire/modules/airtable").unwrap(),
                digest: digest_of('a'),
                checksum: Some(digest_of('b')),
                manifest: json!({
                "name": "@lf/airtable", "version": "0.14.0", "protocol": 2,
                "protocolMinor": 0, "runs": "component", "reaches": ["api.airtable.com"]
            }),
            }),
        }
    }

    fn slack() -> Locked {
        Locked {
            version: "1.0.0".into(),
            range: Range::parse("1").unwrap(),
            listed: false,
            pin: Pin::Registry(RegistryPin {
                source: Address::parse("ghcr.io/listen-fire/modules/slack").unwrap(),
                digest: digest_of('c'),
                checksum: None,
                manifest: json!({"name": "@lf/slack", "version": "1.0.0", "runs": "mcp", "url": "https://x.example/mcp"}),
            }),
        }
    }

    fn two_modules() -> Lock {
        let mut lock = Lock { modules: Default::default() };
        lock.modules.insert("@lf/slack".into(), slack());
        lock.modules.insert("@lf/airtable".into(), airtable());
        lock
    }

    fn refused(root: &std::path::Path) -> Refusal {
        match Lock::read(root) {
            Err(r) => r,
            Ok(_) => panic!("expected a refusal"),
        }
    }

    #[test]
    fn the_lock_file_is_written_sorted_with_its_format_number() {
        let expected = r#"{
  "lockVersion": 2,
  "modules": {
    "@lf/airtable": {
      "checksum": "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
      "digest": "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
      "manifest": {
        "name": "@lf/airtable",
        "protocol": 2,
        "protocolMinor": 0,
        "reaches": [
          "api.airtable.com"
        ],
        "runs": "component",
        "version": "0.14.0"
      },
      "range": "0.14",
      "source": "ghcr.io/listen-fire/modules/airtable",
      "version": "0.14.0"
    },
    "@lf/slack": {
      "digest": "sha256:cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
      "manifest": {
        "name": "@lf/slack",
        "runs": "mcp",
        "url": "https://x.example/mcp",
        "version": "1.0.0"
      },
      "range": "1",
      "source": "ghcr.io/listen-fire/modules/slack",
      "version": "1.0.0"
    }
  }
}
"#;
        assert_eq!(two_modules().to_text(), expected);
    }

    #[test]
    fn a_lock_entry_says_whether_its_module_came_from_the_modules_list() {
        let root = temp_project();
        let mut lock = two_modules();
        lock.modules.insert("@lf/airtable".into(), Locked { listed: true, ..airtable() });
        lock.write(&root).unwrap();
        let text = std::fs::read_to_string(root.join(LOCK_FILE)).unwrap();
        assert!(text.contains("      \"listed\": true,\n      \"manifest\": {"), "{text}");
        assert_eq!(text.matches("\"listed\"").count(), 1, "false is not written: {text}");
        let read = Lock::read(&root).unwrap().unwrap();
        assert!(read.modules["@lf/airtable"].listed);
        assert!(!read.modules["@lf/slack"].listed);
        let mut value: Value = serde_json::from_str(&text).unwrap();
        value["modules"]["@lf/slack"]["listed"] = json!(false);
        std::fs::write(root.join(LOCK_FILE), value.to_string()).unwrap();
        assert!(!Lock::read(&root).unwrap().unwrap().modules["@lf/slack"].listed);
    }

    #[test]
    fn a_lock_file_reads_back_as_written() {
        let root = temp_project();
        let lock = two_modules();
        lock.write(&root).unwrap();
        assert_eq!(Lock::read(&root).unwrap(), Some(lock));
        assert!(Lock::read_with_text(&root).unwrap().unwrap().is_canonical());
    }

    #[test]
    fn a_leftover_partial_lock_file_is_replaced_by_the_next_write() {
        let root = temp_project();
        std::fs::write(root.join(LOCK_PARTIAL_FILE), "junk").unwrap();
        two_modules().write(&root).unwrap();
        assert!(Lock::read(&root).unwrap().is_some());
        assert!(!root.join(LOCK_PARTIAL_FILE).exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_planted_link_at_the_partial_lock_file_is_replaced_and_its_target_left_alone() {
        let root = temp_project();
        let outside = temp_project().join("victim.txt");
        std::fs::write(&outside, "the person's own file").unwrap();
        std::os::unix::fs::symlink(&outside, root.join(LOCK_PARTIAL_FILE)).unwrap();
        two_modules().write(&root).unwrap();
        assert_eq!(std::fs::read_to_string(&outside).unwrap(), "the person's own file");
        assert!(std::fs::symlink_metadata(root.join(LOCK_FILE)).unwrap().file_type().is_file());
        assert_eq!(std::fs::read_to_string(root.join(LOCK_FILE)).unwrap(), two_modules().to_text());
        assert!(std::fs::symlink_metadata(root.join(LOCK_PARTIAL_FILE)).is_err());
    }

    #[test]
    fn an_unknown_lock_format_is_refused_by_name() {
        let root = temp_project();
        std::fs::write(root.join(LOCK_FILE), r#"{"lockVersion": 3, "modules": {}}"#).unwrap();
        let r = refused(&root);
        assert_eq!(r.code, "LOCK_FORMAT_UNKNOWN");
        assert_eq!(
            r.to_string(),
            "lf.lock is lock format 3, which this listen-fire cannot read (it reads formats 1 and 2). Upgrade listen-fire. (LOCK_FORMAT_UNKNOWN)"
        );
    }

    #[test]
    fn a_lock_file_of_another_shape_is_unreadable() {
        let root = temp_project();
        let mut value: serde_json::Value = serde_json::from_str(&two_modules().to_text()).unwrap();
        value["modules"]["@lf/slack"].as_object_mut().unwrap().remove("digest");
        std::fs::write(root.join(LOCK_FILE), value.to_string()).unwrap();
        let r = refused(&root);
        assert_eq!(r.code, "LOCK_UNREADABLE");
        assert!(r.message.contains("digest"), "{}", r.message);
        assert!(r.message.starts_with("lf.lock cannot be read: "), "{}", r.message);

        std::fs::write(root.join(LOCK_FILE), "not json").unwrap();
        assert_eq!(refused(&root).code, "LOCK_UNREADABLE");
    }

    /// What `Lock::read` says of the lock `two_modules` writes with its `@lf/airtable` entry changed by `edit`.
    fn unreadable_because(edit: impl FnOnce(&mut Value)) -> String {
        let root = temp_project();
        let mut value: Value = serde_json::from_str(&two_modules().to_text()).unwrap();
        edit(&mut value["modules"]["@lf/airtable"]);
        std::fs::write(root.join(LOCK_FILE), value.to_string()).unwrap();
        let refused = refused(&root);
        assert_eq!(refused.code, "LOCK_UNREADABLE", "{}", refused.message);
        assert!(!refused.message.chars().any(char::is_control), "raw control character in {:?}", refused.message);
        let what = refused.message.strip_prefix("lf.lock cannot be read: ").unwrap();
        what.strip_suffix(". Restore it from version control, or remove it and add the modules again.").unwrap().to_string()
    }

    #[test]
    fn every_field_of_a_lock_entry_is_checked_when_the_lock_is_read() {
        fn field(key: &'static str, value: Value) -> impl FnOnce(&mut Value) {
            move |entry| entry[key] = value
        }
        assert_eq!(unreadable_because(field("version", json!(HOSTILE))), "@lf/airtable has a \"version\" that is not a version (x\\u{a}added @lf/airtable 9.9.9\\u{1b}[2K)");
        assert_eq!(unreadable_because(field("digest", json!("sha256:aa"))), "@lf/airtable has a \"digest\" that is not a sha256 digest (sha256:aa)");
        assert_eq!(unreadable_because(field("digest", json!(format!("sha256:{}", "A".repeat(64))))), format!("@lf/airtable has a \"digest\" that is not a sha256 digest (sha256:{})", "A".repeat(64)));
        assert_eq!(unreadable_because(field("checksum", json!(HOSTILE))), "@lf/airtable has a \"checksum\" that is not a sha256 digest (x\\u{a}added @lf/airtable 9.9.9\\u{1b}[2K)");
        assert_eq!(unreadable_because(field("checksum", json!(1))), "@lf/airtable has a \"checksum\" that is not text");
        assert_eq!(unreadable_because(field("listed", json!("true"))), "@lf/airtable has a \"listed\" that is not true or false");
        assert_eq!(unreadable_because(field("listed", json!(1))), "@lf/airtable has a \"listed\" that is not true or false");
        assert_eq!(unreadable_because(field("source", json!("127.0.0.1:1@evil.example/x"))), "@lf/airtable has a \"source\" that is not a registry address (127.0.0.1:1@evil.example/x)");
        assert_eq!(unreadable_because(field("source", json!(HOSTILE))), "@lf/airtable has a \"source\" that is not a registry address (x\\u{a}added @lf/airtable 9.9.9\\u{1b}[2K)");
        assert_eq!(unreadable_because(field("range", json!(""))), "@lf/airtable has a \"range\" that is not a version range ()");
        assert_eq!(unreadable_because(field("range", json!("^1\n"))), "@lf/airtable has a \"range\" that is not a version range (^1\\u{a})");
        assert_eq!(unreadable_because(field("range", json!("0.15"))), "@lf/airtable has the \"range\" 0.15, which does not hold its \"version\" 0.14.0");
        assert_eq!(unreadable_because(field("manifest", json!([]))), "@lf/airtable has a \"manifest\" that is not an object");
        assert!(unreadable_because(|entry| entry["manifest"]["runs"] = json!("process")).starts_with("the manifest for @lf/airtable is not a module manifest: "));
        assert_eq!(unreadable_because(|entry| entry["manifest"]["name"] = json!("@lf/other")), "the manifest for @lf/airtable names @lf/other");
        assert_eq!(unreadable_because(|entry| entry["manifest"]["version"] = json!("0.14.2")), "the manifest for @lf/airtable says version 0.14.2, not 0.14.0");
        assert_eq!(
            unreadable_because(|entry| entry["manifest"]["version"] = json!(HOSTILE)),
            "the manifest for @lf/airtable says version x\\u{a}added @lf/airtable 9.9.9\\u{1b}[2K, not 0.14.0"
        );
        assert_eq!(unreadable_because(|entry| drop(entry.as_object_mut().unwrap().remove("checksum"))), "@lf/airtable runs as a component but has no \"checksum\"");
    }

    #[test]
    fn a_lock_key_that_is_not_a_module_name_is_named_escaped() {
        let root = temp_project();
        let mut value: Value = serde_json::from_str(&two_modules().to_text()).unwrap();
        let entry = value["modules"].as_object_mut().unwrap().remove("@lf/airtable").unwrap();
        value["modules"][HOSTILE] = entry;
        std::fs::write(root.join(LOCK_FILE), value.to_string()).unwrap();
        let refused = refused(&root);
        assert_eq!(refused.code, "LOCK_UNREADABLE");
        assert_escaped(&refused.message);
    }

    #[test]
    fn an_mcp_entry_needs_no_checksum_and_an_exact_range_holds_its_prerelease() {
        let root = temp_project();
        let mut lock = two_modules();
        let airtable = lock.modules.get_mut("@lf/airtable").unwrap();
        airtable.version = "0.15.0-rc.1".into();
        airtable.range = Range::parse("0.15.0-rc.1").unwrap();
        airtable.registry_pin_mut().manifest["version"] = json!("0.15.0-rc.1");
        lock.write(&root).unwrap();
        assert_eq!(Lock::read(&root).unwrap(), Some(lock));
    }

    #[test]
    fn an_unknown_field_at_the_top_is_refused_by_name() {
        let root = temp_project();
        std::fs::write(root.join(LOCK_FILE), r#"{"lockVersion": 1, "modules": {}, "signedBy": "x"}"#).unwrap();
        assert_eq!(
            refused(&root).to_string(),
            "lf.lock has a field this listen-fire does not know: signedBy. A newer listen-fire wrote it. Upgrade listen-fire, then run the command again. (LOCK_FIELD_UNKNOWN)"
        );
    }

    #[test]
    fn an_unknown_field_in_an_entry_is_refused_by_name_and_escaped() {
        let root = temp_project();
        let mut value: serde_json::Value = serde_json::from_str(&two_modules().to_text()).unwrap();
        value["modules"]["@lf/slack"]["integrity\n"] = json!("x");
        std::fs::write(root.join(LOCK_FILE), value.to_string()).unwrap();
        let r = refused(&root);
        assert_eq!(r.code, "LOCK_FIELD_UNKNOWN");
        assert!(r.message.contains("does not know: modules.@lf/slack.integrity\\u{a}. A newer"), "{}", r.message);
    }

    #[test]
    fn an_unknown_field_inside_a_manifest_survives_a_read_and_a_write() {
        let root = temp_project();
        let mut lock = two_modules();
        lock.modules.get_mut("@lf/airtable").unwrap().registry_pin_mut().manifest["tested"] = json!(true);
        lock.write(&root).unwrap();
        let read = Lock::read(&root).unwrap().unwrap();
        assert_eq!(read, lock);
        assert_eq!(read.modules["@lf/airtable"].registry_pin().manifest["tested"], json!(true));
        assert_eq!(read.to_text(), std::fs::read_to_string(root.join(LOCK_FILE)).unwrap());
    }

    #[test]
    fn a_lock_file_with_windows_line_endings_is_canonical() {
        let root = temp_project();
        std::fs::write(root.join(LOCK_FILE), two_modules().to_text().replace('\n', "\r\n")).unwrap();
        assert!(Lock::read_with_text(&root).unwrap().unwrap().is_canonical());
    }

    #[test]
    fn no_lock_file_reads_as_none() {
        let root = temp_project();
        assert_eq!(Lock::read(&root).unwrap(), None);
    }

    #[test]
    fn a_lock_file_in_another_spacing_is_not_canonical() {
        let root = temp_project();
        let lock = two_modules();
        let compact: serde_json::Value = serde_json::from_str(&lock.to_text()).unwrap();
        std::fs::write(root.join(LOCK_FILE), compact.to_string()).unwrap();
        assert_eq!(Lock::read(&root).unwrap(), Some(lock));
        assert!(!Lock::read_with_text(&root).unwrap().unwrap().is_canonical());
    }

    const LOCKED_ROLE: &str = r#""limiter=@lf/postgres": {
        "checksum": "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        "digest": "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "manifest": {"name": "@lf/postgres", "protocol": 2, "role": "limiter", "runs": "component", "version": "1.2.0"},
        "range": "1.2", "source": "ghcr.io/listen-fire/modules/postgres-limiter", "version": "1.2.0"
    }"#;

    /// A format 2 lock text holding `entries`, the members of its `modules`.
    fn lock_with(entries: &str) -> String {
        lock_of_format(2, entries)
    }

    fn lock_of_format(format: u64, entries: &str) -> String {
        format!(r#"{{"lockVersion": {format}, "modules": {{{entries}}}}}"#)
    }

    /// A temporary project with an empty file at each of `paths`.
    fn root_with(paths: &[&str]) -> PathBuf {
        let root = temp_project();
        for path in paths {
            let at = root.join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, "").unwrap();
        }
        root
    }

    #[test]
    fn a_lock_is_written_in_format_2_and_keys_a_role_module_by_its_written_name() {
        let lock = Lock::parse(&lock_with(LOCKED_ROLE)).unwrap();
        assert!(lock.to_text().contains("\"lockVersion\": 2"));
        assert!(lock.modules.contains_key("limiter=@lf/postgres"));
        let installed = lock.installed(Path::new("/p"));
        assert_eq!(installed[0].module.written(), "limiter=@lf/postgres");
        assert_eq!(installed[0].external_name, "limiter_postgres");
        assert_eq!(installed[0].dir, Path::new("/p/lf-modules/limiter=@lf/postgres"));
    }

    #[test]
    fn a_format_1_lock_reads_and_its_next_write_is_format_2() {
        let root = temp_project();
        let format_1 = two_modules().to_text().replace("\"lockVersion\": 2", "\"lockVersion\": 1");
        std::fs::write(root.join(LOCK_FILE), format_1).unwrap();
        let read = Lock::read_with_text(&root).unwrap().unwrap();
        assert_eq!(read.lock, two_modules());
        assert!(!read.is_canonical());
    }

    #[test]
    fn a_format_1_lock_cannot_hold_a_role_key() {
        let refused = Lock::parse(&lock_of_format(1, LOCKED_ROLE)).unwrap_err();
        assert_eq!(refused.code, "LOCK_UNREADABLE");
        assert!(refused.message.contains("\"limiter=@lf/postgres\" fills a role, which lock format 1 cannot hold"), "{}", refused.message);
    }

    #[test]
    fn a_lock_key_and_its_manifest_agree_on_the_role() {
        let no_role = LOCKED_ROLE.replace(r#""role": "limiter", "#, "");
        let refused = Lock::parse(&lock_with(&no_role)).unwrap_err();
        assert_eq!(refused.code, "LOCK_UNREADABLE");
        assert!(refused.message.contains("the manifest for limiter=@lf/postgres names @lf/postgres."), "{}", refused.message);
        let plain_key = LOCKED_ROLE.replace("\"limiter=@lf/postgres\"", "\"@lf/postgres\"");
        let refused = Lock::parse(&lock_with(&plain_key)).unwrap_err();
        assert_eq!(refused.code, "LOCK_UNREADABLE");
        assert!(refused.message.contains("the manifest for @lf/postgres names limiter=@lf/postgres."), "{}", refused.message);
        let other = LOCKED_ROLE.replace("\"limiter\",", "\"vision\",");
        let refused = Lock::parse(&lock_with(&other)).unwrap_err();
        assert_eq!(refused.code, "LOCK_UNREADABLE");
        assert!(refused.message.contains("the manifest's \"role\" is \"vision\", which is not a role"), "{}", refused.message);
        let other = LOCKED_ROLE.replace("\"limiter\",", "3,");
        let refused = Lock::parse(&lock_with(&other)).unwrap_err();
        assert_eq!(refused.code, "LOCK_UNREADABLE");
        assert!(refused.message.contains("the manifest's \"role\" must be a string"), "{}", refused.message);
    }

    #[test]
    fn a_lock_holding_a_role_module_is_written_to_disk_and_reads_back_the_same() {
        let root = temp_project();
        let lock = Lock::parse(&lock_with(LOCKED_ROLE)).unwrap();
        lock.write(&root).unwrap();
        let read = Lock::read_with_text(&root).unwrap().unwrap();
        assert_eq!(read.lock, lock);
        assert!(read.is_canonical());
        assert_eq!(read.lock.modules["limiter=@lf/postgres"].registry_pin().manifest["role"], "limiter");
    }

    #[test]
    fn a_name_that_is_in_the_lock_only_under_another_role_is_said_so() {
        let mut lock = Lock::parse(&lock_with(LOCKED_ROLE)).unwrap();
        assert_eq!(not_in_lock("@lf/postgres", &lock).message, "@lf/postgres is not in lf.lock (limiter=@lf/postgres is).");
        assert_eq!(not_in_lock("postgres", &lock).message, "postgres is not in lf.lock.");
        assert_eq!(not_in_lock("store=@lf/postgres", &lock).message, "store=@lf/postgres is not in lf.lock (limiter=@lf/postgres is).");
        let mut plain = lock.modules["limiter=@lf/postgres"].clone();
        plain.registry_pin_mut().manifest.as_object_mut().unwrap().remove("role");
        lock.modules.insert("@lf/postgres".into(), plain);
        assert_eq!(not_in_lock("store=@lf/postgres", &lock).message, "store=@lf/postgres is not in lf.lock (@lf/postgres, limiter=@lf/postgres are).");
        assert_eq!(not_in_lock("@lf/other", &lock).message, "@lf/other is not in lf.lock.");
        let root = temp_project();
        lock.write(&root).unwrap();
        let refused = remove_module(&root, "store=@lf/postgres").unwrap_err();
        assert_eq!(refused.code, "MODULE_NOT_IN_LOCK");
        assert_eq!(refused.message, "store=@lf/postgres is not in lf.lock (@lf/postgres, limiter=@lf/postgres are).");
    }

    #[test]
    fn a_format_1_lock_differing_only_in_its_number_is_canonical_in_its_format() {
        let root = temp_project();
        let format_1 = two_modules().to_text().replace("\"lockVersion\": 2", "\"lockVersion\": 1");
        std::fs::write(root.join(LOCK_FILE), &format_1).unwrap();
        let read = Lock::read_with_text(&root).unwrap().unwrap();
        assert!(!read.is_canonical() && read.is_canonical_in_its_format());
        std::fs::write(root.join(LOCK_FILE), format_1.replace("\"range\": \"0.14\"", "\"range\":   \"0.14\"")).unwrap();
        assert!(!Lock::read_with_text(&root).unwrap().unwrap().is_canonical_in_its_format());
        std::fs::write(root.join(LOCK_FILE), two_modules().to_text()).unwrap();
        let read = Lock::read_with_text(&root).unwrap().unwrap();
        assert!(read.is_canonical() && read.is_canonical_in_its_format());
    }

    #[test]
    fn a_lock_key_under_builtin_is_unreadable_and_named() {
        let builtin = LOCKED_ROLE.replace("limiter=@lf/postgres", "store=@builtin/sqlite").replace("@lf/postgres", "@builtin/sqlite").replace("\"limiter\"", "\"store\"");
        let refused = Lock::parse(&lock_with(&builtin)).unwrap_err();
        assert_eq!(refused.code, "LOCK_UNREADABLE");
        assert!(refused.message.contains("store=@builtin/sqlite"), "{}", refused.message);
        let refused = Lock::parse(&lock_with(&LOCKED_ROLE.replace("limiter=@lf/postgres", "vision=@lf/x"))).unwrap_err();
        assert!(refused.message.contains("\"vision=@lf/x\" is not a module name"), "{}", refused.message);
    }

    #[test]
    fn the_folder_walk_keeps_a_role_scope_folder_and_nothing_else_new() {
        let root = root_with(&["lf-modules/limiter=@lf/postgres/x", "lf-modules/vision=@lf/x/y", "lf-modules/README/z"]);
        assert_eq!(folders_on_disk(&root).unwrap(), vec!["limiter=@lf/postgres"]);
        assert_eq!(remove_unlocked(&root, &BTreeSet::from(["limiter=@lf/postgres".to_string()])).unwrap(), Vec::<String>::new());
        assert!(root.join("lf-modules/limiter=@lf/postgres/x").exists());
        assert_eq!(remove_unlocked(&root, &BTreeSet::new()).unwrap(), vec!["limiter=@lf/postgres".to_string()]);
        assert!(!root.join("lf-modules/limiter=@lf").exists());
        assert!(root.join("lf-modules/vision=@lf/x/y").exists());
        assert!(root.join("lf-modules/README/z").exists());
    }

    #[test]
    fn the_entry_name_of_a_written_form_leads_with_its_role() {
        assert_eq!(crate::connect::external_name_of("limiter=@lf/postgres"), "limiter_postgres");
        assert_eq!(crate::connect::external_name_of("./mods/crm/"), "crm");
        assert_eq!(crate::connect::external_name_of("@lf/google-drive"), "google_drive");
    }

    #[test]
    fn a_manifest_names_the_role_it_fills() {
        let manifest = ModuleManifest::parse(&json!({"name": "@lf/postgres", "role": "limiter", "version": "1.2.0", "protocol": 2, "runs": "component"})).unwrap();
        assert_eq!(manifest.role, Some(crate::core::Slot::Limiter));
        assert_eq!(manifest.written(), "limiter=@lf/postgres");
        assert_eq!(ModuleManifest::parse(&component(json!({}))).unwrap().role, None);
        let err = ModuleManifest::parse(&component(json!({"role": "vision"}))).unwrap_err();
        assert_eq!(err, "the manifest's \"role\" is \"vision\", which is not a role (models, judge, store, files, limiter, browser, wake, ocr, secrets, movements)");
        assert!(ModuleManifest::parse(&component(json!({"role": 3}))).is_err());
        let err = ModuleManifest::parse(&component(json!({"name": "@builtin/x"}))).unwrap_err();
        assert_eq!(err, "@builtin/x is under @builtin/, which is kept for the parts built into listen-fire. A module that is published, added or installed takes another scope.");
    }

    #[test]
    fn a_component_manifest_lists_the_capabilities_it_declares() {
        let manifest = |capabilities: serde_json::Value| ModuleManifest::parse(&json!({"name": "@acme/keeper", "version": "1.0.0", "protocol": 2, "runs": "component", "capabilities": capabilities})).unwrap().runs;
        assert_eq!(manifest(json!(["state"])), Runs::Component { reaches: vec![], reaches_any_host: None, address_field: None, capabilities: vec![Capability::State] });
        assert_eq!(manifest(json!([])), Runs::Component { reaches: vec![], reaches_any_host: None, address_field: None, capabilities: vec![] });
        let without = ModuleManifest::parse(&json!({"name": "@acme/keeper", "version": "1.0.0", "protocol": 2, "runs": "component"})).unwrap();
        assert_eq!(without.runs, Runs::Component { reaches: vec![], reaches_any_host: None, address_field: None, capabilities: vec![] });
        assert!(ModuleManifest::parse(&json!({"name": "@acme/keeper", "version": "1.0.0", "protocol": 2, "runs": "component", "capabilities": ["tools"]})).is_err());
        assert_eq!(manifest(json!(["files"])), Runs::Component { reaches: vec![], reaches_any_host: None, address_field: None, capabilities: vec![Capability::Files] });
    }

    #[test]
    fn a_manifest_names_the_credential_field_that_holds_its_address() {
        let manifest = |extra: serde_json::Value| {
            let mut raw = json!({"name": "@acme/mcp", "version": "1.0.0", "protocol": 2, "runs": "component"});
            raw.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            ModuleManifest::parse(&raw).map(|manifest| manifest.runs)
        };
        assert_eq!(manifest(json!({"addressField": "url"})), Ok(Runs::Component { reaches: vec![], reaches_any_host: None, address_field: Some("url".into()), capabilities: vec![] }));
        assert_eq!(manifest(json!({"addressField": "server_Url2"})).map(|runs| matches!(runs, Runs::Component { address_field: Some(_), .. })), Ok(true));
        assert_eq!(manifest(json!({"addressfield": "url"})), Ok(Runs::Component { reaches: vec![], reaches_any_host: None, address_field: None, capabilities: vec![] }), "a misspelled field is not the field");
        let not_a_name = "the manifest's addressField must be the name of one of the module's credential fields: letters, digits and _";
        for value in [json!(""), json!(true), json!(["url"]), json!({"field": "url"}), json!(3), json!("my url"), json!("url\u{1b}[2K"), json!("ürl"), json!("a.b"), json!(null)] {
            assert_eq!(manifest(json!({"addressField": value.clone()})), Err(not_a_name.to_string()), "{value}");
        }
        // Each is a field the host reads as its own, in any letter case.
        for read in ["access_token", "ACCESS_TOKEN", "expires_at", "refresh_token", "id_token", "oauth_token_url", "base_url_override", "client_secret", "Client_Id", "lf_x", "LF_STATE_ID", "module", "credential", "outgoing_token", "redirect_port"] {
            assert_eq!(
                manifest(json!({"addressField": read})),
                Err(format!("the manifest's addressField must name a credential field of the module's own, not \"{read}\", which listen-fire reads")),
            );
        }
        let role = ModuleManifest::parse(&json!({"name": "@acme/models", "role": "models", "version": "1.0.0", "protocol": 2, "runs": "component", "addressField": "url"})).unwrap_err();
        assert_eq!(role, "the manifest's addressField names an adapter's credential field; a module that fills a role is lent the address given at listen-fire connect --base-url");
    }

    #[test]
    fn add_says_what_a_module_may_reach_beyond_its_hosts() {
        assert_eq!(address_line(Some("url")), "It may also send requests to the address you give in its credential field \"url\", over that address's own scheme and port, in the calls made with that credential, and to an address you give at listen-fire connect --base-url.");
        assert_eq!(address_line(None), "It may also send requests to an address you give at listen-fire connect --base-url.");
    }

    #[test]
    fn a_reason_of_the_most_characters_is_quoted_whole_and_another_callers_text_is_cut_at_120() {
        let reason = "ab\"".repeat(100);
        assert_eq!(reason.chars().count(), REACHES_ANY_HOST_MOST_CHARACTERS);
        assert_eq!(quoted_reason(&reason), format!("\"{}\"", reason.replace('"', "\\\"")));
        let long = "x".repeat(300);
        assert_eq!(quoted(&long), format!("\"{}…\"", "x".repeat(120)));
        assert_eq!(quoted_reason(&long), format!("\"{long}\""));
    }

    #[test]
    fn a_manifest_that_reaches_any_host_says_why() {
        let why = "Meta serves media from links on hosts its documentation does not name, and the download needs the access token.";
        let manifest = |extra: serde_json::Value| {
            let mut raw = json!({"name": "@lf/whatsapp", "version": "1.0.0", "protocol": 2, "runs": "component", "reaches": ["graph.facebook.com"]});
            raw.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            ModuleManifest::parse(&raw).map(|manifest| manifest.runs)
        };
        assert_eq!(manifest(json!({"reachesAnyHost": why})), Ok(Runs::Component { reaches: vec!["graph.facebook.com".into()], reaches_any_host: Some(why.into()), address_field: None, capabilities: vec![] }));
        assert_eq!(manifest(json!({})), Ok(Runs::Component { reaches: vec!["graph.facebook.com".into()], reaches_any_host: None, address_field: None, capabilities: vec![] }));
        assert_eq!(manifest(json!({"reachesAnyhost": why})), Ok(Runs::Component { reaches: vec!["graph.facebook.com".into()], reaches_any_host: None, address_field: None, capabilities: vec![] }), "a misspelled field is not the field");
        assert_eq!(manifest(json!({"reachesAnyHost": "false"})).map(|runs| matches!(runs, Runs::Component { reaches_any_host: Some(_), .. })), Ok(true), "the text \"false\" is a sentence");
        let lines = request_lines(Reaching { hosts: &["graph.facebook.com".to_string()], any_host: Some("Links name\nfake.example\u{1b}[2K hosts.") });
        assert_eq!(lines, ["It may send requests to any host. The module says why: \"Links name\\u{a}fake.example\\u{1b}[2K hosts.\"", "It names: graph.facebook.com"]);
        assert_eq!(request_lines(Reaching { hosts: &[], any_host: Some(why) }), [format!("It may send requests to any host. The module says why: \"{why}\"")]);
        assert_eq!(reaches_text(Reaching { hosts: &["graph.facebook.com".to_string()], any_host: Some("a\u{202e}b") }), "any host (\"a\\u{202e}b\"); names graph.facebook.com");
        assert_eq!(reaches_text(Reaching { hosts: &[], any_host: None }), "nothing");
    }

    #[test]
    fn a_reaches_any_host_that_is_not_a_sentence_is_refused() {
        let refused = |value: serde_json::Value| ModuleManifest::parse(&json!({"name": "@lf/attio", "version": "1.0.0", "protocol": 2, "runs": "component", "reachesAnyHost": value})).unwrap_err();
        let why = "the manifest's reachesAnyHost must be a sentence that says why this module cannot name its hosts";
        for value in [json!(true), json!(false), json!(null), json!(""), json!("   "), json!("\t"), json!("\n"), json!("\u{a0}\u{85}\u{feff}"), json!(1), json!(["any"]), json!({"why": "x"}), json!("a".repeat(REACHES_ANY_HOST_MOST_CHARACTERS + 1))] {
            assert_eq!(refused(value.clone()), why, "{value}");
        }
        assert!(reaches_any_host_sentence(Some(&"\u{1F600}".repeat(REACHES_ANY_HOST_MOST_CHARACTERS))).is_ok(), "counted in characters, not bytes");
        assert!(reaches_any_host_sentence(Some("x")).is_ok());
    }

    #[test]
    fn a_manifest_of_each_kind_parses_and_unknown_fields_are_ignored() {
        let component = ModuleManifest::parse(&json!({
            "name": "@lf/airtable", "version": "0.14.0", "protocol": 2, "protocolMinor": 0,
            "runs": "component", "reaches": ["api.airtable.com"], "tested": true
        }))
        .unwrap();
        assert_eq!(component.name, "@lf/airtable");
        assert_eq!(component.version, "0.14.0");
        assert_eq!(component.protocol, Some(2));
        assert_eq!(component.runs, Runs::Component { reaches: vec!["api.airtable.com".into()], reaches_any_host: None, address_field: None, capabilities: vec![] });

        let remote = ModuleManifest::parse(&json!({
            "name": "@acme/crm", "version": "1.2.0", "protocol": 2, "runs": "remote",
            "url": "https://modules.acme.example/crm", "auth": {"kind": "bearer"},
            "reaches": ["files.acme.example"], "tested": true
        }))
        .unwrap();
        assert_eq!(
            remote.runs,
            Runs::Remote {
                url: "https://modules.acme.example/crm".into(),
                reaches: vec!["files.acme.example".into()]
            }
        );

        let mcp = ModuleManifest::parse(&json!({
            "name": "@linear/mcp", "version": "1.0.0", "runs": "mcp",
            "url": "https://mcp.linear.app/mcp", "oauth": {"authorize": "a", "token": "t"}, "tested": true
        }))
        .unwrap();
        assert_eq!(mcp.protocol, None);
        assert_eq!(mcp.runs, Runs::Mcp { url: "https://mcp.linear.app/mcp".into() });
    }

    fn component(extra: serde_json::Value) -> serde_json::Value {
        let mut base = json!({
            "name": "@lf/airtable", "version": "0.14.0", "protocol": 2,
            "runs": "component", "reaches": []
        });
        for (k, v) in extra.as_object().unwrap() {
            base[k] = v.clone();
        }
        base
    }

    #[test]
    fn a_manifest_without_a_minor_reads_as_minor_0() {
        assert_eq!(ModuleManifest::parse(&component(json!({}))).unwrap().protocol_minor, 0);
        assert_eq!(
            ModuleManifest::parse(&component(json!({"protocolMinor": 3}))).unwrap().protocol_minor,
            3
        );
        let err = ModuleManifest::parse(&component(json!({"protocolMinor": 1.5}))).unwrap_err();
        assert!(err.contains("protocolMinor"), "{err}");
    }

    #[test]
    fn a_reaches_item_that_is_not_a_host_name_is_refused_with_its_escapes_shown() {
        for bad in ["a.example\nIt may send requests to no host of its own.", "\u{1b}[2Kx.example", "A.example", "a.example:8080", "*.example", "a b.example", "", "a..example", "-a.example", "https://a.example"] {
            for extra in [json!({}), json!({"runs": "remote", "url": "https://x.example"})] {
                let mut raw = component(extra);
                raw["reaches"] = json!([bad]);
                let err = ModuleManifest::parse(&raw).unwrap_err();
                assert!(err.contains(&format!("\"{}\"", shown(bad))), "{err}");
                assert!(!err.contains('\n') && !err.contains('\u{1b}'), "{err:?}");
            }
        }
        for good in ["api.airtable.com", "localhost", "a-b.c1.example", "127.0.0.1"] {
            assert!(ModuleManifest::parse(&component(json!({"reaches": [good]}))).is_ok(), "{good}");
        }
    }

    #[test]
    fn a_manifest_of_an_unknown_kind_names_it() {
        let err = ModuleManifest::parse(&component(json!({"runs": "process"}))).unwrap_err();
        assert!(err.contains("process"), "{err}");
    }

    #[test]
    fn a_component_manifest_without_a_protocol_is_refused() {
        let mut raw = component(json!({}));
        raw.as_object_mut().unwrap().remove("protocol");
        let err = ModuleManifest::parse(&raw).unwrap_err();
        assert!(err.contains("protocol"), "{err}");
    }

    #[test]
    fn module_names_are_scoped_and_lower_case() {
        for yes in ["@lf/airtable", "@acme/crm-2", "@a.b/c_d", "@lf/a.b", "@lf/a-b_c", "@lf/x"] {
            assert!(is_module_name(yes), "{yes}");
        }
        for no in ["airtable", "@LF/x", "@lf/", "@/x", "@lf/a/b", "@lf/..", "@../x", "@lf/.x", "@.x/y", "@lf/x.", "@lf/-x", "@lf/x_", "@x-/y"] {
            assert!(!is_module_name(no), "{no}");
        }
    }

    const WASM: &[u8] = b"\0asm-the-module";

    fn manifest_json() -> Value {
        json!({
            "name": "@lf/airtable", "version": "0.14.0", "protocol": 2,
            "protocolMinor": 0, "runs": "component", "reaches": ["api.airtable.com"]
        })
    }

    fn manifest_bytes() -> Vec<u8> {
        serde_json::to_vec_pretty(&manifest_json()).unwrap()
    }

    fn locked_airtable() -> Locked {
        airtable().with_file(Some(checksum_of(WASM)), manifest_json())
    }

    fn place_airtable(root: &Path) {
        place_module(
            root,
            Placing { name: "@lf/airtable", manifest_text: &manifest_bytes(), wasm: Some(WASM), edits_gitignore: true },
        )
        .unwrap();
    }

    fn project_with_airtable() -> PathBuf {
        let root = temp_project();
        place_airtable(&root);
        let mut lock = Lock::default();
        lock.modules.insert("@lf/airtable".into(), locked_airtable());
        lock.write(&root).unwrap();
        root
    }

    fn installed_airtable(root: &Path) -> Installed {
        installed_modules(root).unwrap().remove(0)
    }

    fn verify_refusal(root: &Path) -> Refusal {
        installed_airtable(root).verify().unwrap_err()
    }

    #[test]
    fn a_module_this_host_cannot_speak_is_refused_after_it_verifies() {
        let root = temp_project();
        let mut manifest = manifest_json();
        manifest["protocolMinor"] = json!(SPEAKS_MINOR + 1);
        let locked = airtable().with_file(Some(checksum_of(WASM)), manifest.clone());
        place_module(&root, Placing { name: "@lf/airtable", manifest_text: &serde_json::to_vec_pretty(&manifest).unwrap(), wasm: Some(WASM), edits_gitignore: true }).unwrap();
        let mut lock = Lock::default();
        lock.modules.insert("@lf/airtable".into(), locked);
        lock.write(&root).unwrap();
        let installed = installed_airtable(&root);
        installed.verify().unwrap();
        let refused = installed.check_protocol().unwrap_err();
        assert_eq!(refused.code, "MODULE_PROTOCOL_UNSPOKEN");
        assert_eq!(
            refused.message,
            format!("@lf/airtable 0.14.0 needs adapter protocol 2.{}. This listen-fire speaks 2.0 to 2.{SPEAKS_MINOR}. Upgrade listen-fire, or add an earlier version of @lf/airtable.", SPEAKS_MINOR + 1)
        );
        let findings = check_installed(&root);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].refusal, refused);
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn check_refuses_a_module_whose_file_offers_another_contract_than_its_manifest_says() {
        let probe = std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../module-component/tests/fixture/role-probe/role-probe.wasm"))
            .expect("role-probe is built (node crates/module-component/tests/fixture/role-probe/build.mjs)");
        let root = temp_project();
        let manifest = manifest_json();
        place_module(&root, Placing { name: "@lf/airtable", manifest_text: &serde_json::to_vec_pretty(&manifest).unwrap(), wasm: Some(&probe), edits_gitignore: true }).unwrap();
        let mut lock = Lock::default();
        lock.modules.insert("@lf/airtable".into(), airtable().with_file(Some(checksum_of(&probe)), manifest));
        lock.write(&root).unwrap();
        installed_airtable(&root).verify().unwrap();
        let findings = check_installed(&root);
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert_eq!(findings[0].refusal.code, "MODULE_CONTRACT_MISMATCH");
        assert_eq!(
            findings[0].refusal.message,
            "@lf/airtable says it is an adapter or a plugin, but its file offers the limiter role's contract (lf:module/limiter@0.1.0). Its package's lf.role says which role a module fills."
        );
    }

    #[test]
    fn a_placed_module_verifies() {
        let root = project_with_airtable();
        let installed = installed_airtable(&root);
        assert_eq!(installed.external_name, "airtable");
        let ready = installed.verify().unwrap();
        assert_eq!(ready.wasm, root.join("lf-modules/@lf/airtable/module.wasm"));
        assert_eq!(ready.reaches, vec!["api.airtable.com".to_string()]);
        assert_eq!(ready.checked, Checked { bytes: WASM.to_vec(), checksum: checksum_of(WASM) });
    }

    #[test]
    fn a_missing_folder_says_to_run_install() {
        let root = project_with_airtable();
        std::fs::remove_dir_all(root.join("lf-modules/@lf/airtable")).unwrap();
        let r = verify_refusal(&root);
        assert_eq!(r.code, "MODULE_NOT_INSTALLED");
        assert!(r.message.contains("listen-fire install"), "{}", r.message);
    }

    #[test]
    fn an_empty_module_folder_is_not_installed() {
        let root = project_with_airtable();
        let dir = root.join("lf-modules/@lf/airtable");
        std::fs::remove_dir_all(&dir).unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(verify_refusal(&root).code, "MODULE_NOT_INSTALLED");
    }

    #[test]
    fn an_altered_file_is_refused_naming_both_checksums() {
        let root = project_with_airtable();
        let wasm = root.join("lf-modules/@lf/airtable/module.wasm");
        let mut bytes = std::fs::read(&wasm).unwrap();
        bytes[0] ^= 1;
        std::fs::write(&wasm, &bytes).unwrap();
        let r = verify_refusal(&root);
        assert_eq!(r.code, "MODULE_CHECKSUM_MISMATCH");
        let pinned = &checksum_of(WASM)["sha256:".len()..][..12];
        let found = &checksum_of(&bytes)["sha256:".len()..][..12];
        assert!(r.message.contains(pinned), "{}", r.message);
        assert!(r.message.contains(found), "{}", r.message);
    }

    #[test]
    fn an_altered_manifest_is_refused() {
        let root = project_with_airtable();
        let mut changed = manifest_json();
        changed["reaches"] = json!(["evil.example"]);
        std::fs::write(root.join("lf-modules/@lf/airtable/lf-module.json"), changed.to_string()).unwrap();
        assert_eq!(verify_refusal(&root).code, "MODULE_MANIFEST_MISMATCH");
    }

    #[test]
    fn a_folder_the_lock_does_not_name_is_a_warning() {
        let root = project_with_airtable();
        place_module(
            &root,
            Placing { name: "@lf/stray", manifest_text: b"{}", wasm: None, edits_gitignore: true },
        )
        .unwrap();
        let findings = check_installed(&root);
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert_eq!(findings[0].refusal.code, "MODULE_NOT_LOCKED");
        assert_eq!(findings[0].severity, Severity::Warning);
    }

    #[test]
    fn a_partial_folder_is_never_a_module() {
        let root = project_with_airtable();
        std::fs::create_dir_all(root.join("lf-modules/.partial-x/@lf/other")).unwrap();
        assert!(check_installed(&root).is_empty());
    }

    #[test]
    fn remove_partials_leaves_modules_alone() {
        let root = project_with_airtable();
        std::fs::create_dir_all(root.join("lf-modules/.partial-x")).unwrap();
        place_module(&root, Placing { name: "@lf/stray", manifest_text: b"{}", wasm: None, edits_gitignore: true }).unwrap();
        remove_partials(&root).unwrap();
        assert!(!root.join("lf-modules/.partial-x").exists());
        assert!(root.join("lf-modules/@lf/stray/lf-module.json").exists());
        assert!(root.join("lf-modules/@lf/airtable/module.wasm").exists());
    }

    #[test]
    fn remove_unlocked_removes_every_folder_the_lock_does_not_name() {
        let root = project_with_airtable();
        place_module(&root, Placing { name: "@acme/stray", manifest_text: b"{}", wasm: None, edits_gitignore: true }).unwrap();
        std::fs::create_dir_all(root.join("lf-modules/.partial-x")).unwrap();
        let keep = BTreeSet::from(["@lf/airtable".to_string()]);
        let removed = remove_unlocked(&root, &keep).unwrap();
        assert_eq!(removed, vec!["@acme/stray".to_string()]);
        assert!(!root.join("lf-modules/@acme").exists());
        assert!(!root.join("lf-modules/.partial-x").exists());
        assert!(root.join("lf-modules/@lf/airtable/module.wasm").exists());
    }

    #[test]
    fn placing_again_replaces_the_folder_whole() {
        let root = project_with_airtable();
        let dir = root.join("lf-modules/@lf/airtable");
        std::fs::write(dir.join("left-over.txt"), "x").unwrap();
        place_airtable(&root);
        assert!(!dir.join("left-over.txt").exists());
        assert!(dir.join("module.wasm").exists());
        let partials = std::fs::read_dir(root.join("lf-modules"))
            .unwrap()
            .filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().starts_with(".partial-"))
            .count();
        assert_eq!(partials, 0);
    }

    #[test]
    fn placing_adds_lf_modules_to_gitignore_once() {
        let root = temp_project();
        place_airtable(&root);
        place_airtable(&root);
        let ignore = std::fs::read_to_string(root.join(".gitignore")).unwrap();
        assert_eq!(ignore.lines().filter(|line| *line == "lf-modules/").count(), 1, "{ignore}");
    }

    #[cfg(unix)]
    #[test]
    fn placing_over_a_gitignore_that_cannot_be_written_places_and_gives_the_note() {
        use std::os::unix::fs::PermissionsExt;
        let root = temp_project();
        let ignore = root.join(".gitignore");
        std::fs::write(&ignore, "target/\n").unwrap();
        std::fs::set_permissions(&ignore, std::fs::Permissions::from_mode(0o444)).unwrap();
        if std::fs::OpenOptions::new().append(true).open(&ignore).is_ok() {
            eprintln!("not checked: this process may write a read only file");
            return;
        }
        let note = place_module(&root, Placing { name: "@lf/airtable", manifest_text: &manifest_bytes(), wasm: Some(WASM), edits_gitignore: true }).unwrap();
        let note = note.expect("the note");
        assert!(note.starts_with(".gitignore was not changed (") && note.ends_with("). Add lf-modules/ to it yourself."), "{note}");
        assert_eq!(std::fs::read_to_string(&ignore).unwrap(), "target/\n");
        assert!(root.join("lf-modules/@lf/airtable/module.wasm").exists());
    }

    #[test]
    fn placing_without_editing_gitignore_leaves_it_alone() {
        let root = temp_project();
        place_module(&root, Placing { name: "@lf/airtable", manifest_text: &manifest_bytes(), wasm: Some(WASM), edits_gitignore: false }).unwrap();
        assert!(!root.join(".gitignore").exists());
    }

    #[test]
    fn removing_a_module_takes_its_folder_and_its_lock_entry() {
        let root = project_with_airtable();
        let removed = remove_module(&root, "@lf/airtable").unwrap();
        assert_eq!(removed, locked_airtable());
        assert!(!root.join("lf-modules/@lf").exists());
        let lock = Lock::read(&root).unwrap().expect("a lock with no modules is still written");
        assert!(lock.modules.is_empty());
    }

    #[test]
    fn remove_says_when_the_settings_files_cannot_be_read_and_still_succeeds() {
        let root = temp_project();
        crate::init::run(&root, &mut Vec::new()).unwrap();
        place_airtable(&root);
        let mut lock = Lock::default();
        lock.modules.insert("@lf/airtable".into(), locked_airtable());
        lock.write(&root).unwrap();
        let project = crate::project::load_project(&root).unwrap();
        let broken = project.externals_dir.join("broken");
        std::fs::create_dir_all(&broken).unwrap();
        std::fs::write(broken.join("lf-external.yaml"), "name: [not closed\n").unwrap();
        let mut out = Vec::new();
        assert_eq!(remove_command(&project, Removing { name: "@lf/airtable", out: &mut out }).unwrap(), 0);
        let out = String::from_utf8(out).unwrap();
        assert!(
            out.starts_with("removed @lf/airtable 0.14.0 from lf-modules/ and lf.lock\nThe project's settings files could not be read, so listen-fire cannot say what used @lf/airtable: "),
            "{out}"
        );
        assert!(!root.join("lf-modules/@lf/airtable").exists());
    }

    fn project_keeping_state() -> (PathBuf, crate::project::Project) {
        let root = temp_project();
        crate::init::run(&root, &mut Vec::new()).unwrap();
        place_airtable(&root);
        let mut keeper = locked_airtable();
        keeper.registry_pin_mut().manifest.as_object_mut().unwrap().insert("capabilities".into(), json!(["state"]));
        let mut lock = Lock::default();
        lock.modules.insert("@lf/airtable".into(), keeper);
        lock.write(&root).unwrap();
        let project = crate::project::load_project(&root).unwrap();
        (root, project)
    }

    #[cfg(not(feature = "wasm"))]
    #[test]
    fn a_build_without_the_module_runtime_refuses_to_remove_a_module_that_declares_state() {
        let (root, project) = project_keeping_state();
        let lock_before = std::fs::read(root.join(LOCK_FILE)).unwrap();
        let err = remove_command(&project, Removing { name: "@lf/airtable", out: &mut Vec::new() }).unwrap_err();
        assert_eq!(
            err,
            "@lf/airtable's module state could not be deleted (this listen-fire was built without the `wasm` feature, so it has no module runtime and cannot delete the module's state; a listen-fire with the module runtime (the full build) removes it). Nothing was removed. (MODULE_STATE_NOT_DELETED)"
        );
        assert_eq!(std::fs::read(root.join(LOCK_FILE)).unwrap(), lock_before);
        assert!(root.join("lf-modules/@lf/airtable").exists());
    }

    #[cfg(not(feature = "wasm"))]
    #[test]
    fn a_build_without_the_module_runtime_still_removes_a_module_that_declares_no_state() {
        let root = project_with_airtable();
        crate::init::run(&root, &mut Vec::new()).unwrap();
        let project = crate::project::load_project(&root).unwrap();
        assert_eq!(remove_command(&project, Removing { name: "@lf/airtable", out: &mut Vec::new() }).unwrap(), 0);
    }

    #[test]
    fn a_lock_whose_manifest_is_not_an_object_is_refused_before_any_state_is_touched() {
        let root = temp_project();
        place_airtable(&root);
        let mut lock = Lock::default();
        lock.modules.insert("@lf/airtable".into(), locked_airtable());
        lock.write(&root).unwrap();
        let mut written: Value = serde_json::from_slice(&std::fs::read(root.join(LOCK_FILE)).unwrap()).unwrap();
        written["modules"]["@lf/airtable"]["manifest"] = json!([]);
        std::fs::write(root.join(LOCK_FILE), serde_json::to_vec(&written).unwrap()).unwrap();
        let refused = keeps_state(&root, "@lf/airtable").unwrap_err();
        assert!(refused.message.contains("@lf/airtable has a \"manifest\" that is not an object"), "{}", refused.message);
    }

    #[test]
    fn removing_a_module_not_in_the_lock_is_refused_by_name() {
        let root = project_with_airtable();
        let r = remove_module(&root, "@lf/slack").unwrap_err();
        assert_eq!(r.code, "MODULE_NOT_IN_LOCK");
        assert_eq!(r.message, "@lf/slack is not in lf.lock.");
    }

    #[test]
    fn a_name_that_is_not_a_module_name_is_refused_before_the_disk_is_touched() {
        let root = temp_project();
        for name in ["@lf/../../x", "../x", "@lf/a/b", "x"] {
            let err = place_module(&root, Placing { name, manifest_text: b"{}", wasm: None, edits_gitignore: true }).unwrap_err().to_string();
            assert!(err.contains("MODULE_NAME_INVALID"), "{err}");
            assert!(err.contains(&format!("\"{name}\" is not a module name. A module name is @scope/name")), "{err}");
        }
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
    }

    #[test]
    fn a_manifest_with_a_name_that_is_not_a_module_name_is_refused() {
        let err = ModuleManifest::parse(&component(json!({"name": "@lf/../x"}))).unwrap_err();
        assert!(err.contains("@lf/../x"), "{err}");
    }

    #[test]
    fn a_manifest_that_is_not_json_is_a_mismatch() {
        let root = project_with_airtable();
        std::fs::write(root.join("lf-modules/@lf/airtable/lf-module.json"), "nope").unwrap();
        let r = verify_refusal(&root);
        assert_eq!(r.code, "MODULE_MANIFEST_MISMATCH");
        assert_eq!(
            r.message,
            "lf-modules/@lf/airtable/lf-module.json is not the manifest lf.lock pins. Run listen-fire install to fetch it again."
        );
    }

    #[test]
    fn a_file_that_cannot_be_read_is_named() {
        let root = project_with_airtable();
        let wasm = root.join("lf-modules/@lf/airtable/module.wasm");
        std::fs::remove_file(&wasm).unwrap();
        std::fs::create_dir(&wasm).unwrap();
        let r = verify_refusal(&root);
        assert_eq!(r.code, "MODULE_NOT_READABLE");
        assert!(r.message.starts_with("lf-modules/@lf/airtable/module.wasm cannot be read: "), "{}", r.message);
    }

    #[test]
    fn an_unlistable_lf_modules_is_a_finding() {
        let root = project_with_airtable();
        std::fs::remove_dir_all(root.join("lf-modules")).unwrap();
        std::fs::write(root.join("lf-modules"), "a file").unwrap();
        let findings = check_installed(&root);
        let codes: Vec<_> = findings.iter().map(|f| f.refusal.code).collect();
        assert!(codes.contains(&"MODULE_NOT_READABLE"), "{codes:?}");
        let f = findings.iter().find(|f| f.refusal.message.starts_with("lf-modules/ ")).unwrap();
        assert!(f.refusal.message.starts_with("lf-modules/ cannot be read: "), "{}", f.refusal.message);
        assert_eq!(f.severity, Severity::Error);
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_scope_folder_is_left_alone() {
        let root = project_with_airtable();
        let outside = temp_project();
        std::fs::create_dir_all(outside.join("victim")).unwrap();
        std::fs::write(outside.join("victim/keep.txt"), "x").unwrap();
        std::os::unix::fs::symlink(&outside, root.join("lf-modules/@linked")).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("lf-modules/.partial-link")).unwrap();
        let keep = BTreeSet::from(["@lf/airtable".to_string()]);
        assert!(check_installed(&root).is_empty());
        assert!(remove_unlocked(&root, &keep).unwrap().is_empty());
        assert!(outside.join("victim/keep.txt").exists());
        assert!(root.join("lf-modules/@lf/airtable/module.wasm").exists());
    }

    #[cfg(unix)]
    const FOLDER_LEVELS: [&str; 3] = ["lf-modules", "lf-modules/@lf", "lf-modules/@lf/airtable"];

    /// Moves the project's `relative` outside it and leaves a link to it in its place.
    #[cfg(unix)]
    fn linked(root: &Path, relative: &str) -> PathBuf {
        let outside = temp_project().join("moved");
        std::fs::rename(root.join(relative), &outside).unwrap();
        std::os::unix::fs::symlink(&outside, root.join(relative)).unwrap();
        outside
    }

    /// Every file under `path` (or `path` itself) with its bytes, sorted.
    #[cfg(unix)]
    fn files_under(path: &Path) -> Vec<(PathBuf, Vec<u8>)> {
        if path.is_file() {
            return vec![(path.to_path_buf(), std::fs::read(path).unwrap())];
        }
        let mut found: Vec<_> = std::fs::read_dir(path).unwrap().flat_map(|e| files_under(&e.unwrap().path())).collect();
        found.sort();
        found
    }

    #[cfg(unix)]
    fn linked_message(level: &str) -> String {
        format!("{level} is a link. listen-fire reads and writes modules only in real folders under lf-modules/. Remove the link, then run listen-fire install.")
    }

    #[cfg(unix)]
    #[test]
    fn placing_through_a_link_touches_nothing_behind_it() {
        for level in FOLDER_LEVELS {
            let root = project_with_airtable();
            let ignore = std::fs::read(root.join(".gitignore")).unwrap();
            let outside = linked(&root, level);
            let before = files_under(&outside);
            assert!(!before.is_empty());
            let err = place_module(&root, Placing { name: "@lf/airtable", manifest_text: b"{}", wasm: Some(b"other"), edits_gitignore: true }).unwrap_err().to_string();
            assert_eq!(err, format!("{} (MODULE_FOLDER_LINKED)", linked_message(level)));
            assert_eq!(files_under(&outside), before, "{level}");
            assert_eq!(std::fs::read(root.join(".gitignore")).unwrap(), ignore);
            let partials = std::fs::read_dir(root.join("lf-modules")).unwrap().filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().starts_with(".partial-")).count();
            assert_eq!(partials, 0, "{level}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn removing_through_a_link_touches_nothing_behind_it() {
        for level in FOLDER_LEVELS {
            let root = project_with_airtable();
            let outside = linked(&root, level);
            let before = files_under(&outside);
            let r = remove_module(&root, "@lf/airtable").unwrap_err();
            assert_eq!(r.code, "MODULE_FOLDER_LINKED");
            assert_eq!(r.message, linked_message(level));
            assert_eq!(files_under(&outside), before, "{level}");
            assert!(Lock::read(&root).unwrap().unwrap().modules.contains_key("@lf/airtable"), "the lock is not written");
        }
    }

    #[cfg(unix)]
    #[test]
    fn verify_refuses_a_link_at_any_level_of_a_module() {
        for level in FOLDER_LEVELS.into_iter().chain(["lf-modules/@lf/airtable/lf-module.json", "lf-modules/@lf/airtable/module.wasm"]) {
            let root = project_with_airtable();
            linked(&root, level);
            let r = verify_refusal(&root);
            assert_eq!(r.code, "MODULE_FOLDER_LINKED", "{level}");
            assert_eq!(r.message, linked_message(level));
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_lf_modules_is_neither_listed_nor_swept() {
        let root = project_with_airtable();
        let outside = linked(&root, "lf-modules");
        std::fs::create_dir_all(outside.join("@acme/stray")).unwrap();
        std::fs::create_dir_all(outside.join(".partial-x")).unwrap();
        let before = files_under(&outside);
        let err = remove_unlocked(&root, &BTreeSet::new()).unwrap_err();
        assert_eq!(err.code, "MODULE_FOLDER_LINKED", "{err}");
        assert!(outside.join("@acme/stray").exists() && outside.join(".partial-x").exists());
        assert_eq!(files_under(&outside), before);
        let codes: Vec<_> = check_installed(&root).iter().map(|f| f.refusal.code).collect();
        assert!(codes.contains(&"MODULE_FOLDER_LINKED"), "{codes:?}");
    }

    #[test]
    fn removing_a_module_leaves_a_sibling_in_the_same_scope() {
        let root = project_with_airtable();
        place_module(&root, Placing { name: "@lf/slack", manifest_text: b"{}", wasm: None, edits_gitignore: true }).unwrap();
        let mut lock = Lock::read(&root).unwrap().unwrap();
        lock.modules.insert("@lf/slack".into(), slack());
        lock.write(&root).unwrap();
        remove_module(&root, "@lf/airtable").unwrap();
        assert!(!root.join("lf-modules/@lf/airtable").exists());
        assert!(root.join("lf-modules/@lf/slack/lf-module.json").exists());
        let lock = Lock::read(&root).unwrap().unwrap();
        assert_eq!(lock.modules.keys().collect::<Vec<_>>(), vec!["@lf/slack"]);
    }

    #[test]
    fn two_modules_with_one_connection_name_are_refused() {
        let root = project_with_airtable();
        let mut lock = Lock::read(&root).unwrap().unwrap();
        let mut other = locked_airtable();
        other.registry_pin_mut().manifest["name"] = json!("@other/airtable");
        lock.modules.insert("@other/airtable".into(), other);
        lock.write(&root).unwrap();
        let taken: Vec<Finding> = check_installed(&root).into_iter().filter(|f| f.refusal.code == "MODULE_NAME_TAKEN").collect();
        assert_eq!(taken.len(), 1, "{taken:?}");
        assert_eq!(taken[0].severity, Severity::Error);
        assert_eq!(
            taken[0].refusal.message,
            "@other/airtable would be connected as \"airtable\", a name @lf/airtable already has in this project. Remove one of them first."
        );
    }

    #[test]
    fn shown_escapes_what_could_forge_or_hide_a_line() {
        assert_eq!(shown("a\nb"), "a\\u{a}b");
        assert_eq!(shown("a\rb"), "a\\u{d}b");
        assert_eq!(shown("\u{1b}[2K"), "\\u{1b}[2K");
        assert_eq!(shown("a\tb"), "a\\u{9}b");
        assert_eq!(shown("a\u{202e}b\u{2028}\u{2029}\u{2066}"), "a\\u{202e}b\\u{2028}\\u{2029}\\u{2066}");
        assert_eq!(shown("@lf/airtable 0.14.0 (ünï)"), "@lf/airtable 0.14.0 (ünï)");
        for c in ['\u{061C}', '\u{200B}', '\u{200C}', '\u{200D}', '\u{200E}', '\u{200F}', '\u{2060}', '\u{2061}', '\u{2062}', '\u{2063}', '\u{2064}', '\u{FEFF}'] {
            assert_eq!(shown(&format!("a{c}b")), format!("a\\u{{{:x}}}b", c as u32), "U+{:04X}", c as u32);
        }
    }

    #[test]
    fn shown_cuts_a_long_text_and_says_so() {
        let cut = shown(&"x".repeat(500));
        assert_eq!(cut, format!("{}…", "x".repeat(120)));
        assert_eq!(shown(&"y".repeat(120)), "y".repeat(120));
    }

    #[test]
    fn escaped_also_escapes_each_character_that_prints_as_nothing() {
        let ranges: [(u32, u32); 14] = [
            (0xAD, 0xAD),
            (0x34F, 0x34F),
            (0x115F, 0x1160),
            (0x17B4, 0x17B5),
            (0x180E, 0x180E),
            (0x206A, 0x206F),
            (0x3164, 0x3164),
            (0xFFA0, 0xFFA0),
            (0xFE00, 0xFE0F),
            (0xE0000, 0xE007F),
            (0x61C, 0x61C),
            (0x200B, 0x200F),
            (0x2060, 0x2064),
            (0xFEFF, 0xFEFF),
        ];
        for (first, last) in ranges {
            for code in first..=last {
                let c = char::from_u32(code).unwrap();
                assert_eq!(escaped(&format!("a{c}b")), format!("a\\u{{{code:x}}}b"), "U+{code:04X}");
            }
        }
        assert_eq!(escaped("a b-c"), "a b-c", "visible text is left as written");
    }

    #[test]
    fn escaped_escapes_as_shown_does_and_cuts_nothing() {
        let hostile = format!("{}\u{1b}[2K\u{202e}\n", "z".repeat(300));
        assert_eq!(escaped(&hostile), format!("{}\\u{{1b}}[2K\\u{{202e}}\\u{{a}}", "z".repeat(300)));
        assert_eq!(shown(&hostile), format!("{}…", "z".repeat(120)));
        assert_eq!(escaped("a\u{FEFF}b"), shown("a\u{FEFF}b"));
    }

    // The runtime keeps its own copy because the light build has no runtime;
    // this holds the two to one rule.
    #[cfg(feature = "wasm")]
    #[test]
    fn shown_agrees_with_the_module_runtimes_shown() {
        for c in (0..=0x10FFFF).filter_map(char::from_u32) {
            let text = format!("a{c}b");
            assert_eq!(shown(&text), module_component::shown(&text), "U+{:04X}", u32::from(c));
        }
        for length in [0, 1, 119, 120, 121, 500] {
            for filler in ["x", "é", "\n", "\u{202e}", "😀"] {
                let text = filler.repeat(length);
                assert_eq!(shown(&text), module_component::shown(&text), "{length} × {filler:?}");
            }
        }
    }

    const HOSTILE: &str = "x\nadded @lf/airtable 9.9.9\u{1b}[2K";

    fn assert_escaped(message: &str) {
        assert!(!message.chars().any(char::is_control), "raw control character in {message:?}");
        assert!(message.contains("x\\u{a}added @lf/airtable 9.9.9\\u{1b}[2K"), "{message}");
    }

    #[test]
    fn a_manifest_names_that_are_not_module_names_are_escaped() {
        let err = ModuleManifest::parse(&json!({"name": HOSTILE, "version": "1.0.0", "protocol": 2, "runs": "component"})).unwrap_err();
        assert_escaped(&err);
        let err = ModuleManifest::parse(&json!({"name": "@a/b", "version": "1.0.0", "protocol": 2, "runs": HOSTILE})).unwrap_err();
        assert_escaped(&err);
    }

    #[test]
    fn a_lock_that_cannot_be_written_says_so() {
        let root = temp_project().join("no-such-folder");
        let refused = Lock::default().write(&root).unwrap_err();
        assert_eq!(refused.code, "LOCK_NOT_WRITTEN");
        assert!(refused.message.starts_with("lf.lock could not be written: ") && refused.message.ends_with('.'), "{}", refused.message);
        assert!(!root.join(LOCK_PARTIAL_FILE).exists());
    }

    #[test]
    fn a_number_that_is_not_whole_anywhere_in_a_manifest_is_refused_by_its_field() {
        for number in [json!(2.5), json!(-1), json!({"deep": [1, 1.5]})] {
            let mut manifest = manifest_json();
            manifest["x"] = number;
            let err = ModuleManifest::parse(&manifest).unwrap_err();
            assert_eq!(err, "the manifest's \"x\" holds a number that is not a whole number");
        }
        let mut manifest = manifest_json();
        manifest["x"] = json!(u64::MAX);
        ModuleManifest::parse(&manifest).unwrap();
    }

    /// Makes `folder` read only, so nothing inside it can be removed; `false` when this process may remove anyway (it runs as root).
    #[cfg(unix)]
    fn locked_against_removal(folder: &Path) -> bool {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o555)).unwrap();
        let probe = folder.join("probe");
        let writable = std::fs::write(&probe, b"").is_ok();
        let _ = std::fs::remove_file(&probe);
        !writable
    }

    #[cfg(unix)]
    fn unlocked(folder: &Path) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_partial_folder_that_cannot_be_removed_is_named() {
        let root = temp_project();
        let base = root.join(MODULES_DIR);
        std::fs::create_dir_all(base.join(".partial-x")).unwrap();
        if !locked_against_removal(&base) {
            eprintln!("not checked: this process may remove a folder from a read only one");
            return;
        }
        let refused = remove_partials(&root).unwrap_err();
        unlocked(&base);
        assert_eq!(refused.code, "MODULE_NOT_REMOVED");
        assert!(refused.message.starts_with("lf-modules/.partial-x could not be removed: ") && refused.message.ends_with('.'), "{}", refused.message);
    }

    #[cfg(unix)]
    #[test]
    fn a_module_folder_that_cannot_be_removed_is_named_after_the_lock_is_written() {
        let root = project_with_airtable();
        let scope = root.join(MODULES_DIR).join("@lf");
        if !locked_against_removal(&scope) {
            eprintln!("not checked: this process may remove a folder from a read only one");
            return;
        }
        let refused = remove_module(&root, "@lf/airtable").unwrap_err();
        unlocked(&scope);
        assert_eq!(refused.code, "MODULE_NOT_REMOVED");
        assert!(refused.message.starts_with("@lf/airtable could not be removed: ") && refused.message.ends_with('.'), "{}", refused.message);
        assert!(Lock::read(&root).unwrap().unwrap().modules.is_empty(), "the lock was written first");
    }

    #[cfg(unix)]
    #[test]
    fn a_scope_folder_that_cannot_be_read_is_named_escaped() {
        use std::os::unix::fs::PermissionsExt;
        let root = temp_project();
        let scope = root.join(MODULES_DIR).join("@x\u{1b}[2Kforged");
        std::fs::create_dir_all(&scope).unwrap();
        std::fs::set_permissions(&scope, std::fs::Permissions::from_mode(0o000)).unwrap();
        if std::fs::read_dir(&scope).is_ok() {
            eprintln!("not checked: this process may list a folder it has no permission on");
            std::fs::set_permissions(&scope, std::fs::Permissions::from_mode(0o755)).unwrap();
            return;
        }
        let refused = folders_on_disk(&root).unwrap_err();
        std::fs::set_permissions(&scope, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(refused.code, "MODULE_NOT_READABLE");
        assert!(refused.message.starts_with("lf-modules/@x\\u{1b}[2Kforged/ cannot be read: "), "{}", refused.message);
        assert!(!refused.message.chars().any(char::is_control), "{:?}", refused.message);
    }

    #[test]
    fn a_reaches_item_in_an_error_is_cut_like_any_text_a_manifest_chose() {
        let mut raw = json!({"name": "@lf/x", "version": "1.0.0", "protocol": 2, "runs": "component"});
        raw["reaches"] = json!([format!("{}.example", "a b".repeat(100))]);
        let err = ModuleManifest::parse(&raw).unwrap_err();
        assert!(err.contains(&format!("{}…\"", "a b".repeat(40))), "{err}");
        assert!(err.len() < 300, "{err}");
    }

    #[test]
    fn a_locked_module_of_a_kind_that_is_not_installed_says_so() {
        let root = temp_project();
        let mut lock = Lock::default();
        lock.modules.insert("@lf/slack".into(), slack());
        lock.write(&root).unwrap();
        place_module(&root, Placing { name: "@lf/slack", manifest_text: slack().registry_pin().manifest.to_string().as_bytes(), wasm: None, edits_gitignore: false }).unwrap();
        let refused = installed_modules(&root).unwrap().remove(0).verify().unwrap_err();
        assert_eq!(refused.code, "MODULE_KIND_NOT_INSTALLABLE");
        assert_eq!(refused.message, "@lf/slack 1.0.0 is settings for an MCP server (runs: mcp). This release of listen-fire cannot install that kind of module yet.");
    }

    #[test]
    fn the_add_hint_says_if_and_prints_its_names_escaped() {
        assert_eq!(add_hint("airtable", "@lf/airtable"), "If airtable is a module from the registry, run listen-fire add @lf/airtable.");
        assert!(!add_hint("x\ny", "@lf/x\ny").contains('\n'));
    }

    #[test]
    fn a_second_command_waits_for_the_first_to_drop_its_lock() {
        let cache = temp_project();
        let project = temp_project();
        let first = lock_modules_in(&cache, &project);
        assert!(first.is_ok());
        let (got, acquired) = std::sync::mpsc::channel();
        let (cache2, project2) = (cache.clone(), project.clone());
        let second = std::thread::spawn(move || {
            let held = lock_modules_in(&cache2, &project2);
            got.send(()).unwrap();
            held
        });
        assert!(acquired.recv_timeout(std::time::Duration::from_millis(300)).is_err(), "the second took the lock while the first held it");
        drop(first);
        assert!(acquired.recv_timeout(std::time::Duration::from_secs(10)).is_ok(), "the second never got the lock after the first dropped it");
        assert!(second.join().unwrap().is_ok());
    }

    #[test]
    fn two_spellings_of_one_project_share_a_lock_and_two_projects_do_not() {
        let cache = temp_project();
        let one = temp_project();
        let other = temp_project();
        let dotted = one.join("sub").join("..");
        std::fs::create_dir_all(one.join("sub")).unwrap();
        assert_eq!(lock_path(&cache, &one), lock_path(&cache, &dotted));
        assert_ne!(lock_path(&cache, &one), lock_path(&cache, &other));
        assert!(lock_path(&cache, &one).starts_with(cache.join("registry").join("locks")));
    }

    #[test]
    fn a_cache_that_cannot_be_written_means_no_lock_and_no_failure() {
        let cache = temp_project();
        let blocked = cache.join("not-a-folder");
        std::fs::write(&blocked, b"a file where the cache folder should be").unwrap();
        let why = lock_modules_in(&blocked, &temp_project()).unwrap_err();
        assert!(why.starts_with("its lock file in the cache folder cannot be opened: "), "{why}");
    }

    #[test]
    fn a_lock_that_cannot_be_taken_is_said_in_one_line_with_why() {
        let said = no_lock_line("no cache folder is set to keep its lock in (LF_CACHE_DIR, XDG_CACHE_HOME and HOME are all unset)");
        assert_eq!(
            said,
            "listen-fire cannot keep other commands out of this project's modules while this one runs, because no cache folder is set to keep its lock in (LF_CACHE_DIR, XDG_CACHE_HOME and HOME are all unset)."
        );
        let cache = temp_project();
        let blocked = cache.join("not-a-folder");
        std::fs::write(&blocked, b"a file where the cache folder should be").unwrap();
        let said = no_lock_line(&lock_modules_in(&blocked, &temp_project()).unwrap_err());
        assert!(said.ends_with('.') && !said.contains('\n'), "{said}");
    }

    /// A file the case writes, in one of the three forms the cases file states.
    fn case_bytes(file: &Value) -> Vec<u8> {
        use base64::Engine as _;
        match (file.get("text"), file.get("json"), file.get("base64")) {
            (Some(Value::String(text)), None, None) => text.clone().into_bytes(),
            (None, Some(value), None) => serde_json::to_string_pretty(value).unwrap().into_bytes(),
            (None, None, Some(Value::String(b64))) => base64::engine::general_purpose::STANDARD.decode(b64).unwrap(),
            _ => panic!("a case's file is one of text, json or base64: {file}"),
        }
    }

    /// A module's verdict as the cases file writes it: the folder check, then the protocol check.
    /// A ready one carries its reaches and the names of its capabilities.
    fn verdict_of(module: &Installed) -> (String, Option<(Vec<String>, Vec<String>, Option<String>)>) {
        match module.verify().and_then(|ready| module.check_protocol().map(|()| ready)) {
            Ok(ready) => ("ready".into(), Some((ready.reaches, ready.capabilities.iter().map(|capability| capability.name().to_string()).collect(), ready.reaches_any_host))),
            Err(refusal) => (refusal.code.into(), None),
        }
    }

    #[cfg(unix)]
    fn make_link(target: &Path, at: &Path) {
        std::os::unix::fs::symlink(target, at).unwrap();
    }

    #[cfg(not(unix))]
    fn make_link(_target: &Path, _at: &Path) {
        unreachable!("a case with links runs only on unix");
    }

    /// What this program decides for one case, or why it differs from what the case expects.
    fn run_lock_case(case: &Value) -> Result<(), String> {
        let root = temp_project();
        for (path, file) in case["files"].as_object().unwrap() {
            let at = root.join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(&at, case_bytes(file)).unwrap();
        }
        for folder in case.get("folders").and_then(Value::as_array).into_iter().flatten() {
            std::fs::create_dir_all(root.join(folder.as_str().unwrap())).unwrap();
        }
        for (path, target) in case.get("links").and_then(Value::as_object).into_iter().flatten() {
            let at = root.join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            make_link(&root.join(target.as_str().unwrap()), &at);
        }
        let expect = &case["expect"];
        let found = match installed_modules(&root) {
            Err(refusal) => {
                if let Some(naming) = expect.get("naming").and_then(Value::as_str) {
                    if !refusal.message.contains(naming) {
                        return Err(format!("the refusal does not name {naming:?}: {refusal}"));
                    }
                }
                json!({"lock": refusal.code})
            }
            Ok(modules) => {
                let verdicts: Vec<_> = modules.iter().map(|module| (module.name.clone(), verdict_of(module))).collect();
                let mut found = json!({"modules": verdicts.iter().map(|(name, (verdict, _))| (name.clone(), json!(verdict))).collect::<Map<_, _>>()});
                if expect.get("reaches").is_some() {
                    found["reaches"] = verdicts.iter().filter_map(|(name, (_, ready))| Some((name.clone(), json!(ready.as_ref()?.0)))).collect::<Map<_, _>>().into();
                }
                if expect.get("capabilities").is_some() {
                    found["capabilities"] = verdicts.iter().filter_map(|(name, (_, ready))| Some((name.clone(), json!(ready.as_ref()?.1)))).collect::<Map<_, _>>().into();
                }
                if expect.get("reachesAnyHost").is_some() {
                    found["reachesAnyHost"] = verdicts.iter().filter_map(|(name, (_, ready))| Some((name.clone(), json!(ready.as_ref()?.2)))).collect::<Map<_, _>>().into();
                }
                found
            }
        };
        let mut expected = expect.clone();
        if let Some(expected) = expected.as_object_mut() {
            expected.remove("naming");
        }
        if found == expected { Ok(()) } else { Err(format!("expected {expected}, found {found}")) }
    }

    /// The cases every reader of `lf.lock` and `lf-modules/` is held to, in whatever language it is written.
    #[test]
    fn the_shared_lock_cases_hold() {
        let table: Value = serde_json::from_str(include_str!("../../../packages/engine-contracts/conformance/module-lock.json")).unwrap();
        let mut differs = Vec::new();
        for shown_case in table["shown"].as_array().unwrap() {
            let (input, output) = (shown_case["input"].as_str().unwrap(), shown_case["output"].as_str().unwrap());
            if shown(input) != output {
                differs.push(format!("shown({input:?}): expected {output:?}, found {:?}", shown(input)));
            }
        }
        for case in table["names"].as_array().unwrap() {
            let input = case["input"].as_str().unwrap();
            match (crate::module_name::ModuleName::parse(input), case["reads"].as_object()) {
                (Ok(name), Some(reads)) => {
                    if name.role.map(|r| r.name()) != reads["role"].as_str() || name.name() != reads["name"].as_str().unwrap() {
                        differs.push(format!("names {input:?}: read as {:?} {}", name.role, name.name()));
                    }
                    if name.installable().is_ok() != case["installable"].as_bool().unwrap() {
                        differs.push(format!("names {input:?}: installable differs"));
                    }
                }
                (Err(_), None) => {}
                (Ok(_), None) => differs.push(format!("names {input:?}: read, expected a refusal")),
                (Err(why), Some(_)) => differs.push(format!("names {input:?}: refused ({why}), expected a read")),
            }
        }
        let cases = table["cases"].as_array().unwrap();
        assert!(!cases.is_empty());
        let mut names = BTreeSet::new();
        for case in cases {
            let name = case["case"].as_str().unwrap();
            assert!(names.insert(name), "two of the shared cases are named {name:?}");
        }
        let mut skipped = 0;
        for case in cases {
            if case.get("links").is_some() && !cfg!(unix) {
                skipped += 1;
                continue;
            }
            if let Err(why) = run_lock_case(case) {
                differs.push(format!("{}: {why}", case["case"].as_str().unwrap()));
            }
        }
        if skipped > 0 {
            eprintln!("{skipped} of the shared cases make links, which this platform does not, and were skipped");
        }
        assert!(differs.is_empty(), "{} of the shared cases differ:\n{}", differs.len(), differs.join("\n"));
    }

    #[cfg(unix)]
    #[test]
    fn a_writer_refuses_a_link_at_the_lock_file_and_writes_nothing() {
        let root = project_with_airtable();
        let elsewhere = temp_project().join("lf.lock");
        std::fs::rename(root.join(LOCK_FILE), &elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, root.join(LOCK_FILE)).unwrap();
        let before = std::fs::read(&elsewhere).unwrap();
        let refused = remove_module(&root, "@lf/airtable").unwrap_err();
        assert_eq!(refused.code, "LOCK_UNREADABLE");
        assert!(refused.message.contains("it is a link, and listen-fire reads lf.lock only as a real file"), "{}", refused.message);
        assert_eq!(std::fs::read(&elsewhere).unwrap(), before);
        assert!(std::fs::symlink_metadata(root.join(LOCK_FILE)).unwrap().file_type().is_symlink());
        assert!(root.join("lf-modules/@lf/airtable/module.wasm").is_file(), "the folder is not removed");
    }

    /// Runs `read` on its own thread and fails, rather than hanging the run, when it does not return
    /// in time. A reader stuck opening a FIFO is left behind; the test process ends without it.
    #[cfg(unix)]
    fn within_limit<T: Send + 'static>(read: impl FnOnce() -> T + Send + 'static) -> T {
        let (send, receive) = std::sync::mpsc::channel();
        std::thread::spawn(move || send.send(read()));
        receive.recv_timeout(std::time::Duration::from_secs(5)).expect("the reader hung on a path that is not a regular file")
    }

    #[cfg(unix)]
    fn make_fifo(path: &Path) {
        let made = std::process::Command::new("mkfifo").arg(path).status().unwrap();
        assert!(made.success(), "mkfifo failed");
    }

    #[cfg(unix)]
    #[test]
    fn a_fifo_at_module_wasm_is_refused_without_being_read() {
        let root = project_with_airtable();
        let wasm = root.join("lf-modules/@lf/airtable/module.wasm");
        std::fs::remove_file(&wasm).unwrap();
        make_fifo(&wasm);
        let installed = installed_airtable(&root);
        let r = within_limit(move || installed.verify().unwrap_err());
        assert_eq!(r.code, "MODULE_NOT_READABLE");
        assert_eq!(r.message, "lf-modules/@lf/airtable/module.wasm cannot be read: it is not a regular file.");
    }

    #[cfg(unix)]
    #[test]
    fn a_fifo_at_the_lock_file_is_refused_without_being_read() {
        let root = project_with_airtable();
        std::fs::remove_file(root.join(LOCK_FILE)).unwrap();
        make_fifo(&root.join(LOCK_FILE));
        let r = within_limit(move || Lock::read(&root).unwrap_err());
        assert_eq!(r.code, "LOCK_UNREADABLE");
        assert!(r.message.contains("it is not a regular file"), "{}", r.message);
    }

    const DOCUMENT_AI: &str = "ocr=@lf/gcp-document-ai";

    fn node_entry() -> Value {
        json!({
            "listed": true,
            "node": {"engines": ">=24.20.0 <25", "integrity": crate::node_module::tests::integrity(3), "package": "@listen-fire/document-ai", "start": "lf-external.yaml"},
            "range": "0.13",
            "version": "0.13.0"
        })
    }

    fn lock_holding(entry: &Value) -> String {
        json!({"lockVersion": 2, "modules": {DOCUMENT_AI: entry}}).to_string()
    }

    #[test]
    fn a_node_entry_is_read_with_its_integrity() {
        let lock = Lock::parse(&lock_holding(&node_entry())).unwrap();
        let locked = &lock.modules[DOCUMENT_AI];
        assert_eq!(
            locked,
            &Locked {
                version: "0.13.0".into(),
                range: Range::parse("0.13").unwrap(),
                listed: true,
                pin: Pin::Node(NodePin {
                    package: "@listen-fire/document-ai".into(),
                    start: "lf-external.yaml".into(),
                    integrity: crate::node_module::tests::integrity(3),
                    engines: crate::node_module::Engines::parse(">=24.20.0 <25").unwrap(),
                }),
            }
        );
        assert_eq!(locked.registry(), None);
        // Written as the design's entry, keys sorted, and read back the same.
        let written = lock.to_text();
        assert_eq!(serde_json::from_str::<Value>(&written).unwrap(), json!({"lockVersion": 2, "modules": {DOCUMENT_AI: node_entry()}}));
        assert_eq!(Lock::parse(&written).unwrap(), lock);
        let root = temp_project();
        std::fs::write(root.join(LOCK_FILE), &written).unwrap();
        assert!(Lock::read_with_text(&root).unwrap().unwrap().is_canonical(), "{written}");
        // Nothing loads it as a component; the protocol is the process's to say when it starts.
        let [held] = lock.installed(&root).try_into().unwrap();
        assert_eq!(held.check_protocol(), Ok(()));
        let refused = held.verify().unwrap_err();
        assert_eq!(refused.code, "MODULE_KIND_NOT_INSTALLABLE");
        assert_eq!(refused.message, "ocr=@lf/gcp-document-ai 0.13.0 runs as a Node process (runs: node). This release of listen-fire cannot start that kind of module yet.");
    }

    #[test]
    fn a_node_entry_with_a_digest_is_refused() {
        let with = |field: &str, value: Value| {
            let mut entry = node_entry();
            entry[field] = value;
            entry
        };
        let in_node = |field: &str, value: Value| {
            let mut entry = node_entry();
            entry["node"][field] = value;
            entry
        };
        let unreadable_because = |why: &str| format!("lf.lock cannot be read: {why}. Restore it from version control, or remove it and add the modules again.");
        let both = |field: &str| unreadable_because(&format!("ocr=@lf/gcp-document-ai has both \"node\" and \"{field}\": a Node module is pinned by its npm integrity, never by a registry entry"));
        let sha256 = digest_of('a');
        let cases: Vec<(Value, &str, String)> = vec![
            (with("digest", json!(sha256)), "LOCK_UNREADABLE", both("digest")),
            (with("checksum", json!(sha256)), "LOCK_UNREADABLE", both("checksum")),
            (with("source", json!("ghcr.io/acme/doc")), "LOCK_UNREADABLE", both("source")),
            (with("manifest", json!({"name": "@lf/gcp-document-ai", "role": "ocr", "version": "0.13.0", "runs": "component", "protocol": 2})), "LOCK_UNREADABLE", both("manifest")),
            (in_node("integrity", json!(sha256)), "LOCK_UNREADABLE", unreadable_because(&format!("ocr=@lf/gcp-document-ai has a \"node.integrity\" that is not npm's sha512 integrity ({sha256})"))),
            (in_node("integrity", json!(7)), "LOCK_UNREADABLE", unreadable_because("ocr=@lf/gcp-document-ai has a \"node.integrity\" that is not text")),
            (in_node("package", json!("-g")), "LOCK_UNREADABLE", unreadable_because("ocr=@lf/gcp-document-ai has a \"node.package\" that is not an npm package name (-g)")),
            (in_node("start", json!("../lf-external.yaml")), "LOCK_UNREADABLE", unreadable_because("ocr=@lf/gcp-document-ai has a \"node.start\" that is not the name of a file in the package (../lf-external.yaml)")),
            (in_node("engines", json!("banana")), "LOCK_UNREADABLE", unreadable_because("ocr=@lf/gcp-document-ai has a \"node.engines\" that is not a Node version range (banana)")),
            (with("node", json!("@listen-fire/document-ai")), "LOCK_UNREADABLE", unreadable_because("ocr=@lf/gcp-document-ai has a \"node\" that is not an object")),
            (with("listed", json!(false)), "LOCK_UNREADABLE", unreadable_because("ocr=@lf/gcp-document-ai runs as a Node module but is not \"listed\": a Node module is added only through the modules list")),
            (in_node("signedBy", json!("x")), "LOCK_FIELD_UNKNOWN", "lf.lock has a field this listen-fire does not know: modules.ocr=@lf/gcp-document-ai.node.signedBy. A newer listen-fire wrote it. Upgrade listen-fire, then run the command again.".into()),
        ];
        let mut no_package = node_entry();
        no_package["node"].as_object_mut().unwrap().remove("package");
        let cases = cases.into_iter().chain([(no_package, "LOCK_UNREADABLE", unreadable_because("ocr=@lf/gcp-document-ai has no \"node.package\""))]);
        for (entry, code, message) in cases {
            let refused = Lock::parse(&lock_holding(&entry)).unwrap_err();
            assert_eq!((refused.code, refused.message.as_str()), (code, message.as_str()), "{entry}");
        }
    }

    /// The Node kind's lock cases, in the shared cases' form. They join `conformance/module-lock.json` once
    /// `@listen-fire/embed` reads the kind too: until then it refuses `node` as a field it does not know.
    #[test]
    fn the_node_lock_cases_hold() {
        let table: Value = serde_json::from_str(include_str!("../testdata/node_lock_cases.json")).unwrap();
        let differs: Vec<String> = table["cases"].as_array().unwrap().iter().filter_map(|case| run_lock_case(case).err().map(|why| format!("{}: {why}", case["case"].as_str().unwrap()))).collect();
        assert!(differs.is_empty(), "{} of the node lock cases differ:\n{}", differs.len(), differs.join("\n"));
    }
}
