//! limiter=@lf/postgres: the limiter role kept in Postgres, as a WebAssembly module. It exports
//! `lf:module/limiter@0.1.0` (one slot request in, one answer out: docs/contracts/limiter-slot.md)
//! and speaks Postgres, through tokio-postgres, over byte connections listen-fire lends it to the
//! address its `url` setting gives (`lf:module/net@0.1.0`). Its tables and statements are the Node
//! limiter's (`modules/postgres-limiter`).
//!
//! What the module answers never holds a setting's value: not the URL, its password, its host or
//! the schema. An error from the driver or the host is reduced to its kind first (`Refused`).

pub mod limiter;
pub mod settings;
pub mod windowing;

#[cfg(target_arch = "wasm32")]
mod lent;
#[cfg(target_arch = "wasm32")]
mod pool;

#[cfg(target_arch = "wasm32")]
wit_bindgen::generate!({ world: "limiter-component", path: "../../packages/module-kit/wit" });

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

/// The instance: the pool it is open with, and the methods.
#[cfg(target_arch = "wasm32")]
mod served {
    use std::cell::RefCell;
    use std::rc::Rc;

    use futures::lock::Mutex;
    use serde_json::Value;

    use crate::limiter::{self, Tables};
    use crate::pool::Pool;
    use crate::{Refused, Request, manifest, settings};

    struct Opened {
        pool: Rc<Pool>,
        tables: Tables,
    }

    thread_local! {
        static OPEN: RefCell<Option<Rc<Opened>>> = const { RefCell::new(None) };
        /// One opening at a time: a second request waits for the first's setup, then finds the
        /// instance open for its settings.
        static OPENING: Rc<Mutex<()>> = Rc::new(Mutex::new(()));
    }

    enum Method {
        Open,
        Acquire,
        Release,
        Throttle,
    }

    pub async fn answer(request: Request) -> Result<Value, Refused> {
        let method = match request.method.as_str() {
            "manifest" => return Ok(manifest()),
            "limiter.open" => Method::Open,
            "limiter.acquire" => Method::Acquire,
            "limiter.release" => Method::Release,
            "limiter.throttle" => Method::Throttle,
            other => return Err(Refused::bad_request(format!("no method {}", Value::from(other)))),
        };
        let opened = opened(&request).await?;
        let (pool, tables) = (&opened.pool, &opened.tables);
        let params = &request.params;
        let text = |key: &str| params.get(key).and_then(Value::as_str).ok_or_else(|| Refused::bad_request(format!("{}: {key} is not a text", request.method)));
        match method {
            Method::Open => Ok(Value::Null),
            Method::Acquire => {
                let acquire = limiter::acquire_request(&Value::Object(params.clone()))?;
                pool.with(async |db| limiter::acquire(db, tables, &acquire).await).await
            }
            Method::Release => {
                let permit = text("permit")?;
                pool.with(async |db| limiter::release(db, tables, permit).await).await.map(|()| Value::Null)
            }
            Method::Throttle => {
                let (key, until) = (text("key")?, text("until")?);
                let until = limiter::instant_of(until).ok_or_else(|| Refused::bad_request(format!("throttle until {}: not an instant", Value::from(until))))?;
                pool.with(async |db| limiter::throttle(db, tables, key, until).await).await.map(|()| Value::Null)
            }
        }
    }

    /// The instance, open for the settings `request` carries: every method opens when the
    /// instance is not open for them (a fresh instance was never sent `limiter.open`), and opening
    /// sets the schema up. Settings with no `url` use what the instance is open with.
    async fn opened(request: &Request) -> Result<Rc<Opened>, Refused> {
        let opening = OPENING.with(Rc::clone);
        let _turn = opening.lock().await;
        let open = OPEN.with_borrow(Option::clone);
        let Some(given) = settings::opening(&request.opening_settings())? else {
            return open.ok_or_else(|| Refused { code: "missing_setting", message: "the url setting is not given".into(), retryable: false });
        };
        if let Some(open) = open
            && open.pool.opening().given == given.given
        {
            return Ok(open);
        }
        if let Some(was) = OPEN.with_borrow_mut(Option::take) {
            was.pool.close();
        }
        let tables = Tables::of(&given.schema)?;
        let pool = Pool::new(given);
        // A failed setup is tried again by the next request, not remembered.
        pool.with(async |db| limiter::setup(db, &tables).await).await?;
        let opened = Rc::new(Opened { pool, tables });
        OPEN.with_borrow_mut(|open| *open = Some(opened.clone()));
        Ok(opened)
    }
}

use std::fmt;

use serde_json::{Map, Value, json};

/// The protocol the envelope is (adapter protocol 2).
const PROTOCOL_VERSION: u64 = 2;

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
}

impl Refused {
    pub fn bad_settings(message: impl Into<String>) -> Self {
        Refused { code: "bad_settings", message: message.into(), retryable: false }
    }

    pub fn bad_request(message: impl Into<String>) -> Self {
        Refused { code: "bad_request", message: message.into(), retryable: false }
    }

    /// The connection to the database failed: the client that met it is dropped, and the next
    /// call connects again.
    pub fn transport(what: impl fmt::Display) -> Self {
        Refused { code: "transport", message: format!("the database: {what}"), retryable: true }
    }

    pub fn module_error(message: impl Into<String>) -> Self {
        Refused { code: "module_error", message: message.into(), retryable: true }
    }

    /// The driver's error, reduced to what cannot quote a setting: the kind tokio-postgres names
    /// it by, a statement's SQLSTATE (the server's own message can quote the user, the database
    /// or the schema), and what the host said with the database's address taken out (`NetSaid`).
    pub fn of_driver(error: &tokio_postgres::Error) -> Self {
        match error.as_db_error() {
            // A statement the server refused leaves the connection usable.
            Some(_) => Refused::module_error(format!("the database refused a statement: {}", described(error))),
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

/// What the host answered a connection's `connect`, `read`, `write` or `start-tls` with, the
/// database's host and port taken out: the host's texts name the address (`{host}:{port}: …`).
#[derive(Debug, Clone, PartialEq)]
pub struct NetSaid(pub String);

impl NetSaid {
    pub fn reduced(text: &str, host: &str, port: u16) -> Self {
        let text = text.replace(&format!("[{host}]:{port}"), "the database's address").replace(&format!("{host}:{port}"), "the database's address");
        NetSaid(text.replace(&format!("[{host}]"), "the database's host").replace(host, "the database's host"))
    }
}

/// tokio-postgres's Display is its error's kind alone. Its causes are its own texts or what the
/// host said, and only the host's, reduced, is kept; of a server's refusal, only its SQLSTATE.
fn described(error: &tokio_postgres::Error) -> String {
    if let Some(db) = error.as_db_error() {
        let code = db.code().code();
        return match sqlstate_meaning(code) {
            Some(meaning) => format!("{meaning} (SQLSTATE {code})"),
            None => format!("SQLSTATE {code}"),
        };
    }
    let kind = error.to_string();
    match (net_said(error), std::error::Error::source(error)) {
        (Some(said), _) => format!("{kind}: {said}"),
        // These two kinds' causes are tokio-postgres's own fixed texts ("password missing",
        // "unsupported SASL mechanism").
        (None, Some(cause)) if kind == "invalid configuration" || kind == "authentication error" => format!("{kind}: {cause}"),
        (None, _) => kind,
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
#[derive(Debug, PartialEq)]
pub struct Request {
    pub method: String,
    pub params: Map<String, Value>,
    pub settings: Map<String, Value>,
}

impl Request {
    /// The envelope's rules, as the Node limiter's wire (`answerSlotRequest`) holds them.
    pub fn of(envelope: &str) -> Result<Request, Refused> {
        let malformed = || Refused::bad_request("the request is not the protocol's envelope");
        let Ok(Value::Object(mut envelope)) = serde_json::from_str::<Value>(envelope) else { return Err(malformed()) };
        if envelope.get("protocolVersion").is_some_and(|version| version.as_u64() != Some(PROTOCOL_VERSION)) {
            return Err(Refused { code: "protocol_version", message: format!("this module speaks protocol {PROTOCOL_VERSION}"), retryable: false });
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

pub fn answer_text(answer: Result<Value, Refused>) -> String {
    match answer {
        Ok(result) => json!({ "ok": true, "result": result }),
        Err(Refused { code, message, retryable }) => json!({ "ok": false, "error": { "code": code, "message": message, "retryable": retryable } }),
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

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
                ],
            })
        );
    }

    #[test]
    fn an_envelope_gives_its_method_params_and_settings_and_another_protocol_is_refused() {
        let request = Request::of(r#"{"protocolVersion":2,"method":"limiter.release","cacheScopeId":"<slot>","params":{"permit":"p"},"settings":{"url":"x"},"hostRelease":"0.18.0"}"#).unwrap();
        assert_eq!(request.method, "limiter.release");
        assert_eq!(request.params["permit"], "p");
        assert_eq!(request.settings["url"], "x");
        let bare = Request::of(r#"{"protocolVersion":2,"method":"limiter.release"}"#).unwrap();
        assert!(bare.params.is_empty() && bare.settings.is_empty());

        let other = Request::of(r#"{"protocolVersion":3,"method":"limiter.release","params":{}}"#).unwrap_err();
        assert_eq!((other.code, other.message.as_str(), other.retryable), ("protocol_version", "this module speaks protocol 2", false));
        for malformed in ["not json", "[]", r#"{"protocolVersion":2}"#, r#"{"protocolVersion":2,"method":"m","params":[]}"#] {
            let refused = Request::of(malformed).unwrap_err();
            assert_eq!((refused.code, refused.message.as_str()), ("bad_request", "the request is not the protocol's envelope"), "{malformed}");
        }
    }

    #[test]
    fn limiter_open_opens_from_its_params_settings_under_the_envelopes_own() {
        let open = Request::of(r#"{"protocolVersion":2,"method":"limiter.open","params":{"settings":{"url":"a","schema":"s"}},"settings":{"url":"b"}}"#).unwrap();
        assert_eq!(Value::Object(open.opening_settings()), json!({ "url": "b", "schema": "s" }));
        let acquire = Request::of(r#"{"protocolVersion":2,"method":"limiter.acquire","params":{"settings":{"url":"a"}},"settings":{}}"#).unwrap();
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
}
