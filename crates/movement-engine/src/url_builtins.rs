//! The URL built ins modelled on Gleam's `uri`
//! (plans/next-release-2026-12-26/BUILTINS-PLAN.md, batch 5).
//!
//! A URL is read by RFC 3986, as Gleam's `uri.parse` reads one, and not by
//! WHATWG (`url_parts`, which `Url.host` keeps): nothing is lower cased,
//! resolved or added, so a URL written back is the URL that was read. A text
//! that is no URL answers absent, and so does a percent escape that is
//! broken or that decodes to bytes that are no text. The engine hands a
//! program the same answer whatever runtime hosts it, as it has no parser of
//! its own to differ: this is a few hundred lines over `std`.

use crate::eval::EvalError;
use crate::js::{Js, JsObject};

/// A URL's seven parts, as `Url.parse` answers them.
struct Uri {
    scheme: Option<String>,
    userinfo: Option<String>,
    host: Option<String>,
    port: Option<u64>,
    path: String,
    query: Option<String>,
    fragment: Option<String>,
}

/// The largest whole number a program's number holds exactly.
const LARGEST_PORT: u64 = 9_007_199_254_740_991;

fn text_of(value: &Js) -> Option<String> {
    (!value.is_nullish()).then(|| value.to_js_string())
}

/// A text that is made only of what RFC 3986 allows in the part it stands
/// in: the unreserved characters, the sub delimiters, a percent escape of
/// two hex digits, and any character past ASCII (as a person writes an
/// address), and of `extra`.
fn allowed_in(part: &str, extra: &[char]) -> bool {
    let mut chars = part.chars();
    while let Some(c) = chars.next() {
        match c {
            '%' => {
                let escape: Vec<char> = chars.by_ref().take(2).collect();
                if escape.len() != 2 || !escape.iter().all(char::is_ascii_hexdigit) {
                    return false;
                }
            }
            c if c.is_ascii_alphanumeric() || "-._~!$&'()*+,;=".contains(c) || !c.is_ascii() || extra.contains(&c) => {}
            _ => return false,
        }
    }
    true
}

/// The characters a path, a query and a fragment add to the unreserved ones.
const PATH_EXTRA: [char; 3] = [':', '@', '/'];
const QUERY_EXTRA: [char; 4] = [':', '@', '/', '?'];

fn scheme_of(text: &str) -> Option<&str> {
    let (scheme, _) = text.split_once(':')?;
    let mut chars = scheme.chars();
    (chars.next().is_some_and(|c| c.is_ascii_alphabetic()) && chars.all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))).then_some(scheme)
}

/// A host in brackets: an IPv6 address, or IPvFuture.
fn ip_literal_ok(inside: &str) -> bool {
    match inside.strip_prefix(['v', 'V']) {
        Some(future) => !future.is_empty() && allowed_in(future, &[':']) && !future.contains('%'),
        None => inside.contains(':') && inside.chars().all(|c| c.is_ascii_hexdigit() || c == ':' || c == '.'),
    }
}

/// `host`, `host:port` or `[ip]:port`, with the userinfo before it taken off.
fn read_host_and_port(rest: &str) -> Option<(String, Option<u64>)> {
    let (host, port) = if let Some(after) = rest.strip_prefix('[') {
        let (inside, tail) = after.split_once(']')?;
        if !ip_literal_ok(inside) {
            return None;
        }
        let port = match tail {
            "" => None,
            tail => Some(tail.strip_prefix(':')?),
        };
        (format!("[{inside}]"), port)
    } else {
        match rest.rsplit_once(':') {
            Some((host, port)) => (host.to_string(), Some(port)),
            None => (rest.to_string(), None),
        }
    };
    if !host.starts_with('[') && !allowed_in(&host, &[]) {
        return None;
    }
    let port = match port {
        None | Some("") => None,
        Some(digits) if digits.bytes().all(|b| b.is_ascii_digit()) => Some(digits.parse::<u64>().ok().filter(|port| *port <= LARGEST_PORT)?),
        Some(_) => return None,
    };
    Some((host, port))
}

fn parse_uri(text: &str) -> Option<Uri> {
    let (rest, fragment) = match text.split_once('#') {
        Some((rest, fragment)) => (rest, Some(fragment)),
        None => (text, None),
    };
    let (rest, query) = match rest.split_once('?') {
        Some((rest, query)) => (rest, Some(query)),
        None => (rest, None),
    };
    if !fragment.is_none_or(|f| allowed_in(f, &QUERY_EXTRA)) || !query.is_none_or(|q| allowed_in(q, &QUERY_EXTRA)) {
        return None;
    }
    let (scheme, rest) = match scheme_of(rest) {
        Some(scheme) => (Some(scheme.to_string()), &rest[scheme.len() + 1..]),
        None => (None, rest),
    };
    let (userinfo, host, port, path) = match rest.strip_prefix("//") {
        Some(after) => {
            let (authority, path) = after.split_at(after.find('/').unwrap_or(after.len()));
            if authority.matches('@').count() > 1 {
                return None;
            }
            let (userinfo, hostport) = match authority.split_once('@') {
                Some((userinfo, hostport)) => (Some(userinfo.to_string()), hostport),
                None => (None, authority),
            };
            if !userinfo.as_deref().is_none_or(|u| allowed_in(u, &[':'])) {
                return None;
            }
            let (host, port) = read_host_and_port(hostport)?;
            (userinfo, Some(host), port, path)
        }
        None => {
            // Without a scheme, a colon in the first segment would read as one.
            if scheme.is_none() && rest.split('/').next().is_some_and(|first| first.contains(':')) {
                return None;
            }
            (None, None, None, rest)
        }
    };
    if !allowed_in(path, &PATH_EXTRA) {
        return None;
    }
    Some(Uri { scheme, userinfo, host, port, path: path.to_string(), query: query.map(String::from), fragment: fragment.map(String::from) })
}

fn text_or_absent(part: &Option<String>) -> Js {
    part.as_deref().map_or(Js::Null, Js::str)
}

pub fn parse(text: &Js) -> Js {
    let Some(uri) = text_of(text).and_then(|text| parse_uri(&text)) else { return Js::Null };
    let mut parts = JsObject::new();
    parts.set("scheme".into(), text_or_absent(&uri.scheme));
    parts.set("userinfo".into(), text_or_absent(&uri.userinfo));
    parts.set("host".into(), text_or_absent(&uri.host));
    parts.set("port".into(), uri.port.map_or(Js::Null, |port| Js::Number(port as f64)));
    parts.set("path".into(), Js::str(uri.path));
    parts.set("query".into(), text_or_absent(&uri.query));
    parts.set("fragment".into(), text_or_absent(&uri.fragment));
    Js::object(parts)
}

/// A URL written as text. A path that has a host before it starts with a
/// slash, so a host and a path never run together.
fn write_uri(uri: &Uri) -> String {
    let mut out = String::new();
    if let Some(scheme) = &uri.scheme {
        out.push_str(scheme);
        out.push(':');
    }
    if let Some(host) = &uri.host {
        out.push_str("//");
        if let Some(userinfo) = &uri.userinfo {
            out.push_str(userinfo);
            out.push('@');
        }
        out.push_str(host);
        if let Some(port) = uri.port {
            out.push_str(&format!(":{port}"));
        }
        if !uri.path.is_empty() && !uri.path.starts_with('/') {
            out.push('/');
        }
    }
    out.push_str(&uri.path);
    if let Some(query) = &uri.query {
        out.push('?');
        out.push_str(query);
    }
    if let Some(fragment) = &uri.fragment {
        out.push('#');
        out.push_str(fragment);
    }
    out
}

fn part_text(parts: &JsObject, key: &str) -> Result<Option<String>, EvalError> {
    match parts.get(key) {
        None | Some(Js::Null | Js::Undefined) => Ok(None),
        Some(Js::String(text)) => Ok(Some(text.to_string())),
        Some(other) => Err(EvalError::error(format!("Url.toText's {key} must be text, and this is {}", other.to_js_string()))),
    }
}

fn part_port(parts: &JsObject) -> Result<Option<u64>, EvalError> {
    match parts.get("port") {
        None | Some(Js::Null | Js::Undefined) => Ok(None),
        Some(Js::Number(n)) if n.fract() == 0.0 && *n >= 0.0 && *n <= LARGEST_PORT as f64 => Ok(Some(*n as u64)),
        Some(other) => Err(EvalError::error(format!("Url.toText's port must be a whole number, and this is {}", other.to_js_string()))),
    }
}

pub fn to_text(parts: &Js) -> Result<Js, EvalError> {
    let Js::Object(parts) = parts else {
        return Err(EvalError::error(format!("Url.toText takes the parts of a URL, a dict that Url.parse answers, and this is {}", parts.to_js_string())));
    };
    let uri = Uri {
        scheme: part_text(parts, "scheme")?,
        userinfo: part_text(parts, "userinfo")?,
        host: part_text(parts, "host")?,
        port: part_port(parts)?,
        path: part_text(parts, "path")?.unwrap_or_default(),
        query: part_text(parts, "query")?,
        fragment: part_text(parts, "fragment")?,
    };
    Ok(Js::str(write_uri(&uri)))
}

/// An http or https URL's scheme, host and port, with the scheme's own port
/// left out, so two spellings of one site are one text.
pub fn origin(text: &Js) -> Js {
    let Some(uri) = text_of(text).and_then(|text| parse_uri(&text)) else { return Js::Null };
    let (Some(scheme), Some(host)) = (uri.scheme.as_deref().map(str::to_ascii_lowercase), uri.host.as_deref()) else { return Js::Null };
    let default_port = match scheme.as_str() {
        "http" => 80,
        "https" => 443,
        _ => return Js::Null,
    };
    if host.is_empty() {
        return Js::Null;
    }
    let port = uri.port.filter(|port| *port != default_port).map(|port| format!(":{port}")).unwrap_or_default();
    Js::str(format!("{scheme}://{}{port}", host.to_ascii_lowercase()))
}

/// RFC 3986's 5.2.4: `.` and `..` segments taken out of a path, its trailing
/// slash and its empty segments kept.
fn remove_dot_segments(path: &str) -> String {
    let mut input = path;
    let mut out = String::new();
    let drop_last_segment = |out: &mut String| match out.rfind('/') {
        Some(at) => out.truncate(at),
        None => out.clear(),
    };
    while !input.is_empty() {
        if let Some(rest) = input.strip_prefix("../").or_else(|| input.strip_prefix("./")) {
            input = rest;
        } else if input.starts_with("/./") {
            input = &input[2..];
        } else if input == "/." {
            input = "/";
        } else if input.starts_with("/../") {
            input = &input[3..];
            drop_last_segment(&mut out);
        } else if input == "/.." {
            input = "/";
            drop_last_segment(&mut out);
        } else if input == "." || input == ".." {
            input = "";
        } else {
            let from = usize::from(input.starts_with('/'));
            let end = input[from..].find('/').map_or(input.len(), |at| at + from);
            out.push_str(&input[..end]);
            input = &input[end..];
        }
    }
    out
}

/// RFC 3986's 5.2.2: a relative reference resolved against a base that has a
/// scheme and a host, as Gleam's `uri.merge` asks of its base.
pub fn merge(base: &Js, relative: &Js) -> Js {
    let (Some(base), Some(relative)) = (text_of(base).and_then(|text| parse_uri(&text)), text_of(relative).and_then(|text| parse_uri(&text))) else {
        return Js::Null;
    };
    if base.scheme.is_none() || base.host.is_none() {
        return Js::Null;
    }
    let resolved = if relative.scheme.is_some() {
        Uri { path: remove_dot_segments(&relative.path), ..relative }
    } else if relative.host.is_some() {
        Uri { scheme: base.scheme, path: remove_dot_segments(&relative.path), ..relative }
    } else {
        let (path, query) = if relative.path.is_empty() {
            (base.path.clone(), relative.query.or(base.query))
        } else if relative.path.starts_with('/') {
            (remove_dot_segments(&relative.path), relative.query)
        } else {
            let joined = match base.path.rfind('/') {
                Some(at) => format!("{}{}", &base.path[..=at], relative.path),
                None => format!("/{}", relative.path),
            };
            (remove_dot_segments(&joined), relative.query)
        };
        Uri { scheme: base.scheme, userinfo: base.userinfo, host: base.host, port: base.port, path, query, fragment: relative.fragment }
    };
    Js::str(write_uri(&resolved))
}

/// Gleam's `uri.path_segments`: the segments of a path with `.` and `..`
/// resolved and the empty ones dropped, each as written.
pub fn path_segments(path: &Js) -> Js {
    let text = text_of(path).unwrap_or_default();
    let mut kept: Vec<&str> = Vec::new();
    for segment in text.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                kept.pop();
            }
            segment => kept.push(segment),
        }
    }
    Js::array(kept.into_iter().map(Js::str).collect())
}

/// The bytes a percent encoded text stands for, as text; absent for an escape
/// that is not two hex digits and for bytes that are no UTF-8.
fn decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let digits = std::str::from_utf8(bytes.get(at + 1..at + 3)?).ok()?;
            out.push(u8::from_str_radix(digits, 16).ok().filter(|_| digits.bytes().all(|b| b.is_ascii_hexdigit()))?);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Everything but the unreserved characters, as an escape of each UTF-8 byte.
fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

pub fn percent_encode(text: &Js) -> Js {
    text_of(text).map_or(Js::Null, |text| Js::str(encode(&text)))
}

pub fn percent_decode(text: &Js) -> Js {
    text_of(text).and_then(|text| decode(&text)).map_or(Js::Null, Js::str)
}

/// A query's pairs, each side decoded with a `+` read as a space first, so
/// an escaped `%2B` stays a plus.
pub fn parse_query(query: &Js) -> Js {
    let Some(query) = text_of(query) else { return Js::Null };
    let mut pairs = Vec::new();
    for section in query.split('&').filter(|section| !section.is_empty()) {
        let (key, value) = section.split_once('=').unwrap_or((section, ""));
        let read = |side: &str| decode(&side.replace('+', " "));
        let (Some(key), Some(value)) = (read(key), read(value)) else { return Js::Null };
        pairs.push(Js::array(vec![Js::str(key), Js::str(value)]));
    }
    Js::array(pairs)
}

pub fn query_to_text(pairs: &Js) -> Result<Js, EvalError> {
    let Js::Array(pairs) = pairs else {
        return if pairs.is_nullish() { Ok(Js::str("")) } else { Err(not_pairs(pairs)) };
    };
    let mut written = Vec::new();
    for pair in pairs.items().iter() {
        let sides = match pair {
            Js::Array(sides) => sides.items().clone(),
            _ => Vec::new(),
        };
        let [Js::String(key), Js::String(value)] = sides.as_slice() else { return Err(not_pairs(pair)) };
        written.push(format!("{}={}", encode(&key.to_string()), encode(&value.to_string())));
    }
    Ok(Js::str(written.join("&")))
}

fn not_pairs(given: &Js) -> EvalError {
    EvalError::error(format!("Url.queryToText takes pairs of a key and a value, and this is {}", given.to_js_string()))
}

#[cfg(test)]
mod tests {
    use crate::js::Js;
    use crate::limits::Limits;
    use crate::stdlib::{Surroundings, apply_namespaced};
    use serde_json::{Value, json};

    fn js(value: &Value) -> Js {
        match value {
            Value::Null => Js::Null,
            Value::Bool(b) => Js::Bool(*b),
            Value::Number(n) => Js::Number(n.as_f64().unwrap()),
            Value::String(s) => Js::str(s.as_str()),
            Value::Array(items) => Js::array(items.iter().map(js).collect()),
            Value::Object(map) => {
                let mut object = crate::js::JsObject::new();
                for (key, value) in map {
                    object.set(key.clone(), js(value));
                }
                Js::object(object)
            }
        }
    }

    fn plain(value: &Js) -> Value {
        match value {
            Js::Undefined | Js::Null => Value::Null,
            Js::Bool(b) => json!(b),
            Js::Number(n) if n.fract() == 0.0 => json!(*n as i64),
            Js::Number(n) => json!(n),
            Js::Array(items) => Value::Array(items.items().iter().map(plain).collect()),
            Js::Object(object) => Value::Object(object.entries().iter().map(|(key, value)| (key.clone(), plain(value))).collect()),
            other => json!(other.to_js_string()),
        }
    }

    fn answer(id: &str, args: Value) -> Value {
        let args: Vec<Js> = args.as_array().unwrap().iter().map(js).collect();
        let around = Surroundings { services: crate::env_services::current(), now: Some(0.0), limits: Limits::default() };
        match apply_namespaced(id, &args, around) {
            Ok(value) => plain(&value),
            Err(error) => panic!("{id}: {error:?}"),
        }
    }

    fn failure(id: &str, args: Value) -> String {
        let args: Vec<Js> = args.as_array().unwrap().iter().map(js).collect();
        let around = Surroundings { services: crate::env_services::current(), now: Some(0.0), limits: Limits::default() };
        match apply_namespaced(id, &args, around) {
            Ok(value) => panic!("{id} answered {value:?}"),
            Err(crate::eval::EvalError::Thrown { message, .. }) => message,
            Err(other) => panic!("{other:?}"),
        }
    }

    fn parts(scheme: Value, userinfo: Value, host: Value, port: Value, path: &str, query: Value, fragment: Value) -> Value {
        json!({ "scheme": scheme, "userinfo": userinfo, "host": host, "port": port, "path": path, "query": query, "fragment": fragment })
    }

    #[test]
    fn parse_reads_a_url_by_rfc_3986_into_its_seven_parts() {
        let parse = |text: &str| answer("url.parse", json!([text]));
        assert_eq!(
            parse("https://user:pw@example.com:8080/a/b?x=1#top"),
            parts(json!("https"), json!("user:pw"), json!("example.com"), json!(8080), "/a/b", json!("x=1"), json!("top"))
        );
        assert_eq!(parse("https://example.com"), parts(json!("https"), json!(null), json!("example.com"), json!(null), "", json!(null), json!(null)));
        assert_eq!(parse("/just/a/path?q"), parts(json!(null), json!(null), json!(null), json!(null), "/just/a/path", json!("q"), json!(null)));
        assert_eq!(parse("mailto:joe@acme.com"), parts(json!("mailto"), json!(null), json!(null), json!(null), "joe@acme.com", json!(null), json!(null)));
        assert_eq!(parse("http://[::1]:80/x"), parts(json!("http"), json!(null), json!("[::1]"), json!(80), "/x", json!(null), json!(null)));
        assert_eq!(parse("file:///etc/hosts"), parts(json!("file"), json!(null), json!(""), json!(null), "/etc/hosts", json!(null), json!(null)));
        // An empty port is no port; the text is kept as written, not normalised.
        assert_eq!(parse("HTTP://Example.COM:/X"), parts(json!("HTTP"), json!(null), json!("Example.COM"), json!(null), "/X", json!(null), json!(null)));
        // Query and fragment hold what follows their mark, a `?` inside included.
        assert_eq!(parse("a?b?c#d?e"), parts(json!(null), json!(null), json!(null), json!(null), "a", json!("b?c"), json!("d?e")));
        assert_eq!(parse(""), parts(json!(null), json!(null), json!(null), json!(null), "", json!(null), json!(null)));
        assert_eq!(parse("é/ü?ö#ä"), parts(json!(null), json!(null), json!(null), json!(null), "é/ü", json!("ö"), json!("ä")));
    }

    #[test]
    fn parse_is_absent_for_text_that_is_no_url() {
        let parse = |text: &str| answer("url.parse", json!([text]));
        for text in [
            "http://exa mple.com",
            "http://example.com/a b",
            "http://example.com/%zz",
            "http://example.com/%2",
            "http://example.com:99999999999999999999/",
            "http://example.com:80a/",
            "http://a@b@example.com/",
            "http://[::1/x",
            "http://[zz]/x",
            "1a:b",
            "a b",
            "http://example.com/<>",
            "http://example.com/a[0]",
            "a#b#c",
            "\u{1}",
        ] {
            assert_eq!(parse(text), json!(null), "{text}");
        }
    }

    #[test]
    fn to_text_writes_the_parts_as_gleam_does_and_leaves_an_absent_part_out() {
        let to_text = |parts: Value| answer("url.to_text", json!([parts]));
        assert_eq!(to_text(json!({ "scheme": "http", "host": "example.com", "path": "/foo", "query": "bar=baz" })), json!("http://example.com/foo?bar=baz"));
        assert_eq!(
            to_text(json!({ "scheme": "https", "userinfo": "u:p", "host": "example.com", "port": 8080, "path": "/a", "query": "b=c", "fragment": "d" })),
            json!("https://u:p@example.com:8080/a?b=c#d")
        );
        assert_eq!(to_text(json!({ "scheme": "mailto", "path": "joe@acme.com" })), json!("mailto:joe@acme.com"));
        // A host with a path that does not start with a slash gets one.
        assert_eq!(to_text(json!({ "scheme": "http", "host": "example.com", "path": "a" })), json!("http://example.com/a"));
        assert_eq!(to_text(json!({ "host": "example.com", "path": "/a" })), json!("//example.com/a"));
        assert_eq!(to_text(json!({ "scheme": "http", "host": "example.com", "port": 81 })), json!("http://example.com:81"));
        assert_eq!(to_text(json!({ "scheme": "http", "host": "example.com", "path": null, "query": null })), json!("http://example.com"));
        assert_eq!(to_text(json!({})), json!(""));
        // What parse answers, written back, is the text parse read.
        for text in ["https://u@example.com:8080/a/b?x=1#top", "/a/b", "mailto:joe@acme.com", "//example.com/a", "?q", "#f", "http://example.com"] {
            let read = answer("url.parse", json!([text]));
            assert_eq!(to_text(read), json!(text), "{text}");
        }
    }

    #[test]
    fn to_text_fails_the_run_naming_a_part_of_the_wrong_type() {
        assert_eq!(failure("url.to_text", json!([{ "port": "80" }])), "Url.toText's port must be a whole number, and this is 80");
        assert_eq!(failure("url.to_text", json!([{ "port": 1.5 }])), "Url.toText's port must be a whole number, and this is 1.5");
        assert_eq!(failure("url.to_text", json!([{ "host": 3 }])), "Url.toText's host must be text, and this is 3");
        assert_eq!(failure("url.to_text", json!([{ "path": ["a"] }])), "Url.toText's path must be text, and this is a");
        assert_eq!(failure("url.to_text", json!(["http://x"])), "Url.toText takes the parts of a URL, a dict that Url.parse answers, and this is http://x");
    }

    #[test]
    fn origin_is_absent_unless_the_scheme_is_http_or_https_and_leaves_out_the_default_port() {
        let origin = |text: &str| answer("url.origin", json!([text]));
        assert_eq!(origin("https://example.com:443/x?y"), json!("https://example.com"));
        assert_eq!(origin("http://example.com:80/x"), json!("http://example.com"));
        assert_eq!(origin("http://example.com:443/x"), json!("http://example.com:443"));
        assert_eq!(origin("https://example.com:80/x"), json!("https://example.com:80"));
        assert_eq!(origin("http://example.com:8080/x"), json!("http://example.com:8080"));
        assert_eq!(origin("HTTPS://Example.COM/x"), json!("https://example.com"));
        assert_eq!(origin("ftp://example.com/x"), json!(null));
        assert_eq!(origin("/x"), json!(null));
        assert_eq!(origin("https:///x"), json!(null));
        assert_eq!(origin("not a url"), json!(null));
    }

    #[test]
    fn merge_resolves_a_relative_url_against_an_absolute_base() {
        let merge = |base: &str, relative: &str| answer("url.merge", json!([base, relative]));
        let base = "http://example.com/a/b";
        assert_eq!(merge(base, "../c"), json!("http://example.com/c"));
        assert_eq!(merge(base, "c"), json!("http://example.com/a/c"));
        assert_eq!(merge(base, "./c/./d"), json!("http://example.com/a/c/d"));
        assert_eq!(merge(base, "../../../c"), json!("http://example.com/c"));
        assert_eq!(merge(base, "/c?q#f"), json!("http://example.com/c?q#f"));
        assert_eq!(merge("http://example.com/a/b?k=1", ""), json!("http://example.com/a/b?k=1"));
        assert_eq!(merge("http://example.com/a/b?k=1", "?z=2"), json!("http://example.com/a/b?z=2"));
        assert_eq!(merge("http://example.com/a/b?k=1", "#f"), json!("http://example.com/a/b?k=1#f"));
        assert_eq!(merge(base, "//other.com/x"), json!("http://other.com/x"));
        assert_eq!(merge(base, "https://x.org/y/../z"), json!("https://x.org/z"));
        assert_eq!(merge("http://example.com", "x"), json!("http://example.com/x"));
        assert_eq!(merge("http://example.com/a/", "b/"), json!("http://example.com/a/b/"));
        assert_eq!(merge("http://u@example.com:81/a", "b"), json!("http://u@example.com:81/b"));
        assert_eq!(merge("/a/b", "c"), json!(null));
        assert_eq!(merge("mailto:joe@acme.com", "c"), json!(null));
        assert_eq!(merge("not a url", "c"), json!(null));
        assert_eq!(merge(base, "not a url"), json!(null));
    }

    #[test]
    fn path_segments_resolves_dots_and_drops_empty_segments() {
        let segments = |text: &str| answer("url.path_segments", json!([text]));
        assert_eq!(segments("/a/b/c"), json!(["a", "b", "c"]));
        assert_eq!(segments("/a/./b/../c//d"), json!(["a", "c", "d"]));
        assert_eq!(segments("../x"), json!(["x"]));
        assert_eq!(segments("/../../x"), json!(["x"]));
        assert_eq!(segments("/"), json!([]));
        assert_eq!(segments(""), json!([]));
        assert_eq!(segments("/a%20b/c"), json!(["a%20b", "c"]));
        assert_eq!(answer("url.path_segments", json!([null])), json!([]));
    }

    #[test]
    fn parse_query_splits_decodes_and_is_absent_for_a_broken_escape() {
        let query = |text: &str| answer("url.parse_query", json!([text]));
        assert_eq!(query("a=1&b=2"), json!([["a", "1"], ["b", "2"]]));
        assert_eq!(query("a=1&b"), json!([["a", "1"], ["b", ""]]));
        assert_eq!(query("a=%41%20b&c=d+e"), json!([["a", "A b"], ["c", "d e"]]));
        assert_eq!(query("a=1&&b=2"), json!([["a", "1"], ["b", "2"]]));
        assert_eq!(query("k=v=w"), json!([["k", "v=w"]]));
        assert_eq!(query("=x"), json!([["", "x"]]));
        assert_eq!(query("a%3Db=c%26d"), json!([["a=b", "c&d"]]));
        assert_eq!(query("a=%C3%A9"), json!([["a", "é"]]));
        assert_eq!(query(""), json!([]));
        assert_eq!(query("a=%zz"), json!(null));
        assert_eq!(query("a=1&b=%2"), json!(null));
        assert_eq!(query("a=%ff"), json!(null));
        assert_eq!(answer("url.parse_query", json!([null])), json!(null));
    }

    #[test]
    fn query_to_text_encodes_each_key_and_value() {
        let text = |pairs: Value| answer("url.query_to_text", json!([pairs]));
        assert_eq!(text(json!([["a", "1"], ["b", "x y&z"]])), json!("a=1&b=x%20y%26z"));
        assert_eq!(text(json!([["a b", "é"]])), json!("a%20b=%C3%A9"));
        assert_eq!(text(json!([["a", ""]])), json!("a="));
        assert_eq!(text(json!([])), json!(""));
        assert_eq!(failure("url.query_to_text", json!([[["a"]]])), "Url.queryToText takes pairs of a key and a value, and this is a");
        assert_eq!(failure("url.query_to_text", json!([[["a", 1]]])), "Url.queryToText takes pairs of a key and a value, and this is a,1");
    }

    #[test]
    fn percent_encode_leaves_only_the_unreserved_characters() {
        let encode = |text: &str| answer("url.percent_encode", json!([text]));
        assert_eq!(encode("100% great"), json!("100%25%20great"));
        assert_eq!(encode("a/b?c=d&e+f~g-h_i.j"), json!("a%2Fb%3Fc%3Dd%26e%2Bf~g-h_i.j"));
        // The five characters JavaScript's encodeURIComponent leaves.
        assert_eq!(encode("!'()*"), json!("%21%27%28%29%2A"));
        assert_eq!(encode("é😀"), json!("%C3%A9%F0%9F%98%80"));
        assert_eq!(encode(""), json!(""));
        assert_eq!(answer("url.percent_encode", json!([null])), json!(null));
    }

    #[test]
    fn percent_decode_is_absent_for_a_broken_escape_and_leaves_a_plus_alone() {
        let decode = |text: &str| answer("url.percent_decode", json!([text]));
        assert_eq!(decode("100%25%20great+fun"), json!("100% great+fun"));
        assert_eq!(decode("%C3%A9%F0%9F%98%80"), json!("é😀"));
        assert_eq!(decode("a%2fb%2Fc"), json!("a/b/c"));
        assert_eq!(decode("plain é"), json!("plain é"));
        assert_eq!(decode(""), json!(""));
        assert_eq!(decode("%zz"), json!(null));
        assert_eq!(decode("100%2"), json!(null));
        assert_eq!(decode("100%"), json!(null));
        // Bytes that are no text once decoded.
        assert_eq!(decode("%ff"), json!(null));
        assert_eq!(decode("%C3"), json!(null));
        assert_eq!(answer("url.percent_decode", json!([null])), json!(null));
    }

    #[test]
    fn what_percent_encode_writes_percent_decode_reads_back() {
        for text in ["", "a b", "100%", "é😀", "a/b?c=d&e+f", "~-_.", "%41"] {
            let encoded = answer("url.percent_encode", json!([text]));
            assert_eq!(answer("url.percent_decode", json!([encoded])), json!(text), "{text}");
        }
    }

    #[test]
    fn every_url_id_of_the_vocabulary_has_an_arm() {
        for (id, arity) in [
            ("url.parse", 1),
            ("url.to_text", 1),
            ("url.origin", 1),
            ("url.merge", 2),
            ("url.path_segments", 1),
            ("url.parse_query", 1),
            ("url.query_to_text", 1),
            ("url.percent_encode", 1),
            ("url.percent_decode", 1),
        ] {
            let args = vec![Js::Null; arity];
            let around = Surroundings { services: crate::env_services::current(), now: Some(0.0), limits: Limits::default() };
            let result = apply_namespaced(id, &args, around);
            assert!(!matches!(&result, Err(crate::eval::EvalError::Thrown { message, .. }) if message.contains("unknown built-in")), "{id}: {result:?}");
        }
    }
}
