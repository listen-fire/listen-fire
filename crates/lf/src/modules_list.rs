//! The modules list: one small JSON file per module name, saying where the module is
//! published and which hosts it may send requests to. Only `add` reads it, and only for a
//! name; an address needs no list, and `install`, `update`, `check` and `run` never read it.

use std::time::Duration;

use serde_json::Value;

use crate::http_out::{sent, Failure, Outgoing};
use crate::installed::{shown, Refusal};
use crate::module_source::{is_this_machine, Address};

/// Where the list is read unless `LF_MODULES_LIST` says otherwise.
pub const MODULES_LIST_DEFAULT: &str = "https://raw.githubusercontent.com/listen-fire/modules/main/list";

/// Where a person learns how to get a module listed.
const HOW_TO_GET_LISTED: &str = "https://github.com/listen-fire/modules";

/// An entry is three short fields; anything longer is not one.
const MOST_ENTRY_BYTES: usize = 64 * 1024;

const WITHIN: Duration = Duration::from_secs(30);

/// `LF_MODULES_LIST`, without its trailing `/`; unset or empty is the default.
pub fn list_base() -> Result<String, Refusal> {
    base_of(std::env::var("LF_MODULES_LIST").ok().as_deref())
}

/// What `list_base` makes of the setting's value: tests read this, never the process's variables.
fn base_of(setting: Option<&str>) -> Result<String, Refusal> {
    match setting {
        Some(base) if !base.is_empty() => checked_base(base),
        _ => Ok(MODULES_LIST_DEFAULT.to_string()),
    }
}

/// HTTPS, or plain HTTP to this machine only, as for a registry. Nothing that could reshape the
/// entry's address once a name is appended: no user, no query, no fragment.
fn checked_base(text: &str) -> Result<String, Refusal> {
    let base = text.trim_end_matches('/');
    let invalid = || Refusal {
        code: "MODULES_LIST_ADDRESS_INVALID",
        message: format!("LF_MODULES_LIST is \"{}\", which is not the address of a modules list. It is an https address, such as https://example.com/list.", shown(text)),
    };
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
    pub name: String,
    pub address: Address,
    pub hosts: Vec<String>,
}

impl Listing {
    /// The entry the list answered for `asked`; `url` is where it was read, for the message.
    pub fn parse(asked: &str, url: &str, body: &[u8]) -> Result<Listing, Refusal> {
        let invalid = |why: String| entry_invalid(EntryAt { name: asked, url }, why);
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
        if name != asked {
            return Err(invalid(format!("its \"name\" is {}, not {asked}", shown(&name))));
        }
        let address = text("address")?;
        let address = Address::parse(&address).map_err(|_| invalid(format!("its \"address\" is \"{}\", which is not a registry address", shown(&address))))?;
        let hosts = match fields.get("hosts") {
            None => return Err(invalid("it has no \"hosts\"".to_string())),
            Some(Value::Array(items)) => items.iter().map(|item| item.as_str().map(str::to_string)).collect::<Option<Vec<String>>>(),
            Some(_) => None,
        }
        .ok_or_else(|| invalid("its \"hosts\" is not a list of text".to_string()))?;
        Ok(Listing { name, address, hosts })
    }
}

struct EntryAt<'a> {
    name: &'a str,
    url: &'a str,
}

fn entry_invalid(at: EntryAt<'_>, why: String) -> Refusal {
    Refusal {
        code: "MODULES_LIST_ENTRY_INVALID",
        message: format!("The modules list's entry for {} at {} cannot be used: {why}. Nothing was added.", at.name, shown(at.url)),
    }
}

fn unreachable(url: &str, why: String) -> Refusal {
    Refusal {
        code: "MODULES_LIST_UNREACHABLE",
        message: format!(
            "The modules list could not be read at {}: {why}. Nothing was added. To add a module without the list, give its address: listen-fire add <registry>/<path>.",
            shown(url)
        ),
    }
}

/// The entry for `name` (a module name, already checked) from the list at `base`: one GET, no
/// redirect followed and no token sent, so the list never leads the program to another host.
pub async fn listing(name: &str, base: &str) -> Result<Listing, Refusal> {
    let url = format!("{base}/{name}.json");
    let asking = sent(Outgoing { method: "GET", url: &url, headers: &[], body: Vec::new(), most_answer_bytes: MOST_ENTRY_BYTES });
    let answer = match tokio::time::timeout(WITHIN, asking).await {
        Err(_) => return Err(unreachable(&url, format!("it did not answer within {} s", WITHIN.as_secs()))),
        Ok(Err(Failure::Failed(why))) => return Err(unreachable(&url, shown(&why))),
        Ok(Err(Failure::TooLong { status: 200 })) => return Err(entry_invalid(EntryAt { name, url: &url }, format!("it is longer than {} KiB", MOST_ENTRY_BYTES >> 10))),
        Ok(Err(Failure::TooLong { status })) => return Err(answered(Answered { name, url: &url, status, location: None })),
        Ok(Ok(answer)) => answer,
    };
    if answer.status == 200 {
        return Listing::parse(name, &url, &answer.body);
    }
    let location = answer.headers.iter().find(|(header, _)| header.eq_ignore_ascii_case("location")).map(|(_, value)| value.as_str());
    Err(answered(Answered { name, url: &url, status: answer.status, location }))
}

/// An answer that is not the entry.
struct Answered<'a> {
    name: &'a str,
    url: &'a str,
    status: u16,
    location: Option<&'a str>,
}

fn answered(answer: Answered<'_>) -> Refusal {
    let Answered { name, url, status, location } = answer;
    match status {
        404 => Refusal {
            code: "MODULE_NOT_LISTED",
            message: format!(
                "{name} is not in the modules list ({}). If you know where it is published, add it by its address: listen-fire add <registry>/<path>. To get a module listed, see {HOW_TO_GET_LISTED}.",
                shown(url)
            ),
        },
        300..=399 => unreachable(
            url,
            match location {
                Some(to) => format!("it sent the request elsewhere ({}), and listen-fire does not follow that", shown(to)),
                None => "it sent the request elsewhere, and listen-fire does not follow that".to_string(),
            },
        ),
        _ => unreachable(url, format!("it answered HTTP {status}")),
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

    fn parsed(body: &str) -> Result<Listing, Refusal> {
        Listing::parse("@acme/weather", URL, body.as_bytes())
    }

    #[test]
    fn the_default_list_is_listen_fires() {
        assert_eq!(MODULES_LIST_DEFAULT, "https://raw.githubusercontent.com/listen-fire/modules/main/list");
        assert_eq!(base_of(None).unwrap(), MODULES_LIST_DEFAULT);
        assert_eq!(base_of(Some("")).unwrap(), MODULES_LIST_DEFAULT);
    }

    #[test]
    fn a_list_address_drops_trailing_slashes() {
        assert_eq!(base_of(Some("https://x.example/list//")).unwrap(), "https://x.example/list");
        assert_eq!(base_of(Some("http://127.0.0.1:9/list/")).unwrap(), "http://127.0.0.1:9/list");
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
    fn an_entry_reads_its_three_fields_and_ignores_the_rest() {
        let listing = parsed(
            r#"{"name": "@acme/weather", "address": "ghcr.io/acme/weather", "hosts": ["api.weather.example"], "source": "https://github.com/acme/weather", "reviewed": {"version": "1.0.0", "checksum": "sha256:9f"}, "later": [1, 2]}"#,
        )
        .unwrap();
        assert_eq!(
            listing,
            Listing {
                name: "@acme/weather".into(),
                address: Address { registry: "ghcr.io".into(), repository: "acme/weather".into() },
                hosts: vec!["api.weather.example".into()],
            }
        );
    }

    #[test]
    fn an_entry_is_refused_when() {
        let entry = |fields: &str| format!(r#"{{"name": "@acme/weather", "address": "ghcr.io/acme/weather", "hosts": [], {fields}}}"#);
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
        ];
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
        };
        let reaches = |hosts: &[&str]| hosts.iter().map(|h| h.to_string()).collect::<Vec<_>>();
        assert_eq!(unlisted(&reaches(&["api.x.example"]), &listing(&["API.x.example"])), vec!["api.x.example"]);
        assert_eq!(unlisted(&reaches(&["*.x.example"]), &listing(&["*.x.example"])), Vec::<&str>::new());
        assert_eq!(unlisted(&reaches(&["a.x.example"]), &listing(&["*.x.example"])), vec!["a.x.example"]);
        assert_eq!(unlisted(&reaches(&["api.x.example ", "api.x.example"]), &listing(&["api.x.example"])), vec!["api.x.example "]);
    }
}
