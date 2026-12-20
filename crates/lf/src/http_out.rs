//! One HTTP request out, over plain HTTP or HTTPS: what the host sends a
//! provider's token endpoint (a refresh, a code exchange). TLS is rustls on
//! the bundled web root set, so the binary needs no system library.

#[cfg(any(feature = "oauth", feature = "kit", feature = "registry"))]
mod request {
    use super::tls_connector;
    use bytes::Bytes;
    use http_body_util::{BodyExt, Full};
    use hyper::Request;
    use hyper_util::rt::TokioIo;
    use tokio::net::TcpStream;

    pub struct Outgoing<'a> {
        pub method: &'a str,
        pub url: &'a str,
        pub headers: &'a [(String, String)],
        pub body: Vec<u8>,
        /// The longest answer body taken; a longer one is an error, never kept whole in memory.
        pub most_answer_bytes: usize,
    }

    /// What a token endpoint answers is small; this only stops a runaway one.
    #[cfg(feature = "oauth")]
    const MOST_TOKEN_ANSWER_BYTES: usize = 1 << 20;

    pub struct Answer {
        pub status: u16,
        pub headers: Vec<(String, String)>,
        pub body: Vec<u8>,
    }

    /// POST `body` to a token address with `headers`; the answer whatever its status, within the
    /// operator's `LF_TOKEN_CALL_TIMEOUT_MS`.
    #[cfg(feature = "oauth")]
    pub async fn post(url: &str, headers: &[(String, String)], body: String) -> Result<Answer, String> {
        post_within(url, headers, body, std::time::Duration::from_millis(crate::token_settings::settings().call_timeout_ms)).await
    }

    /// `post`, with one total time for the connection, TLS, the headers and the body: a token
    /// address that trickles its answer in is cut at `within`. Every token call names listen-fire
    /// and its release, and nothing about the tenant.
    #[cfg(feature = "oauth")]
    pub async fn post_within(url: &str, headers: &[(String, String)], body: String, within: std::time::Duration) -> Result<Answer, String> {
        let mut headers = headers.to_vec();
        headers.push(("user-agent".to_string(), format!("listen-fire/{}", env!("CARGO_PKG_VERSION"))));
        let outgoing = Outgoing { method: "POST", url, headers: &headers, body: body.into_bytes(), most_answer_bytes: MOST_TOKEN_ANSWER_BYTES };
        // A token address may carry a query, which names a secret in some vendors' setups: a failure names the rest.
        let shown = url.split(['?', '#']).next().unwrap_or(url);
        match tokio::time::timeout(within, sent_as_host(outgoing, None)).await {
            Ok(Ok(answered)) => Ok(answered),
            Ok(Err(Failure::TooLong { .. })) => Err(format!("{shown}: the answer was longer than {} MiB", MOST_TOKEN_ANSWER_BYTES >> 20)),
            Ok(Err(Failure::Failed(why))) => Err(format!("{shown}: {why}")),
            Err(_) => Err(format!("{shown}: no whole answer within {} ms ({})", within.as_millis(), crate::token_settings::CALL_TIMEOUT_ENV)),
        }
    }

    /// Why a request got no answer to hand back.
    pub enum Failure {
        /// The answer's body was longer than `most_answer_bytes`; `status` is what the answer said.
        TooLong { status: u16 },
        /// No answer: the address, the connection, TLS or HTTP failed.
        Failed(String),
    }

    /// One request out; the answer whatever its status. No redirect is followed.
    pub async fn send(outgoing: Outgoing<'_>) -> Result<Answer, String> {
        send_as_host(outgoing, None).await
    }

    /// `send`, with the `Host` header the caller names instead of the one derived from the url. Still exactly one `Host` goes out.
    pub async fn send_as_host(outgoing: Outgoing<'_>, host: Option<&str>) -> Result<Answer, String> {
        let url = outgoing.url;
        let most = outgoing.most_answer_bytes;
        sent_as_host(outgoing, host).await.map_err(|failure| match failure {
            Failure::TooLong { .. } => format!("{url}: the answer was longer than {} MiB", most >> 20),
            Failure::Failed(why) => format!("{url}: {why}"),
        })
    }

    /// `send`, telling an answer that was too long apart from no answer at all.
    pub async fn sent(outgoing: Outgoing<'_>) -> Result<Answer, Failure> {
        sent_as_host(outgoing, None).await
    }

    async fn sent_as_host(outgoing: Outgoing<'_>, host_header: Option<&str>) -> Result<Answer, Failure> {
        let Outgoing { method, url, headers, body, most_answer_bytes } = outgoing;
        let failed = |why: String| Failure::Failed(why);
        let target = url::Url::parse(url).map_err(|e| failed(e.to_string()))?;
        let host = target.host_str().ok_or_else(|| failed("no host".to_string()))?.trim_start_matches('[').trim_end_matches(']').to_string();
        let port = target.port_or_known_default().ok_or_else(|| failed("no port".to_string()))?;
        let path = match target.query() {
            Some(query) => format!("{}?{query}", target.path()),
            None => target.path().to_string(),
        };
        let authority = match target.port() {
            Some(port) => format!("{}:{port}", target.host_str().unwrap_or_default()),
            None => target.host_str().unwrap_or_default().to_string(),
        };
        let mut request = Request::builder().method(method).uri(path).header("host", host_header.unwrap_or(&authority));
        for (name, value) in headers {
            request = request.header(name.as_str(), value.as_str());
        }
        let request = request.body(Full::new(Bytes::from(body))).map_err(|e| failed(e.to_string()))?;
        let stream = TcpStream::connect((host.as_str(), port)).await.map_err(|e| failed(e.to_string()))?;
        match target.scheme() {
            "http" => exchange(stream, request, most_answer_bytes).await,
            "https" => {
                let name = rustls::pki_types::ServerName::try_from(host.clone()).map_err(|e| failed(e.to_string()))?;
                let tls = tls_connector().connect(name, stream).await.map_err(|e| failed(e.to_string()))?;
                exchange(tls, request, most_answer_bytes).await
            }
            other => Err(failed(format!("{other} is not http(s)"))),
        }
    }

    async fn exchange<S>(stream: S, request: Request<Full<Bytes>>, most_answer_bytes: usize) -> Result<Answer, Failure>
    where
        S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
    {
        let failed = |why: String| Failure::Failed(why);
        let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream)).await.map_err(|e| failed(e.to_string()))?;
        tokio::spawn(async move {
            let _ = connection.await;
        });
        let response = sender.send_request(request).await.map_err(|e| failed(e.to_string()))?;
        let status = response.status().as_u16();
        let headers = response.headers().iter().map(|(name, value)| (name.as_str().to_string(), String::from_utf8_lossy(value.as_bytes()).into_owned())).collect();
        let body = http_body_util::Limited::new(response.into_body(), most_answer_bytes)
            .collect()
            .await
            .map_err(|e| if e.is::<http_body_util::LengthLimitError>() { Failure::TooLong { status } } else { failed(e.to_string()) })?
            .to_bytes()
            .to_vec();
        Ok(Answer { status, headers, body })
    }
}

#[cfg(feature = "oauth")]
pub use request::{post, post_within};
#[cfg(any(feature = "kit", feature = "registry"))]
pub use request::{send, send_as_host, Answer, Outgoing};
#[cfg(any(feature = "kit", feature = "registry"))]
pub use request::{sent, Failure};

/// The TLS client every HTTPS call out uses (a token endpoint, a remote module).
#[cfg(feature = "tls")]
pub fn tls_connector() -> tokio_rustls::TlsConnector {
    static CONFIG: std::sync::OnceLock<std::sync::Arc<rustls::ClientConfig>> = std::sync::OnceLock::new();
    let config = CONFIG.get_or_init(|| {
        let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
        let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
        let config = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("rustls supports its default protocol versions")
            .with_root_certificates(roots)
            .with_no_client_auth();
        std::sync::Arc::new(config)
    });
    tokio_rustls::TlsConnector::from(config.clone())
}

// ── Encodings the token calls use ───────────────────────────────────────────

#[cfg(feature = "oauth")]
/// `application/x-www-form-urlencoded`, as `URLSearchParams` writes it.
pub fn form(pairs: &[(&str, &str)]) -> String {
    url::form_urlencoded::Serializer::new(String::new()).extend_pairs(pairs).finish()
}

/// `encodeURIComponent`.
pub fn encode_uri_component(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        let keep = byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte);
        if keep {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

const STANDARD: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Base64, padded (`Buffer.toString('base64')`).
pub fn base64(bytes: &[u8]) -> String {
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16) | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8) | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(STANDARD[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(feature = "oauth")]
/// Base64url, unpadded (`Buffer.toString('base64url')`).
pub fn base64url(bytes: &[u8]) -> String {
    base64(bytes).trim_end_matches('=').replace('+', "-").replace('/', "_")
}

/// `n` random bytes from the operating system.
pub fn random_bytes(n: usize) -> Result<Vec<u8>, String> {
    let mut bytes = vec![0u8; n];
    getrandom::fill(&mut bytes).map_err(|e| format!("no random bytes from the operating system: {e}"))?;
    Ok(bytes)
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(all(test, feature = "oauth"))]
mod tests {
    use super::*;

    #[test]
    fn encodings_match_node() {
        assert_eq!(base64(b"cid:csecret"), "Y2lkOmNzZWNyZXQ=");
        assert_eq!(base64(b"ab"), "YWI=");
        assert_eq!(base64url(&[0xfb, 0xff]), "-_8");
        assert_eq!(encode_uri_component("a b/c:d"), "a%20b%2Fc%3Ad");
        assert_eq!(form(&[("grant_type", "refresh_token"), ("scope", "a b"), ("x", "é")]), "grant_type=refresh_token&scope=a+b&x=%C3%A9");
    }
}
