//! A module that fills the limiter role, for the module runtime's tests. It
//! answers the limiter's slot requests as a limiter that grants everything,
//! and `probe.*` requests that drive the lent connection and the instance's
//! failures.

wit_bindgen::generate!({ world: "limiter-component", path: "../../../../../packages/module-kit/wit", generate_all });

use std::cell::RefCell;
use std::rc::Rc;

use exports::lf::module::limiter::Guest;
use lf::module::net;
use serde_json::{Value, json};

struct Probe;
export!(Probe);

#[derive(Default)]
struct Instance {
    opened: bool,
    grants: u64,
    kept: Vec<Rc<net::Connection>>,
    /// The names of the settings the manifest request carried.
    manifest_settings: Vec<String>,
}

thread_local! {
    static INSTANCE: RefCell<Instance> = RefCell::default();
}

/// A test that wants the probe to wait on a connection while its instance is
/// made writes a port over the dashes in the component's bytes (`tests/role.rs`).
/// The probe then connects to 127.0.0.1 on that port as it starts, and reads.
static START_PORT: [u8; 30] = *b"lf-role-probe-start-port:-----";

// Run as the instance is made: wit-component calls the module's
// `_initialize`, which runs every function listed here.
#[used]
#[unsafe(link_section = ".init_array")]
static START: extern "C" fn() = start;

extern "C" fn start() {
    // Read as the bytes stand in the file, never as the compiler saw them.
    let marker = unsafe { std::ptr::read_volatile(&START_PORT) };
    let Some(port) = std::str::from_utf8(&marker[25..]).ok().and_then(|port| port.trim().parse::<u16>().ok()) else { return };
    wit_bindgen::block_on(async move {
        if let Ok(connection) = net::connect("127.0.0.1".to_owned(), port).await {
            let _ = connection.read(1).await;
        }
    });
}

/// A refusal the module answers, as `{ ok: false, error: { code, message } }`.
struct Refused {
    code: &'static str,
    message: String,
}

impl Refused {
    fn bad(message: impl Into<String>) -> Self {
        Refused { code: "BAD_REQUEST", message: message.into() }
    }

    /// The host's own `err` text, word for word, so a test can compare it.
    fn net(message: String) -> Self {
        Refused { code: "NET", message }
    }
}

impl Guest for Probe {
    async fn handle(envelope: String) -> String {
        let request: Value = serde_json::from_str(&envelope).unwrap_or(Value::Null);
        match answer(&request).await {
            Ok(result) => json!({ "ok": true, "result": result }).to_string(),
            Err(Refused { code, message }) => json!({ "ok": false, "error": { "code": code, "message": message } }).to_string(),
        }
    }
}

fn text<'a>(params: &'a Value, key: &str) -> Result<&'a str, Refused> {
    params[key].as_str().ok_or_else(|| Refused::bad(format!("{key} is not a text")))
}

fn port(params: &Value) -> Result<u16, Refused> {
    params["port"].as_u64().and_then(|port| u16::try_from(port).ok()).ok_or_else(|| Refused::bad("port is not a port"))
}

async fn connect(params: &Value) -> Result<net::Connection, Refused> {
    net::connect(text(params, "host")?.to_owned(), port(params)?).await.map_err(Refused::net)
}

/// What `then` answers, `first` polled before it every time, so `first`'s host
/// call is under way when `then`'s is made.
async fn while_waiting<T>(first: impl Future<Output = ()>, then: impl Future<Output = T>) -> T {
    let (mut first, mut then) = (std::pin::pin!(first), std::pin::pin!(then));
    let mut first_done = false;
    std::future::poll_fn(|cx| {
        if !first_done {
            first_done = first.as_mut().poll(cx).is_ready();
        }
        then.as_mut().poll(cx)
    })
    .await
}

async fn answer(request: &Value) -> Result<Value, Refused> {
    // The envelope rules every slot module keeps, so the module test kit's judgments of them pass and it judges the limiting.
    if request["protocolVersion"].as_str().is_some_and(|version| version != "2") {
        return Err(Refused { code: "protocol_version", message: "the probe speaks protocol 2".to_owned() });
    }
    let params = &request["params"];
    let settings = &request["settings"];
    match request["method"].as_str().unwrap_or_default() {
        // A setting `manifest_connects: <host>:<port>` makes the manifest read connect there first, and
        // answer the host's refusal if it is refused, so a test sees whether a command lends while it reads.
        "manifest" if settings["manifest_connects"].is_string() => {
            let at = settings["manifest_connects"].as_str().unwrap_or_default();
            let (host, port) = at.rsplit_once(':').ok_or_else(|| Refused::bad("manifest_connects is not <host>:<port>"))?;
            let port = port.parse::<u16>().map_err(|_| Refused::bad("manifest_connects's port is not a port"))?;
            net::connect(host.to_owned(), port).await.map_err(Refused::net)?;
            Err(Refused::bad("the probe connected while its manifest was read"))
        }
        "manifest" => {
            let names = settings.as_object().map(|sent| sent.keys().cloned().collect::<Vec<_>>()).unwrap_or_default();
            INSTANCE.with_borrow_mut(|instance| instance.manifest_settings = names);
            let mut answer = json!({
            "protocolVersion": settings.get("protocol").cloned().unwrap_or(json!(2)),
            "protocolMinor": 0,
            "name": "@acme/probe",
            "kind": "core",
            "slot": settings.get("slot").cloned().unwrap_or(json!("limiter")),
            "methods": ["limiter.open", "limiter.acquire", "limiter.release", "limiter.throttle"],
            "settings": [{ "name": "target", "label": "an address to connect to", "secret": false, "optional": true, "address": { "defaultPort": 9 } }, { "name": "probe_token", "label": "a token, which has no default", "secret": true, "optional": true }],
            });
            // A setting `credentials: <JSON list>` is declared as the manifest's credentials, so a test can declare one.
            if let Some(credentials) = settings["credentials"].as_str() {
                answer["credentials"] = serde_json::from_str(credentials).map_err(|_| Refused::bad("credentials is not JSON"))?;
            }
            Ok(answer)
        }
        "limiter.open" => {
            INSTANCE.with_borrow_mut(|instance| instance.opened = true);
            Ok(Value::Null)
        }
        // A key `probe.connect:<host>:<port>` connects there first, so a test that reaches the probe
        // only through the limiter's methods can make it connect.
        "limiter.acquire" if params["key"].as_str().is_some_and(|key| key.starts_with("probe.connect:")) => {
            let at = params["key"].as_str().unwrap_or_default().trim_start_matches("probe.connect:");
            let (host, port) = at.rsplit_once(':').ok_or_else(|| Refused::bad("the key is not probe.connect:<host>:<port>"))?;
            let port = port.parse::<u16>().map_err(|_| Refused::bad("the key's port is not a port"))?;
            let connection = net::connect(host.to_owned(), port).await.map_err(Refused::net)?;
            connection.write(b"granted".to_vec()).await.map_err(Refused::net)?;
            let read = connection.read(65_536).await.map_err(Refused::net)?;
            Ok(json!({ "granted": true, "permit": String::from_utf8_lossy(&read) }))
        }
        // A key `probe.vendor:<host>:<port>` is a request to a vendor, made as a role module makes one:
        // over the connection the host lends, carrying the token the host handed it.
        "limiter.acquire" if params["key"].as_str().is_some_and(|key| key.starts_with("probe.vendor:")) => {
            let at = params["key"].as_str().unwrap_or_default().trim_start_matches("probe.vendor:");
            let (host, port) = at.rsplit_once(':').ok_or_else(|| Refused::bad("the key is not probe.vendor:<host>:<port>"))?;
            let port = port.parse::<u16>().map_err(|_| Refused::bad("the key's port is not a port"))?;
            let token = request["credential"]["fields"]["access_token"].as_str().ok_or_else(|| Refused::bad("the request carried no access_token"))?;
            let connection = net::connect(host.to_owned(), port).await.map_err(Refused::net)?;
            let asking = format!("GET /v1/ping HTTP/1.1\r\nhost: {host}\r\nauthorization: Bearer {token}\r\nconnection: close\r\n\r\n");
            connection.write(asking.into_bytes()).await.map_err(Refused::net)?;
            let read = connection.read(65_536).await.map_err(Refused::net)?;
            Ok(json!({ "granted": true, "permit": String::from_utf8_lossy(&read) }))
        }
        // The names of the credential's fields and settings the request carried, and its token, as the permit.
        "limiter.acquire" if params["key"].as_str() == Some("probe.echo") => {
            let names = |value: &Value| value.as_object().map(|sent| sent.keys().cloned().collect::<Vec<_>>()).unwrap_or_default();
            let seen = json!({ "fields": names(&request["credential"]["fields"]), "settings": names(settings), "token": request["credential"]["fields"]["access_token"] });
            Ok(json!({ "granted": true, "permit": seen.to_string() }))
        }
        "limiter.acquire" => {
            let n =INSTANCE.with_borrow_mut(|instance| {
                instance.grants += 1;
                instance.grants
            });
            Ok(json!({ "granted": true, "permit": format!("p-{n}") }))
        }
        "limiter.release" | "limiter.throttle" => Ok(Value::Null),
        "probe.settings" => Ok(json!(settings.as_object().map(|sent| sent.keys().cloned().collect::<Vec<_>>()).unwrap_or_default())),
        "probe.manifest_settings" => Ok(INSTANCE.with_borrow(|instance| json!(instance.manifest_settings))),
        // The names of the credential's fields the request carried, and its token, which a test compares.
        "probe.credential" => Ok(json!({
            "fields": request["credential"]["fields"].as_object().map(|sent| sent.keys().cloned().collect::<Vec<_>>()).unwrap_or_default(),
            "token": request["credential"]["fields"]["access_token"],
        })),
        "probe.state" => Ok(INSTANCE.with_borrow(|instance| json!({ "opened": instance.opened, "grants": instance.grants }))),
        "probe.connect" => {
            let connection = connect(params).await?;
            if let Some(server_name) = params["tls"].as_str() {
                connection.start_tls(server_name.to_owned()).await.map_err(Refused::net)?;
                if params["tlsAgain"].as_bool() == Some(true) {
                    connection.start_tls(server_name.to_owned()).await.map_err(Refused::net)?;
                }
            }
            if let Some(send) = params["send"].as_str() {
                connection.write(send.as_bytes().to_vec()).await.map_err(Refused::net)?;
            }
            let read = connection.read(65_536).await.map_err(Refused::net)?;
            if params["keep"].as_bool() == Some(true) {
                let kept = Rc::new(connection);
                INSTANCE.with_borrow_mut(|instance| instance.kept.push(kept.clone()));
                // Runs on after the answer: the host holds a read waiting on
                // the kept connection.
                wit_bindgen::spawn(async move {
                    let _ = kept.read(1).await;
                });
            }
            Ok(json!({ "read": String::from_utf8_lossy(&read) }))
        }
        "probe.kept" => {
            let kept = INSTANCE.with_borrow(|instance| instance.kept.clone());
            if let (Some(send), Some(first)) = (params["send"].as_str(), kept.first()) {
                first.write(send.as_bytes().to_vec()).await.map_err(Refused::net)?;
            }
            Ok(json!(kept.len()))
        }
        "probe.raw" => {
            let connection = connect(params).await?;
            if let Some(size) = params["write"].as_u64() {
                connection.write(vec![b'x'; usize::try_from(size).unwrap_or(usize::MAX)]).await.map_err(Refused::net)?;
            }
            let read = match params["readMax"].as_u64() {
                Some(max) => connection.read(u32::try_from(max).unwrap_or(u32::MAX)).await.map_err(Refused::net)?.len(),
                None => 0,
            };
            Ok(json!({ "read": read }))
        }
        // `first` ("read" or "write") is left waiting on the host while `then`
        // ("read", "write" or "tls") is asked on the same connection.
        "probe.both" => {
            let connection = connect(params).await?;
            let first = async {
                match params["first"].as_str() {
                    // Writes until one waits: the peer echoes, and the probe never reads.
                    Some("write") => {
                        for _ in 0..256 {
                            if connection.write(vec![b'x'; 1_048_576]).await.is_err() {
                                return;
                            }
                        }
                    }
                    _ => {
                        let _ = connection.read(1).await;
                    }
                }
            };
            let then = async {
                match params["then"].as_str() {
                    Some("write") => connection.write(b"x".to_vec()).await,
                    Some("tls") => connection.start_tls("localhost".to_owned()).await,
                    _ => connection.read(1).await.map(drop),
                }
            };
            while_waiting(first, then).await.map_err(Refused::net)?;
            Ok(Value::Null)
        }
        // Waits on the clock the host lends a limiter, and answers whether it waited at least as long as asked.
        "probe.clock" => {
            use wasi::clocks::monotonic_clock::{now, wait_for};
            let before = now();
            wait_for(5_000_000).await;
            Ok(json!({ "waited": now() - before >= 5_000_000 }))
        }
        "probe.trap" => panic!("the probe was asked to trap"),
        "probe.allocate" => {
            let bytes = params.get("bytes").and_then(Value::as_u64).unwrap_or(0) as usize;
            let held = std::hint::black_box(vec![1u8; bytes]);
            Ok(json!({ "allocated": held.iter().map(|byte| usize::from(*byte)).sum::<usize>() }))
        }
        "probe.spin" => loop {
            std::hint::black_box(());
        },
        "probe.hang" => {
            let connection = connect(params).await?;
            let read = connection.read(1).await.map_err(Refused::net)?;
            Ok(json!({ "read": read.len() }))
        }
        other => Err(Refused { code: "method_not_implemented", message: format!("the probe has no method {other}") }),
    }
}
