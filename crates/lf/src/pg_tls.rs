//! TLS for Postgres addresses the host reads: rustls on the bundled web root set (or the PEM
//! file `sslrootcert` names), so the binary still needs no system library.
//!
//! One rule for the address's `sslmode`, the same one the Postgres limiter module reads
//! (role-modules/limiter-postgres, `settings.rs`; both read the cases in
//! `testdata/postgres_sslmode_cases.json`):
//!
//!   disable                                        plain text, the only way to it
//!   (none), prefer, require, verify-ca, verify-full  TLS, the certificate's chain and host name checked
//!   anything else (allow, an empty value, a wrong case)  refused by name
//!
//! Why: an address with no `sslmode`, or with `prefer`, once fell back to plain text when the
//! server offered no TLS, sending the password in it; and `require` and `verify-ca` once skipped
//! checks, so whoever sat between the host and the database could be the one it talked to. Plain
//! text now needs the address to say `disable`, and no mode skips a check. A server that offers
//! no TLS is refused before the startup message, which holds the user name, is sent.

use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use rustls::RootCertStore;
use rustls::pki_types::ServerName;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio_postgres::config::SslMode;
use tokio_postgres::tls::{ChannelBinding, MakeTlsConnect, TlsConnect};

/// The `sslmode` an address named.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Named {
    Unnamed,
    Disable,
    Prefer,
    Require,
    VerifyCa,
    VerifyFull,
}

impl Named {
    fn of(word: Option<&str>) -> Result<Named, String> {
        Ok(match word {
            None => Named::Unnamed,
            Some("disable") => Named::Disable,
            Some("prefer") => Named::Prefer,
            Some("require") => Named::Require,
            Some("verify-ca") => Named::VerifyCa,
            Some("verify-full") => Named::VerifyFull,
            Some(other) => return Err(format!("sslmode={other}: expected disable, prefer, require, verify-ca or verify-full (no sslmode reads as verify-full; plain text only with disable)")),
        })
    }
}

/// A connection URL read for listen-fire: the config tokio-postgres connects with,
/// and the connector its `sslmode` asks for.
pub fn config_of(url: &str) -> Result<(tokio_postgres::Config, RustlsConnect), String> {
    let mut parsed = url::Url::parse(url).map_err(|e| format!("not a Postgres URL: {e}"))?;
    let (mut mode, mut root_cert) = (None, None);
    let kept: Vec<(String, String)> = parsed
        .query_pairs()
        .filter_map(|(k, v)| match k.as_ref() {
            "sslmode" => {
                mode = Some(v.into_owned());
                None
            }
            "sslrootcert" => {
                root_cert = Some(v.into_owned());
                None
            }
            _ => Some((k.into_owned(), v.into_owned())),
        })
        .collect();
    if kept.is_empty() {
        parsed.set_query(None);
    } else {
        parsed.query_pairs_mut().clear().extend_pairs(kept);
    }
    let named = Named::of(mode.as_deref())?;
    let mut config: tokio_postgres::Config = parsed.as_str().parse().map_err(|e| format!("not a Postgres URL: {e}"))?;
    config.ssl_mode(match named {
        Named::Disable => SslMode::Disable,
        Named::Unnamed | Named::Prefer | Named::Require | Named::VerifyCa | Named::VerifyFull => SslMode::Require,
    });
    let roots = match root_cert {
        None => crate::tls_roots::web_roots(),
        Some(path) => roots_from_pem(&path)?,
    };
    let tls = crate::tls_roots::verifying(roots)?;
    Ok((config, RustlsConnect { config: Arc::new(tls), named }))
}

/// Every certificate in a PEM file, as the trust anchors.
fn roots_from_pem(path: &str) -> Result<RootCertStore, String> {
    crate::tls_roots::roots_from_pem(std::path::Path::new(path)).map_err(|fault| match fault {
        crate::tls_roots::RootsFault::Unreadable(e) => format!("sslrootcert {path}: {e}"),
        crate::tls_roots::RootsFault::NoCertificate => format!("sslrootcert {path}: no certificate in it"),
        crate::tls_roots::RootsFault::BadCertificate(e) => format!("sslrootcert {path}: {e}"),
    })
}

/// tokio-postgres's TLS hook over tokio-rustls.
#[derive(Clone)]
pub struct RustlsConnect {
    config: Arc<rustls::ClientConfig>,
    named: Named,
}

impl RustlsConnect {
    /// What to do about a connection that failed, when it failed on TLS: the refusal of a server
    /// that offers none, or of a certificate. None for any other failure. A certificate's refusal
    /// names the kind of fault in the host's own words: the library's text of it can carry text
    /// the server chose (the names its certificate lists), so that text goes to the debug log only.
    pub fn refusal_of(&self, error: &tokio_postgres::Error) -> Option<String> {
        // tokio-postgres says "no TLS here" only as the text of a boxed string: its error's kind is
        // private and the source has no type to match. Its wording changing fails the test
        // `a_server_that_offers_no_tls_is_sent_nothing_after_the_request_unless_the_address_says_disable`.
        if std::error::Error::source(error).is_some_and(|cause| cause.to_string().contains("does not support TLS")) {
            return Some(
                "postgres: the server does not offer TLS. From 0.18.0 an address without sslmode=disable requires TLS, and nothing is sent to a server that does not offer it. Turn TLS on at the database, or add ?sslmode=disable to the address."
                    .to_string(),
            );
        }
        let fault = certificate_fault(error)?;
        crate::log::debug(|| format!("postgres: the server's certificate was refused: {fault}"));
        let lead = match self.named {
            Named::Require | Named::VerifyCa => "From 0.18.0 sslmode=require and sslmode=verify-ca check the certificate's chain and host name, as sslmode=verify-full does.",
            Named::Unnamed | Named::Prefer | Named::VerifyFull => "The address's sslmode checks the certificate's chain and host name.",
            Named::Disable => return None,
        };
        Some(format!(
            "postgres: the server's certificate was refused: {}. {lead} For a certificate from a private authority, name the authority's PEM file with sslrootcert=/path/to/ca.pem in the address; connect by a host name the certificate lists.",
            fault_kind(fault)
        ))
    }
}

/// The certificate fault rustls refused the handshake for, found down the connection error's
/// sources: tokio-rustls hands it up inside an `io::Error`, whose own `source` skips it.
fn certificate_fault(error: &tokio_postgres::Error) -> Option<&rustls::CertificateError> {
    let mut source = std::error::Error::source(error);
    while let Some(cause) = source {
        let inner = cause.downcast_ref::<io::Error>().and_then(io::Error::get_ref).map_or(cause, |inner| inner as &(dyn std::error::Error + 'static));
        if let Some(rustls::Error::InvalidCertificate(fault)) = inner.downcast_ref::<rustls::Error>() {
            return Some(fault);
        }
        source = cause.source();
    }
    None
}

/// The kind of a certificate fault, in words of the host's own.
fn fault_kind(fault: &rustls::CertificateError) -> &'static str {
    use rustls::CertificateError as Fault;
    match fault {
        Fault::NotValidForName | Fault::NotValidForNameContext { .. } => "the certificate is for another name",
        Fault::UnknownIssuer => "the certificate's authority is not known",
        Fault::Expired | Fault::ExpiredContext { .. } | Fault::NotValidYet | Fault::NotValidYetContext { .. } => "the certificate has expired or is not yet valid",
        // rustls marks the enum non exhaustive: a fault it adds later has to land somewhere.
        _ => "the certificate has another fault",
    }
}

impl<S> MakeTlsConnect<S> for RustlsConnect
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    type Stream = RustlsStream<S>;
    type TlsConnect = RustlsConnectOne;
    type Error = io::Error;

    fn make_tls_connect(&mut self, domain: &str) -> io::Result<RustlsConnectOne> {
        let name = ServerName::try_from(domain.to_string()).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
        Ok(RustlsConnectOne { connector: tokio_rustls::TlsConnector::from(self.config.clone()), name })
    }
}

pub struct RustlsConnectOne {
    connector: tokio_rustls::TlsConnector,
    name: ServerName<'static>,
}

impl<S> TlsConnect<S> for RustlsConnectOne
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    type Stream = RustlsStream<S>;
    type Error = io::Error;
    type Future = Pin<Box<dyn Future<Output = io::Result<RustlsStream<S>>> + Send>>;

    fn connect(self, stream: S) -> Self::Future {
        Box::pin(async move { self.connector.connect(self.name, stream).await.map(RustlsStream) })
    }
}

pub struct RustlsStream<S>(tokio_rustls::client::TlsStream<S>);

impl<S: AsyncRead + AsyncWrite + Unpin> tokio_postgres::tls::TlsStream for RustlsStream<S> {
    fn channel_binding(&self) -> ChannelBinding {
        ChannelBinding::none()
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> AsyncRead for RustlsStream<S> {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_read(cx, buf)
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> AsyncWrite for RustlsStream<S> {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.0).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::path::PathBuf;

    use super::*;
    use crate::pg_store::connect_client;

    const SSL_REQUEST: [u8; 8] = [0, 0, 0, 8, 4, 0xd2, 0x16, 0x2f];
    /// AuthenticationOk, then ReadyForQuery: all a client waits for before it is connected.
    const READY: [u8; 15] = [b'R', 0, 0, 0, 8, 0, 0, 0, 0, b'Z', 0, 0, 0, 5, b'I'];

    fn fixture(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../module-component/tests/fixture/tls").join(name)
    }

    /// The rows the Postgres limiter module reads too (role-modules/limiter-postgres, settings.rs).
    #[test]
    fn every_address_form_gives_the_mode_or_the_refusal_the_shared_table_names() {
        let table: serde_json::Value = serde_json::from_str(include_str!("../testdata/postgres_sslmode_cases.json")).unwrap();
        let base = table["base"].as_str().unwrap();
        let cases = table["cases"].as_array().unwrap();
        assert!(cases.len() >= 20);
        for case in cases {
            let (query, want) = (case["query"].as_str().unwrap(), case["result"].as_str().unwrap());
            let got = match config_of(&format!("{base}{query}")) {
                Ok((config, _)) if config.get_ssl_mode() == SslMode::Disable => "plain".to_string(),
                Ok((config, _)) => {
                    assert_eq!(config.get_ssl_mode(), SslMode::Require, "{query}");
                    "tls".to_string()
                }
                Err(message) => {
                    assert!(message.contains("sslmode"), "{query}: {message}");
                    "refused".to_string()
                }
            };
            assert_eq!(got, want, "{query}");
        }
    }

    /// Where the store and the module read an address differently, on purpose: the table's `store` column.
    #[test]
    fn where_the_two_readers_differ_the_store_gives_its_column_of_the_shared_table() {
        let table: serde_json::Value = serde_json::from_str(include_str!("../testdata/postgres_sslmode_cases.json")).unwrap();
        let rows = table["readersDiffer"].as_array().unwrap();
        assert!(rows.len() >= 8);
        for row in rows {
            let url = row["url"].as_str().unwrap().replace("{ca}", &fixture("ca.pem").display().to_string());
            let got = match config_of(&url) {
                Ok((config, _)) if config.get_ssl_mode() == SslMode::Disable => "plain",
                Ok(_) => "tls",
                Err(_) => "refused",
            };
            assert_eq!(got, row["store"].as_str().unwrap(), "{url}");
        }
    }

    #[test]
    fn the_store_keeps_sslrootcert_and_the_other_options_the_module_does_not_read() {
        let ca = fixture("ca.pem");
        let with_root = |mode: &str| config_of(&format!("postgres://u@h:5433/db?{mode}sslrootcert={}&application_name=lf", ca.display()));
        for mode in ["", "sslmode=require&", "sslmode=verify-ca&", "sslmode=verify-full&", "sslmode=prefer&"] {
            let (config, _) = with_root(mode).unwrap();
            assert_eq!((config.get_ssl_mode(), config.get_user(), config.get_dbname(), config.get_application_name()), (SslMode::Require, Some("u"), Some("db"), Some("lf")), "{mode}");
        }
        assert_eq!(with_root("sslmode=disable&").unwrap().0.get_ssl_mode(), SslMode::Disable);
        assert!(with_root("sslmode=allow&").err().unwrap().contains("sslmode=allow"));
        assert!(config_of("postgres://h/db?sslrootcert=/no/such/file.pem").err().unwrap().contains("sslrootcert"));
    }

    fn url_of(port: u16, query: &str) -> String {
        format!("postgres://u:pw@127.0.0.1:{port}/db{query}")
    }

    /// A server that answers the TLS request with "no", then reads what the client sends until it
    /// hangs up: the bytes it was sent after the request.
    fn serve_no_tls(listener: TcpListener) -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
            let mut request = [0u8; 8];
            stream.read_exact(&mut request).unwrap();
            assert_eq!(request, SSL_REQUEST, "the client begins with the TLS request");
            stream.write_all(b"N").unwrap();
            let mut after = Vec::new();
            let _ = stream.read_to_end(&mut after);
            after
        })
    }

    #[test]
    fn a_server_that_offers_no_tls_is_sent_nothing_after_the_request_unless_the_address_says_disable() {
        for query in ["", "?sslmode=prefer", "?sslmode=require", "?sslmode=verify-ca", "?sslmode=verify-full", "?application_name=x"] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let server = serve_no_tls(listener);
            let refused = connect_client(&url_of(port, query)).err().unwrap_or_else(|| panic!("{query}: connected")).to_string();
            assert!(
                refused.contains("From 0.18.0 an address without sslmode=disable requires TLS") && refused.contains("Turn TLS on at the database, or add ?sslmode=disable"),
                "{query}: {refused}"
            );
            assert!(!refused.contains("pw"), "{refused}");
            assert_eq!(server.join().unwrap(), Vec::<u8>::new(), "{query}: bytes sent after the TLS request");
        }
    }

    #[test]
    fn sslmode_disable_sends_the_startup_message_in_plain_text_and_connects() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
            let mut head = [0u8; 8];
            stream.read_exact(&mut head).unwrap();
            let length = u32::from_be_bytes(head[..4].try_into().unwrap()) as usize;
            let mut rest = vec![0u8; length - 8];
            stream.read_exact(&mut rest).unwrap();
            stream.write_all(&READY).unwrap();
            let _ = stream.read(&mut [0u8; 1]);
            (head, rest)
        });
        let client = connect_client(&url_of(port, "?sslmode=disable")).unwrap();
        drop(client);
        let (head, rest) = server.join().unwrap();
        assert_eq!(head[4..], [0, 3, 0, 0], "the first thing sent is the protocol 3.0 startup message, not a TLS request");
        assert!(String::from_utf8_lossy(&rest).contains("user"), "the user name travels in it");
    }

    /// A server with the fixture's certificate (for localhost, 127.0.0.1 and ::1, signed by
    /// ca.pem): the startup message it was sent over TLS, or None when the handshake failed.
    fn serve_tls(listener: TcpListener) -> std::thread::JoinHandle<Option<Vec<u8>>> {
        serve_tls_with(listener, fixture)
    }

    /// `serve_tls` presenting the certificate in the folder `at` names.
    fn serve_tls_with(listener: TcpListener, at: fn(&str) -> PathBuf) -> std::thread::JoinHandle<Option<Vec<u8>>> {
        use base64::Engine as _;
        let der = |name: &str, label: &str| {
            let text = std::fs::read_to_string(at(name)).unwrap();
            let body = text.split(&format!("-----BEGIN {label}-----")).nth(1).unwrap().split("-----END").next().unwrap().split_whitespace().collect::<String>();
            base64::engine::general_purpose::STANDARD.decode(body).unwrap()
        };
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![rustls::pki_types::CertificateDer::from(der("server.pem", "CERTIFICATE"))],
                rustls::pki_types::PrivatePkcs8KeyDer::from(der("server.key", "PRIVATE KEY")).into(),
            )
            .unwrap();
        std::thread::spawn(move || {
            let (mut tcp, _): (TcpStream, _) = listener.accept().unwrap();
            tcp.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
            let mut request = [0u8; 8];
            tcp.read_exact(&mut request).unwrap();
            assert_eq!(request, SSL_REQUEST);
            tcp.write_all(b"S").unwrap();
            let mut tls = rustls::StreamOwned::new(rustls::ServerConnection::new(Arc::new(config)).unwrap(), tcp);
            let mut startup = [0u8; 512];
            let read = tls.read(&mut startup).ok().filter(|n| *n > 0)?;
            tls.write_all(&READY).ok()?;
            tls.flush().ok()?;
            let _ = tls.read(&mut [0u8; 1]);
            Some(startup[..read].to_vec())
        })
    }

    /// The address of the TLS server at `port`, reached by the numeric address but named `host`.
    fn tls_url(host: &str, port: u16, query: &str) -> String {
        let joined = if query.is_empty() { "?" } else { "&" };
        format!("postgres://u:pw@{host}:{port}/db{query}{joined}hostaddr=127.0.0.1")
    }

    #[test]
    fn against_a_tls_server_a_certificate_that_verifies_connects_under_every_mode_but_disable() {
        let root = format!("sslrootcert={}", fixture("ca.pem").display());
        for mode in ["", "sslmode=prefer&", "sslmode=require&", "sslmode=verify-ca&", "sslmode=verify-full&"] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let server = serve_tls(listener);
            let query = format!("?{mode}{root}");
            connect_client(&tls_url("localhost", port, &query)).unwrap_or_else(|e| panic!("{mode}: {e}"));
            assert!(server.join().unwrap().is_some_and(|startup| startup.len() > 8), "{mode}: the startup message arrived over TLS");
        }
    }

    #[test]
    fn a_certificate_whose_name_does_not_match_is_refused_under_every_mode_and_the_startup_message_is_not_sent() {
        let root = format!("sslrootcert={}", fixture("ca.pem").display());
        for (mode, lead) in [
            ("", "The address's sslmode checks"),
            ("sslmode=prefer&", "The address's sslmode checks"),
            ("sslmode=require&", "From 0.18.0 sslmode=require and sslmode=verify-ca check the certificate's chain and host name"),
            ("sslmode=verify-ca&", "From 0.18.0 sslmode=require and sslmode=verify-ca check the certificate's chain and host name"),
            ("sslmode=verify-full&", "The address's sslmode checks"),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let server = serve_tls(listener);
            let query = format!("?{mode}{root}");
            let refused = connect_client(&tls_url("other.example", port, &query)).err().unwrap_or_else(|| panic!("{mode}: connected")).to_string();
            assert!(refused.contains("the server's certificate was refused") && refused.contains(lead) && refused.contains("sslrootcert="), "{mode}: {refused}");
            assert_eq!(server.join().unwrap(), None, "{mode}: nothing was sent over the connection");
        }
    }

    /// testdata/tls_marker: a certificate whose only name is the marker, signed by its own ca.pem.
    fn marker_fixture(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/tls_marker").join(name)
    }

    const MARKER: &str = "marker-q7v2-chosen-by-the-server";

    /// The names a certificate lists are the server's to choose: a refusal names the kind of
    /// fault in the host's own words and never repeats them.
    #[test]
    fn a_refused_certificates_names_are_not_in_the_refusal_which_says_it_is_for_another_name() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = serve_tls_with(listener, marker_fixture);
        let query = format!("?sslmode=verify-full&sslrootcert={}", marker_fixture("ca.pem").display());
        let refused = connect_client(&tls_url("localhost", port, &query)).err().expect("connected").to_string();
        assert_eq!(
            refused,
            "postgres: the server's certificate was refused: the certificate is for another name. The address's sslmode checks the certificate's chain and host name. For a certificate from a private authority, name the authority's PEM file with sslrootcert=/path/to/ca.pem in the address; connect by a host name the certificate lists."
        );
        assert!(!refused.contains(MARKER));
        assert_eq!(server.join().unwrap(), None);
    }

    #[test]
    fn a_certificate_from_an_authority_the_web_does_not_know_is_refused_unless_sslrootcert_names_it() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = serve_tls(listener);
        let refused = connect_client(&tls_url("localhost", port, "?sslmode=require")).err().expect("connected").to_string();
        assert!(refused.contains("From 0.18.0") && refused.contains("the certificate's authority is not known") && refused.contains("sslrootcert="), "{refused}");
        assert_eq!(server.join().unwrap(), None);
    }

    /// Against a real Postgres started with TLS (`ssl=on`) whose certificate is for `localhost`
    /// alone, signed by the authority in the PEM file named: `LF_TEST_POSTGRES_TLS` is
    /// `port:user:password:/path/ca.pem`. Without it the test says so and passes.
    #[test]
    fn against_a_real_postgres_with_tls_the_rows_of_the_table_hold() {
        let Some(given) = std::env::var("LF_TEST_POSTGRES_TLS").ok().filter(|given| !given.is_empty()) else {
            println!("skipped: LF_TEST_POSTGRES_TLS is not set (port:user:password:/path/ca.pem of a throwaway Postgres with ssl=on)");
            return;
        };
        let parts: Vec<&str> = given.splitn(4, ':').collect();
        let [port, user, password, ca] = parts[..] else { panic!("LF_TEST_POSTGRES_TLS is port:user:password:/path/ca.pem") };
        let at = |host: &str, query: &str| format!("postgres://{user}:{password}@{host}:{port}/postgres{query}");
        let connects = |url: String| connect_client(&url).map(|_| ()).map_err(|e| e.to_string());
        for mode in ["", "sslmode=prefer&", "sslmode=require&", "sslmode=verify-ca&", "sslmode=verify-full&"] {
            connects(at("localhost", &format!("?{mode}sslrootcert={ca}"))).unwrap_or_else(|e| panic!("{mode}: {e}"));
            let refused = connects(at("127.0.0.1", &format!("?{mode}sslrootcert={ca}"))).unwrap_err();
            assert!(refused.contains("the certificate is for another name") && refused.contains("sslrootcert="), "{mode}: {refused}");
            let unknown_authority = connects(at("localhost", &format!("?{}", mode.trim_end_matches('&')))).unwrap_err();
            assert!(unknown_authority.contains("the certificate's authority is not known"), "{mode}: {unknown_authority}");
        }
        connects(at("localhost", "?sslmode=disable")).expect("plain text, because the address says disable");
    }
}
