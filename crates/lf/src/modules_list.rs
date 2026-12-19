//! The modules list: one small JSON file per module name, saying where the module is
//! published, which hosts it may send requests to, and every released version with the
//! checksum of the release (the digest of its registry entry, covering its file and its manifest). `add` reads it for a name, and `update` for a module added by name;
//! an address needs no list, and `install`, `check` and `run` never read it.

use std::ffi::OsStr;
use std::time::Duration;

use semver::Version;
use serde_json::Value;

use crate::http_out::{sent, Failure, Outgoing};
use crate::installed::{shown, Refusal};
use crate::module_name::ModuleName;
use crate::module_source::{fits, is_digest, is_this_machine, Address, Range};

/// Where the list is read unless `LF_MODULES_LIST` says otherwise.
pub const MODULES_LIST_DEFAULT: &str = "https://raw.githubusercontent.com/listen-fire/modules/main/list";

/// Where a person learns how to get a module listed.
const HOW_TO_GET_LISTED: &str = "https://github.com/listen-fire/modules";

/// An entry is a few short fields and a line per version; anything longer is not one.
const MOST_ENTRY_BYTES: usize = 64 * 1024;

const WITHIN: Duration = Duration::from_secs(30);

/// `LF_MODULES_LIST`, without its trailing `/`; unset or empty is the default.
pub fn list_base() -> Result<String, Refusal> {
    base_of(std::env::var_os("LF_MODULES_LIST").as_deref())
}

/// What `list_base` makes of the setting's value: tests read this, never the process's variables.
/// A value that is not text is refused, never read as unset, or the default list would be read unannounced.
fn base_of(setting: Option<&OsStr>) -> Result<String, Refusal> {
    match setting {
        None => Ok(MODULES_LIST_DEFAULT.to_string()),
        Some(value) => match value.to_str() {
            Some("") => Ok(MODULES_LIST_DEFAULT.to_string()),
            Some(base) => checked_base(base),
            None => Err(address_invalid(&value.to_string_lossy())),
        },
    }
}

fn address_invalid(text: &str) -> Refusal {
    Refusal {
        code: "MODULES_LIST_ADDRESS_INVALID",
        message: format!("LF_MODULES_LIST is \"{}\", which is not the address of a modules list. It is an https address, such as https://example.com/list.", shown(text)),
    }
}

/// HTTPS, or plain HTTP to this machine only, as for a registry. Nothing that could reshape the
/// entry's address once a name is appended: no user, no query, no fragment.
fn checked_base(text: &str) -> Result<String, Refusal> {
    let base = text.trim_end_matches('/');
    let invalid = || address_invalid(text);
    // The URL parser drops tabs and line breaks silently, so they are refused before it sees them.
    if base.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(invalid());
    }
    let url = url::Url::parse(base).map_err(|_| invalid())?;
    let host = url.host_str().unwrap_or_default();
    let scheme_ok = match url.scheme() {
        "https" => !host.is_empty(),
        "http" => is_this_machine(host),
        _ => false,
    };
    if !scheme_ok || !url.username().is_empty() || url.password().is_some() || url.query().is_some() || url.fragment().is_some() {
        return Err(invalid());
    }
    Ok(base.to_string())
}

/// What the list says about one module: the fields the program reads. Every other field is ignored.
#[derive(Debug, Clone, PartialEq)]
pub struct Listing {
    /// The written form the entry was read for.
    pub name: String,
    pub address: Address,
    pub hosts: Vec<String>,
    /// The module's sentence of why it cannot name its hosts, as the list's review saw it: `add`
    /// allows any host only when the manifest holds the same text.
    pub reaches_any_host: Option<String>,
    /// Oldest first.
    pub versions: Vec<ListedVersion>,
}

/// A released version and the checksum of the release, as its review saw it: the digest of its
/// registry entry, which names the file's checksum and holds the manifest, so neither can change unseen.
#[derive(Debug, Clone, PartialEq)]
pub struct ListedVersion {
    pub version: Version,
    pub checksum: String,
}

/// Why the list is read, so that each refusal says what did not happen.
#[derive(Debug, Clone, Copy)]
pub enum Purpose<'a> {
    Adding,
    /// `held` is the version the project keeps running.
    Updating { held: &'a str },
}

impl Purpose<'_> {
    /// What did not happen, and for an update what the project keeps.
    pub fn outcome(&self, name: &str) -> String {
        match self {
            Purpose::Adding => "Nothing was added.".to_string(),
            Purpose::Updating { held } => format!("{name} was not updated. The project keeps running {held}."),
        }
    }
}

/// Where an entry was read, and why.
struct EntryAt<'a> {
    name: &'a ModuleName,
    url: &'a str,
    purpose: Purpose<'a>,
}

impl EntryAt<'_> {
    fn written(&self) -> String {
        self.name.written()
    }
}

impl Listing {
    /// The entry the list answered for `at.name`.
    fn parse(at: EntryAt<'_>, body: &[u8]) -> Result<Listing, Refusal> {
        let asked = at.name.written();
        let invalid = |why: String| entry_invalid(&at, why);
        let value: Value = serde_json::from_slice(body).map_err(|_| invalid("it is not JSON".to_string()))?;
        let Value::Object(fields) = value else {
            return Err(invalid("it is not a JSON object".to_string()));
        };
        let text = |field: &str| match fields.get(field) {
            None => Err(invalid(format!("it has no \"{field}\""))),
            Some(Value::String(text)) => Ok(text.clone()),
            Some(_) => Err(invalid(format!("its \"{field}\" is not text"))),
        };
        let name = text("name")?;
        if ModuleName::parse(&name).is_ok_and(|parsed| parsed.role.is_some()) {
            return Err(invalid(format!("its \"name\" is {}, which holds a role; \"name\" is the plain name, and \"role\" is a field of its own", shown(&name))));
        }
        let role = match fields.get("role") {
            None => None,
            Some(Value::String(role)) => Some(role.clone()),
            Some(_) => return Err(invalid("its \"role\" is not text".to_string())),
        };
        let written = match &role {
            Some(role) => format!("{role}={name}"),
            None => name.clone(),
        };
        if written != asked {
            return Err(invalid(match (&role, at.name.role) {
                (None, None) => format!("its \"name\" is {}, not {asked}", shown(&name)),
                _ => format!("its \"name\" and \"role\" are {}, not {asked}", shown(&written)),
            }));
        }
        let address = text("address")?;
        let address = Address::parse(&address).map_err(|_| invalid(format!("its \"address\" is \"{}\", which is not a registry address", shown(&address))))?;
        let hosts = match fields.get("hosts") {
            None => return Err(invalid("it has no \"hosts\"".to_string())),
            Some(Value::Array(items)) => items.iter().map(|item| item.as_str().map(str::to_string)).collect::<Option<Vec<String>>>(),
            Some(_) => None,
        }
        .ok_or_else(|| invalid("its \"hosts\" is not a list of text".to_string()))?;
        let reaches_any_host = fields
            .get("reachesAnyHost")
            .map(|value| crate::installed::reaches_any_host_sentence(value.as_str()))
            .transpose()
            .map_err(|_| invalid("its \"reachesAnyHost\" is not a sentence that says why the module cannot name its hosts".to_string()))?;
        let listed = match fields.get("versions") {
            None => return Err(invalid("it has no \"versions\"".to_string())),
            Some(Value::Object(listed)) => listed,
            Some(_) => return Err(invalid("its \"versions\" is not an object".to_string())),
        };
        let mut versions = listed
            .iter()
            .map(|(key, checksum)| {
                let version = Version::parse(key).map_err(|_| invalid(format!("its \"versions\" names \"{}\", which is not a version", shown(key))))?;
                match checksum {
                    Value::String(checksum) if is_digest(checksum) => Ok(ListedVersion { version, checksum: checksum.clone() }),
                    Value::String(checksum) => Err(invalid(format!("its checksum for {key} is \"{}\", which is not sha256: and 64 lower case hex digits", shown(checksum)))),
                    _ => Err(invalid(format!("its checksum for {key} is not text"))),
                }
            })
            .collect::<Result<Vec<ListedVersion>, Refusal>>()?;
        versions.sort_by(|a, b| a.version.cmp(&b.version));
        Ok(Listing { name: written, address, hosts, reaches_any_host, versions })
    }

    /// The newest listed version `range` holds, as `pick` chooses among a registry's tags.
    pub fn newest(&self, range: Option<&Range>) -> Option<&ListedVersion> {
        self.versions.iter().filter(|listed| fits(&listed.version, range)).max_by(|a, b| a.version.cmp(&b.version))
    }

    /// No listed version fits what was asked: `range`, or the newest release when `None`.
    pub fn no_version_fits(&self, range: Option<&Range>, purpose: Purpose<'_>) -> Refusal {
        let name = &self.name;
        let asked = match range {
            Some(range) => format!("{name} has no version matching {} in the modules list.", range.text()),
            None => format!("{name} has no released version in the modules list."),
        };
        let holds = match self.versions.as_slice() {
            [] => "The list holds no version of it yet.".to_string(),
            [only] => format!("The list holds {}.", only.version),
            [earlier @ .., last] => format!("The list holds {} and {}.", earlier.iter().map(|listed| listed.version.to_string()).collect::<Vec<_>>().join(", "), last.version),
        };
        let prerelease = match (range, self.versions.is_empty()) {
            (None, false) => " Name a version to add a prerelease.",
            _ => "",
        };
        Refusal {
            code: "MODULE_VERSION_NOT_LISTED",
            message: format!(
                "{asked} {holds}{prerelease} A version is listed once its author's pull request to the list is merged. {}",
                purpose.outcome(name)
            ),
        }
    }
}

/// The release `add` or `update` is about to place, and what the list records for its version.
pub struct ReleaseCheck<'a> {
    pub listed: &'a ListedVersion,
    /// The digest of the registry entry read, which `lf.lock` would hold as `digest`.
    pub found: &'a str,
    pub purpose: Purpose<'a>,
}

/// The registry's release must be the one the list records, so what a review saw is what a project gets:
/// the file and the manifest beside it, whose `reaches` are the hosts the module may send requests to.
/// Compared as text: both are `sha256:` and 64 lower case hex digits.
pub fn release_is_listed(name: &str, check: ReleaseCheck<'_>) -> Result<(), Refusal> {
    let ReleaseCheck { listed, found, purpose } = check;
    if found == listed.checksum {
        return Ok(());
    }
    let way_on = match purpose {
        Purpose::Adding => "Add another version the list holds, or tell the module's author.",
        Purpose::Updating { .. } => "Tell the module's author.",
    };
    Err(Refusal {
        code: "MODULE_CHECKSUM_NOT_LISTED",
        message: format!(
            "The checksum of the release {name} {} in the registry is not the one the modules list records. It covers the module's file and its manifest. The registry's is {}. The list records {}. {} {way_on}",
            listed.version,
            shown(found),
            listed.checksum,
            purpose.outcome(name)
        ),
    })
}

fn entry_invalid(at: &EntryAt<'_>, why: String) -> Refusal {
    Refusal {
        code: "MODULES_LIST_ENTRY_INVALID",
        message: format!("The modules list's entry for {} at {} cannot be used: {why}. {}", at.written(), shown(at.url), at.purpose.outcome(&at.written())),
    }
}

fn unreachable(at: &EntryAt<'_>, why: String) -> Refusal {
    let after = match at.purpose {
        Purpose::Adding => "Nothing was added. To add a module without the list, give its address: listen-fire add <registry>/<path>.".to_string(),
        purpose @ Purpose::Updating { .. } => format!("{} Try again later.", purpose.outcome(&at.written())),
    };
    Refusal { code: "MODULES_LIST_UNREACHABLE", message: format!("The modules list could not be read at {}: {why}. {after}", shown(at.url)) }
}

/// What to read from the list, and why.
pub struct Reading<'a> {
    /// A module's written name, already checked.
    pub name: &'a ModuleName,
    pub base: &'a str,
    pub purpose: Purpose<'a>,
}

/// The entry for a module from the list: one GET, no redirect followed and no token sent, so the
/// list never leads the program to another host.
pub async fn listing(reading: Reading<'_>) -> Result<Listing, Refusal> {
    let Reading { name, base, purpose } = reading;
    let url = format!("{base}/{}.json", name.written());
    let at = EntryAt { name, url: &url, purpose };
    let asking = sent(Outgoing { method: "GET", url: &url, headers: &[], body: Vec::new(), most_answer_bytes: MOST_ENTRY_BYTES });
    let answer = match tokio::time::timeout(WITHIN, asking).await {
        Err(_) => return Err(unreachable(&at, format!("it did not answer within {} s", WITHIN.as_secs()))),
        Ok(Err(Failure::Failed(why))) => return Err(unreachable(&at, shown(&why))),
        Ok(Err(Failure::TooLong { status: 200 })) => return Err(entry_invalid(&at, format!("it is longer than {} KiB", MOST_ENTRY_BYTES >> 10))),
        Ok(Err(Failure::TooLong { status })) => return Err(answered(&at, Answered { status, location: None })),
        Ok(Ok(answer)) => answer,
    };
    if answer.status == 200 {
        return Listing::parse(at, &answer.body);
    }
    let location = answer.headers.iter().find(|(header, _)| header.eq_ignore_ascii_case("location")).map(|(_, value)| value.as_str());
    Err(answered(&at, Answered { status: answer.status, location }))
}

/// An answer that is not the entry.
struct Answered<'a> {
    status: u16,
    location: Option<&'a str>,
}

fn answered(at: &EntryAt<'_>, answer: Answered<'_>) -> Refusal {
    let Answered { status, location } = answer;
    let EntryAt { url, purpose, .. } = at;
    let name = at.written();
    match status {
        404 => Refusal {
            code: "MODULE_NOT_LISTED",
            message: match purpose {
                Purpose::Adding => format!(
                    "{name} is not in the modules list ({}). If you know where it is published, add it by its address: listen-fire add <registry>/<path>. To get a module listed, see {HOW_TO_GET_LISTED}.",
                    shown(url)
                ),
                Purpose::Updating { held } => format!(
                    "{name} is no longer in the modules list ({}). It was not updated. The project keeps running {held}. To keep that version, do nothing. To stop using it, run listen-fire remove {name}.",
                    shown(url)
                ),
            },
        },
        300..=399 => unreachable(
            at,
            match location {
                Some(to) => format!("it sent the request elsewhere ({}), and listen-fire does not follow that", shown(to)),
                None => "it sent the request elsewhere, and listen-fire does not follow that".to_string(),
            },
        ),
        _ => unreachable(at, format!("it answered HTTP {status}")),
    }
}

/// The hosts in `reaches` the listing does not allow, compared as text: nothing is lowered,
/// trimmed or expanded, so a pattern is allowed only by the same pattern.
pub fn unlisted<'a>(reaches: &'a [String], listing: &Listing) -> Vec<&'a str> {
    reaches.iter().map(String::as_str).filter(|host| !listing.hosts.iter().any(|listed| listed == host)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str = "https://x.example/list/@acme/weather.json";

    fn weather_name() -> ModuleName {
        ModuleName::parse("@acme/weather").unwrap()
    }

    fn parsed(body: &str) -> Result<Listing, Refusal> {
        Listing::parse(EntryAt { name: &weather_name(), url: URL, purpose: Purpose::Adding }, body.as_bytes())
    }

    fn parsed_as(name: &str, body: &str) -> Result<Listing, Refusal> {
        Listing::parse(EntryAt { name: &ModuleName::parse(name).unwrap(), url: URL, purpose: Purpose::Adding }, body.as_bytes())
    }

    fn digest(hex: char) -> String {
        format!("sha256:{}", hex.to_string().repeat(64))
    }

    #[test]
    fn the_default_list_is_listen_fires() {
        assert_eq!(MODULES_LIST_DEFAULT, "https://raw.githubusercontent.com/listen-fire/modules/main/list");
        assert_eq!(base_of(None).unwrap(), MODULES_LIST_DEFAULT);
        assert_eq!(base_of(Some(OsStr::new(""))).unwrap(), MODULES_LIST_DEFAULT);
    }

    #[test]
    #[cfg(unix)]
    fn a_setting_that_is_not_text_is_refused_not_read_as_unset() {
        use std::os::unix::ffi::OsStrExt;
        let refused = base_of(Some(OsStr::from_bytes(b"https://x.example/\xff\x1b[2K"))).unwrap_err();
        assert_eq!(refused.code, "MODULES_LIST_ADDRESS_INVALID");
        assert_eq!(
            refused.message,
            "LF_MODULES_LIST is \"https://x.example/\u{fffd}\\u{1b}[2K\", which is not the address of a modules list. It is an https address, such as https://example.com/list."
        );
    }

    #[test]
    fn a_list_address_drops_trailing_slashes() {
        assert_eq!(base_of(Some(OsStr::new("https://x.example/list//"))).unwrap(), "https://x.example/list");
        assert_eq!(base_of(Some(OsStr::new("http://127.0.0.1:9/list/"))).unwrap(), "http://127.0.0.1:9/list");
    }

    #[test]
    fn a_list_is_https_or_on_this_machine() {
        for good in ["https://x.example/list", "http://127.0.0.1:9/list", "http://localhost:9/list", "http://[::1]:9/list"] {
            assert_eq!(checked_base(good).unwrap(), good);
        }
        for bad in ["http://x.example/list", "ftp://x", "x.example/list", "https://user@x.example/list", "https://x.example/list?a=b", "http://127.0.0.1.x.example/list"] {
            let refused = checked_base(bad).unwrap_err();
            assert_eq!(refused.code, "MODULES_LIST_ADDRESS_INVALID", "{bad}");
            assert_eq!(
                refused.message,
                format!("LF_MODULES_LIST is \"{bad}\", which is not the address of a modules list. It is an https address, such as https://example.com/list.")
            );
        }
        for hidden in ["https://x.example/li\nst", "https://x.example/\u{1b}[2Klist"] {
            let refused = checked_base(hidden).unwrap_err();
            assert_eq!(refused.code, "MODULES_LIST_ADDRESS_INVALID", "{hidden:?}");
            assert!(!refused.message.contains(['\n', '\u{1b}']), "{}", refused.message);
        }
        assert!(checked_base("https://x.example/\u{1b}[2Klist").unwrap_err().message.contains("https://x.example/\\u{1b}[2Klist"));
    }

    #[test]
    fn an_entry_reads_its_four_fields_and_ignores_the_rest() {
        let body = format!(
            r#"{{"name": "@acme/weather", "address": "ghcr.io/acme/weather", "hosts": ["api.weather.example"], "versions": {{"1.10.0": "{}", "1.2.0": "{}"}}, "source": "https://github.com/acme/weather", "later": [1, 2]}}"#,
            digest('b'),
            digest('a')
        );
        assert_eq!(
            parsed(&body).unwrap(),
            Listing {
                name: "@acme/weather".into(),
                address: Address { registry: "ghcr.io".into(), repository: "acme/weather".into() },
                hosts: vec!["api.weather.example".into()],
                reaches_any_host: None,
                versions: vec![
                    ListedVersion { version: Version::new(1, 2, 0), checksum: digest('a') },
                    ListedVersion { version: Version::new(1, 10, 0), checksum: digest('b') },
                ],
            }
        );
        let none = parsed(r#"{"name": "@acme/weather", "address": "ghcr.io/acme/weather", "hosts": [], "versions": {}}"#).unwrap();
        assert_eq!(none.versions, vec![]);
        assert_eq!(none.newest(None), None);
    }

    #[test]
    fn versions_are_refused_when() {
        let entry = |versions: &str| format!(r#"{{"name": "@acme/weather", "address": "ghcr.io/acme/weather", "hosts": [], {versions}}}"#);
        let hex = "a".repeat(64);
        let cases: Vec<(String, String)> = vec![
            (entry(r#""other": 1"#), "it has no \"versions\"".into()),
            (entry(&format!(r#""versions": ["1.0.0", "sha256:{hex}"]"#)), "its \"versions\" is not an object".into()),
            (entry(r#""versions": "1.0.0""#), "its \"versions\" is not an object".into()),
            (entry(&format!(r#""versions": {{"1.0": "sha256:{hex}"}}"#)), "its \"versions\" names \"1.0\", which is not a version".into()),
            (entry(&format!(r#""versions": {{"1.0.0\u001b[2K": "sha256:{hex}"}}"#)), "its \"versions\" names \"1.0.0\\u{1b}[2K\", which is not a version".into()),
            (entry(&format!(r#""versions": {{"1.0.0": "{hex}"}}"#)), format!("its checksum for 1.0.0 is \"{hex}\", which is not sha256: and 64 lower case hex digits")),
            (entry(&format!(r#""versions": {{"1.0.0": "sha256:{}"}}"#, "A".repeat(64))), format!("its checksum for 1.0.0 is \"sha256:{}\", which is not sha256: and 64 lower case hex digits", "A".repeat(64))),
            (entry(&format!(r#""versions": {{"1.0.0": "sha256:{}"}}"#, "a".repeat(63))), format!("its checksum for 1.0.0 is \"sha256:{}\", which is not sha256: and 64 lower case hex digits", "a".repeat(63))),
            (entry(r#""versions": {"1.0.0": 7}"#), "its checksum for 1.0.0 is not text".into()),
        ];
        for (body, why) in cases {
            let refused = parsed(&body).unwrap_err();
            assert_eq!(refused.code, "MODULES_LIST_ENTRY_INVALID", "{body}");
            assert_eq!(refused.message, format!("The modules list's entry for @acme/weather at {URL} cannot be used: {why}. Nothing was added."), "{body}");
        }
    }

    fn weather(versions: &[&str]) -> Listing {
        Listing {
            name: "@acme/weather".into(),
            address: Address { registry: "ghcr.io".into(), repository: "acme/weather".into() },
            hosts: vec![],
            reaches_any_host: None,
            versions: versions.iter().map(|v| ListedVersion { version: Version::parse(v).unwrap(), checksum: digest('a') }).collect(),
        }
    }

    #[test]
    fn the_newest_listed_version_in_a_range_is_taken() {
        let listing = weather(&["1.0.0", "1.1.0", "2.0.0-rc.1"]);
        let newest = |range: Option<&str>| listing.newest(range.map(|r| Range::parse(r).unwrap()).as_ref()).map(|listed| listed.version.to_string());
        assert_eq!(newest(None).as_deref(), Some("1.1.0"));
        assert_eq!(newest(Some("1.0")).as_deref(), Some("1.0.0"));
        assert_eq!(newest(Some("2.0.0-rc.1")).as_deref(), Some("2.0.0-rc.1"));
        assert_eq!(newest(Some("2")), None);
    }

    #[test]
    fn no_listed_version_says_what_the_list_holds() {
        let said = |versions: &[&str], range: Option<&str>, purpose| weather(versions).no_version_fits(range.map(|r| Range::parse(r).unwrap()).as_ref(), purpose).message;
        let pr = "A version is listed once its author's pull request to the list is merged.";
        assert_eq!(said(&["1.0.0"], Some("2"), Purpose::Adding), format!("@acme/weather has no version matching 2 in the modules list. The list holds 1.0.0. {pr} Nothing was added."));
        assert_eq!(
            said(&["1.0.0", "1.1.0", "1.2.0"], Some("2"), Purpose::Updating { held: "1.0.0" }),
            format!("@acme/weather has no version matching 2 in the modules list. The list holds 1.0.0, 1.1.0 and 1.2.0. {pr} @acme/weather was not updated. The project keeps running 1.0.0.")
        );
        assert_eq!(said(&[], None, Purpose::Adding), format!("@acme/weather has no released version in the modules list. The list holds no version of it yet. {pr} Nothing was added."));
        assert_eq!(
            said(&["2.0.0-rc.1"], None, Purpose::Adding),
            format!("@acme/weather has no released version in the modules list. The list holds 2.0.0-rc.1. Name a version to add a prerelease. {pr} Nothing was added.")
        );
    }

    #[test]
    fn a_release_is_compared_with_its_listed_checksum_as_text() {
        let listed = ListedVersion { version: Version::new(1, 0, 0), checksum: digest('a') };
        assert!(release_is_listed("@acme/weather", ReleaseCheck { listed: &listed, found: &digest('a'), purpose: Purpose::Adding }).is_ok());
        let refused = release_is_listed("@acme/weather", ReleaseCheck { listed: &listed, found: &digest('b'), purpose: Purpose::Adding }).unwrap_err();
        assert_eq!(refused.code, "MODULE_CHECKSUM_NOT_LISTED");
        let differs = format!(
            "The checksum of the release @acme/weather 1.0.0 in the registry is not the one the modules list records. It covers the module's file and its manifest. The registry's is {}. The list records {}.",
            digest('b'),
            digest('a')
        );
        assert_eq!(refused.message, format!("{differs} Nothing was added. Add another version the list holds, or tell the module's author."));
        let updating = release_is_listed("@acme/weather", ReleaseCheck { listed: &listed, found: &digest('b'), purpose: Purpose::Updating { held: "0.9.0" } }).unwrap_err();
        assert_eq!(updating.message, format!("{differs} @acme/weather was not updated. The project keeps running 0.9.0. Tell the module's author."));
    }

    #[test]
    fn an_entry_read_for_an_update_says_the_module_was_not_updated() {
        let at = EntryAt { name: &weather_name(), url: URL, purpose: Purpose::Updating { held: "1.0.0" } };
        let refused = Listing::parse(at, b"[]").unwrap_err();
        assert_eq!(refused.message, format!("The modules list's entry for @acme/weather at {URL} cannot be used: it is not a JSON object. @acme/weather was not updated. The project keeps running 1.0.0."));
        let at = EntryAt { name: &weather_name(), url: URL, purpose: Purpose::Updating { held: "1.0.0" } };
        assert_eq!(
            answered(&at, Answered { status: 404, location: None }).message,
            format!("@acme/weather is no longer in the modules list ({URL}). It was not updated. The project keeps running 1.0.0. To keep that version, do nothing. To stop using it, run listen-fire remove @acme/weather.")
        );
        assert_eq!(
            answered(&at, Answered { status: 500, location: None }).message,
            format!("The modules list could not be read at {URL}: it answered HTTP 500. @acme/weather was not updated. The project keeps running 1.0.0. Try again later.")
        );
    }

    #[test]
    fn an_entry_is_refused_when() {
        let entry = |fields: &str| format!(r#"{{"name": "@acme/weather", "address": "ghcr.io/acme/weather", "hosts": [], "versions": {{}}, {fields}}}"#);
        let cases: Vec<(String, &str)> = vec![
            ("not json".into(), "it is not JSON"),
            ("[]".into(), "it is not a JSON object"),
            ("null".into(), "it is not a JSON object"),
            ("7".into(), "it is not a JSON object"),
            (r#"{"address": "ghcr.io/acme/weather", "hosts": []}"#.into(), "it has no \"name\""),
            (r#"{"name": 7, "address": "ghcr.io/acme/weather", "hosts": []}"#.into(), "its \"name\" is not text"),
            (r#"{"name": "@acme/other", "address": "ghcr.io/acme/weather", "hosts": []}"#.into(), "its \"name\" is @acme/other, not @acme/weather"),
            (r#"{"name": "@acme/weather\u001b[2K", "address": "ghcr.io/acme/weather", "hosts": []}"#.into(), "its \"name\" is @acme/weather\\u{1b}[2K, not @acme/weather"),
            (r#"{"name": "@acme/weather", "hosts": []}"#.into(), "it has no \"address\""),
            (r#"{"name": "@acme/weather", "address": "ghcr.io/Acme/x", "hosts": []}"#.into(), "its \"address\" is \"ghcr.io/Acme/x\", which is not a registry address"),
            (r#"{"name": "@acme/weather", "address": "user@ghcr.io/acme/x", "hosts": []}"#.into(), "its \"address\" is \"user@ghcr.io/acme/x\", which is not a registry address"),
            (r#"{"name": "@acme/weather", "address": "ghcr.io/acme/x/", "hosts": []}"#.into(), "its \"address\" is \"ghcr.io/acme/x/\", which is not a registry address"),
            (r#"{"name": "@acme/weather", "address": "ghcr.io/acme/weather"}"#.into(), "it has no \"hosts\""),
            (r#"{"name": "@acme/weather", "address": "ghcr.io/acme/weather", "hosts": "api.weather.example"}"#.into(), "its \"hosts\" is not a list of text"),
            (r#"{"name": "@acme/weather", "address": "ghcr.io/acme/weather", "hosts": ["api.weather.example", 7]}"#.into(), "its \"hosts\" is not a list of text"),
            (entry(r#""reachesAnyHost": true"#), "its \"reachesAnyHost\" is not a sentence that says why the module cannot name its hosts"),
            (entry(r#""reachesAnyHost": """#), "its \"reachesAnyHost\" is not a sentence that says why the module cannot name its hosts"),
            (entry(&format!(r#""reachesAnyHost": "{}""#, "a".repeat(301))), "its \"reachesAnyHost\" is not a sentence that says why the module cannot name its hosts"),
        ];
        assert_eq!(parsed(&entry(r#""reachesAnyHost": "Its files are on hosts it cannot name.""#)).unwrap().reaches_any_host.as_deref(), Some("Its files are on hosts it cannot name."));
        assert_eq!(parsed(&entry(r#""reachesAnyhost": "misspelled""#)).unwrap().reaches_any_host, None);
        assert!(parsed(&entry(r#""extra": 1"#)).is_ok());
        for (body, why) in cases {
            let refused = parsed(&body).unwrap_err();
            assert_eq!(refused.code, "MODULES_LIST_ENTRY_INVALID", "{body}");
            assert_eq!(refused.message, format!("The modules list's entry for @acme/weather at {URL} cannot be used: {why}. Nothing was added."), "{body}");
        }
    }

    #[test]
    fn hosts_are_compared_as_text() {
        let listing = |hosts: &[&str]| Listing {
            name: "@acme/weather".into(),
            address: Address { registry: "ghcr.io".into(), repository: "acme/weather".into() },
            hosts: hosts.iter().map(|h| h.to_string()).collect(),
            reaches_any_host: None,
            versions: vec![],
        };
        let reaches = |hosts: &[&str]| hosts.iter().map(|h| h.to_string()).collect::<Vec<_>>();
        assert_eq!(unlisted(&reaches(&["api.x.example"]), &listing(&["API.x.example"])), vec!["api.x.example"]);
        assert_eq!(unlisted(&reaches(&["*.x.example"]), &listing(&["*.x.example"])), Vec::<&str>::new());
        assert_eq!(unlisted(&reaches(&["a.x.example"]), &listing(&["*.x.example"])), vec!["a.x.example"]);
        assert_eq!(unlisted(&reaches(&["api.x.example ", "api.x.example"]), &listing(&["api.x.example"])), vec!["api.x.example "]);
    }

    #[test]
    fn an_answer_that_is_not_the_entry_says_what_happened() {
        let said = |status: u16, location: Option<&str>, purpose| answered(&EntryAt { name: &weather_name(), url: URL, purpose }, Answered { status, location });
        let elsewhere = said(302, None, Purpose::Adding);
        assert_eq!(elsewhere.code, "MODULES_LIST_UNREACHABLE");
        assert_eq!(
            elsewhere.message,
            format!("The modules list could not be read at {URL}: it sent the request elsewhere, and listen-fire does not follow that. Nothing was added. To add a module without the list, give its address: listen-fire add <registry>/<path>.")
        );
        assert_eq!(said(301, None, Purpose::Adding).message, elsewhere.message);
        let with_location = said(302, Some("https://evil.example/\u{1b}[2K"), Purpose::Adding);
        assert!(with_location.message.contains("(https://evil.example/\\u{1b}[2K)") && !with_location.message.contains('\u{1b}'), "{}", with_location.message);
        let broken = said(500, None, Purpose::Updating { held: "1.2.0" });
        assert_eq!(broken.code, "MODULES_LIST_UNREACHABLE");
        assert_eq!(broken.message, format!("The modules list could not be read at {URL}: it answered HTTP 500. @acme/weather was not updated. The project keeps running 1.2.0. Try again later."));
    }

    #[test]
    fn an_entry_for_a_role_module_says_the_role_and_the_two_joined_are_the_name_asked() {
        let entry = |role: &str| format!(r#"{{"name": "@lf/postgres", {role}"address": "ghcr.io/acme/pg", "hosts": [], "versions": {{}}}}"#);
        let listing = parsed_as("limiter=@lf/postgres", &entry(r#""role": "limiter", "#)).unwrap();
        assert_eq!(listing.name, "limiter=@lf/postgres");
        let refused = parsed_as("limiter=@lf/postgres", &entry("")).unwrap_err();
        assert_eq!(refused.code, "MODULES_LIST_ENTRY_INVALID");
        assert!(refused.message.contains("cannot be used: its \"name\" and \"role\" are @lf/postgres, not limiter=@lf/postgres."), "{}", refused.message);
        let refused = parsed_as("@lf/postgres", &entry(r#""role": "limiter", "#)).unwrap_err();
        assert!(refused.message.contains("its \"name\" and \"role\" are limiter=@lf/postgres, not @lf/postgres."), "{}", refused.message);
        let refused = parsed_as("limiter=@lf/postgres", &entry(r#""role": "store", "#)).unwrap_err();
        assert!(refused.message.contains("are store=@lf/postgres, not limiter=@lf/postgres."), "{}", refused.message);
        let refused = parsed_as("limiter=@lf/postgres", &entry(r#""role": 3, "#)).unwrap_err();
        assert!(refused.message.contains("its \"role\" is not text"), "{}", refused.message);
        let refused = parsed_as("limiter=@lf/postgres", &entry(r#""role": "vision", "#)).unwrap_err();
        assert!(refused.message.contains("are vision=@lf/postgres, not limiter=@lf/postgres."), "{}", refused.message);
    }

    #[test]
    fn an_entry_whose_name_holds_a_role_is_refused_since_the_role_is_its_own_field() {
        let body = r#"{"name": "limiter=@lf/postgres", "address": "ghcr.io/acme/pg", "hosts": [], "versions": {}}"#;
        let refused = parsed_as("limiter=@lf/postgres", body).unwrap_err();
        assert_eq!(refused.code, "MODULES_LIST_ENTRY_INVALID");
        assert!(
            refused.message.contains("cannot be used: its \"name\" is limiter=@lf/postgres, which holds a role; \"name\" is the plain name, and \"role\" is a field of its own."),
            "{}",
            refused.message
        );
    }
}
