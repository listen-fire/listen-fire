//! What the module connects to, read from the settings every request carries: the `url` setting
//! (a Postgres URL, read by tokio-postgres) and the `schema` setting. No message says a setting's
//! value: the URL holds a password, and the other parts of it are the operator's.

use serde_json::{Map, Value};
use tokio_postgres::Config;
use tokio_postgres::config::SslMode;

use crate::Refused;

pub const DEFAULT_SCHEMA: &str = "lf_postgres_limiter";

/// Every connection of the pool says so, which is how a database's own count finds them.
pub const APPLICATION_NAME: &str = "listen-fire limiter=@lf/postgres";

/// Whether a connection uses TLS. Whenever it does, the host checks the server's certificate in
/// full against the URL's host: listen-fire lends no way to skip that check.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tls {
    /// `sslmode=disable`.
    Off,
    /// `sslmode=prefer`, or no `sslmode`: TLS when the server offers it.
    IfOffered,
    /// `sslmode=require`, `verify-ca` or `verify-full`.
    Required,
}

/// What a pool opens connections to.
#[derive(Debug, Clone)]
pub struct Opening {
    /// The settings as given, to tell whether a request carries the ones the instance is open for.
    pub given: (String, String),
    pub config: Config,
    pub host: String,
    pub port: u16,
    pub tls: Tls,
    pub schema: String,
}

/// The URL options tokio-postgres reads. Any other is refused before it is given the URL, so its
/// own refusal, which quotes an unknown option's name, never has one to quote.
const READ_OPTIONS: &[&str] = &[
    "user",
    "password",
    "dbname",
    "options",
    "application_name",
    "sslnegotiation",
    "host",
    "port",
    "connect_timeout",
    "tcp_user_timeout",
    "keepalives",
    "keepalives_idle",
    "keepalives_interval",
    "keepalives_retries",
    "target_session_attrs",
    "channel_binding",
    "load_balance_hosts",
];

/// The settings a request carries, read: None when they give no `url`.
pub fn opening(settings: &Map<String, Value>) -> Result<Option<Opening>, Refused> {
    let Some(url) = given(settings, "url") else { return Ok(None) };
    let schema = given(settings, "schema").unwrap_or(DEFAULT_SCHEMA);
    schema_identifier(schema)?;
    let (read, tls) = without_sslmode(url)?;
    let mut config: Config = read.parse().map_err(|error: tokio_postgres::Error| {
        // tokio-postgres's reasons name an option or a part of the URL, never its value; an
        // unknown option's name, which is the URL's, cannot reach here (READ_OPTIONS).
        let why = std::error::Error::source(&error).map(ToString::to_string).unwrap_or_else(|| error.to_string());
        Refused::bad_settings(format!("the url setting is not a Postgres URL this module reads: {why}"))
    })?;
    let hosts = config.get_hosts();
    #[allow(irrefutable_let_patterns, reason = "a Unix socket host exists only on Unix targets")]
    let host = match hosts {
        [tokio_postgres::config::Host::Tcp(host)] => host.clone(),
        _ => return Err(Refused::bad_settings(format!("the url setting names {} hosts; this module connects to one", hosts.len()))),
    };
    let port = match config.get_ports() {
        [port] => *port,
        ports => return Err(Refused::bad_settings(format!("the url setting names {} ports; this module connects to one", ports.len()))),
    };
    config.ssl_mode(match tls {
        Tls::Off => SslMode::Disable,
        Tls::IfOffered => SslMode::Prefer,
        Tls::Required => SslMode::Require,
    });
    config.application_name(APPLICATION_NAME);
    Ok(Some(Opening { given: (url.to_string(), schema.to_string()), config, host, port, tls, schema: schema.to_string() }))
}

/// A setting given as a text that is not empty, as the Node limiter read one.
fn given<'a>(settings: &'a Map<String, Value>, name: &str) -> Option<&'a str> {
    settings.get(name).and_then(Value::as_str).filter(|value| !value.is_empty())
}

/// The URL with its `sslmode` taken out (tokio-postgres reads three of libpq's modes, and this
/// module reads five), and every other option checked against what tokio-postgres reads.
fn without_sslmode(url: &str) -> Result<(String, Tls), Refused> {
    let Some((base, query)) = url.split_once('?') else { return Ok((url.to_string(), Tls::IfOffered)) };
    let mut tls = Tls::IfOffered;
    let mut kept: Vec<&str> = Vec::new();
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let key = percent_decoded(key);
        match key.as_str() {
            "sslmode" => {
                tls = match percent_decoded(value).as_str() {
                    "disable" => Tls::Off,
                    "prefer" => Tls::IfOffered,
                    "require" | "verify-ca" | "verify-full" => Tls::Required,
                    _ => return Err(Refused::bad_settings("the url setting's sslmode is not one of disable, prefer, require, verify-ca and verify-full")),
                }
            }
            "sslrootcert" | "sslcert" | "sslkey" => {
                return Err(Refused::bad_settings(format!(
                    "the url setting gives {key}, which this module does not read: the host checks the server's certificate, against the web's certificate authorities or the file the install field lf_tls_roots names"
                )));
            }
            "hostaddr" => return Err(Refused::bad_settings("the url setting gives hostaddr, which this module does not read: it connects to the URL's host")),
            read if READ_OPTIONS.contains(&read) => kept.push(pair),
            // A name is shown only when it reads as an option's name: a mistyped URL can put
            // anything before an `=`.
            other if (1..=32).contains(&other.len()) && other.bytes().all(|b| b.is_ascii_lowercase() || b == b'_') => {
                return Err(Refused::bad_settings(format!("the url setting gives the option {other}, which this module does not read")));
            }
            _ => return Err(Refused::bad_settings("the url setting gives an option this module does not read")),
        }
    }
    let read = if kept.is_empty() { base.to_string() } else { format!("{base}?{}", kept.join("&")) };
    Ok((read, tls))
}

/// `%XX` decoded, as tokio-postgres decodes an option's key; bytes that are not UTF-8 read as no option.
fn percent_decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |at: usize| bytes.get(at).and_then(|b| (*b as char).to_digit(16));
        match (bytes[i], hex(i + 1), hex(i + 2)) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                i += 3;
            }
            (byte, _, _) => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_default()
}

/// `name` quoted for SQL, as `schemaIdentifier` in the Node limiter's `schema.ts`; a schema name is
/// never put in a statement unchecked.
pub fn schema_identifier(name: &str) -> Result<String, Refused> {
    let mut bytes = name.bytes();
    let first = bytes.next().is_some_and(|b| b.is_ascii_lowercase() || b == b'_');
    let rest = bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    if !(first && rest && name.len() <= 63) {
        return Err(Refused::bad_settings("the schema setting is not a schema name: lowercase letters, digits and underscores, not starting with a digit, at most 63"));
    }
    Ok(format!("\"{name}\""))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const PASSWORD: &str = "s3cret-word";

    fn settings(value: Value) -> Map<String, Value> {
        value.as_object().cloned().unwrap()
    }

    fn opened(url: &str) -> Opening {
        opening(&settings(json!({ "url": url }))).unwrap().unwrap()
    }

    fn refused(given: Value) -> Refused {
        let refused = opening(&settings(given.clone())).unwrap_err();
        for value in given.as_object().unwrap().values() {
            let value = value.as_str().unwrap();
            assert!(!refused.message.contains(value), "{refused:?} quotes {value}");
        }
        assert!(!refused.message.contains(PASSWORD), "{refused:?}");
        assert_eq!(refused.code, "bad_settings");
        refused
    }

    #[test]
    fn the_url_gives_one_host_and_its_port_and_the_password_reaches_only_the_config() {
        let opening = opened(&format!("postgres://limiter:{PASSWORD}@DB.example.com:6543/limits"));
        assert_eq!((opening.host.as_str(), opening.port), ("DB.example.com", 6543));
        assert_eq!(opening.config.get_user(), Some("limiter"));
        assert_eq!(opening.config.get_password(), Some(PASSWORD.as_bytes()));
        assert_eq!(opening.config.get_dbname(), Some("limits"));
        assert_eq!(opening.config.get_application_name(), Some(APPLICATION_NAME));
        assert_eq!(opening.schema, DEFAULT_SCHEMA);
    }

    #[test]
    fn a_url_with_no_port_connects_to_5432_and_an_ipv6_host_is_read_without_brackets() {
        assert_eq!(opened("postgres://u:p@db.example.com/x").port, 5432);
        let v6 = opened("postgres://u:p@[::1]:6543/x");
        assert_eq!((v6.host.as_str(), v6.port), ("::1", 6543));
    }

    #[test]
    fn a_url_naming_more_than_one_host_or_none_is_refused_by_count_without_the_url() {
        let url = format!("postgres://u:{PASSWORD}@a.example.com,b.example.com/x");
        assert_eq!(refused(json!({ "url": url })).message, "the url setting names 2 hosts; this module connects to one");
        let url = format!("postgres://u:{PASSWORD}@a.example.com/x?host=b.example.com");
        assert_eq!(refused(json!({ "url": url })).message, "the url setting names 2 hosts; this module connects to one");
        let url = format!("postgres://u:{PASSWORD}@/x");
        assert_eq!(refused(json!({ "url": url })).message, "the url setting names 0 hosts; this module connects to one");
    }

    #[test]
    fn sslmode_disable_is_no_tls_prefer_or_none_is_tls_when_offered_and_every_other_mode_requires_it() {
        let tls = |mode: &str| opened(&format!("postgres://u:p@db.example.com/x{mode}")).tls;
        assert_eq!(tls("?sslmode=disable"), Tls::Off);
        assert_eq!(tls(""), Tls::IfOffered);
        assert_eq!(tls("?sslmode=prefer"), Tls::IfOffered);
        assert_eq!(tls("?sslmode=require"), Tls::Required);
        assert_eq!(tls("?sslmode=verify-ca"), Tls::Required);
        assert_eq!(tls("?application_name=x&sslmode=verify-full&connect_timeout=5"), Tls::Required);
        assert_eq!(opened("postgres://u:p@db.example.com/x?sslmode=disable").config.get_ssl_mode(), SslMode::Disable);
        assert_eq!(opened("postgres://u:p@db.example.com/x?sslmode=verify-full").config.get_ssl_mode(), SslMode::Require);
    }

    #[test]
    fn an_sslmode_that_would_skip_the_certificate_check_or_try_without_tls_first_is_refused() {
        for mode in ["no-verify", "allow", "VERIFY-FULL"] {
            let message = refused(json!({ "url": format!("postgres://u:{PASSWORD}@db.example.com/x?sslmode={mode}") })).message;
            assert_eq!(message, "the url setting's sslmode is not one of disable, prefer, require, verify-ca and verify-full");
        }
    }

    #[test]
    fn a_certificate_file_named_in_the_url_is_refused_by_its_option_and_points_at_lf_tls_roots() {
        for option in ["sslrootcert", "sslcert", "sslkey"] {
            let message = refused(json!({ "url": format!("postgres://u:{PASSWORD}@db.example.com/x?{option}=/etc/certs/mine.pem") })).message;
            assert_eq!(
                message,
                format!("the url setting gives {option}, which this module does not read: the host checks the server's certificate, against the web's certificate authorities or the file the install field lf_tls_roots names")
            );
        }
    }

    #[test]
    fn an_option_tokio_postgres_does_not_read_is_refused_by_its_name_only_when_it_reads_as_one() {
        let message = refused(json!({ "url": format!("postgres://u:{PASSWORD}@db.example.com/x?hostaddr=10.0.0.1") })).message;
        assert_eq!(message, "the url setting gives hostaddr, which this module does not read: it connects to the URL's host");
        let message = refused(json!({ "url": format!("postgres://u:{PASSWORD}@db.example.com/x?ssl=true") })).message;
        assert_eq!(message, "the url setting gives the option ssl, which this module does not read");
        let message = refused(json!({ "url": format!("postgres://u:{PASSWORD}@db.example.com/x?{PASSWORD}=1") })).message;
        assert_eq!(message, "the url setting gives an option this module does not read");
    }

    #[test]
    fn a_url_tokio_postgres_cannot_read_is_refused_without_the_url() {
        let message = refused(json!({ "url": format!("postgres://u:{PASSWORD}@db.example.com:port/x") })).message;
        assert_eq!(message, "the url setting is not a Postgres URL this module reads: invalid value for option `port`");
    }

    #[test]
    fn the_schema_setting_is_checked_without_quoting_it_and_defaults() {
        assert_eq!(opening(&settings(json!({ "url": "postgres://u:p@h/x", "schema": "limits_2" }))).unwrap().unwrap().schema, "limits_2");
        assert_eq!(opening(&settings(json!({ "url": "postgres://u:p@h/x", "schema": "" }))).unwrap().unwrap().schema, DEFAULT_SCHEMA);
        let message = refused(json!({ "url": "postgres://u:p@h/x", "schema": "x\"; drop table y; --" })).message;
        assert_eq!(message, "the schema setting is not a schema name: lowercase letters, digits and underscores, not starting with a digit, at most 63");
    }

    #[test]
    fn settings_with_no_url_open_nothing() {
        assert!(opening(&settings(json!({}))).unwrap().is_none());
        assert!(opening(&settings(json!({ "url": "" }))).unwrap().is_none());
    }

    #[test]
    fn the_given_settings_tell_two_requests_apart() {
        assert_eq!(opened("postgres://u:p@h/x").given, ("postgres://u:p@h/x".to_string(), DEFAULT_SCHEMA.to_string()));
    }

    /// Ported from the Node limiter's `__test__/windowing.unit.test.ts`, "the schema name".
    #[test]
    fn the_schema_name_is_quoted_and_refuses_anything_that_could_be_sql() {
        assert_eq!(schema_identifier("lf_postgres_limiter").unwrap(), "\"lf_postgres_limiter\"");
        assert!(schema_identifier("x\"; drop table y; --").is_err());
        assert!(schema_identifier("1abc").is_err());
    }
}
