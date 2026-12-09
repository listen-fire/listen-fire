//! A module's place in a container registry: the address a name maps to, the
//! version range a person asks for, which tag that range picks
//! (docs/contracts/module-lock.md, "Names"), and a small client for the
//! registry's read endpoints, with a download cache checked by checksum.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;
use sha2::{Digest, Sha256};
use url::Url;

use crate::http_out::{base64, hex, random_bytes, send, Answer, Outgoing};
use crate::installed::{is_module_name, is_name_part, ModuleManifest, Refusal, Runs, shown};
use crate::module_source::{digest_hex, is_this_machine, Address, Range};
#[cfg(test)]
use crate::module_source::{lf_address, pick, range_of};

#[derive(Debug, Clone, PartialEq)]
pub enum Wanted {
    Lf { name: String },
    At { address: Address },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Asked {
    pub wanted: Wanted,
    pub range: Option<Range>,
}

impl Asked {
    /// `@lf/airtable@0.14`, `ghcr.io/acme/crm@1.2`, `127.0.0.1:5000/acme/crm`.
    pub fn parse(text: &str) -> Result<Asked, Refusal> {
        let invalid = || Refusal {
            code: "MODULE_NAME_INVALID",
            message: format!("\"{text}\" is not a module name. A module name is @scope/name, in lower case letters, digits, \"-\", \"_\" and \".\"."),
        };
        // A leading `@` belongs to the scope, so the version starts at a later one.
        let (subject, version) = match text.char_indices().skip(1).find(|(_, c)| *c == '@') {
            Some((at, _)) => (&text[..at], Some(&text[at + 1..])),
            None => (text, None),
        };
        let range = version
            .map(|v| Range::parse(v).map_err(|message| Refusal { code: "MODULE_VERSION_INVALID", message }))
            .transpose()?;
        let wanted = if subject.starts_with('@') {
            if !is_module_name(subject) {
                return Err(invalid());
            }
            if !subject.starts_with("@lf/") {
                return Err(Refusal {
                    code: "MODULE_NAME_UNRESOLVED",
                    message: format!("{subject} cannot be found by name yet: only @lf/ modules can, until the module index exists. Give its registry address instead: listen-fire add <registry>/<path>[@<version>]"),
                });
            }
            Wanted::Lf { name: subject.to_string() }
        } else if is_name_part(subject) {
            // `add airtable`: most likely `@lf/airtable` was meant.
            return Err(Refusal {
                code: "REGISTRY_ADDRESS_INVALID",
                message: format!("\"{subject}\" is not a module name or a registry address. A module is named @scope/name, such as @lf/{subject}, or by its address, such as ghcr.io/acme/crm."),
            });
        } else {
            Wanted::At { address: Address::parse(subject).map_err(|message| Refusal { code: "REGISTRY_ADDRESS_INVALID", message })? }
        };
        Ok(Asked { wanted, range })
    }
}

/// The environment variable holding a private registry's token: one per host,
/// so a token for one registry is never sent to another.
pub fn token_variable(registry: &str) -> String {
    // `.`, `-` and `:` each spell differently, and no host label starts or ends with `-`, so no two registries share a name.
    let mut host = String::new();
    for c in registry.chars() {
        match c {
            '[' | ']' => {}
            '.' => host.push('_'),
            '-' => host.push_str("__"),
            ':' => host.push_str("___"),
            c => host.push(c.to_ascii_uppercase()),
        }
    }
    format!("LF_REGISTRY_TOKEN_{host}")
}

// ── The registry's read endpoints ───────────────────────────────────────────
//
// A tag list, an image manifest and a file by digest (docs/contracts/module-lock.md,
// "A registry entry"). Nothing is retried: a failed fetch fails the command, which a person runs again.

/// The largest module file taken; a longer answer is refused, never buffered whole.
pub const MOST_COMPONENT_BYTES: usize = 64 << 20;
/// The largest image manifest, tag page or token answer taken.
pub const MOST_MANIFEST_BYTES: usize = 4 << 20;
/// The image manifest's annotation that holds the module manifest, as JSON text.
pub const MODULE_ANNOTATION: &str = "io.github.listen-fire.module";

const IMAGE_MANIFEST: &str = "application/vnd.oci.image.manifest.v1+json";
const WASM_CONFIG: &str = "application/vnd.wasm.config.v0+json";
const WASM_FILE: &str = "application/wasm";
const MODULE_ARTIFACT: &str = "application/vnd.listen-fire.module.v1+json";
const EMPTY: &str = "application/vnd.oci.empty.v1+json";
const REDIRECTS: usize = 5;
/// A registry pages its tags a hundred or a thousand at a time; past this many pages something is looping.
const MOST_TAG_PAGES: usize = 100;
/// Past this many tags in all, the list is not a module's versions.
const MOST_TAGS: usize = 10_000;
/// Each covers the whole call: every redirect, page and token request in it.
const LIST_WITHIN: Duration = Duration::from_secs(120);
const ENTRY_WITHIN: Duration = Duration::from_secs(120);
/// Long enough for the largest module file over a slow connection.
const FILE_WITHIN: Duration = Duration::from_secs(900);

/// One module version as its registry entry holds it.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// `sha256:<hex>` of the image manifest's bytes.
    pub digest: String,
    pub manifest: ModuleManifest,
    /// The annotation's text, byte for byte: what `lf-module.json` holds.
    pub manifest_text: String,
    /// The `application/wasm` layer's digest; `None` for a kind with no file.
    pub component: Option<String>,
}

fn sha256_of(bytes: &[u8]) -> String {
    format!("sha256:{}", hex(&Sha256::digest(bytes)))
}

/// A tag as the OCI distribution spec allows one.
fn is_tag(text: &str) -> bool {
    let first = text.chars().next().is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
    first && text.len() <= 128 && text.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

fn runs_name(runs: &Runs) -> &'static str {
    match runs {
        Runs::Component { .. } => "component",
        Runs::Remote { .. } => "remote",
        Runs::Mcp { .. } => "mcp",
    }
}

impl Entry {
    /// Reads the WebAssembly layout (one `application/wasm` layer, for `runs: component`) and the
    /// layout other kinds take (the empty config and at most the empty layer, for `remote` and `mcp`).
    pub fn of_image_manifest(bytes: &[u8]) -> Result<Entry, String> {
        let raw: Value = serde_json::from_slice(bytes).map_err(|_| "its image manifest is not JSON".to_string())?;
        let raw = raw.as_object().ok_or("its image manifest is not a JSON object")?;
        let media_type = raw.get("mediaType").and_then(Value::as_str);
        if raw.contains_key("manifests") || media_type.is_some_and(|t| t != IMAGE_MANIFEST) {
            let kind = media_type.map_or_else(|| "an image index".to_string(), shown);
            return Err(format!("it is {kind}, not an image manifest ({IMAGE_MANIFEST})"));
        }
        let manifest_text = raw
            .get("annotations")
            .and_then(|annotations| annotations.get(MODULE_ANNOTATION))
            .and_then(Value::as_str)
            .ok_or_else(|| format!("it carries no module manifest (the annotation {MODULE_ANNOTATION})"))?
            .to_string();
        let manifest_json: Value = serde_json::from_str(&manifest_text).map_err(|_| format!("its module manifest (the annotation {MODULE_ANNOTATION}) is not JSON"))?;
        let manifest = ModuleManifest::parse(&manifest_json).map_err(|why| format!("its module manifest is not valid: {why}"))?;
        let config_type = raw.get("config").and_then(|config| config.get("mediaType")).and_then(Value::as_str).unwrap_or_default();
        let layers = match raw.get("layers") {
            None => &[][..],
            Some(Value::Array(layers)) => layers.as_slice(),
            Some(_) => return Err("its \"layers\" is not a list".into()),
        };
        let layer_type = |layer: &Value| layer.get("mediaType").and_then(Value::as_str).unwrap_or_default().to_string();
        let kind = runs_name(&manifest.runs);
        let component = if config_type == WASM_CONFIG {
            let [layer] = layers else {
                return Err(format!("it has {} layers, and a WebAssembly entry has exactly one", layers.len()));
            };
            if layer_type(layer) != WASM_FILE {
                return Err(format!("its one layer is \"{}\", not {WASM_FILE}", shown(&layer_type(layer))));
            }
            let digest = layer.get("digest").and_then(Value::as_str).filter(|d| digest_hex(d).is_some()).ok_or("its application/wasm layer has no sha256 digest")?;
            if !matches!(manifest.runs, Runs::Component { .. }) {
                return Err(format!("it holds a WebAssembly file, but its module manifest says runs: {kind}"));
            }
            Some(digest.to_string())
        } else if raw.get("artifactType").and_then(Value::as_str) == Some(MODULE_ARTIFACT) && config_type == EMPTY {
            if layers.len() > 1 {
                return Err(format!("it has {} layers, and a listen-fire module entry has at most one, the empty layer", layers.len()));
            }
            if let Some(other) = layers.iter().map(layer_type).find(|t| t != EMPTY) {
                return Err(format!("its layer is \"{}\", and a listen-fire module entry's one layer is the empty layer", shown(&other)));
            }
            if matches!(manifest.runs, Runs::Component { .. }) {
                return Err("its module manifest says runs: component, but it holds no WebAssembly file".into());
            }
            None
        } else {
            return Err(format!(
                "its config is \"{}\", which is neither a WebAssembly component's ({WASM_CONFIG}) nor a listen-fire module's ({EMPTY} with artifactType {MODULE_ARTIFACT})",
                shown(config_type)
            ));
        };
        Ok(Entry { digest: sha256_of(bytes), manifest, manifest_text, component })
    }
}

/// What a fetch names in a repository: a tag, or a digest `sha256:<hex>`.
#[derive(Debug, Clone, Copy)]
pub struct Reference<'a> {
    pub at: &'a Address,
    pub reference: &'a str,
}

/// Bytes whose SHA-256 is not the digest asked for. The caller words it: only it knows
/// the module's name and who named the expected checksum.
#[derive(Debug, Clone, PartialEq)]
pub struct Mismatch {
    pub expected: String,
    pub received: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FetchFailure {
    Refused(Refusal),
    Mismatch(Mismatch),
}

impl From<Refusal> for FetchFailure {
    fn from(refusal: Refusal) -> FetchFailure {
        FetchFailure::Refused(refusal)
    }
}

/// A `WWW-Authenticate` challenge this client answers.
#[derive(Debug, Clone, PartialEq)]
pub enum Challenge {
    Bearer { realm: String, service: Option<String>, scope: Option<String> },
    Basic,
}

/// `Bearer realm="…",service="…",scope="…"` or `Basic …`; `None` for any other scheme, or a bearer with no realm.
pub fn challenge(header: &str) -> Option<Challenge> {
    let header = header.trim();
    let (scheme, rest) = header.split_once(char::is_whitespace).unwrap_or((header, ""));
    if scheme.eq_ignore_ascii_case("basic") {
        return Some(Challenge::Basic);
    }
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let params = auth_params(rest);
    let param = |name: &str| params.iter().find(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, value)| value.clone());
    Some(Challenge::Bearer { realm: param("realm")?, service: param("service"), scope: param("scope") })
}

/// `name=value` or `name="quoted, value"` pairs, comma separated (RFC 9110, "auth-param").
fn auth_params(text: &str) -> Vec<(String, String)> {
    let mut params = Vec::new();
    let mut chars = text.chars().peekable();
    loop {
        while chars.next_if(|c| *c == ',' || c.is_whitespace()).is_some() {}
        let name: String = std::iter::from_fn(|| chars.next_if(|c| *c != '=' && *c != ',' && !c.is_whitespace())).collect();
        if name.is_empty() {
            return params;
        }
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        if chars.next_if_eq(&'=').is_none() {
            continue;
        }
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        let value = if chars.next_if_eq(&'"').is_some() {
            let mut value = String::new();
            while let Some(c) = chars.next() {
                match c {
                    '"' => break,
                    '\\' => value.extend(chars.next()),
                    c => value.push(c),
                }
            }
            value
        } else {
            std::iter::from_fn(|| chars.next_if(|c| *c != ',' && !c.is_whitespace())).collect()
        };
        params.push((name, value));
    }
}

/// A registry's credential goes to its token address only over HTTPS or on this machine.
fn carries_credentials(realm: &Url) -> bool {
    match realm.scheme() {
        "https" => true,
        "http" => realm.host_str().is_some_and(is_this_machine),
        _ => false,
    }
}

/// A redirect keeps the `Authorization` header only when scheme, host and port all stay the same.
fn keeps_authorization(from: &Url, to: &Url) -> bool {
    from.origin() == to.origin()
}

/// Whether `url` is the registry's own origin: the scheme, host and port of `Address::base_url`.
/// Only there is a stored token sent or a challenge answered.
fn on_registry(at: &Address, url: &Url) -> bool {
    Url::parse(&at.base_url()).is_ok_and(|registry| registry.origin() == url.origin())
}

/// Where a `Location` leads: HTTPS, or plain HTTP only to this machine.
fn next_hop(from: &Url, location: &str) -> Result<Url, String> {
    let to = from.join(location).map_err(|e| format!("{from} pointed to \"{}\", which is not an address ({e})", shown(location)))?;
    match to.scheme() {
        "https" => Ok(to),
        "http" if to.host_str().is_some_and(is_this_machine) => Ok(to),
        "http" => Err(format!("{from} pointed to plain HTTP on another machine ({to})")),
        other => Err(format!("{from} pointed to a {other} address, not HTTP or HTTPS")),
    }
}

/// The tag list's next page, which must be on the registry's own origin.
fn next_page_url(at: &Address, target: &str) -> Result<Url, String> {
    // Against the registry's origin, not the address a redirect reached: a page is the registry's to name.
    let registry = Url::parse(&at.base_url()).map_err(|e| e.to_string())?;
    let next = registry.join(target).map_err(|e| format!("its list of tags names \"{}\" as its next page, which is not an address ({e})", shown(target)))?;
    if !on_registry(at, &next) {
        return Err(format!("its list of tags points its next page at another host ({next})"));
    }
    Ok(next)
}

/// The `rel="next"` target of a `Link` header (RFC 8288), as the tag list pages.
fn next_page(link: &str) -> Option<&str> {
    let mut rest = link;
    while let Some(start) = rest.find('<') {
        let end = start + rest[start..].find('>')?;
        let target = &rest[start + 1..end];
        let params_end = rest[end..].find('<').map_or(rest.len(), |at| end + at);
        let is_next = rest[end + 1..params_end].split([';', ',']).any(|param| {
            let param = param.trim();
            param.strip_prefix("rel=").is_some_and(|rel| rel.trim_matches('"').split_whitespace().any(|r| r.eq_ignore_ascii_case("next")))
        });
        if is_next {
            return Some(target);
        }
        rest = &rest[params_end..];
    }
    None
}

/// A token endpoint's answer names its token `token`, or, the OAuth way, `access_token`.
fn token_of(body: &[u8]) -> Option<String> {
    let answer: Value = serde_json::from_slice(body).ok()?;
    ["token", "access_token"].iter().find_map(|field| answer.get(field).and_then(Value::as_str).filter(|t| !t.is_empty()).map(str::to_string))
}

// ── The download cache: each file named by its checksum, checked against its name on every read ──
//
// A module's file is kept by checksum alone: whichever registry sent it, the bytes are what the checksum names, and
// the entry that names the checksum came from the right registry. An image manifest is kept under the registry and
// repository that sent it, so one another registry sent is never taken as what this one holds.

fn file_path(dir: &Path, digest: &str) -> Option<PathBuf> {
    Some(dir.join("registry").join("sha256").join(digest_hex(digest)?))
}

fn manifest_path(dir: &Path, of: Reference<'_>) -> Option<PathBuf> {
    let Reference { at, reference: digest } = of;
    // Built only from an address that parses, whatever made `at`: each part is then a plain folder name.
    let at = Address::parse(&at.to_string()).ok()?;
    let mut path = dir.join("registry").join("manifests").join(at.registry.replace(':', "_"));
    for part in at.repository.split('/') {
        path.push(part);
    }
    Some(path.join("sha256").join(digest_hex(digest)?))
}

/// What is asked of the cache: the file a digest names, kept at `path`, no longer than the limit for its kind.
#[derive(Debug, Clone, Copy)]
struct CacheRead<'a> {
    path: &'a Path,
    digest: &'a str,
    most_bytes: usize,
}

fn cached(asked: CacheRead<'_>) -> Option<Vec<u8>> {
    let path = asked.path;
    let metadata = std::fs::symlink_metadata(path).ok()?;
    let bytes = (metadata.is_file() && metadata.len() <= asked.most_bytes as u64).then(|| read_at_most(path, asked.most_bytes)).flatten();
    match bytes {
        Some(bytes) if sha256_of(&bytes) == asked.digest => Some(bytes),
        _ => {
            if metadata.is_file() || metadata.is_symlink() {
                let _ = std::fs::remove_file(path);
            }
            None
        }
    }
}

/// The file whole, or `None` when it has grown past `most_bytes` since its size was read.
fn read_at_most(path: &Path, most_bytes: usize) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path).ok()?.take(most_bytes as u64 + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() <= most_bytes).then_some(bytes)
}

/// Best effort: a cache that cannot be written only means the next install fetches again.
/// `path` is named by the bytes' own checksum, so nothing is ever kept under another's name.
fn store(path: Option<PathBuf>, bytes: &[u8]) {
    let (Some(path), Ok(random)) = (path, random_bytes(6)) else {
        return;
    };
    let Some(folder) = path.parent() else {
        return;
    };
    // Each writer its own partial file, so two installs at once never rename each other's half.
    let partial = path.with_extension(format!("partial-{}", hex(&random)));
    let written = std::fs::create_dir_all(folder).and_then(|()| std::fs::write(&partial, bytes)).and_then(|()| std::fs::rename(&partial, &path));
    if written.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
}

// ── The client ──────────────────────────────────────────────────────────────

fn refused(at: &Address, status: u16) -> Refusal {
    Refusal {
        code: "REGISTRY_REFUSED",
        message: format!(
            "the registry at {} refused to let listen-fire read {} (HTTP {status}). If it is private, set {} to a token that can read it.",
            at.registry,
            at.repository,
            token_variable(&at.registry)
        ),
    }
}

/// A 404: the list of versions names no reference; one entry or file names its tag or digest.
fn not_found(at: &Address, reference: Option<&str>) -> Refusal {
    let what = match reference {
        Some(reference) => format!("{} at {reference}", at.repository),
        None => at.repository.clone(),
    };
    Refusal { code: "REGISTRY_NOT_FOUND", message: format!("the registry at {} has no {what}. Check the module's name and version.", at.registry) }
}

/// The error is often a registry's or a server's own text, so it is shown escaped and cut; the address is the client's own.
fn unreachable(at: &Address, error: impl fmt::Display) -> Refusal {
    Refusal { code: "REGISTRY_UNREACHABLE", message: format!("listen-fire could not reach the registry at {}: {}.", at.registry, shown(&error.to_string())) }
}

fn entry_unreadable(of: Reference<'_>, why: impl fmt::Display) -> Refusal {
    Refusal { code: "MODULE_ENTRY_UNREADABLE", message: format!("{} {} is not a listen-fire module: {why}.", of.at, of.reference) }
}

fn header<'a>(answer: &'a Answer, name: &str) -> Option<&'a str> {
    answer.headers.iter().find(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, value)| value.as_str())
}

/// When a public call gives up: one deadline covers every hop, page and token request inside it.
#[derive(Debug, Clone, Copy)]
struct Deadline {
    at: tokio::time::Instant,
    within: Duration,
}

impl Deadline {
    fn after(within: Duration) -> Deadline {
        Deadline { at: tokio::time::Instant::now() + within, within }
    }
}

/// One GET to make, and what bounds it.
#[derive(Debug, Clone)]
struct Ask<'a> {
    at: &'a Address,
    url: Url,
    /// What a 404 names: the tag or digest asked for, or nothing for the list of tags.
    reference: Option<&'a str>,
    accept: Option<&'a str>,
    most_answer_bytes: usize,
    deadline: Deadline,
}

/// One GET, before the call's deadline; a connection that fails or stalls is `REGISTRY_UNREACHABLE`.
async fn fetched(ask: &Ask<'_>, authorization: Option<&str>) -> Result<Answer, Refusal> {
    let headers: Vec<(String, String)> = [ask.accept.map(|a| ("accept", a)), authorization.map(|a| ("authorization", a))]
        .into_iter()
        .flatten()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
    let sending = send(Outgoing { method: "GET", url: ask.url.as_str(), headers: &headers, body: Vec::new(), most_answer_bytes: ask.most_answer_bytes });
    tokio::time::timeout_at(ask.deadline.at, sending)
        .await
        .map_err(|_| unreachable(ask.at, format!("it did not finish answering within {} s", ask.deadline.within.as_secs())))?
        .map_err(|why| unreachable(ask.at, why))
}

/// GET, following up to five redirects. The `Authorization` header is dropped at the first
/// redirect that leaves its origin and is not sent again. Also gives the address that answered.
async fn followed(ask: &Ask<'_>, authorization: Option<String>) -> Result<(Answer, Url), Refusal> {
    let mut hop = ask.clone();
    let mut authorization = authorization;
    for _ in 0..=REDIRECTS {
        let answer = fetched(&hop, authorization.as_deref()).await?;
        if !matches!(answer.status, 301 | 302 | 303 | 307 | 308) {
            return Ok((answer, hop.url));
        }
        let location = header(&answer, "location").ok_or_else(|| unreachable(ask.at, format!("{} answered {} with no location", hop.url, answer.status)))?;
        let next = next_hop(&hop.url, location).map_err(|why| unreachable(ask.at, why))?;
        if !keeps_authorization(&hop.url, &next) {
            authorization = None;
        }
        hop.url = next;
    }
    Err(unreachable(ask.at, format!("it redirected more than {REDIRECTS} times")))
}

/// The `Authorization` a challenge from the registry's own origin asks for. The token variable's
/// value goes only to this registry, or to the token address it names when that is HTTPS or this
/// machine, and never into a message.
async fn authorization(asked: Challenge, ask: &Ask<'_>) -> Result<String, Refusal> {
    let at = ask.at;
    let basic = std::env::var(token_variable(&at.registry))
        .ok()
        .filter(|token| !token.is_empty())
        .map(|token| format!("Basic {}", base64(format!("listen-fire:{token}").as_bytes())));
    match asked {
        Challenge::Basic => basic.ok_or_else(|| refused(at, 401)),
        Challenge::Bearer { realm, service, scope: _ } => {
            let address = Url::parse(&realm).map_err(|_| unreachable(at, format!("its token address \"{}\" is not an address", shown(&realm))))?;
            // Held to what a redirect is held to: plain HTTP is for this machine only.
            let mut address = next_hop(&ask.url, address.as_str()).map_err(|why| unreachable(at, why))?;
            {
                let mut query = address.query_pairs_mut();
                if let Some(service) = &service {
                    query.append_pair("service", service);
                }
                query.append_pair("scope", &format!("repository:{}:pull", at.repository));
            }
            let basic = basic.filter(|_| carries_credentials(&address));
            let token_ask = Ask { at, url: address, reference: None, accept: None, most_answer_bytes: MOST_MANIFEST_BYTES, deadline: ask.deadline };
            let answer = fetched(&token_ask, basic.as_deref()).await?;
            if !(200..=299).contains(&answer.status) {
                return Err(refused(at, answer.status));
            }
            let token = token_of(&answer.body).ok_or_else(|| unreachable(at, "its token address answered with no token"))?;
            Ok(format!("Bearer {token}"))
        }
    }
}

/// Reads a registry's tags, entries and files. It keeps, for its life, the `Authorization`
/// each registry and repository accepted, and sends it to nowhere but that registry's origin.
pub struct Client {
    authorizations: HashMap<(String, String), String>,
    cache: Option<PathBuf>,
}

impl Client {
    pub fn new() -> Client {
        Client { authorizations: HashMap::new(), cache: crate::externals::cache_dir() }
    }

    fn v2(at: &Address, path: &str) -> Result<Url, Refusal> {
        Url::parse(&format!("{}/v2/{}/{path}", at.base_url(), at.repository)).map_err(|e| unreachable(at, e))
    }

    /// GET, answered 2xx: first with no token, then once with whatever the registry's challenge asks for.
    /// A challenge from any other origin is refused, so no other host can draw out a credential.
    async fn get(&mut self, ask: &Ask<'_>) -> Result<Answer, Refusal> {
        let at = ask.at;
        let key = (at.registry.clone(), at.repository.clone());
        let mut challenged = false;
        loop {
            let stored = self.authorizations.get(&key).filter(|_| on_registry(at, &ask.url)).cloned();
            let (answer, answered_at) = followed(ask, stored).await?;
            match answer.status {
                200..=299 => return Ok(answer),
                401 if !challenged && on_registry(at, &answered_at) => {
                    challenged = true;
                    let asked = answer.headers.iter().filter(|(name, _)| name.eq_ignore_ascii_case("www-authenticate")).find_map(|(_, value)| challenge(value));
                    let authorization = authorization(asked.ok_or_else(|| refused(at, 401))?, ask).await?;
                    self.authorizations.insert(key.clone(), authorization);
                }
                404 => return Err(not_found(at, ask.reference)),
                status => return Err(refused(at, status)),
            }
        }
    }

    /// Every tag the repository holds, following the `Link` header's next page on the registry's own origin.
    pub async fn tags(&mut self, at: &Address) -> Result<Vec<String>, Refusal> {
        let mut ask = Ask { at, url: Client::v2(at, "tags/list")?, reference: None, accept: Some("application/json"), most_answer_bytes: MOST_MANIFEST_BYTES, deadline: Deadline::after(LIST_WITHIN) };
        let mut seen = HashSet::from([ask.url.to_string()]);
        let mut tags = Vec::new();
        for _ in 0..MOST_TAG_PAGES {
            let answer = self.get(&ask).await?;
            let list: Value = serde_json::from_slice(&answer.body).map_err(|_| unreachable(at, "its list of tags is not JSON"))?;
            match list.get("tags") {
                Some(Value::Array(items)) => tags.extend(items.iter().filter_map(Value::as_str).map(str::to_string)),
                Some(Value::Null) | None => {}
                Some(_) => return Err(unreachable(at, "its list of tags is not a list")),
            }
            if tags.len() > MOST_TAGS {
                return Err(unreachable(at, format!("its list of tags is too long (more than {MOST_TAGS})")));
            }
            let Some(next) = header(&answer, "link").and_then(next_page) else {
                return Ok(tags);
            };
            ask.url = next_page_url(at, next).map_err(|why| unreachable(at, why))?;
            if !seen.insert(ask.url.to_string()) {
                return Err(unreachable(at, "its list of tags leads back to a page it already gave"));
            }
        }
        Err(unreachable(at, format!("its list of tags runs past {MOST_TAG_PAGES} pages")))
    }

    /// The entry a tag or a digest names. By digest it is read from the cache first, and bytes
    /// whose SHA-256 is not the digest are a `Mismatch`.
    pub async fn entry(&mut self, of: Reference<'_>) -> Result<Entry, FetchFailure> {
        let Reference { at, reference } = of;
        let by_digest = reference.starts_with("sha256:");
        if (by_digest && digest_hex(reference).is_none()) || (!by_digest && !is_tag(reference)) {
            return Err(entry_unreadable(of, "it is neither a tag nor a sha256 digest").into());
        }
        let kept = self.cache.as_deref().filter(|_| by_digest).and_then(|dir| manifest_path(dir, of));
        if let Some(bytes) = kept.as_deref().and_then(|path| cached(CacheRead { path, digest: reference, most_bytes: MOST_MANIFEST_BYTES })) {
            return Entry::of_image_manifest(&bytes).map_err(|why| entry_unreadable(of, why).into());
        }
        let url = Client::v2(at, &format!("manifests/{reference}"))?;
        let ask = Ask { at, url, reference: Some(reference), accept: Some(IMAGE_MANIFEST), most_answer_bytes: MOST_MANIFEST_BYTES, deadline: Deadline::after(ENTRY_WITHIN) };
        let answer = self.get(&ask).await?;
        let received = sha256_of(&answer.body);
        if by_digest && received != reference {
            return Err(FetchFailure::Mismatch(Mismatch { expected: reference.to_string(), received }));
        }
        let entry = Entry::of_image_manifest(&answer.body).map_err(|why| entry_unreadable(of, why))?;
        if let Some(dir) = &self.cache {
            store(manifest_path(dir, Reference { at, reference: &received }), &answer.body);
        }
        Ok(entry)
    }

    /// The file a digest names: from the cache first, else fetched through up to five redirects.
    /// Bytes whose SHA-256 is not the digest are a `Mismatch`, and are neither returned nor kept.
    pub async fn file(&mut self, of: Reference<'_>) -> Result<Vec<u8>, FetchFailure> {
        let Reference { at, reference } = of;
        if digest_hex(reference).is_none() {
            return Err(entry_unreadable(of, "a file is fetched by its sha256 digest").into());
        }
        let kept = self.cache.as_deref().and_then(|dir| file_path(dir, reference));
        if let Some(bytes) = kept.as_deref().and_then(|path| cached(CacheRead { path, digest: reference, most_bytes: MOST_COMPONENT_BYTES })) {
            return Ok(bytes);
        }
        let url = Client::v2(at, &format!("blobs/{reference}"))?;
        let ask = Ask { at, url, reference: Some(reference), accept: None, most_answer_bytes: MOST_COMPONENT_BYTES, deadline: Deadline::after(FILE_WITHIN) };
        let answer = self.get(&ask).await?;
        let received = sha256_of(&answer.body);
        if received != reference {
            return Err(FetchFailure::Mismatch(Mismatch { expected: reference.to_string(), received }));
        }
        if let Some(dir) = &self.cache {
            store(file_path(dir, &received), &answer.body);
        }
        Ok(answer.body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(list: &[&str]) -> Vec<String> {
        list.iter().map(|t| t.to_string()).collect()
    }

    fn picked(list: &[&str], range: Option<&str>) -> Option<String> {
        let range = range.map(|text| Range::parse(text).unwrap());
        pick(&tags(list), range.as_ref()).map(|v| v.to_string())
    }

    #[test]
    fn an_lf_name_maps_to_the_projects_registry() {
        assert_eq!(lf_address("@lf/airtable", None).unwrap().to_string(), "ghcr.io/listen-fire/modules/airtable");
        let at = lf_address("@lf/airtable", Some("127.0.0.1:5000/x")).unwrap();
        assert_eq!(at.to_string(), "127.0.0.1:5000/x/airtable");
        assert_eq!((at.registry.as_str(), at.repository.as_str()), ("127.0.0.1:5000", "x/airtable"));
    }

    #[test]
    fn a_registry_address_parses_with_or_without_a_version() {
        let asked = Asked::parse("ghcr.io/acme/crm@1.2").unwrap();
        assert_eq!(asked.wanted, Wanted::At { address: Address { registry: "ghcr.io".into(), repository: "acme/crm".into() } });
        assert_eq!(asked.range.as_ref().map(Range::text), Some("1.2"));
        let asked = Asked::parse("127.0.0.1:5000/acme/crm").unwrap();
        assert_eq!(asked.wanted, Wanted::At { address: Address { registry: "127.0.0.1:5000".into(), repository: "acme/crm".into() } });
        assert!(asked.range.is_none());
        let asked = Asked::parse("@lf/airtable@0.14").unwrap();
        assert_eq!(asked.wanted, Wanted::Lf { name: "@lf/airtable".into() });
        assert_eq!(asked.range.as_ref().map(Range::text), Some("0.14"));
        assert_eq!(Asked::parse("@lf/airtable").unwrap().range, None);
    }

    #[test]
    fn a_name_outside_lf_needs_an_address() {
        let err = Asked::parse("@acme/crm@1").unwrap_err();
        assert_eq!(err.code, "MODULE_NAME_UNRESOLVED");
        assert_eq!(
            err.message,
            "@acme/crm cannot be found by name yet: only @lf/ modules can, until the module index exists. Give its registry address instead: listen-fire add <registry>/<path>[@<version>]"
        );
    }

    #[test]
    fn text_that_is_neither_a_name_nor_an_address_is_refused_by_name() {
        for text in ["@lf/Airtable", "@lf/../x", "@lf/.x", "@lf/x."] {
            let err = Asked::parse(text).unwrap_err();
            assert_eq!(err.code, "MODULE_NAME_INVALID", "{text}");
        }
    }

    #[test]
    fn a_bad_version_is_named_as_one() {
        for text in ["@lf/airtable@^1", "@lf/airtable@1.2.3.4", "ghcr.io/acme/crm@", "ghcr.io/acme/crm@v1"] {
            let err = Asked::parse(text).unwrap_err();
            assert_eq!(err.code, "MODULE_VERSION_INVALID", "{text}");
        }
        let err = Asked::parse("@lf/airtable@^1").unwrap_err();
        assert_eq!(err.message, "\"^1\" is not a version this command reads. Give a version such as 0.14 or 0.14.2.");
    }

    #[test]
    fn a_bad_address_is_named_as_one() {
        for text in ["", "crm", "ghcr.io/", "ghcr.io/acme//crm", "ghcr.io/.", "ghcr.io/..", "ghcr.io/../x", "ghcr.io/acme/-x", "ghcr.io/acme/x_", "ghcr.io/Acme/x"] {
            let err = Asked::parse(text).unwrap_err();
            assert_eq!(err.code, "REGISTRY_ADDRESS_INVALID", "{text}");
        }
        let err = Asked::parse("crm").unwrap_err();
        assert_eq!(err.message, "\"crm\" is not a module name or a registry address. A module is named @scope/name, such as @lf/crm, or by its address, such as ghcr.io/acme/crm.");
        let err = Asked::parse("airtable@0.14").unwrap_err();
        assert_eq!(err.code, "REGISTRY_ADDRESS_INVALID");
        assert!(err.message.starts_with("\"airtable\" is not a module name or a registry address. A module is named @scope/name, such as @lf/airtable,"), "{}", err.message);
        let err = Asked::parse("Crm").unwrap_err();
        assert_eq!(err.message, "\"Crm\" is not a registry address. An address is <registry>/<path>, such as ghcr.io/acme/crm.");
        assert!(Address::parse("ghcr.io/a/b.c-d_e").is_ok());
    }

    #[test]
    fn plain_http_is_only_for_this_machine() {
        for text in ["[::1].evil.com/x", "127.0.0.1:80@evil.com/x", "LOCALHOST/x", "localhost.evil.example/x", "127.0.0.1.evil.example/x", "[::2]/x", "[::1]x/x", "localhost:/x", "localhost:5a/x"] {
            if let Ok(address) = Address::parse(text) {
                assert!(address.base_url().starts_with("https://"), "{text}");
            }
        }
        assert!(Address::parse("[::1].evil.com/x").is_err());
        assert!(Address::parse("127.0.0.1:80@evil.com/x").is_err());
        assert!(Address::parse("LOCALHOST/x").is_err());
        for text in ["localhost:5000/x", "127.0.0.1:5000/x", "[::1]:5000/x"] {
            assert!(Address::parse(text).unwrap().base_url().starts_with("http://"), "{text}");
        }
        let hostile = lf_address("@lf/a", Some("127.0.0.1:80@evil.com/x")).unwrap_err();
        assert_eq!(hostile.code, "REGISTRY_ADDRESS_INVALID");
        assert_eq!(
            hostile.message,
            "LF_REGISTRY_BASE is \"127.0.0.1:80@evil.com/x\", which is not a registry address. An address is <registry>/<path>, such as ghcr.io/acme/crm."
        );
        assert!(lf_address("@lf/a", Some("nonsense")).is_err());
    }

    #[test]
    fn loopback_registries_are_plain_http_and_others_https() {
        let url = |registry: &str| Address { registry: registry.into(), repository: "a/b".into() }.base_url();
        assert_eq!(url("localhost"), "http://localhost");
        assert_eq!(url("localhost:5000"), "http://localhost:5000");
        assert_eq!(url("127.0.0.1:5000"), "http://127.0.0.1:5000");
        assert_eq!(url("[::1]:5000"), "http://[::1]:5000");
        assert_eq!(url("ghcr.io"), "https://ghcr.io");
        assert_eq!(url("localhost.example.com"), "https://localhost.example.com");
    }

    #[test]
    fn a_range_picks_the_newest_release_in_it() {
        let all = ["0.13.9", "0.14.0", "0.14.2", "0.15.0-rc.1", "latest"];
        assert_eq!(picked(&all, None).as_deref(), Some("0.14.2"));
        assert_eq!(picked(&all, Some("0.14")).as_deref(), Some("0.14.2"));
        assert_eq!(picked(&all, Some("0.15")), None);
        assert_eq!(picked(&all, Some("0.15.0-rc.1")).as_deref(), Some("0.15.0-rc.1"));
        assert_eq!(picked(&all, Some("0.14.0")).as_deref(), Some("0.14.0"));
        assert_eq!(picked(&all, Some("1")), None);
        assert_eq!(picked(&["1.0.0", "1.4.1", "2.0.0"], Some("1")).as_deref(), Some("1.4.1"));
        assert_eq!(picked(&["latest"], None), None);
        assert_eq!(picked(&[], None), None);
    }

    #[test]
    fn the_range_recorded_for_no_range_is_the_compatibility_key() {
        assert_eq!(range_of(&semver::Version::parse("0.14.2").unwrap()).text(), "0.14");
        assert_eq!(range_of(&semver::Version::parse("1.3.0").unwrap()).text(), "1");
    }

    const WASM_LAYER: &str = "sha256:1111111111111111111111111111111111111111111111111111111111111111";

    fn component_manifest() -> &'static str {
        r#"{"name":"@lf/airtable","version":"0.14.0","protocol":2,"runs":"component","reaches":["api.airtable.com"]}"#
    }

    fn wasm_entry(annotation: Option<&str>, layers: serde_json::Value) -> Vec<u8> {
        let mut entry = serde_json::json!({
            "schemaVersion": 2,
            "mediaType": "application/vnd.oci.image.manifest.v1+json",
            "config": { "mediaType": "application/vnd.wasm.config.v0+json", "digest": "sha256:2222222222222222222222222222222222222222222222222222222222222222", "size": 2 },
            "layers": layers,
        });
        if let Some(text) = annotation {
            entry["annotations"] = serde_json::json!({ MODULE_ANNOTATION: text });
        }
        serde_json::to_vec(&entry).unwrap()
    }

    fn wasm_layer() -> serde_json::Value {
        serde_json::json!({ "mediaType": "application/wasm", "digest": WASM_LAYER, "size": 1024 })
    }

    #[test]
    fn a_bearer_challenge_names_its_realm_service_and_scope() {
        let header = r#"Bearer realm="https://ghcr.io/token",service="ghcr.io",scope="repository:listen-fire/modules/airtable:pull""#;
        assert_eq!(
            challenge(header),
            Some(Challenge::Bearer {
                realm: "https://ghcr.io/token".into(),
                service: Some("ghcr.io".into()),
                scope: Some("repository:listen-fire/modules/airtable:pull".into()),
            })
        );
        assert_eq!(
            challenge(r#"bearer realm="https://auth.example/t", scope="repository:a:pull,push""#),
            Some(Challenge::Bearer { realm: "https://auth.example/t".into(), service: None, scope: Some("repository:a:pull,push".into()) })
        );
        assert_eq!(challenge(r#"Basic realm="registry""#), Some(Challenge::Basic));
        assert_eq!(challenge("Bearer service=\"x\""), None, "a bearer challenge with no realm says nowhere to ask");
        assert_eq!(challenge("Negotiate abc"), None);
    }

    #[test]
    fn a_wasm_image_manifest_is_a_module_entry() {
        let bytes = wasm_entry(Some(component_manifest()), serde_json::json!([wasm_layer()]));
        let entry = Entry::of_image_manifest(&bytes).unwrap();
        assert_eq!(entry.component.as_deref(), Some(WASM_LAYER));
        assert_eq!(entry.manifest.name, "@lf/airtable");
        assert_eq!(entry.manifest_text, component_manifest());
        assert_eq!(entry.digest, format!("sha256:{}", hex(&Sha256::digest(&bytes))));
    }

    #[test]
    fn a_remote_entry_has_no_file() {
        let annotation = r#"{"name":"@acme/crm","version":"1.0.0","protocol":2,"runs":"remote","url":"https://crm.example/lf"}"#;
        let bytes = serde_json::to_vec(&serde_json::json!({
            "schemaVersion": 2,
            "mediaType": "application/vnd.oci.image.manifest.v1+json",
            "artifactType": "application/vnd.listen-fire.module.v1+json",
            "config": { "mediaType": "application/vnd.oci.empty.v1+json", "digest": "sha256:44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a", "size": 2 },
            "layers": [{ "mediaType": "application/vnd.oci.empty.v1+json", "digest": "sha256:44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a", "size": 2 }],
            "annotations": { MODULE_ANNOTATION: annotation },
        }))
        .unwrap();
        let entry = Entry::of_image_manifest(&bytes).unwrap();
        assert_eq!(entry.component, None);
        assert_eq!(entry.manifest.runs, Runs::Remote { url: "https://crm.example/lf".into(), reaches: vec![] });
    }

    #[test]
    fn an_entry_whose_layout_and_kind_disagree_is_not_a_module() {
        let annotation = r#"{"name":"@acme/crm","version":"1.0.0","protocol":2,"runs":"remote","url":"https://crm.example/lf"}"#;
        let err = Entry::of_image_manifest(&wasm_entry(Some(annotation), serde_json::json!([wasm_layer()]))).unwrap_err();
        assert!(err.contains("runs: remote"), "{err}");
    }

    #[test]
    fn an_entry_without_the_annotation_is_not_a_module() {
        let err = Entry::of_image_manifest(&wasm_entry(None, serde_json::json!([wasm_layer()]))).unwrap_err();
        assert!(err.contains("carries no module manifest"), "{err}");
    }

    #[test]
    fn an_entry_with_two_layers_is_not_a_module() {
        let err = Entry::of_image_manifest(&wasm_entry(Some(component_manifest()), serde_json::json!([wasm_layer(), wasm_layer()]))).unwrap_err();
        assert!(err.contains("2 layers"), "{err}");
    }

    #[test]
    fn an_image_index_is_not_a_module() {
        let bytes = serde_json::to_vec(&serde_json::json!({
            "schemaVersion": 2,
            "mediaType": "application/vnd.oci.image.index.v1+json",
            "manifests": [],
        }))
        .unwrap();
        let err = Entry::of_image_manifest(&bytes).unwrap_err();
        assert!(err.contains("application/vnd.oci.image.index.v1+json"), "{err}");
    }

    #[test]
    fn a_layer_digest_that_is_not_a_sha256_is_not_a_module() {
        let layer = serde_json::json!({ "mediaType": "application/wasm", "digest": "sha256:../../etc/passwd", "size": 1 });
        assert!(Entry::of_image_manifest(&wasm_entry(Some(component_manifest()), serde_json::json!([layer]))).is_err());
    }

    #[test]
    fn a_cached_file_that_differs_from_its_name_is_not_used() {
        let dir = std::env::temp_dir().join(format!("lf-registry-{}", uuid::Uuid::new_v4()));
        let bytes = b"the module".to_vec();
        let digest = format!("sha256:{}", hex(&Sha256::digest(&bytes)));
        let path = file_path(&dir, &digest).unwrap();
        let asked = CacheRead { path: &path, digest: &digest, most_bytes: 1024 };
        store(Some(path.clone()), &bytes);
        assert_eq!(cached(asked), Some(bytes.clone()));
        assert!(path.starts_with(dir.join("registry/sha256")));
        std::fs::write(&path, b"something else").unwrap();
        assert_eq!(cached(asked), None);
        assert!(!path.exists(), "the wrong file is removed");
        store(Some(path.clone()), &bytes);
        assert_eq!(cached(CacheRead { path: &path, digest: &digest, most_bytes: 4 }), None, "a file longer than the limit is not read");
        assert!(!path.exists(), "the long file is removed");
        assert_eq!(file_path(&dir, "sha256:../../x"), None, "a digest never names a path outside the cache");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_cached_link_is_not_followed() {
        let dir = std::env::temp_dir().join(format!("lf-registry-{}", uuid::Uuid::new_v4()));
        let bytes = b"the module".to_vec();
        let digest = format!("sha256:{}", hex(&Sha256::digest(&bytes)));
        let elsewhere = dir.join("elsewhere");
        std::fs::create_dir_all(dir.join("registry/sha256")).unwrap();
        std::fs::write(&elsewhere, &bytes).unwrap();
        let path = file_path(&dir, &digest).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &path).unwrap();
        assert_eq!(cached(CacheRead { path: &path, digest: &digest, most_bytes: 1024 }), None);
        assert!(std::fs::symlink_metadata(&path).is_err(), "the link is removed");
        assert!(elsewhere.exists(), "what it pointed at is left alone");
        std::fs::create_dir_all(&path).unwrap();
        assert_eq!(cached(CacheRead { path: &path, digest: &digest, most_bytes: 1024 }), None, "a folder is not a cached file");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_the_registrys_own_origin_is_the_registry() {
        let at = Address::parse("ghcr.io/listen-fire/modules/airtable").unwrap();
        let url = |text: &str| url::Url::parse(text).unwrap();
        assert!(on_registry(&at, &url("https://ghcr.io/v2/listen-fire/modules/airtable/tags/list")));
        assert!(on_registry(&at, &url("https://ghcr.io:443/v2/x")));
        assert!(!on_registry(&at, &url("https://evil.example/v2/x")));
        assert!(!on_registry(&at, &url("https://ghcr.io:444/v2/x")));
        assert!(!on_registry(&at, &url("http://ghcr.io/v2/x")));
        let local = Address::parse("127.0.0.1:5000/a").unwrap();
        assert!(on_registry(&local, &url("http://127.0.0.1:5000/v2/a")));
        assert!(!on_registry(&local, &url("http://127.0.0.1:5001/v2/a")));
    }

    #[test]
    fn a_tag_lists_next_page_stays_on_the_registry() {
        let at = Address::parse("ghcr.io/a/b").unwrap();
        assert_eq!(next_page_url(&at, "/v2/a/b/tags/list?n=2&last=x").unwrap().as_str(), "https://ghcr.io/v2/a/b/tags/list?n=2&last=x");
        assert_eq!(next_page_url(&at, "https://ghcr.io/v2/a/b/tags/list?last=y").unwrap().as_str(), "https://ghcr.io/v2/a/b/tags/list?last=y");
        let err = next_page_url(&at, "https://evil.example/v2/a/b/tags/list").unwrap_err();
        assert!(err.contains("another host"), "{err}");
        assert!(next_page_url(&at, "http://ghcr.io/v2/a/b/tags/list").is_err());
        assert!(next_page_url(&at, "https://ghcr.io:444/v2/a/b/tags/list").is_err());
    }

    #[test]
    fn a_missing_repository_or_reference_is_not_found_not_refused() {
        let at = Address::parse("ghcr.io/a/b").unwrap();
        let list = not_found(&at, None);
        assert_eq!(list.code, "REGISTRY_NOT_FOUND");
        assert_eq!(list.message, "the registry at ghcr.io has no a/b. Check the module's name and version.");
        assert_eq!(not_found(&at, Some("0.14.0")).message, "the registry at ghcr.io has no a/b at 0.14.0. Check the module's name and version.");
    }

    #[test]
    fn credentials_go_to_a_realm_only_over_https_or_on_this_machine() {
        let url = |text: &str| url::Url::parse(text).unwrap();
        assert!(carries_credentials(&url("https://ghcr.io/token")));
        assert!(carries_credentials(&url("http://127.0.0.1:5000/token")));
        assert!(carries_credentials(&url("http://localhost:5000/token")));
        assert!(carries_credentials(&url("http://[::1]:5000/token")));
        assert!(!carries_credentials(&url("http://auth.example/token")));
        assert!(!carries_credentials(&url("http://127.0.0.2/token")));
    }

    #[test]
    fn authorization_is_dropped_when_a_redirect_leaves_the_origin() {
        let url = |text: &str| url::Url::parse(text).unwrap();
        let from = url("https://ghcr.io/v2/a/blobs/sha256:1");
        assert!(keeps_authorization(&from, &url("https://ghcr.io/v2/other")));
        assert!(!keeps_authorization(&from, &url("https://pkg-containers.githubusercontent.com/x")));
        assert!(!keeps_authorization(&from, &url("https://ghcr.io:444/x")));
        assert!(!keeps_authorization(&from, &url("http://ghcr.io/x")));
    }

    #[test]
    fn a_redirect_goes_to_plain_http_only_on_this_machine() {
        let from = url::Url::parse("https://ghcr.io/v2/a/blobs/sha256:1").unwrap();
        assert_eq!(next_hop(&from, "/elsewhere").unwrap().as_str(), "https://ghcr.io/elsewhere");
        assert_eq!(next_hop(&from, "https://cdn.example/x?sig=1").unwrap().as_str(), "https://cdn.example/x?sig=1");
        assert!(next_hop(&from, "http://cdn.example/x").is_err());
        assert!(next_hop(&from, "file:///etc/passwd").is_err());
        let local = url::Url::parse("http://127.0.0.1:5000/v2/a").unwrap();
        assert_eq!(next_hop(&local, "http://127.0.0.1:5001/x").unwrap().as_str(), "http://127.0.0.1:5001/x");
        assert_eq!(next_hop(&local, "http://localhost:5001/x").unwrap().as_str(), "http://localhost:5001/x");
        assert!(next_hop(&local, "http://cdn.example/x").is_err(), "plain HTTP only on this machine, even from this machine");
        assert!(next_hop(&local, "http://127.0.0.2/x").is_err());
    }

    #[test]
    fn a_link_header_names_the_next_page() {
        assert_eq!(next_page(r#"</v2/a/tags/list?n=2&last=b>; rel="next""#), Some("/v2/a/tags/list?n=2&last=b"));
        assert_eq!(next_page(r#"<https://x/p1>; rel="prev", <https://x/p3>; rel=next"#), Some("https://x/p3"));
        assert_eq!(next_page(r#"</v2/a/tags/list?n=2&last=b>; rel="prev""#), None);
    }

    #[test]
    fn a_token_answer_names_its_token_in_either_field() {
        assert_eq!(token_of(br#"{"token":"abc"}"#).as_deref(), Some("abc"));
        assert_eq!(token_of(br#"{"access_token":"xyz"}"#).as_deref(), Some("xyz"));
        assert_eq!(token_of(br#"{"token":""}"#), None);
        assert_eq!(token_of(b"not json"), None);
    }

    #[test]
    fn the_token_variable_is_named_for_the_host() {
        assert_eq!(token_variable("ghcr.io"), "LF_REGISTRY_TOKEN_GHCR_IO");
        assert_eq!(token_variable("us-docker.pkg.dev"), "LF_REGISTRY_TOKEN_US__DOCKER_PKG_DEV");
        assert_eq!(token_variable("localhost:5000"), "LF_REGISTRY_TOKEN_LOCALHOST___5000");
        assert_eq!(token_variable("[::1]:5000"), "LF_REGISTRY_TOKEN_______1___5000");
        assert_ne!(token_variable("registry.gitlab.com"), token_variable("registry-gitlab.com"));
    }

    #[test]
    fn a_host_label_never_starts_or_ends_with_a_dash() {
        for text in ["-ghcr.io/a", "ghcr-.io/a", "ghcr.-io/a", "ghcr.io-/a", "registry.-gitlab.com/a"] {
            assert!(Address::parse(text).is_err(), "{text}");
        }
        assert!(Address::parse("us-docker.pkg.dev/a/b").is_ok());
    }

    const HOSTILE: &str = "x\nadded @lf/airtable 9.9.9\u{1b}[2K";
    const ESCAPED: &str = "x\\u{a}added @lf/airtable 9.9.9\\u{1b}[2K";

    fn assert_escaped(message: &str) {
        assert!(!message.chars().any(char::is_control), "raw control character in {message:?}");
        assert!(message.contains(ESCAPED), "{message}");
    }

    #[test]
    fn media_types_a_registry_chose_are_escaped_in_refusals() {
        let image_index = serde_json::to_vec(&serde_json::json!({ "schemaVersion": 2, "mediaType": HOSTILE })).unwrap();
        assert_escaped(&Entry::of_image_manifest(&image_index).unwrap_err());

        let bad_layer = serde_json::json!([{ "mediaType": HOSTILE, "digest": WASM_LAYER, "size": 1 }]);
        assert_escaped(&Entry::of_image_manifest(&wasm_entry(Some(component_manifest()), bad_layer)).unwrap_err());

        let empty_entry = |config_type: &str, layer_type: &str| {
            serde_json::to_vec(&serde_json::json!({
                "schemaVersion": 2,
                "mediaType": "application/vnd.oci.image.manifest.v1+json",
                "artifactType": "application/vnd.listen-fire.module.v1+json",
                "config": { "mediaType": config_type, "digest": "sha256:44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a", "size": 2 },
                "layers": [{ "mediaType": layer_type, "digest": "sha256:44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a", "size": 2 }],
                "annotations": { MODULE_ANNOTATION: r#"{"name":"@acme/crm","version":"1.0.0","protocol":2,"runs":"remote","url":"https://crm.example/lf"}"# },
            }))
            .unwrap()
        };
        assert_escaped(&Entry::of_image_manifest(&empty_entry("application/vnd.oci.empty.v1+json", HOSTILE)).unwrap_err());
        assert_escaped(&Entry::of_image_manifest(&empty_entry(HOSTILE, "application/vnd.oci.empty.v1+json")).unwrap_err());
    }

    #[test]
    fn addresses_a_host_chose_are_escaped_in_refusals() {
        let hostile = "http://[h\u{1b}\nadded lf airtable 9.9.9";
        let escaped = "[h\\u{1b}\\u{a}added lf airtable 9.9.9";
        let from = Url::parse("https://ghcr.io/v2/a/b/tags/list").unwrap();
        let at = Address { registry: "ghcr.io".into(), repository: "a/b".into() };
        for message in [next_hop(&from, hostile).unwrap_err(), next_page_url(&at, hostile).unwrap_err()] {
            assert!(!message.chars().any(char::is_control), "raw control character in {message:?}");
            assert!(message.contains(escaped), "{message}");
        }
    }

    #[test]
    fn a_token_address_a_host_chose_is_escaped_in_the_refusal() {
        let at = Address { registry: "ghcr.io".into(), repository: "a/b".into() };
        let ask = Ask { at: &at, url: Url::parse("https://ghcr.io/v2/a/b/tags/list").unwrap(), reference: None, accept: None, most_answer_bytes: 1024, deadline: Deadline::after(Duration::from_secs(1)) };
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        for realm in [HOSTILE.to_string(), format!("ftp://h/{HOSTILE}")] {
            let refused = runtime.block_on(authorization(Challenge::Bearer { realm, service: None, scope: None }, &ask)).unwrap_err();
            assert_eq!(refused.code, "REGISTRY_UNREACHABLE");
            assert!(!refused.message.chars().any(char::is_control), "{:?}", refused.message);
        }
    }

    /// A registry on this machine that answers every request 404 and counts them.
    fn registry_that_has_nothing() -> (Address, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let asked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = asked.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let mut request = [0u8; 4096];
                let _ = stream.read(&mut request);
                counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
            }
        });
        (Address::parse(&format!("127.0.0.1:{port}/listen-fire/modules/airtable")).unwrap(), asked)
    }

    #[test]
    fn a_manifest_cached_for_one_registry_is_not_taken_for_another_at_the_same_digest() {
        let dir = std::env::temp_dir().join(format!("lf-registry-{}", uuid::Uuid::new_v4()));
        let bytes = wasm_entry(Some(component_manifest()), serde_json::json!([wasm_layer()]));
        let digest = sha256_of(&bytes);
        let elsewhere = Address::parse("other.example/acme/airtable").unwrap();
        store(manifest_path(&dir, Reference { at: &elsewhere, reference: &digest }), &bytes);
        let (at, asked) = registry_that_has_nothing();
        let mut client = Client { authorizations: HashMap::new(), cache: Some(dir.clone()) };
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let got = runtime.block_on(client.entry(Reference { at: &at, reference: &digest }));
        match got {
            Err(FetchFailure::Refused(refusal)) => assert_eq!(refusal.code, "REGISTRY_NOT_FOUND"),
            other => panic!("expected the registry to be asked, and to have nothing: {other:?}"),
        }
        assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 1, "the registry the reference names was asked");
        let mut same = Client { authorizations: HashMap::new(), cache: Some(dir.clone()) };
        assert!(runtime.block_on(same.entry(Reference { at: &elsewhere, reference: &digest })).is_ok(), "the registry that sent it reads it from the cache");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_manifest_is_cached_under_the_registry_and_repository_that_sent_it() {
        let dir = Path::new("/cache");
        let digest = format!("sha256:{}", "a".repeat(64));
        let at = Address::parse("127.0.0.1:5000/acme/crm").unwrap();
        assert_eq!(manifest_path(dir, Reference { at: &at, reference: &digest }).unwrap(), dir.join(format!("registry/manifests/127.0.0.1_5000/acme/crm/sha256/{}", "a".repeat(64))));
        let made = Address { registry: "..".into(), repository: "../x".into() };
        assert_eq!(manifest_path(dir, Reference { at: &made, reference: &digest }), None, "an address that does not parse names no path");
    }

    #[test]
    fn a_token_address_over_plain_http_on_another_machine_is_refused_as_a_redirect_there_is() {
        let at = Address { registry: "ghcr.io".into(), repository: "a/b".into() };
        let ask = Ask { at: &at, url: Url::parse("https://ghcr.io/v2/a/b/tags/list").unwrap(), reference: None, accept: None, most_answer_bytes: 1024, deadline: Deadline::after(Duration::from_secs(1)) };
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let refused = runtime.block_on(authorization(Challenge::Bearer { realm: "http://auth.example/token".into(), service: None, scope: None }, &ask)).unwrap_err();
        assert_eq!(refused, unreachable(&at, next_hop(&ask.url, "http://auth.example/token").unwrap_err()));
        assert_eq!(
            refused.message,
            "listen-fire could not reach the registry at ghcr.io: https://ghcr.io/v2/a/b/tags/list pointed to plain HTTP on another machine (http://auth.example/token)."
        );
    }

    #[test]
    fn an_unreachable_registrys_error_is_escaped_and_cut_but_its_address_is_whole() {
        let at = Address { registry: "a-very-long-registry-name.registry.example.com:5000".into(), repository: "a/b".into() };
        let refused = unreachable(&at, format!("{HOSTILE}\u{200B}{}", "y".repeat(300)));
        assert!(refused.message.starts_with("listen-fire could not reach the registry at a-very-long-registry-name.registry.example.com:5000: "), "{}", refused.message);
        assert_escaped(&refused.message);
        assert!(refused.message.contains("\\u{200b}"), "{}", refused.message);
        assert!(refused.message.ends_with("y….") , "{}", refused.message);
    }
}
