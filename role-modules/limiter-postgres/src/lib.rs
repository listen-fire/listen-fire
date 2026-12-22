//! limiter=@lf/postgres: the limiter role kept in Postgres, as a WebAssembly module. It exports
//! `lf:module/limiter@0.1.0` (one slot request in, one answer out: docs/contracts/limiter-slot.md)
//! and speaks Postgres, through tokio-postgres, over byte connections listen-fire lends it to the
//! address its `url` setting gives (`lf:module/net@0.1.0`). Each declared rate is a token bucket
//! kept in the database (limiter.rs), sized as every limiter sizes it (sizing.rs).
//!
//! What the module answers is built to hold no setting's value (the URL, its password, its host,
//! the schema): a refusal of the settings is a fixed text, or names one of five options refused on
//! purpose, or a count; an error from the driver is said by its kind and, for a server's refusal,
//! its SQLSTATE, never by the driver's or the server's own text; and what listen-fire said is kept
//! with the database's host and port taken out (`Refused`, `NetSaid`).

pub mod limiter;
pub mod settings;
pub mod sizing;

mod connection;
mod lent;

#[cfg(target_arch = "wasm32")]
wit_bindgen::generate!({ world: "limiter-component", path: "../../packages/module-kit/wit", generate_all });

#[cfg(target_arch = "wasm32")]
struct Component;
#[cfg(target_arch = "wasm32")]
export!(Component);

#[cfg(target_arch = "wasm32")]
impl exports::lf::module::limiter::Guest for Component {
    async fn handle(envelope: String) -> String {
        answer_text(match Request::of(&envelope) {
            Ok(request) => served::answer(request).await,
            Err(refused) => Err(refused),
        })
    }
}

/// The instance: the connection it is open with, and the methods.
#[cfg(target_arch = "wasm32")]
mod served {
    use std::cell::RefCell;
    use std::rc::Rc;

    use serde_json::Value;

    use crate::connection::Database;
    use crate::limiter::{self, Tables};
    use crate::{InFlight, Method, Refused, Request, bounded, manifest, settings};

    struct Opened {
        database: Database,
        tables: Tables,
    }

    thread_local! {
        static OPEN: RefCell<Option<Rc<Opened>>> = const { RefCell::new(None) };
    }

    pub async fn answer(request: Request) -> Result<Value, Refused> {
        // The manifest waits on nothing, so it is answered beside a call in flight: a session's
        // open reads it while the client's calling thread may be serving a call.
        let method = match Method::of(&request)? {
            Method::Manifest => return Ok(manifest()),
            method => method,
        };
        let _in_flight = InFlight::take()?;
        let bound = settings::database_timeout(&request.opening_settings())?;
        // One bound for every round trip of the request (connect, set up, count): a limiter that cannot
        // count refuses, and never grants on silence.
        bounded(serve(&request, method), timer(bound), bound).await
    }

    async fn serve(request: &Request, method: Method) -> Result<Value, Refused> {
        let opened = opened(request).await?;
        let (database, tables) = (&opened.database, &opened.tables);
        let params = &request.params;
        let text = |key: &str| params.get(key).and_then(Value::as_str).ok_or_else(|| Refused::bad_request(format!("{}: {key} is not a text", request.method)));
        let answer = match method {
            Method::Manifest | Method::Open => Ok(Value::Null),
            Method::Acquire => {
                let request = limiter::acquire_request(&Value::Object(params.clone()))?;
                let acquiring = limiter::Acquiring { request: &request, permit: limiter::new_permit()?, random: crate::sizing::random_unit() };
                database.with(async |db| limiter::acquire(db, tables, &acquiring).await).await
            }
            Method::Release => {
                let permit = text("permit")?;
                database.with(async |db| limiter::release(db, tables, permit).await).await.map(|()| Value::Null)
            }
            Method::Throttle => {
                let (key, for_ms) = limiter::throttle_request(&Value::Object(params.clone()))?;
                database.with(async |db| limiter::throttle(db, tables, &key, for_ms).await).await.map(|()| Value::Null)
            }
        };
        if answer.as_ref().is_err_and(|refused| refused.tables_changed) {
            OPEN.with_borrow_mut(Option::take);
        }
        answer
    }

    /// Ends once `bound` has passed, by the host's monotonic clock.
    async fn timer(bound: std::time::Duration) {
        let nanoseconds = u64::try_from(bound.as_nanos()).unwrap_or(u64::MAX);
        crate::wasi::clocks::monotonic_clock::wait_for(nanoseconds).await;
    }

    /// The instance, open for the settings `request` carries: every method opens when the
    /// instance is not open for them (a fresh instance was never sent `limiter.open`), and opening
    /// sets the schema up. Settings with no `url` use what the instance is open with.
    async fn opened(request: &Request) -> Result<Rc<Opened>, Refused> {
        let open = OPEN.with_borrow(Option::clone);
        let Some(given) = settings::opening(&request.opening_settings())? else {
            return open.ok_or_else(|| Refused { code: "missing_setting", message: "the url setting is not given".into(), retryable: false, tables_changed: false });
        };
        if let Some(open) = open
            && open.database.opening().given == given.given
        {
            return Ok(open);
        }
        // Dropping the instance's last hold on the old opening closes its connection.
        OPEN.with_borrow_mut(Option::take);
        let tables = Tables::of(&given.schema)?;
        let database = Database::new(given);
        // A failed setup is tried again by the next request, not remembered.
        database.with(async |db| limiter::setup(db, &tables).await).await?;
        let opened = Rc::new(Opened { database, tables });
        OPEN.with_borrow_mut(|open| *open = Some(opened.clone()));
        Ok(opened)
    }
}

use std::fmt;
use std::future::Future;

use serde_json::{Map, Value, json};
use tokio_postgres::error::SqlState;

/// The protocol the envelope is (adapter protocol 2): a number in the manifest, and a text in a
/// request's envelope, as every host sends it (`PROTOCOL_VERSION` in engine-contracts and
/// module-wire).
const PROTOCOL_VERSION: u64 = 2;
const ENVELOPE_VERSION: &str = "2";

pub fn manifest() -> Value {
    json!({
        "protocolVersion": PROTOCOL_VERSION,
        "protocolMinor": 0,
        "name": "@lf/postgres",
        "kind": "core",
        "slot": "limiter",
        "methods": ["limiter.open", "limiter.acquire", "limiter.release", "limiter.throttle"],
        "settings": [
            { "name": "url", "label": "the Postgres URL (postgres://user:password@host:port/database?sslmode=…)", "secret": true, "optional": false, "address": { "defaultPort": 5432 } },
            { "name": "schema", "label": "the schema holding the limiter's tables (default lf_postgres_limiter)", "secret": false, "optional": true },
            { "name": "database_timeout_ms", "label": "how long the database may take for one request, in milliseconds, 1000 to 25000 (default 12000); past it the call is refused", "secret": false, "optional": true },
        ],
    })
}

/// A refusal the module answers, as `{ ok: false, error: { code, message, retryable } }`.
#[derive(Debug, Clone, PartialEq)]
pub struct Refused {
    pub code: &'static str,
    pub message: String,
    /// As the Node limiter's wire said it: a refusal of the module's own is not, an error is.
    pub retryable: bool,
    /// A statement met a table or a column that is not there (SQLSTATE 42P01, 42703): an operator
    /// dropped or changed the tables under a running worker. Not sent: the loaded copy forgets
    /// that it set the schema up, so its next call sets it up again (LIMITER-ATTACK.md finding 9).
    pub tables_changed: bool,
}

impl Refused {
    pub fn bad_settings(message: impl Into<String>) -> Self {
        Refused { code: "bad_settings", message: message.into(), retryable: false, tables_changed: false }
    }

    pub fn bad_request(message: impl Into<String>) -> Self {
        Refused { code: "bad_request", message: message.into(), retryable: false, tables_changed: false }
    }

    pub fn method_not_implemented(message: impl Into<String>) -> Self {
        Refused { code: "method_not_implemented", message: message.into(), retryable: false, tables_changed: false }
    }

    /// The connection to the database failed: the client that met it is dropped, and the next
    /// call connects again.
    pub fn transport(what: impl fmt::Display) -> Self {
        Refused { code: "transport", message: format!("the database: {what}"), retryable: true, tables_changed: false }
    }

    pub fn module_error(message: impl Into<String>) -> Self {
        Refused { code: "module_error", message: message.into(), retryable: true, tables_changed: false }
    }

    /// The driver's error, reduced to what cannot quote a setting: the kind tokio-postgres names
    /// it by, a statement's SQLSTATE (the server's own message can quote the user, the database
    /// or the schema), and what the host said with the database's address taken out (`NetSaid`).
    /// No other text of the driver's is passed on.
    pub fn of_driver(error: &tokio_postgres::Error) -> Self {
        match error.as_db_error() {
            // A statement the server refused leaves the connection usable.
            Some(db) => Refused {
                tables_changed: [SqlState::UNDEFINED_TABLE, SqlState::UNDEFINED_COLUMN].contains(db.code()),
                ..Refused::module_error(format!("the database refused a statement: {}", described(error)))
            },
            None => Refused::transport(described(error)),
        }
    }

    /// The driver's error while it connects and signs in: whatever it is, there is no connection.
    pub fn of_driver_connecting(error: &tokio_postgres::Error) -> Self {
        Refused::transport(described(error))
    }

    /// Whether the connection that met this is to be dropped.
    pub fn lost_connection(&self) -> bool {
        self.code == "transport"
    }
}

/// `work`, unless `timer` ends first: then the database did not answer in time, and the call is refused,
/// never granted. The work is dropped, which lets its connection go.
pub async fn bounded<T>(work: impl Future<Output = Result<T, Refused>>, timer: impl Future<Output = ()>, bound: std::time::Duration) -> Result<T, Refused> {
    use futures::future::{Either, select};
    match select(std::pin::pin!(work), std::pin::pin!(timer)).await {
        Either::Left((answer, _)) => answer,
        Either::Right(((), _)) => Err(Refused::transport(format!("did not answer within {} ms", bound.as_millis()))),
    }
}

/// The answer to a call that arrives while another is in flight.
pub const ONE_CALL_AT_A_TIME: &str = "limiter=@lf/postgres serves one call at a time, and another call is in flight";

thread_local! {
    static IN_FLIGHT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Held while a call is served. listen-fire sends a kept module one call at a time; a second call
/// that came anyway is answered at once rather than made to wait, because a component-model task
/// that sleeps on a waker another call's task holds traps under wit-bindgen 0.57.1. Let go when
/// the call's future ends or is dropped. A panic aborts on wasm32-wasip2, which ends the loaded
/// copy, flag and all: the host loads a fresh one.
pub struct InFlight(());

impl InFlight {
    pub fn take() -> Result<InFlight, Refused> {
        if IN_FLIGHT.replace(true) {
            return Err(Refused::module_error(ONE_CALL_AT_A_TIME));
        }
        Ok(InFlight(()))
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        IN_FLIGHT.set(false);
    }
}

/// What the host answered a connection's `connect`, `read`, `write` or `start-tls` with, the
/// database's host and port taken out: the host's texts name the address (`{host}:{port}: …`).
#[derive(Debug, Clone, PartialEq)]
pub struct NetSaid(pub String);

const ADDRESS: &str = "the database's address";
const HOST: &str = "the database's host";

impl NetSaid {
    /// `text` with the host and port taken out in each form listen-fire writes them: as given, and
    /// as `shown` writes a text a module chose (escaped, and cut at 120 characters with `…`). A
    /// text listen-fire cut can end in the first characters of the host; those go too.
    pub fn reduced(text: &str, host: &str, port: u16) -> Self {
        let (escaped, shown) = (escaped(host), shown(host));
        let forms = [shown.as_str(), escaped.as_str(), host];
        let mut text = text.to_string();
        for form in forms {
            text = text.replace(&format!("[{form}]:{port}"), ADDRESS).replace(&format!("{form}:{port}"), ADDRESS);
        }
        for form in forms {
            text = text.replace(&format!("[{form}]"), HOST).replace(form, HOST);
        }
        if let Some(body) = text.strip_suffix('…') {
            let cut = [escaped.as_str(), host].into_iter().filter_map(|form| ending_in_the_start_of(body, form)).max();
            if let Some(cut) = cut {
                text = format!("{}{HOST}…", &body[..body.len() - cut]);
            }
        }
        NetSaid(text)
    }
}

/// The byte length of the longest end of `body` that is the start of `form`, if it is 3 or more
/// characters: a shorter one says next to nothing and may be the text's own.
fn ending_in_the_start_of(body: &str, form: &str) -> Option<usize> {
    form.char_indices()
        .map(|(at, c)| at + c.len_utf8())
        .skip(2)
        .filter(|end| body.ends_with(&form[..*end]))
        .max()
}

/// listen-fire's `shown` (crates/module-component, net.rs): control and invisible formatting
/// characters as `\u{…}`, cut at 120 characters with `…`.
fn shown(text: &str) -> String {
    const MOST: usize = 120;
    let mut shown = escaped(&text.chars().take(MOST).collect::<String>());
    if text.chars().nth(MOST).is_some() {
        shown.push('…');
    }
    shown
}

fn escaped(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_control()
            || matches!(c, '\u{061C}' | '\u{200B}'..='\u{200F}' | '\u{2028}' | '\u{2029}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}')
        {
            out.push_str(&format!("\\u{{{:x}}}", u32::from(c)));
        } else {
            out.push(c);
        }
    }
    out
}

/// tokio-postgres's Display is its error's kind alone, a fixed text for each kind (its
/// `error/mod.rs`; the two that hold a value hold a column name or a parameter's number, both
/// this module's). No cause is passed on: a cause can be the server's own text (a SCRAM error),
/// and of a server's refusal only its SQLSTATE is kept. What the host said is kept, reduced. Two
/// causes that tell an operator what to do are recognised by their fixed texts and said in this
/// module's words.
pub(crate) fn described(error: &tokio_postgres::Error) -> String {
    if let Some(db) = error.as_db_error() {
        let code = db.code().code();
        return match sqlstate_meaning(code) {
            Some(meaning) => format!("{meaning} (SQLSTATE {code})"),
            None => format!("SQLSTATE {code}"),
        };
    }
    let kind = error.to_string();
    if let Some(said) = net_said(error) {
        return format!("{kind}: {said}");
    }
    let cause = std::error::Error::source(error).map(ToString::to_string);
    match (kind.as_str(), cause.as_deref()) {
        ("error performing TLS handshake", Some("server does not support TLS")) => "the server does not offer TLS, and the url setting needs it: only sslmode=disable sends plain text".to_string(),
        ("invalid configuration", Some("password missing")) => "the server asks for a password, and the url setting gives none".to_string(),
        _ => kind,
    }
}

/// What the host said, if it is among `error`'s causes: Lent wraps it in an `io::Error`.
fn net_said(error: &tokio_postgres::Error) -> Option<&NetSaid> {
    let mut cause = std::error::Error::source(error);
    while let Some(at) = cause {
        if let Some(said) = at.downcast_ref::<NetSaid>() {
            return Some(said);
        }
        if let Some(said) = at.downcast_ref::<std::io::Error>().and_then(|io| io.get_ref()).and_then(|inner| inner.downcast_ref::<NetSaid>()) {
            return Some(said);
        }
        cause = at.source();
    }
    None
}

/// What an operator can do something about, said in words.
fn sqlstate_meaning(code: &str) -> Option<&'static str> {
    Some(match code {
        "28P01" => "the password was refused",
        "28000" => "the user may not connect",
        "3D000" => "the database does not exist",
        "42501" => "the user lacks a permission",
        "53300" => "the server has too many connections",
        "57P01" | "57P02" | "57P03" => "the server is shutting down or starting",
        "55P03" => "a row stayed locked by another session past this module's wait for it",
        "57014" => "the statement ran past this module's 10 s limit, or was cancelled",
        _ => return None,
    })
}

impl fmt::Display for NetSaid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NetSaid {}

/// One slot request.
#[derive(PartialEq)]
pub struct Request {
    pub method: String,
    pub params: Map<String, Value>,
    pub settings: Map<String, Value>,
}

/// Printed with the method only: `settings` holds the URL and its password, `params` a limit's key.
impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Request").field("method", &self.method).finish_non_exhaustive()
    }
}

impl Request {
    /// The envelope's rules, as listen-fire's slot server (`slot_server.rs`) holds them: a
    /// `protocolVersion` other than the text "2", or none, is another protocol's.
    pub fn of(envelope: &str) -> Result<Request, Refused> {
        let malformed = || Refused::bad_request("the request is not the protocol's envelope");
        let Ok(Value::Object(mut envelope)) = serde_json::from_str::<Value>(envelope) else { return Err(malformed()) };
        if envelope.get("protocolVersion").and_then(Value::as_str) != Some(ENVELOPE_VERSION) {
            return Err(Refused { code: "protocol_version", message: format!("this module speaks protocol {PROTOCOL_VERSION}"), retryable: false, tables_changed: false });
        }
        let mut object = |key: &str| match envelope.remove(key) {
            None | Some(Value::Null) => Ok(Map::new()),
            Some(Value::Object(object)) => Ok(object),
            Some(_) => Err(malformed()),
        };
        let (params, settings) = (object("params")?, object("settings")?);
        let Some(Value::String(method)) = envelope.remove("method") else { return Err(malformed()) };
        Ok(Request { method, params, settings })
    }

    /// The settings to open from: `limiter.open`'s `params.settings` under the envelope's own, as
    /// the Node limiter merged them.
    pub fn opening_settings(&self) -> Map<String, Value> {
        let mut given = match (self.method.as_str(), self.params.get("settings")) {
            ("limiter.open", Some(Value::Object(settings))) => settings.clone(),
            _ => Map::new(),
        };
        given.extend(self.settings.clone());
        given
    }
}

/// The slot methods the module answers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Method {
    Manifest,
    Open,
    Acquire,
    Release,
    Throttle,
}

impl Method {
    pub fn of(request: &Request) -> Result<Method, Refused> {
        Ok(match request.method.as_str() {
            "manifest" => Method::Manifest,
            "limiter.open" => Method::Open,
            "limiter.acquire" => Method::Acquire,
            "limiter.release" => Method::Release,
            "limiter.throttle" => Method::Throttle,
            other => return Err(Refused::method_not_implemented(format!("no method {}", Value::from(other)))),
        })
    }
}

pub fn answer_text(answer: Result<Value, Refused>) -> String {
    match answer {
        Ok(result) => json!({ "ok": true, "result": result }),
        Err(Refused { code, message, retryable, .. }) => json!({ "ok": false, "error": { "code": code, "message": message, "retryable": retryable } }),
    }
    .to_string()
}

/// The first run of three characters of `of` that `text` holds, if any.
#[cfg(test)]
pub(crate) fn a_run_of_three(text: &str, of: &str) -> Option<String> {
    let chars: Vec<char> = of.chars().collect();
    chars.windows(3).map(|run| run.iter().collect::<String>()).find(|run| text.contains(run.as_str()))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A Postgres server played over an in-memory pipe, for the driver's errors: the client half
    /// goes to tokio-postgres, `serve` answers on the other.
    pub(crate) mod played {
        use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};

        pub struct Server(pub DuplexStream);

        impl Server {
            /// The client's startup message, read and set aside.
            pub async fn startup(&mut self) {
                let length = self.0.read_i32().await.unwrap();
                let mut rest = vec![0; usize::try_from(length).unwrap() - 4];
                self.0.read_exact(&mut rest).await.unwrap();
            }

            /// A message the client sends after its startup: its body.
            pub async fn message(&mut self) -> Vec<u8> {
                let _tag = self.0.read_u8().await.unwrap();
                let length = self.0.read_i32().await.unwrap();
                let mut body = vec![0; usize::try_from(length).unwrap() - 4];
                self.0.read_exact(&mut body).await.unwrap();
                body
            }

            pub async fn send(&mut self, tag: u8, body: &[u8]) {
                self.0.write_u8(tag).await.unwrap();
                self.0.write_i32(i32::try_from(body.len() + 4).unwrap()).await.unwrap();
                self.0.write_all(body).await.unwrap();
            }

            /// An `AuthenticationSASL*` message: its code, then `data`.
            pub async fn authentication(&mut self, code: i32, data: &[u8]) {
                let mut body = code.to_be_bytes().to_vec();
                body.extend_from_slice(data);
                self.send(b'R', &body).await;
            }
        }
    }

    pub(crate) fn connecting_error(config: &str, serve: impl AsyncFnOnce(played::Server)) -> tokio_postgres::Error {
        connecting_error_with(config.parse().unwrap(), serve)
    }

    pub(crate) fn connecting_error_with(config: tokio_postgres::Config, serve: impl AsyncFnOnce(played::Server)) -> tokio_postgres::Error {
        let (client, server) = tokio::io::duplex(4096);
        let connecting = async { config.connect_raw(client, tokio_postgres::NoTls).await.map(drop) };
        let (connected, ()) = futures::executor::block_on(futures::future::join(connecting, serve(played::Server(server))));
        connected.unwrap_err()
    }

    #[test]
    fn a_server_that_does_not_offer_tls_where_it_is_required_is_said_apart_from_a_failed_handshake() {
        let error = connecting_error("postgres://alice@db.example.com/x?sslmode=require", async |mut server| {
            let mut request = [0; 8];
            tokio::io::AsyncReadExt::read_exact(&mut server.0, &mut request).await.unwrap();
            tokio::io::AsyncWriteExt::write_all(&mut server.0, b"N").await.unwrap();
        });
        assert_eq!(Refused::of_driver_connecting(&error).message, "the database: the server does not offer TLS, and the url setting needs it: only sslmode=disable sends plain text");
    }

    #[test]
    fn an_address_with_no_sslmode_is_refused_by_a_server_that_does_not_offer_tls_as_verify_full_is_and_sends_nothing_more() {
        let refusal = |url: &str| {
            let settings = serde_json::json!({ "url": url }).as_object().cloned().unwrap();
            let config = crate::settings::opening(&settings).unwrap().unwrap().config;
            let after_refusal = std::cell::RefCell::new(Vec::new());
            let error = connecting_error_with(config, async |mut server| {
                let mut request = [0; 8];
                tokio::io::AsyncReadExt::read_exact(&mut server.0, &mut request).await.unwrap();
                tokio::io::AsyncWriteExt::write_all(&mut server.0, b"N").await.unwrap();
                // Closed after the N, so a client that goes on in plain text meets the end of the stream
                // rather than waiting for an answer for ever.
                tokio::io::AsyncWriteExt::shutdown(&mut server.0).await.unwrap();
                tokio::io::AsyncReadExt::read_to_end(&mut server.0, &mut after_refusal.borrow_mut()).await.unwrap();
            });
            assert_eq!(after_refusal.into_inner(), Vec::<u8>::new(), "{url}: nothing was sent in plain text");
            Refused::of_driver_connecting(&error).message
        };
        let verified = refusal("postgres://alice:pw@db.example.com/x?sslmode=verify-full");
        assert_eq!(refusal("postgres://alice:pw@db.example.com/x"), verified);
        assert_eq!(refusal("postgres://alice:pw@db.example.com/x?application_name=x"), verified);
        assert!(verified.contains("does not offer TLS"), "{verified}");
    }

    #[test]
    fn an_authentication_error_is_a_fixed_text_whatever_the_server_said() {
        let error = connecting_error(&format!("postgres://alice:{}@db.example.com/x?sslmode=disable", "q%3Dz%20x%22k"), async |mut server| {
            server.startup().await;
            server.authentication(10, b"SCRAM-SHA-256\0\0").await;
            // SASLInitialResponse: the mechanism, then the client's first message.
            let initial = server.message().await;
            let first = String::from_utf8_lossy(&initial[b"SCRAM-SHA-256\0".len() + 4..]).into_owned();
            let nonce = first.split("r=").nth(1).unwrap().to_string();
            server.authentication(11, format!("r={nonce}srv,s=c2FsdA==,i=1").as_bytes()).await;
            let _final = server.message().await;
            server.authentication(12, b"e=zz9 alice q z x\"k").await;
        });
        let message = Refused::of_driver_connecting(&error).message;
        assert_eq!(message, "the database: authentication error");
        for secret in ["alice", "q=z x\"k", "zz9"] {
            assert_eq!(a_run_of_three(&message, secret), None, "{message:?} holds part of {secret:?}");
        }
    }

    #[test]
    fn the_manifest_names_the_module_its_role_its_methods_and_its_settings() {
        assert_eq!(
            manifest(),
            json!({
                "protocolVersion": 2,
                "protocolMinor": 0,
                "name": "@lf/postgres",
                "kind": "core",
                "slot": "limiter",
                "methods": ["limiter.open", "limiter.acquire", "limiter.release", "limiter.throttle"],
                "settings": [
                    { "name": "url", "label": "the Postgres URL (postgres://user:password@host:port/database?sslmode=…)", "secret": true, "optional": false, "address": { "defaultPort": 5432 } },
                    { "name": "schema", "label": "the schema holding the limiter's tables (default lf_postgres_limiter)", "secret": false, "optional": true },
                    { "name": "database_timeout_ms", "label": "how long the database may take for one request, in milliseconds, 1000 to 25000 (default 12000); past it the call is refused", "secret": false, "optional": true },
                ],
            })
        );
    }

    #[test]
    fn an_envelope_gives_its_method_params_and_settings_and_another_protocol_or_none_is_refused() {
        let request = Request::of(r#"{"protocolVersion":"2","method":"limiter.release","cacheScopeId":"<slot>","params":{"permit":"p"},"settings":{"url":"x"},"hostRelease":"0.18.0"}"#).unwrap();
        assert_eq!(request.method, "limiter.release");
        assert_eq!(request.params["permit"], "p");
        assert_eq!(request.settings["url"], "x");
        let bare = Request::of(r#"{"protocolVersion":"2","method":"limiter.release"}"#).unwrap();
        assert!(bare.params.is_empty() && bare.settings.is_empty());

        // The envelope's version is a text, as Node's wire (answerSlotRequest) holds it: a number is another protocol's.
        for other in [r#""3""#, "3", "2"] {
            let refused = Request::of(&format!(r#"{{"protocolVersion":{other},"method":"limiter.release","params":{{}}}}"#)).unwrap_err();
            assert_eq!((refused.code, refused.message.as_str(), refused.retryable), ("protocol_version", "this module speaks protocol 2", false), "{other}");
        }
        for unversioned in [r#"{"method":"limiter.release","params":{}}"#, r#"{"protocolVersion":null,"method":"limiter.release"}"#] {
            let refused = Request::of(unversioned).unwrap_err();
            assert_eq!((refused.code, refused.message.as_str(), refused.retryable), ("protocol_version", "this module speaks protocol 2", false), "{unversioned}");
        }
        for malformed in ["not json", "[]", r#"{"protocolVersion":"2"}"#, r#"{"protocolVersion":"2","method":"m","params":[]}"#] {
            let refused = Request::of(malformed).unwrap_err();
            assert_eq!((refused.code, refused.message.as_str()), ("bad_request", "the request is not the protocol's envelope"), "{malformed}");
        }
    }

    #[test]
    fn work_that_outlasts_its_bound_is_refused_as_the_database_not_answering_and_work_in_time_is_answered() {
        use std::future::{pending, ready};
        use std::time::Duration;

        use futures::executor::block_on;

        let bound = Duration::from_millis(12_000);
        let refused = block_on(bounded(pending::<Result<u8, Refused>>(), ready(()), bound)).unwrap_err();
        assert_eq!((refused.code, refused.message.as_str(), refused.retryable), ("transport", "the database: did not answer within 12000 ms", true));
        assert!(refused.lost_connection());
        assert_eq!(block_on(bounded(ready(Ok(7u8)), pending(), bound)), Ok(7));
        let failed = block_on(bounded(ready(Err::<u8, _>(Refused::module_error("x"))), pending(), bound)).unwrap_err();
        assert_eq!(failed.code, "module_error");
    }

    #[test]
    fn a_method_the_module_does_not_have_is_refused_as_method_not_implemented_as_the_role_names_it() {
        let request = Request::of(r#"{"protocolVersion":"2","method":"limiter.noSuchMethod","params":{}}"#).unwrap();
        let refused = Method::of(&request).unwrap_err();
        assert_eq!((refused.code, refused.message.as_str(), refused.retryable), ("method_not_implemented", "no method \"limiter.noSuchMethod\"", false));
    }

    /// The bytes listen-fire sends a limiter module for one acquire; crates/lf's
    /// `the_acquire_listen_fire_sends_a_limiter_module_is_the_shared_fixture` holds the host to them.
    const SENT_BY_LISTEN_FIRE: &str = include_str!("../../../packages/engine-contracts/conformance/limiter-acquire-request.json");

    #[test]
    fn a_second_call_while_one_is_in_flight_is_answered_at_once_and_the_flag_is_let_go_however_a_call_ends() {
        let first = InFlight::take().unwrap();
        let second = InFlight::take().map(drop).unwrap_err();
        assert_eq!(second, Refused::module_error(ONE_CALL_AT_A_TIME));
        drop(first);

        // A call's future dropped part way drops its flag with it.
        use std::future::Future as _;
        let in_flight = futures::executor::block_on(futures::future::poll_fn(|cx| {
            let mut call = Box::pin(async {
                let _in_flight = InFlight::take().unwrap();
                std::future::pending::<()>().await;
            });
            let _ = call.as_mut().poll(cx);
            let held = InFlight::take().is_err();
            drop(call);
            std::task::Poll::Ready(held)
        }));
        assert!(in_flight, "the flag is held while the call waits");
        drop(InFlight::take().unwrap());

        // On the host target a panic unwinds, and lets the flag go too.
        let panicked = std::panic::catch_unwind(|| {
            let _in_flight = InFlight::take().unwrap();
            panic!("a fault mid call");
        });
        assert!(panicked.is_err());
        drop(InFlight::take().unwrap());
    }

    /// Everything the module does with a request before it asks the host for a connection to the
    /// address its settings give (connection.rs, wasm only).
    #[test]
    fn an_acquire_as_listen_fire_sends_it_is_read_as_far_as_the_connection_it_asks_for() {
        let request = Request::of(SENT_BY_LISTEN_FIRE).unwrap();
        assert_eq!(Method::of(&request), Ok(Method::Acquire));
        let opening = settings::opening(&request.opening_settings()).unwrap().expect("the url setting is given");
        assert_eq!((opening.host.as_str(), opening.port, opening.schema.as_str()), ("127.0.0.1", 55432, "lf_limiter_fixture"));
        let read = limiter::acquire_request(&Value::Object(request.params.clone())).unwrap();
        assert_eq!((read.key.as_str(), read.cost, read.hold_ms, read.limits.len()), ("k:alice", 1.0, 60_000.0, 2));
    }

    #[test]
    fn limiter_open_opens_from_its_params_settings_under_the_envelopes_own() {
        let open = Request::of(r#"{"protocolVersion":"2","method":"limiter.open","params":{"settings":{"url":"a","schema":"s"}},"settings":{"url":"b"}}"#).unwrap();
        assert_eq!(Value::Object(open.opening_settings()), json!({ "url": "b", "schema": "s" }));
        let acquire = Request::of(r#"{"protocolVersion":"2","method":"limiter.acquire","params":{"settings":{"url":"a"}},"settings":{}}"#).unwrap();
        assert!(acquire.opening_settings().is_empty());
    }

    #[test]
    fn an_answer_is_the_protocols_envelope() {
        assert_eq!(answer_text(Ok(Value::Null)), r#"{"ok":true,"result":null}"#);
        let refused: Value = serde_json::from_str(&answer_text(Err(Refused::transport("connection closed")))).unwrap();
        assert_eq!(refused, json!({ "ok": false, "error": { "code": "transport", "message": "the database: connection closed", "retryable": true } }));
    }

    #[test]
    fn what_the_host_said_is_kept_with_the_databases_address_taken_out() {
        let reduced = |text: &str| NetSaid::reduced(text, "db.example.com", 6543).0;
        assert_eq!(reduced("db.example.com:6543 is not an address in this module's settings"), "the database's address is not an address in this module's settings");
        assert_eq!(reduced("db.example.com:6543: connection refused (os error 61)"), "the database's address: connection refused (os error 61)");
        assert_eq!(reduced("db.example.com:6543 did not accept a connection within 10 s"), "the database's address did not accept a connection within 10 s");
        assert_eq!(reduced("TLS with db.example.com: invalid peer certificate: UnknownIssuer"), "TLS with the database's host: invalid peer certificate: UnknownIssuer");
        assert_eq!(reduced("this connection was closed by listen-fire: a call passed its time limit"), "this connection was closed by listen-fire: a call passed its time limit");
        let v6 = |text: &str| NetSaid::reduced(text, "::1", 6543).0;
        assert_eq!(v6("::1:6543: connection refused"), "the database's address: connection refused");
        assert_eq!(v6("[::1]:6543: connection refused; ::1 again"), "the database's address: connection refused; the database's host again");
    }

    #[test]
    fn a_host_the_host_cut_at_120_characters_is_taken_out_too() {
        let host = format!("{}.example", "q7zk".repeat(48));
        assert_eq!(host.chars().count(), 200);
        // As listen-fire writes a text a module chose: its first 120 characters, then `…`.
        let cut = |text: &str| format!("{}…", text.chars().take(120).collect::<String>());
        let why = format!("invalid peer certificate: certificate not valid for name {host:?}; certificate is only valid for DnsName(\"other.example\")");
        for (said, reduced) in [
            (format!("{}:6543: connection refused (os error 61)", cut(&host)), "the database's address: connection refused (os error 61)".to_string()),
            (format!("{}:6543 is not an address in this module's settings", cut(&host)), "the database's address is not an address in this module's settings".to_string()),
            (format!("TLS with {}: {}", cut(&host), cut(&why)), "TLS with the database's host: invalid peer certificate: certificate not valid for name \"the database's host…".to_string()),
        ] {
            let got = NetSaid::reduced(&said, &host, 6543).0;
            assert_eq!(a_run_of_three(&got, &host), None, "{got:?} holds part of the host");
            assert_eq!(got, reduced);
        }
    }

    #[test]
    fn a_request_prints_no_value_of_its_envelope() {
        let request = Request::of(r#"{"protocolVersion":"2","method":"limiter.acquire","params":{"key":"zebra-quartz"},"settings":{"url":"postgres://velma:kzwqpv88@pgdb.corp:6543/ledger","schema":"gamma_ray"}}"#).unwrap();
        let printed = format!("{request:?} {request:#?}");
        for value in ["velma", "kzwqpv88", "pgdb.corp", "6543", "ledger", "gamma_ray", "zebra-quartz", "postgres://"] {
            assert_eq!(a_run_of_three(&printed, value), None, "{printed} holds part of {value}");
        }
    }
}
