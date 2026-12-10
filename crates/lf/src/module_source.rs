//! Where a module comes from, as text a person or `lf.lock` writes: a registry
//! address, the address `@lf/<name>` maps to, a version range, and a sha256
//! digest (docs/contracts/module-lock.md, "Names"). Parsing only: every build has
//! it, so a build without the registry client still checks `lf.lock` whole.

use std::fmt;

use semver::Version;

use crate::installed::{shown, Refusal};

/// Where `@lf/<name>` modules live unless `LF_REGISTRY_BASE` says otherwise.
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

fn address_invalid(text: &str) -> String {
    format!("\"{}\" is not a registry address. An address is <registry>/<path>, such as ghcr.io/acme/crm.", shown(text))
}

/// A host the way DNS writes it: labels of lower case letters, digits and `-`, joined by dots.
/// No label starts or ends with `-`, which keeps each registry's token variable its own.
fn is_dns_name(host: &str) -> bool {
    host.split('.').all(|label| {
        !label.is_empty() && !label.starts_with('-') && !label.ends_with('-') && label.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    })
}

/// Exactly this machine: the only hosts spoken to over plain HTTP.
pub(crate) fn is_this_machine(host: &str) -> bool {
    matches!(host, "localhost" | "127.0.0.1" | "[::1]")
}

fn is_port(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

/// The host and the port of a registry written as one of the accepted shapes (a DNS name, an IPv4
/// address, or exactly `[::1]`, each with an optional `:<port>`); `None` for anything else.
fn split_registry(registry: &str) -> Option<(&str, Option<&str>)> {
    let (host, port) = match registry.strip_prefix("[::1]") {
        Some("") => ("[::1]", None),
        Some(rest) => ("[::1]", Some(rest.strip_prefix(':')?)),
        None => match registry.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (registry, None),
        },
    };
    let host_ok = host == "[::1]" || is_dns_name(host);
    let port_ok = port.is_none_or(is_port);
    (host_ok && port_ok).then_some((host, port))
}

/// A repository path part: starts and ends with a lower case letter or digit, with `.`, `_` and `-` between.
fn is_repository_part(part: &str) -> bool {
    let edge = |c: Option<char>| c.is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    edge(part.chars().next())
        && edge(part.chars().last())
        && part.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
}

impl Address {
    /// `<registry>/<repository>`: the first part is a host, so it holds a dot or a port, or is `localhost`.
    pub fn parse(text: &str) -> Result<Address, String> {
        let invalid = || address_invalid(text);
        let (registry, repository) = text.split_once('/').ok_or_else(invalid)?;
        let (host, port) = split_registry(registry).ok_or_else(invalid)?;
        if !(host == "localhost" || host.contains('.') || host.contains(':') || port.is_some()) || !repository.split('/').all(is_repository_part) {
            return Err(invalid());
        }
        Ok(Address { registry: registry.to_string(), repository: repository.to_string() })
    }

    /// Plain HTTP only for this machine (as Docker does); HTTPS for every other registry.
    pub fn base_url(&self) -> String {
        let local = split_registry(&self.registry).is_some_and(|(host, _)| is_this_machine(host));
        format!("{}://{}", if local { "http" } else { "https" }, self.registry)
    }
}

/// `LF_REGISTRY_BASE`, where `@lf/` names map; empty is unset.
pub fn registry_base() -> Option<String> {
    std::env::var("LF_REGISTRY_BASE").ok().filter(|base| !base.is_empty())
}

/// `@lf/<name>` maps to `<base>/<name>` by rule: no list of modules is held anywhere.
/// `base` is `LF_REGISTRY_BASE`, and is checked as any address is.
pub fn lf_address(name: &str, base: Option<&str>) -> Result<Address, Refusal> {
    let short = name.strip_prefix("@lf/").unwrap_or(name);
    let base = base.unwrap_or(LF_REGISTRY_BASE_DEFAULT);
    let at = Address::parse(base.trim_end_matches('/')).map_err(|_| Refusal {
        code: "REGISTRY_ADDRESS_INVALID",
        message: format!("LF_REGISTRY_BASE is \"{}\", which is not a registry address. An address is <registry>/<path>, such as ghcr.io/acme/crm.", crate::installed::shown(base)),
    })?;
    Ok(Address { registry: at.registry, repository: format!("{}/{short}", at.repository) })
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
    pub fn parse(text: &str) -> Result<Range, String> {
        let bad = || format!("\"{}\" is not a version this command reads. Give a version such as 0.14 or 0.14.2.", shown(text));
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

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn holds(&self, version: &Version) -> bool {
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
pub fn pick(tags: &[String], range: Option<&Range>) -> Option<Version> {
    tags.iter().filter_map(|tag| Version::parse(tag).ok()).filter(|version| fits(version, range)).max()
}

/// Whether `pick` may take `version` for `range`.
pub fn fits(version: &Version, range: Option<&Range>) -> bool {
    match range {
        Some(range) => range.holds(version),
        None => version.pre.is_empty(),
    }
}

/// The range recorded when none was given: the version's compatibility key,
/// so an update never crosses a breaking change (the minor under 0.x, the major from 1.0).
pub fn range_of(picked: &Version) -> Range {
    if picked.major == 0 {
        Range { text: format!("0.{}", picked.minor), spec: Spec::Prefix(vec![0, picked.minor]) }
    } else {
        Range { text: picked.major.to_string(), spec: Spec::Prefix(vec![picked.major]) }
    }
}

/// Whether `text` is `sha256:<64 lower case hex>`, so a digest never names a path.
pub(crate) fn is_digest(text: &str) -> bool {
    digest_hex(text).is_some()
}

/// The hex of a `sha256:<64 lower case hex>` digest; `None` for anything else.
pub(crate) fn digest_hex(digest: &str) -> Option<&str> {
    let hex = digest.strip_prefix("sha256:")?;
    (hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))).then_some(hex)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_that_is_not_one_is_quoted_escaped() {
        let err = Address::parse("ghcr.io/acme\u{1b}[2K/crm").unwrap_err();
        assert!(err.starts_with("\"ghcr.io/acme\\u{1b}[2K/crm\" is not a registry address."), "{err}");
    }

    #[test]
    fn a_version_that_is_not_one_is_quoted_escaped() {
        let err = Range::parse("0.14\u{7}").unwrap_err();
        assert!(err.starts_with("\"0.14\\u{7}\" is not a version this command reads."), "{err}");
    }

    #[test]
    fn a_registry_base_that_is_not_an_address_is_quoted_escaped() {
        let err = lf_address("@lf/a", Some("ghcr.io/acme\n[2K")).unwrap_err();
        assert!(err.message.starts_with("LF_REGISTRY_BASE is \"ghcr.io/acme\\u{a}[2K\", which is not a registry address."), "{}", err.message);
    }
}
