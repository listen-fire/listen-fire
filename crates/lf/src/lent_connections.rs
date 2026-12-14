//! What a module that fills a role is lent of `lf:module/net`: the addresses its operator gave in
//! its settings, and the certificate authorities its TLS sessions are checked against.
//!
//! An address comes only from a setting the module's manifest answer marks as one (`address`), read
//! as a URL: its host and its port, or the declared default port when it names none. The user,
//! password, path and query are not read. A host is kept as text and compared as text when the
//! module connects (module_component::net); nothing is looked up here. A setting's value never
//! reaches a message: a refusal names the setting.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use module_component::{Address, Connecting, Connects};

use crate::core::Setting;
use crate::installed::{escaped, shown, Refusal};
use crate::secrets::TLS_ROOTS_FIELD;

/// One module's settings, as the command was given them.
pub struct Lending<'a> {
    /// The module's written form (`limiter=@lf/postgres`).
    pub written: &'a str,
    pub declared: &'a [Setting],
    /// Every field of its entry, `lf_tls_roots` among them.
    pub settings: &'a BTreeMap<String, String>,
    /// Where a relative `lf_tls_roots` is read from.
    pub project_root: &'a Path,
}

pub fn connecting(lending: Lending<'_>) -> Result<Connecting, Refusal> {
    let addresses = addresses(&lending)?;
    // rustls refuses only a store with no root, which `roots` never gives (the web's are bundled, and a
    // file that holds no certificate is refused there); were it to, it reads as that refusal.
    let config = crate::tls_roots::verifying(roots(&lending)?).map_err(|_| roots_refused(&lending, "holds no certificate".to_owned()))?;
    Ok(Connecting::To(Connects::new(addresses, Arc::new(config))))
}

/// The address each address setting gives; a setting left empty gives none.
fn addresses(lending: &Lending<'_>) -> Result<Vec<Address>, Refusal> {
    let mut addresses = Vec::new();
    for setting in lending.declared {
        let Some(of) = &setting.address else { continue };
        let Some(value) = lending.settings.get(setting.name.as_ref()).filter(|value| !value.is_empty()) else { continue };
        let invalid = |why: &str| Refusal {
            code: "ADDRESS_SETTING_INVALID",
            message: format!("{}: the setting \"{}\" gives the address it connects to, but {why}. The value is not shown.", lending.written, shown(&setting.name)),
        };
        let not_a_host = || invalid("its value is not a URL with a host (scheme://host[:port]/…)");
        // The parser's own error may quote the value, so it is dropped.
        let url = url::Url::parse(value).map_err(|_| not_a_host())?;
        let host = match url.host() {
            Some(url::Host::Domain(name)) if !name.is_empty() => name.to_owned(),
            Some(url::Host::Ipv4(ip)) => ip.to_string(),
            // Without the brackets a URL writes it in.
            Some(url::Host::Ipv6(ip)) => ip.to_string(),
            Some(url::Host::Domain(_)) | None => return Err(not_a_host()),
        };
        // The reader drops a port equal to a scheme's own (https and 443), so with such a scheme the
        // port written cannot be told from none; a scheme that takes no port (file) cannot carry one.
        let mut bare = url.clone();
        if bare.set_port(None).is_err() || bare.port_or_known_default().is_some() {
            return Err(invalid("its scheme has a port of its own, which the address would not keep as written: write it as tcp://host:port, or in the module's own scheme"));
        }
        addresses.push(Address { host, port: url.port().unwrap_or(of.default_port) });
    }
    Ok(addresses)
}

/// The operator's own certificate authorities when `lf_tls_roots` names a file, else the web's.
fn roots(lending: &Lending<'_>) -> Result<rustls::RootCertStore, Refusal> {
    let Some(named) = lending.settings.get(TLS_ROOTS_FIELD).filter(|named| !named.is_empty()) else {
        return Ok(crate::tls_roots::web_roots());
    };
    let refused = |why: String| roots_refused(lending, why);
    crate::tls_roots::roots_from_pem(&lending.project_root.join(named)).map_err(|fault| match fault {
        crate::tls_roots::RootsFault::Unreadable(e) => refused(format!("cannot be read: {e}")),
        crate::tls_roots::RootsFault::NoCertificate => refused("holds no certificate".to_owned()),
        crate::tls_roots::RootsFault::BadCertificate(e) => refused(format!("holds a certificate that cannot be read: {e}")),
    })
}

fn roots_refused(lending: &Lending<'_>, why: String) -> Refusal {
    let named = lending.settings.get(TLS_ROOTS_FIELD).map(String::as_str).unwrap_or_default();
    Refusal { code: "TLS_ROOTS_INVALID", message: format!("{}: lf_tls_roots names {}, which {why}", lending.written, escaped(named)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::AddressOf;
    use std::borrow::Cow;

    fn declared() -> Vec<Setting> {
        vec![
            Setting { name: Cow::Borrowed("url"), label: Cow::Borrowed(""), secret: true, optional: false, address: Some(AddressOf { default_port: 5432 }) },
            Setting { name: Cow::Borrowed("schema"), label: Cow::Borrowed(""), secret: false, optional: true, address: None },
        ]
    }

    fn settings(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn lent(pairs: &[(&str, &str)]) -> Result<Connecting, Refusal> {
        let declared = declared();
        let settings = settings(pairs);
        connecting(Lending { written: "limiter=@lf/postgres", declared: &declared, settings: &settings, project_root: Path::new("/") })
    }

    fn addresses_of(connecting: &Connecting) -> Vec<Address> {
        match connecting {
            Connecting::To(connects) => connects.addresses.clone(),
            Connecting::Refused(why) => panic!("refused: {why}"),
        }
    }

    fn address(host: &str, port: u16) -> Address {
        Address { host: host.to_owned(), port }
    }

    fn ca() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../module-component/tests/fixture/tls/ca.pem")
    }

    #[test]
    fn an_address_is_the_urls_host_as_written_and_the_declared_port_when_it_names_none() {
        let url = "postgres://u:p@DB.example.com/db?sslmode=require";
        assert_eq!(addresses_of(&lent(&[("url", url), ("schema", "s")]).unwrap()), vec![address("DB.example.com", 5432)]);
        assert_eq!(addresses_of(&lent(&[("url", "postgres://u:p@[::1]:6543/db")]).unwrap()), vec![address("::1", 6543)]);
        assert_eq!(addresses_of(&lent(&[("url", "tcp://127.0.0.1:9")]).unwrap()), vec![address("127.0.0.1", 9)]);
        assert_eq!(addresses_of(&lent(&[("url", "postgres://localhost/db")]).unwrap()), vec![address("localhost", 5432)]);
    }

    #[test]
    fn a_setting_that_is_not_an_address_is_refused_by_its_name_without_its_value() {
        for value in ["not a url", "postgres://u:secret-word@/db?host=/var/run/postgresql", "127.0.0.1:5432", "mailto:secret-word@example.com"] {
            let refused = lent(&[("url", value)]).unwrap_err();
            assert_eq!(refused.code, "ADDRESS_SETTING_INVALID", "{value}");
            assert_eq!(
                refused.message,
                "limiter=@lf/postgres: the setting \"url\" gives the address it connects to, but its value is not a URL with a host (scheme://host[:port]/…). The value is not shown."
            );
            assert!(!refused.message.contains("secret-word") && !refused.message.contains("not a url"), "{}", refused.message);
        }
    }

    #[test]
    fn a_url_whose_scheme_has_a_port_of_its_own_is_refused_because_its_reader_drops_that_port() {
        for value in ["https://u:secret-word@h:443/db", "http://h:80", "ftp://h:21", "file://h/x"] {
            let refused = lent(&[("url", value)]).unwrap_err();
            assert_eq!(refused.code, "ADDRESS_SETTING_INVALID", "{value}");
            assert_eq!(
                refused.message,
                "limiter=@lf/postgres: the setting \"url\" gives the address it connects to, but its scheme has a port of its own, which the address would not keep as written: write it as tcp://host:port, or in the module's own scheme. The value is not shown."
            );
            assert!(!refused.message.contains("secret-word") && !refused.message.contains("h:"), "{}", refused.message);
        }
        assert_eq!(addresses_of(&lent(&[("url", "postgres://h:5432")]).unwrap()), vec![address("h", 5432)]);
        assert_eq!(addresses_of(&lent(&[("url", "postgres://h")]).unwrap()), vec![address("h", 5432)]);
        assert_eq!(addresses_of(&lent(&[("url", "tcp://h:9")]).unwrap()), vec![address("h", 9)]);
    }

    #[test]
    fn an_address_setting_left_empty_or_absent_lends_no_address() {
        assert_eq!(addresses_of(&lent(&[("url", "postgres://filled.example.com/db")]).unwrap()), vec![address("filled.example.com", 5432)], "filled in, it lends one");
        assert_eq!(addresses_of(&lent(&[("url", "")]).unwrap()), Vec::new());
        assert_eq!(addresses_of(&lent(&[]).unwrap()), Vec::new());
        assert_eq!(addresses_of(&lent(&[("schema", "postgres://other.example.com/db")]).unwrap()), Vec::new(), "only a setting declared as an address gives one");
    }

    #[test]
    fn the_operators_roots_replace_the_webs_and_a_file_that_gives_none_is_refused() {
        let declared = declared();
        let roots_of = |named: &str| {
            let settings = settings(&[(TLS_ROOTS_FIELD, named)]);
            roots(&Lending { written: "limiter=@lf/postgres", declared: &declared, settings: &settings, project_root: Path::new("/") })
        };
        assert_eq!(roots_of(&ca().display().to_string()).unwrap().len(), 1);
        assert_eq!(roots_of("").unwrap().len(), webpki_roots::TLS_SERVER_ROOTS.len(), "empty: the web's");
        let settings = settings(&[]);
        let web = roots(&Lending { written: "limiter=@lf/postgres", declared: &declared, settings: &settings, project_root: Path::new("/") }).unwrap();
        assert_eq!(web.len(), webpki_roots::TLS_SERVER_ROOTS.len(), "absent: the web's");
        assert!(matches!(lent(&[(TLS_ROOTS_FIELD, &ca().display().to_string())]).unwrap(), Connecting::To(_)));

        let missing = roots_of("/no/such/roots.pem").unwrap_err();
        assert_eq!(missing.code, "TLS_ROOTS_INVALID");
        assert!(missing.message.starts_with("limiter=@lf/postgres: lf_tls_roots names /no/such/roots.pem, which cannot be read: "), "{}", missing.message);

        let empty = std::env::temp_dir().join(format!("lf-no-certificate-{}.pem", uuid::Uuid::new_v4()));
        std::fs::write(&empty, "-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n").unwrap();
        let none = roots_of(&empty.display().to_string()).unwrap_err();
        assert_eq!(none.message, format!("limiter=@lf/postgres: lf_tls_roots names {}, which holds no certificate", empty.display()));
        std::fs::write(&empty, "-----BEGIN CERTIFICATE-----\n!!!!\n-----END CERTIFICATE-----\n").unwrap();
        let bad = roots_of(&empty.display().to_string()).unwrap_err();
        assert!(bad.message.contains("which holds a certificate that cannot be read: "), "{}", bad.message);
        std::fs::remove_file(empty).ok();
    }

    #[test]
    fn a_relative_roots_file_is_read_from_the_project_folder() {
        let declared = declared();
        let folder = ca().parent().unwrap().to_path_buf();
        let settings = settings(&[(TLS_ROOTS_FIELD, "ca.pem")]);
        let read = roots(&Lending { written: "limiter=@lf/postgres", declared: &declared, settings: &settings, project_root: &folder }).unwrap();
        assert_eq!(read.len(), 1);
    }
}
