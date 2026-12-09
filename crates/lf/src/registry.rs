//! A module's place in a container registry: the address a name maps to, the
//! version range a person asks for, and which tag that range picks
//! (docs/contracts/module-lock.md, "Names"). Nothing here touches the network.

use std::fmt;

use semver::Version;

use crate::installed::{is_module_name, Refusal};

/// Where `@lf/<name>` modules live unless `LF_REGISTRY_BASE` says otherwise.
#[allow(dead_code)]
pub const LF_REGISTRY_BASE_DEFAULT: &str = "ghcr.io/listen-fire/modules";

#[derive(Debug, Clone, PartialEq)]
pub struct Address {
    pub registry: String,
    pub repository: String,
}

impl fmt::Display for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.registry, self.repository)
    }
}

impl Address {
    /// `<registry>/<repository>`: the first part is a host, so it holds a dot or a port, or is `localhost`.
    #[allow(dead_code)]
    pub fn parse(text: &str) -> Result<Address, String> {
        let (registry, repository) = text.split_once('/').ok_or_else(|| format!("\"{text}\" has no repository after the registry"))?;
        let host_like = registry == "localhost" || registry.contains('.') || registry.contains(':');
        let host_chars = registry.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']'));
        if !host_like || !host_chars {
            return Err(format!("\"{registry}\" is not a registry host"));
        }
        let component = |c: &str| !c.is_empty() && c.chars().all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, '.' | '_' | '-'));
        if !repository.split('/').all(component) {
            return Err(format!("\"{repository}\" is not a repository path"));
        }
        Ok(Address { registry: registry.to_string(), repository: repository.to_string() })
    }

    /// Plain HTTP for a loopback registry, as Docker does; HTTPS for every other.
    #[allow(dead_code)]
    pub fn base_url(&self) -> String {
        let host = if self.registry.starts_with('[') {
            self.registry.find(']').map_or(self.registry.as_str(), |end| &self.registry[..=end])
        } else {
            self.registry.split(':').next().unwrap_or(&self.registry)
        };
        let scheme = if matches!(host, "localhost" | "127.0.0.1" | "[::1]") { "http" } else { "https" };
        format!("{scheme}://{}", self.registry)
    }
}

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
    #[allow(dead_code)]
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
        let range = version.map(|v| Range::parse(v).map_err(|_| invalid())).transpose()?;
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
        } else {
            Wanted::At { address: Address::parse(subject).map_err(|_| invalid())? }
        };
        Ok(Asked { wanted, range })
    }
}

/// `@lf/<name>` maps to `<base>/<name>` by rule: no list of modules is held anywhere.
/// `base` is `LF_REGISTRY_BASE`.
#[allow(dead_code)]
pub fn lf_address(name: &str, base: Option<&str>) -> Address {
    let short = name.strip_prefix("@lf/").unwrap_or(name);
    let base = base.unwrap_or(LF_REGISTRY_BASE_DEFAULT).trim_end_matches('/');
    match base.split_once('/') {
        Some((registry, path)) => Address { registry: registry.to_string(), repository: format!("{path}/{short}") },
        None => Address { registry: base.to_string(), repository: short.to_string() },
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Spec {
    /// A full version, a prerelease included: only that one.
    Exact(Version),
    /// `1` or `0.14`: the releases that begin with these numbers.
    Prefix(Vec<u64>),
}

/// A version range as a person writes it. The text is what the lock keeps.
#[derive(Debug, Clone, PartialEq)]
pub struct Range {
    text: String,
    spec: Spec,
}

impl Range {
    #[allow(dead_code)]
    pub fn parse(text: &str) -> Result<Range, String> {
        let bad = || format!("\"{text}\" is not a version or a range of versions: give a version such as 0.14 or 0.14.2");
        if let Ok(version) = Version::parse(text) {
            return Ok(Range { text: text.to_string(), spec: Spec::Exact(version) });
        }
        let numbers = text
            .split('.')
            .map(|n| if n.bytes().all(|b| b.is_ascii_digit()) && (n == "0" || !n.starts_with('0')) { n.parse::<u64>().ok() } else { None })
            .collect::<Option<Vec<u64>>>()
            .filter(|numbers| numbers.len() < 3)
            .ok_or_else(bad)?;
        Ok(Range { text: text.to_string(), spec: Spec::Prefix(numbers) })
    }

    #[allow(dead_code)]
    pub fn text(&self) -> &str {
        &self.text
    }

    fn holds(&self, version: &Version) -> bool {
        match &self.spec {
            Spec::Exact(exact) => version == exact,
            Spec::Prefix(numbers) => {
                version.pre.is_empty() && [version.major, version.minor].iter().zip(numbers).all(|(have, want)| have == want)
            }
        }
    }
}

/// The newest tag, among those that are versions, that the range holds. With no range, the newest release:
/// a prerelease is taken only when a range names it exactly.
#[allow(dead_code)]
pub fn pick(tags: &[String], range: Option<&Range>) -> Option<Version> {
    tags.iter()
        .filter_map(|tag| Version::parse(tag).ok())
        .filter(|version| match range {
            Some(range) => range.holds(version),
            None => version.pre.is_empty(),
        })
        .max()
}

/// The range recorded when none was given: the version's compatibility key,
/// so an update never crosses a breaking change (the minor under 0.x, the major from 1.0).
#[allow(dead_code)]
pub fn range_of(picked: &Version) -> String {
    if picked.major == 0 { format!("0.{}", picked.minor) } else { picked.major.to_string() }
}

/// The environment variable holding a private registry's token: one per host,
/// so a token for one registry is never sent to another.
#[allow(dead_code)]
pub fn token_variable(registry: &str) -> String {
    let host: String = registry.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_uppercase() } else { '_' }).collect();
    format!("LF_REGISTRY_TOKEN_{host}")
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
        assert_eq!(lf_address("@lf/airtable", None).to_string(), "ghcr.io/listen-fire/modules/airtable");
        let at = lf_address("@lf/airtable", Some("127.0.0.1:5000/x"));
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
        for text in ["", "crm", "@lf/Airtable", "@lf/../x", "ghcr.io/", "ghcr.io/acme//crm", "ghcr.io/acme/crm@", "@lf/airtable@^1", "@lf/airtable@1.2.3.4"] {
            let err = Asked::parse(text).unwrap_err();
            assert_eq!(err.code, "MODULE_NAME_INVALID", "{text}");
        }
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
        assert_eq!(range_of(&semver::Version::parse("0.14.2").unwrap()), "0.14");
        assert_eq!(range_of(&semver::Version::parse("1.3.0").unwrap()), "1");
    }

    #[test]
    fn the_token_variable_is_named_for_the_host() {
        assert_eq!(token_variable("ghcr.io"), "LF_REGISTRY_TOKEN_GHCR_IO");
        assert_eq!(token_variable("127.0.0.1:5000"), "LF_REGISTRY_TOKEN_127_0_0_1_5000");
    }
}
