//! Certificate authorities read from a PEM file the operator names: the Postgres store's
//! `sslrootcert` (crate::pg_tls), and a role module's `lf_tls_roots` (crate::lent_connections).

use rustls::RootCertStore;
use rustls::pki_types::CertificateDer;

/// Why a PEM file gave no trust anchors.
#[derive(Debug)]
pub enum RootsFault {
    Unreadable(std::io::Error),
    NoCertificate,
    BadCertificate(String),
}

/// Every certificate in the PEM file at `path`, as the trust anchors.
pub fn roots_from_pem(path: &std::path::Path) -> Result<RootCertStore, RootsFault> {
    use base64::Engine as _;
    let text = std::fs::read_to_string(path).map_err(RootsFault::Unreadable)?;
    let mut roots = RootCertStore::empty();
    for block in text.split("-----BEGIN CERTIFICATE-----").skip(1) {
        let body = block.split("-----END CERTIFICATE-----").next().unwrap_or_default();
        let der: String = body.chars().filter(|c| !c.is_whitespace()).collect();
        let der = base64::engine::general_purpose::STANDARD.decode(der).map_err(|e| RootsFault::BadCertificate(e.to_string()))?;
        roots.add(CertificateDer::from(der)).map_err(|e| RootsFault::BadCertificate(e.to_string()))?;
    }
    if roots.is_empty() {
        return Err(RootsFault::NoCertificate);
    }
    Ok(roots)
}

/// The web's certificate authorities, bundled with listen-fire.
pub fn web_roots() -> RootCertStore {
    RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() }
}

/// A TLS client that checks a server's certificate chain and name against `roots`, as the Postgres
/// store's does under `sslmode=verify-full`.
#[cfg(feature = "wasm")]
pub fn verifying(roots: RootCertStore) -> Result<rustls::ClientConfig, String> {
    let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
    let verifier = rustls::client::WebPkiServerVerifier::builder_with_provider(std::sync::Arc::new(roots), provider.clone()).build().map_err(|e| e.to_string())?;
    let builder = rustls::ClientConfig::builder_with_provider(provider).with_safe_default_protocol_versions().map_err(|e| e.to_string())?;
    Ok(builder.with_webpki_verifier(verifier).with_no_client_auth())
}
