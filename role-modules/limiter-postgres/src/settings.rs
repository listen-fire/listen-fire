//! What the module connects to, read from the settings every request carries: the `url` setting
//! (a Postgres URL, read by tokio-postgres) and the `schema` setting. No message says a setting's
//! value: the URL holds a password, and the other parts of it are the operator's. A refusal is a
//! fixed text, or names one of five options the module refuses on purpose, or a count; tokio-postgres's
//! own reasons are never passed on (its parser, given a URL it does not take for one, quotes it).

use serde_json::{Map, Value};
use tokio_postgres::Config;
use tokio_postgres::config::SslMode;

use crate::Refused;

pub const DEFAULT_SCHEMA: &str = "lf_postgres_limiter";

/// How long the database's work for one request may take before the module gives up and refuses:
/// the host gives a limiter call 30 s, a statement may run 10 s (`statement_timeout`), and the
/// kit's silent database answers after 15 s, which a limiter must not outwait and then grant.
pub const DEFAULT_DATABASE_TIMEOUT_MS: u64 = 12_000;
/// The most the setting may say: under the host's 30 s, with room to answer after it.
pub const LONGEST_DATABASE_TIMEOUT_MS: u64 = 25_000;
pub const SHORTEST_DATABASE_TIMEOUT_MS: u64 = 1_000;

/// The module's connection says so, which is how a database's own count finds them.
pub const APPLICATION_NAME: &str = "listen-fire limiter=@lf/postgres";

/// Whether a connection uses TLS. Whenever it does, the host checks the server's certificate in
/// full against the URL's host: listen-fire lends no way to skip that check.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tls {
    /// `sslmode=disable`, the only way to plain text.
    Off,
    /// No `sslmode`, or `prefer`, `require`, `verify-ca` or `verify-full`: a server that does not
    /// offer TLS is refused. No `sslmode` reads as `verify-full`, so a password is never sent in
    /// plain text unless the URL says so; `prefer` is read as the Node limiter read it, so an
    /// operator moving from it keeps what they had.
    Required,
}

/// What the module opens its connection to.
#[derive(Clone)]
pub struct Opening {
    /// The settings as given, to tell whether a request carries the ones the instance is open for.
    pub given: (String, String),
    pub config: Config,
    pub host: String,
    pub port: u16,
    pub tls: Tls,
    pub schema: String,
}

/// Printed with no setting's value: `given` holds the URL and its password, `config` the user, the
/// host and the database.
impl std::fmt::Debug for Opening {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Opening").field("tls", &self.tls).finish_non_exhaustive()
    }
}

/// The two forms of a Postgres URL tokio-postgres reads as a URL. Given anything else, it reads
/// the text as `key=value` pairs and its refusal quotes a piece of it, the password included.
const URL_FORMS: [&str; 2] = ["postgres://", "postgresql://"];
const NOT_A_POSTGRES_URL: &str = "the url setting is not a Postgres URL: it begins with postgres:// or postgresql://";
const AT_AFTER_PATH: &str = "the url setting has an @ after its first / or ?: this module reads the user and password as ending at the first @";
const NOT_READ: &str = "the url setting is not a Postgres URL this module reads: postgres://user:password@host:port/database?options";

/// The URL options tokio-postgres reads. Any other is refused here, since tokio-postgres would
/// otherwise refuse it with a reason this module does not pass on; five are named by the refusal
/// (the ones refused on purpose), the rest by one fixed text.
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
    let Some((form, rest)) = URL_FORMS.iter().find_map(|form| Some((*form, url.strip_prefix(form)?))) else {
        return Err(Refused::bad_settings(NOT_A_POSTGRES_URL));
    };
    let (read, tls) = without_sslmode(rest)?;
    // Its reason can quote the URL: the fixed text alone is said.
    let mut config: Config = format!("{form}{read}").parse().map_err(|_: tokio_postgres::Error| Refused::bad_settings(NOT_READ))?;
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
        Tls::Required => SslMode::Require,
    });
    config.application_name(APPLICATION_NAME);
    Ok(Some(Opening { given: (url.to_string(), schema.to_string()), config, host, port, tls, schema: schema.to_string() }))
}

/// The `database_timeout_ms` setting, a whole number of milliseconds (a text, as a host sends
/// settings, or a number): the bound on the database's work for one request. Absent, or empty, it
/// is the default.
pub fn database_timeout(settings: &Map<String, Value>) -> Result<std::time::Duration, Refused> {
    let ms = match settings.get("database_timeout_ms") {
        None | Some(Value::Null) => DEFAULT_DATABASE_TIMEOUT_MS,
        Some(Value::String(text)) if text.is_empty() => DEFAULT_DATABASE_TIMEOUT_MS,
        Some(Value::String(text)) => text.parse().unwrap_or(0),
        Some(number) => number.as_u64().unwrap_or(0),
    };
    if !(SHORTEST_DATABASE_TIMEOUT_MS..=LONGEST_DATABASE_TIMEOUT_MS).contains(&ms) {
        return Err(Refused::bad_settings(format!("the database_timeout_ms setting is not a whole number of milliseconds from {SHORTEST_DATABASE_TIMEOUT_MS} to {LONGEST_DATABASE_TIMEOUT_MS}")));
    }
    Ok(std::time::Duration::from_millis(ms))
}

/// A setting given as a text that is not empty, as the Node limiter read one.
fn given<'a>(settings: &'a Map<String, Value>, name: &str) -> Option<&'a str> {
    settings.get(name).and_then(Value::as_str).filter(|value| !value.is_empty())
}

/// The URL after its `postgres://` with its `sslmode` taken out (tokio-postgres reads three of
/// libpq's modes, and this module reads five), and every other option checked against what
/// tokio-postgres reads.
///
/// The options are found where tokio-postgres finds them: the user and password run to the first
/// `@`, and the options begin at the first `?` after it, so a `?` in a password is never read as
/// the start of an option.
fn without_sslmode(rest: &str) -> Result<(String, Tls), Refused> {
    // Where the options begin depends on where the credentials end; with a `/` or `?` before the
    // first `@`, this reader and the driver can disagree, and `sslmode` could be missed.
    if rest.find('@').is_some_and(|at| rest[..at].contains(['/', '?'])) {
        return Err(Refused::bad_settings(AT_AFTER_PATH));
    }
    let after_credentials = rest.find('@').map_or(0, |at| at + 1);
    let Some(at) = rest[after_credentials..].find('?').map(|at| after_credentials + at) else { return Ok((rest.to_string(), Tls::Required)) };
    let (base, query) = (&rest[..at], &rest[at + 1..]);
    let mut tls = Tls::Required;
    let mut kept: Vec<&str> = Vec::new();
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let key = percent_decoded(key);
        match key.as_str() {
            "sslmode" => {
                tls = match percent_decoded(value).as_str() {
                    "disable" => Tls::Off,
                    "prefer" | "require" | "verify-ca" | "verify-full" => Tls::Required,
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
            // Only an option this module refuses on purpose is named: whatever else stands where
            // an option's name would, a mistyped URL can put a part of the password there.
            "ssl" => return Err(Refused::bad_settings("the url setting gives the option ssl, which this module does not read")),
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

    /// LIMITER-ATTACK.md finding 6: `disable` percent encoded is read as `disable`, as the driver
    /// reads it; the docs once said only the plain spelling sent plain text.
    #[test]
    fn sslmode_disable_percent_encoded_in_its_name_or_its_value_is_plain_text_and_so_is_nothing_else() {
        let tls = |query: &str| opened(&format!("postgres://u:p@db.example.com/x?{query}")).tls;
        assert_eq!(tls("%73slmode=disable"), Tls::Off, "the name encoded");
        assert_eq!(tls("sslmode=%64isable"), Tls::Off, "the value encoded");
        assert_eq!(tls("%73%73%6C%6D%6F%64%65=%64%69%73%61%62%6C%65"), Tls::Off, "both, every letter");
        assert_eq!(tls("sslmode=%72equire"), Tls::Required);
        assert_eq!(tls("%73slmode=require"), Tls::Required);
        assert_eq!(opened("postgres://u:p@db.example.com/x?%73slmode=%64isable").config.get_ssl_mode(), SslMode::Disable);
    }

    #[test]
    fn only_sslmode_disable_is_no_tls_and_no_sslmode_and_every_other_mode_prefer_included_requires_it() {
        let tls = |mode: &str| opened(&format!("postgres://u:p@db.example.com/x{mode}")).tls;
        assert_eq!(tls("?sslmode=disable"), Tls::Off);
        assert_eq!(tls(""), Tls::Required, "no sslmode reads as verify-full");
        assert_eq!(tls("?sslmode=prefer"), Tls::Required, "prefer is read as the Node limiter read it");
        assert_eq!(tls("?sslmode=require"), Tls::Required);
        assert_eq!(tls("?sslmode=verify-ca"), Tls::Required);
        assert_eq!(tls("?application_name=x&sslmode=verify-full&connect_timeout=5"), Tls::Required);
        let mode = |url: &str| opened(url).config.get_ssl_mode();
        assert_eq!(mode("postgres://u:p@db.example.com/x?sslmode=disable"), SslMode::Disable);
        assert_eq!(mode("postgres://u:p@db.example.com/x"), SslMode::Require);
        assert_eq!(mode("postgres://u:p@db.example.com/x?application_name=x"), SslMode::Require);
        assert_eq!(mode("postgres://u:p@db.example.com/x?sslmode=prefer"), SslMode::Require);
        assert_eq!(mode("postgres://u:p@db.example.com/x?sslmode=verify-full"), SslMode::Require);
    }

    const USER: &str = "alice";
    /// A made up password holding `=`, a space and a quote.
    const ODD_PASSWORD: &str = "q=z x\"k";

    fn holds_no_part_of_the_user_or_password(message: &str) {
        for secret in [USER, ODD_PASSWORD] {
            assert_eq!(crate::a_run_of_three(message, secret), None, "{message:?} holds part of {secret:?}");
        }
    }

    #[test]
    fn a_url_that_does_not_begin_with_postgres_or_postgresql_is_refused_by_a_text_holding_no_part_of_it() {
        for scheme in ["Postgres", "pg", "postgresql+ssl"] {
            let url = format!("{scheme}://{USER}:{ODD_PASSWORD}@db.example.com/x");
            let message = refused(json!({ "url": url })).message;
            holds_no_part_of_the_user_or_password(&message);
            assert_eq!(message, "the url setting is not a Postgres URL: it begins with postgres:// or postgresql://", "{scheme}");
        }
    }

    #[test]
    fn every_error_reading_the_url_is_a_fixed_text() {
        for url in [
            format!("postgres://{USER}:{ODD_PASSWORD}@db.example.com:port/x"),
            format!("postgres://{USER}:{ODD_PASSWORD}@[::1/x"),
            format!("postgresql://{USER}:{ODD_PASSWORD}@db.example.com/%ff"),
        ] {
            let message = refused(json!({ "url": url })).message;
            holds_no_part_of_the_user_or_password(&message);
            assert_eq!(message, "the url setting is not a Postgres URL this module reads: postgres://user:password@host:port/database?options", "{url}");
        }
    }

    #[test]
    fn a_question_mark_in_the_password_is_refused_unless_written_as_percent_3f() {
        let fixed = "the url setting has an @ after its first / or ?: this module reads the user and password as ending at the first @";
        assert_eq!(refused(json!({ "url": format!("postgres://{USER}:pa?ss=wd@db.example.com/x?sslmode=require") })).message, fixed);
        let opening = opened(&format!("postgres://{USER}:pa%3Fss%3Dwd@db.example.com/x?sslmode=require"));
        assert_eq!(opening.config.get_password(), Some("pa?ss=wd".as_bytes()));
        assert_eq!(opening.tls, Tls::Required);
    }

    #[test]
    fn an_opening_prints_no_settings_value() {
        let printed = format!("{:?}", opened(&format!("postgres://{USER}:{ODD_PASSWORD}@limiter-db.example.com:6543/limits")));
        for value in [USER, ODD_PASSWORD, "limiter-db.example.com", "6543", "limits"] {
            assert_eq!(crate::a_run_of_three(&printed, value), None, "{printed} holds part of {value}");
        }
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
    fn an_option_the_module_does_not_know_is_never_named_whatever_the_url_puts_where_an_option_would_be() {
        let generic = "the url setting gives an option this module does not read";
        let fragment = "abcdefghij_klmnopqrstuvwxyz_abcd";
        assert_eq!(fragment.len(), 32);
        for url in [
            "postgres://u:p@ss?hunter@db.example.com/x".to_string(),
            "postgres://u:pw@db.example.com/x?hunter".to_string(),
            "postgres://u:pw@db.example.com/x?hunter&sslmode=require".to_string(),
            format!("postgres://u:p@word?{fragment}@db.example.com/x"),
            format!("postgres://u:pw@db.example.com/x?{fragment}"),
            format!("postgres://u:pw@db.example.com/x?{fragment}=1"),
            "postgres://u:pw@db.example.com/x?ab=1".to_string(),
        ] {
            let message = refused(json!({ "url": url })).message;
            assert_eq!(message, generic, "{url}");
            for part in ["hunter", fragment] {
                assert_eq!(crate::a_run_of_three(&message, part), None, "{message:?} holds part of {part}");
            }
        }
    }

    #[test]
    fn a_url_whose_first_at_sign_comes_after_a_slash_or_a_question_mark_is_refused_without_the_url() {
        let fixed = "the url setting has an @ after its first / or ?: this module reads the user and password as ending at the first @";
        for url in [
            "postgres://db.example.com/x?application_name=s3cretname@h",
            "postgres://db.example.com?sslmode=require@h",
            "postgres://u:pw/zzz@db.example.com/x",
            "postgresql://u:pw?sslmode=disable@db.example.com/x",
        ] {
            let message = refused(json!({ "url": url })).message;
            assert_eq!(message, fixed, "{url}");
            assert_eq!(crate::a_run_of_three(&message, "s3cretname"), None);
        }
        assert!(opening(&settings(json!({ "url": "postgres://u:pw@db.example.com/x?application_name=a@b" }))).is_ok(), "an @ after the first one is the option's");
        assert!(opening(&settings(json!({ "url": "postgres://db.example.com/x" }))).is_ok(), "no @ at all reads as no credentials");
    }

    #[test]
    fn a_url_that_is_not_written_with_two_slashes_exactly_at_its_start_is_refused_by_the_fixed_text() {
        for url in ["Postgres:/u:pw@db.example.com/x", "postgres:/u:pw@db.example.com/x", " postgres://u:pw@db.example.com/x", "\u{feff}postgres://u:pw@db.example.com/x"] {
            let message = refused(json!({ "url": url })).message;
            assert_eq!(message, NOT_A_POSTGRES_URL, "{url:?}");
        }
    }

    #[test]
    fn a_url_giving_sslmode_twice_takes_the_last() {
        let tls = |query: &str| opened(&format!("postgres://u:p@db.example.com/x?{query}")).tls;
        assert_eq!(tls("sslmode=disable&sslmode=require"), Tls::Required);
        assert_eq!(tls("sslmode=require&sslmode=disable"), Tls::Off);
        assert_eq!(opened("postgres://u:p@db.example.com/x?sslmode=require&sslmode=disable").config.get_ssl_mode(), SslMode::Disable);
    }

    /// The rows listen-fire's own Postgres reader reads too (crates/lf/src/pg_tls.rs): the two
    /// read one word one way.
    #[test]
    fn every_row_of_the_table_shared_with_the_hosts_reader_gives_its_answer() {
        let table: Value = serde_json::from_str(include_str!("../../../crates/lf/testdata/postgres_sslmode_cases.json")).unwrap();
        let base = table["base"].as_str().unwrap();
        let cases = table["cases"].as_array().unwrap();
        assert!(cases.len() >= 20);
        for case in cases {
            let (query, want) = (case["query"].as_str().unwrap(), case["result"].as_str().unwrap());
            let got = match opening(&settings(json!({ "url": format!("{base}{query}") }))) {
                Ok(Some(opening)) => match opening.tls {
                    Tls::Off => "plain",
                    Tls::Required => "tls",
                },
                Ok(None) => panic!("{query}: no url"),
                Err(refused) => {
                    assert!(refused.message.contains("sslmode"), "{query}: {}", refused.message);
                    "refused"
                }
            };
            assert_eq!(got, want, "{query}");
        }
    }

    /// Where this module and listen-fire's store read an address differently, on purpose: the table's `module` column.
    #[test]
    fn where_the_two_readers_differ_the_module_gives_its_column_of_the_shared_table() {
        let table: Value = serde_json::from_str(include_str!("../../../crates/lf/testdata/postgres_sslmode_cases.json")).unwrap();
        let rows = table["readersDiffer"].as_array().unwrap();
        assert!(rows.len() >= 8);
        for row in rows {
            let url = row["url"].as_str().unwrap().replace("{ca}", "/etc/ca.pem");
            let got = match opening(&settings(json!({ "url": url }))) {
                Ok(Some(opening)) => match opening.tls {
                    Tls::Off => "plain",
                    Tls::Required => "tls",
                },
                Ok(None) => panic!("{url}: no url"),
                Err(_) => "refused",
            };
            assert_eq!(got, row["module"].as_str().unwrap(), "{url}");
        }
    }

    #[test]
    fn a_url_tokio_postgres_cannot_read_is_refused_without_the_url() {
        let message = refused(json!({ "url": format!("postgres://u:{PASSWORD}@db.example.com:port/x") })).message;
        assert_eq!(message, "the url setting is not a Postgres URL this module reads: postgres://user:password@host:port/database?options");
    }

    #[test]
    fn the_schema_setting_is_checked_without_quoting_it_and_defaults() {
        assert_eq!(opening(&settings(json!({ "url": "postgres://u:p@h/x", "schema": "limits_2" }))).unwrap().unwrap().schema, "limits_2");
        assert_eq!(opening(&settings(json!({ "url": "postgres://u:p@h/x", "schema": "" }))).unwrap().unwrap().schema, DEFAULT_SCHEMA);
        let message = refused(json!({ "url": "postgres://u:p@h/x", "schema": "x\"; drop table y; --" })).message;
        assert_eq!(message, "the schema setting is not a schema name: lowercase letters, digits and underscores, not starting with a digit, at most 63");
    }

    #[test]
    fn the_database_timeout_defaults_and_is_a_whole_number_of_milliseconds_in_range() {
        let timeout = |given: Value| database_timeout(&settings(given));
        let ms = |given: Value| timeout(given).map(|bound| bound.as_millis());
        assert_eq!(ms(json!({})), Ok(12_000));
        assert_eq!(ms(json!({ "database_timeout_ms": "" })), Ok(12_000));
        assert_eq!(ms(json!({ "database_timeout_ms": "5000" })), Ok(5_000));
        assert_eq!(ms(json!({ "database_timeout_ms": 1000 })), Ok(1_000));
        assert_eq!(ms(json!({ "database_timeout_ms": "25000" })), Ok(25_000));
        for bad in [json!("999"), json!("25001"), json!("0"), json!("-5"), json!("1.5"), json!("soon"), json!(1.5), json!(true), json!(30_000)] {
            let refused = timeout(json!({ "database_timeout_ms": bad })).unwrap_err();
            assert_eq!(refused.code, "bad_settings", "{bad}");
            assert_eq!(refused.message, "the database_timeout_ms setting is not a whole number of milliseconds from 1000 to 25000", "{bad}");
        }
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
