//! WHATWG URL parsing, by the `url` crate in every build of the engine, so
//! the language reads a URL alike whatever runtime hosts it (Node's own
//! parser answers some hosts differently from one release to the next).
//! `tests/env_services.rs` holds it to the answers tests/env/fixture.json
//! froze, which Node 22's `new URL` gave.

use serde::Serialize;

/// A WHATWG URL's components, as `new URL(text)` names them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UrlParts {
    pub href: String,
    pub protocol: String,
    pub username: String,
    pub password: String,
    pub host: String,
    pub hostname: String,
    pub port: String,
    pub pathname: String,
    pub search: String,
    pub hash: String,
}

/// `new URL(text)`, or `None` where it throws.
pub fn parse(text: &str) -> Option<UrlParts> {
    let url = url::Url::parse(text).ok()?;
    if !url.is_special() && opaque_authority_has_backslash(text) {
        return None;
    }
    let hostname = url.host_str().unwrap_or("").to_string();
    let port = url.port().map(|p| p.to_string()).unwrap_or_default();
    let prefixed = |prefix: &str, part: Option<&str>| part.filter(|p| !p.is_empty()).map(|p| format!("{prefix}{p}")).unwrap_or_default();
    Some(UrlParts {
        href: url.as_str().to_string(),
        protocol: format!("{}:", url.scheme()),
        username: url.username().to_string(),
        password: url.password().unwrap_or("").to_string(),
        host: if port.is_empty() { hostname.clone() } else { format!("{hostname}:{port}") },
        hostname,
        port,
        pathname: url.path().to_string(),
        search: prefixed("?", url.query()),
        hash: prefixed("#", url.fragment()),
    })
}

/// WHATWG fails a non-special URL whose authority holds a `\\` (a forbidden
/// host code point, or a port that is not digits), where the `url` crate
/// reads the backslash into the path.
fn opaque_authority_has_backslash(text: &str) -> bool {
    let Some((_, rest)) = text.split_once("://") else { return false };
    rest.split(['/', '?', '#']).next().is_some_and(|authority| authority.contains('\\'))
}
