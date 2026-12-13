//! The lent connection: `lf:module/net`, a byte connection to an address the
//! operator gave in the module's settings. Only a module that fills a role is
//! lent connections, and every loader says what it lends.
//!
//! This release links the interface so a module that imports it loads, and
//! answers every function with why no connection is opened.

use std::sync::Arc;

use wasmtime::component::{Accessor, Linker, Resource, ResourceType};

use super::Guest;

pub(crate) const NET: &str = "lf:module/net@0.1.0";

const OPENS_NONE_YET: &str = "this release of the module runtime opens no connections yet";

/// What a module's instances are lent of the network beyond `wasi:http`.
#[derive(Debug, Clone)]
pub enum Connecting {
    /// No connection: every function answers this text.
    Refused(String),
    To(Connects),
}

/// The addresses a module may connect to, and how its TLS sessions check a
/// server's certificate.
#[derive(Debug, Clone)]
pub struct Connects {
    pub addresses: Vec<Address>,
    pub tls: Arc<tokio_rustls::rustls::ClientConfig>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address {
    pub host: String,
    pub port: u16,
}

impl Connecting {
    fn refusal(&self) -> String {
        match self {
            Connecting::Refused(why) => why.clone(),
            Connecting::To(_) => OPENS_NONE_YET.to_owned(),
        }
    }
}

/// Text a module chose, fit for a message: control and invisible formatting
/// characters as `\u{…}`, cut at 120 characters with `…`.
pub fn shown(text: &str) -> String {
    const MOST: usize = 120;
    let mut rest = text.chars();
    let mut out = String::new();
    for c in rest.by_ref().take(MOST) {
        if c.is_control()
            || matches!(c, '\u{061C}' | '\u{200B}'..='\u{200F}' | '\u{2028}' | '\u{2029}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}')
        {
            out.push_str(&format!("\\u{{{:x}}}", u32::from(c)));
        } else {
            out.push(c);
        }
    }
    if rest.next().is_some() {
        out.push('…');
    }
    out
}

/// The host's side of the `connection` resource.
pub(crate) struct Connection;

type Answer<T> = wasmtime::Result<(Result<T, String>,)>;

fn refusal(accessor: &Accessor<Guest>) -> String {
    accessor.with(|mut access| access.get().connecting.refusal())
}

/// Links `net`; a component that does not import it is unaffected.
pub(crate) fn link(linker: &mut Linker<Guest>) -> wasmtime::Result<()> {
    let mut net = linker.instance(NET)?;
    net.resource("connection", ResourceType::host::<Connection>(), |_, _| Ok(()))?;
    net.func_wrap_concurrent("connect", |accessor: &Accessor<Guest>, (_host, _port): (String, u16)| {
        Box::pin(async move { Answer::<Resource<Connection>>::Ok((Err(refusal(accessor)),)) })
    })?;
    net.func_wrap_concurrent("[method]connection.write", |accessor: &Accessor<Guest>, (_this, _bytes): (Resource<Connection>, Vec<u8>)| {
        Box::pin(async move { Answer::<()>::Ok((Err(refusal(accessor)),)) })
    })?;
    net.func_wrap_concurrent("[method]connection.read", |accessor: &Accessor<Guest>, (_this, _max): (Resource<Connection>, u32)| {
        Box::pin(async move { Answer::<Vec<u8>>::Ok((Err(refusal(accessor)),)) })
    })?;
    net.func_wrap_concurrent("[method]connection.start-tls", |accessor: &Accessor<Guest>, (_this, _server_name): (Resource<Connection>, String)| {
        Box::pin(async move { Answer::<()>::Ok((Err(refusal(accessor)),)) })
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::shown;

    #[test]
    fn shown_escapes_control_and_invisible_characters_and_cuts_at_120() {
        assert_eq!(shown("db.example.com\n\u{1b}[2K\u{202e}"), "db.example.com\\u{a}\\u{1b}[2K\\u{202e}");
        assert_eq!(shown(&"x".repeat(500)), format!("{}…", "x".repeat(120)));
        assert_eq!(shown(&"y".repeat(120)), "y".repeat(120));
    }
}
