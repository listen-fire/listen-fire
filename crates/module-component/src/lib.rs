//! A listen-fire module built as a WebAssembly component, run in process on
//! wasmtime. The component speaks the `lf:module` world
//! (packages/module-kit/wit): it exports an async `handle` that takes one
//! adapter-protocol envelope, and reaches the network only through
//! `wasi:http`, where every request is checked against the hosts the module
//! may reach.
//!
//! A module keeps one instance for every caller, as a served module keeps one
//! process: its caches outlive a call. That instance lives in a task of its
//! own on the caller's `LocalSet`, fed by a channel, so calls from separate
//! callers overlap on it.
//!
//! A call past its deadline is answered `TimedOut`, and its instance takes no
//! new call: the next call starts a fresh instance. The calls still in flight
//! on the old one are left to end, each by its own answer or deadline, and the
//! old instance is stopped as the last of them ends, so a late call's code runs
//! on at most until then. At most `OLD_COPIES_PER_MODULE` old instances of one
//! module are left so; past that, the oldest is stopped at once. A guest that
//! keeps the thread for a whole deadline, never once waiting, is interrupted at
//! the next tick of the engine's epoch, and so is every instance of a module
//! its host stopped (`stop`). That, or a trap, fails every call in flight on
//! the instance, and the next call starts a fresh instance, as a crashed module
//! process restarts.
//!
//! A component that keeps module state exports `lf:module/scoped-adapter`
//! instead, whose `handle` also takes the handle the host makes for that one
//! call (`state`). A component that moves files takes the same handle, and
//! reaches the call's files through `lf:module/call-files` (`files`).
//!
//! A module that fills one of the host's roles exports that role's contract,
//! `lf:module/<role>@0.1.0`, whose `handle` takes one slot request and
//! answers it (`call_role`). Only such a module may be lent connections
//! (`net`): loading an adapter that is offered some fails. An instance's
//! connections are closed when the instance ends and when the module is
//! dropped; making an instance is held to the call deadline too, as its start
//! may wait on a connection.
//!
//! Everything here runs on the current-thread runtime listen-fire runs on: no
//! call blocks the thread, and only a module state store's work goes to the
//! runtime's blocking pool. A running guest yields to the runtime on every
//! tick of the engine's epoch, ticked by one thread.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use futures::StreamExt;
use futures::stream::FuturesUnordered;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot, watch};
use wasmtime::component::{Component, Linker, Resource, ResourceTable, TypedFunc};
use wasmtime::error::Context as _;
use wasmtime::{Cache, CacheConfig, Config, Engine, Store, UpdateDeadline};
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView};
use wasmtime_wasi_http::{RequestOptions, WasiBody, WasiHttpCtx, WasiHttpCtxView, WasiHttpHooks, WasiHttpView};

pub use http::{HeaderName, HeaderValue};

mod files;
use files::Counted;
mod host_models;
mod net;
mod request_limits;
mod state;

pub use request_limits::{ASKING_PER_CALL, Admitted, MOST_REQUEST_WAIT, NotAdmitted, RequestBounds, RequestGate, RequestLimits, REQUESTS_WAITING_PER_CALL};
pub use host_models::{AskingModels, HOST_MODELS, MODEL_CALLS_PER_INSTANCE, MODEL_REQUEST_BYTES, MODELS_ONLY_TO_A_ROLE, ModelAsk, ModelAsks, ModelsDoor};
pub use net::{
    Address, CONNECT_WITHIN, CONNECTING_IN_PROCESS, CONNECTING_PER_MODULE, CONNECTIONS_PER_MODULE, Closed, Connecting, Connects, LENDS_ONLY_TO_A_ROLE, NAME_BYTES, NET, READ_BYTES, TLS_WITHIN,
    WRITE_BYTES, Within, shown,
};
pub use files::{
    BYTES_PER_CALL, CHUNK, CONTENT_TYPE_BYTES, CutKind, CutShort, FILE_BYTES, FILE_NAME_BYTES, FILE_VALUE_BYTES, FILE_VALUE_DEPTH, FILES_PER_CALL, FileBytes, FileStore, FilesLending, IN_FLIGHT_BYTES,
    InFlight, LentFiles, Putting, STREAM_HOLDS, STREAMS_PER_CALL, Storing,
};
pub use futures;
pub use state::{
    BLOCKING_AT_ONCE, CURSOR_BYTES, Capabilities, IN_FLIGHT_PER_CALL, KEY_BYTES, Lending, READS_PER_CALL, STORE_FAILED, StateAccess, StateAt, StateEntry, StateError, StatePage, StatePlace, StateStore,
    WAITING_PER_CALL, Swap, VALUE_BYTES, VALUE_DEPTH, WRITES_PER_CALL, adapter_export_of, capabilities_of, check_key, check_value, check_value_size, same_json,
};

/// The interface and function the component exports.
const ADAPTER: &str = "lf:module/adapter@0.1.0";
const HANDLE: &str = "handle";
const HOST: &str = "lf:module/host@0.1.0";

/// The envelope member through which a host lends one call its id, and the
/// header the module's `ctx.fetch` then names that id in on every request
/// (module-kit's `component/call.ts`). Only a call given a header of its own
/// is lent one.
const HOST_PART: &str = "lfHost";
const CALL_HEADER: &str = "lf-call";

/// How often a running guest gives the thread back.
const EPOCH_TICK: Duration = Duration::from_millis(10);

/// The most memory one instance of a module may have, its linear memories together: 1 GiB.
pub const MEMORY_LIMIT: usize = 1024 * 1024 * 1024;

/// What went wrong loading or calling a component.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComponentError {
    /// The component could not be read, compiled, linked or instantiated.
    Load(String),
    /// The instance failed mid-call: a trap, as the reason wasmtime gives for
    /// it ("wasm trap: wasm unreachable instruction executed"), without the
    /// guest's backtrace. A crashed module.
    Crashed(String),
    /// The call did not answer within its deadline.
    TimedOut(Duration),
    /// The call's deadline ended while it waited for its turn on a copy that runs only so many calls at
    /// once: the module was never asked for it.
    WaitedOut(Duration),
    /// The instance asked for more memory than one instance may have, this many bytes: it is dropped,
    /// and the next call starts a fresh one.
    OutOfMemory(usize),
    /// The call was refused at once, never sent to the instance: this many calls were running on it and this
    /// many already waiting, the most that may wait (`Loading::calls_waiting`).
    Busy { running: usize, waiting: usize },
    /// The call waited for its turn and its copy stopped first, so the module was never asked for it. The text is
    /// why the copy stopped.
    NotSent(String),
    /// The call answered success after the host ended a file it was reading before the file's end.
    /// The module's stream looked to it like the end of the file, so the answer is not given: the
    /// caller decides what kind of failure this is for the method it called.
    ReadCutShort(CutShort),
    /// The call answered a failure of its own after the host ended a file it was reading before the
    /// file's end. Its answer is kept whole, with the cut, so the caller decides what kind of failure
    /// this is for the method it called.
    FailedAfterReadCutShort { answer: String, cut: CutShort },
    /// In the kit's project, the host withheld a request of this module and could not write it to the kit's file
    /// (`Withholding::log`): the call fails, so the kit cannot pass a module whose withheld request it never read. The
    /// text says how many and why.
    Unrecorded(String),
}

impl ComponentError {
    fn load(doing: &str, error: wasmtime::Error) -> Self {
        Self::Load(format!("{doing}: {error:?}"))
    }
}

impl fmt::Display for ComponentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Load(message) | Self::Crashed(message) | Self::Unrecorded(message) => f.write_str(message),
            Self::TimedOut(deadline) => write!(f, "the module did not answer within {}s", deadline.as_secs_f64()),
            Self::WaitedOut(deadline) => write!(f, "the call waited its turn at the module and the time ran out ({}s): it was not sent to the module", deadline.as_secs_f64()),
            Self::NotSent(why) => write!(f, "this call was not sent to the module: it was waiting for its turn when its copy stopped ({why})"),
            Self::Busy { running, waiting } => {
                write!(f, "the module is busy: {running} calls are running and {waiting} are waiting, the most that may wait; this call was not sent to it")
            }
            Self::OutOfMemory(most) => write!(f, "the module asked for more memory than the {most} bytes one copy of it may have; the copy was dropped"),
            Self::ReadCutShort(cut) | Self::FailedAfterReadCutShort { cut, .. } => cut.fmt(f),
        }
    }
}

impl std::error::Error for ComponentError {}

/// One line the module logged through `lf:module/host.log`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogLine {
    pub level: String,
    pub message: String,
}

/// The most bytes of one line a module logs that listen-fire keeps; the rest is cut, and the line says so.
pub const LOG_LINE_BYTES: usize = 16 * 1024;
/// The most lines of a module's that listen-fire keeps between two takings (each call's end): the rest
/// are dropped, and one line says how many.
pub const LOG_LINES: usize = 1000;

/// What a module logged since its lines were last taken, held to `LOG_LINES` lines of `LOG_LINE_BYTES`,
/// so a module that logs in a loop holds the host's memory to that.
#[derive(Default)]
struct Logs {
    lines: Vec<LogLine>,
    dropped: u64,
}

impl Logs {
    fn push(&mut self, level: String, message: String) {
        if self.lines.len() >= LOG_LINES {
            self.dropped += 1;
            return;
        }
        self.lines.push(LogLine { level, message: cut(message) });
    }

    fn take(&mut self) -> Vec<LogLine> {
        let mut lines = std::mem::take(&mut self.lines);
        let dropped = std::mem::take(&mut self.dropped);
        if dropped > 0 {
            let message = format!("{dropped} more lines were dropped: listen-fire keeps at most {LOG_LINES} lines of a module's for each call");
            lines.push(LogLine { level: "warn".to_owned(), message });
        }
        lines
    }
}

fn cut(message: String) -> String {
    if message.len() <= LOG_LINE_BYTES {
        return message;
    }
    let mut end = LOG_LINE_BYTES;
    while !message.is_char_boundary(end) {
        end -= 1;
    }
    format!("{} [cut: the line was {} bytes; listen-fire keeps the first {LOG_LINE_BYTES}]", &message[..end], message.len())
}

/// The hosts a module may reach. A request to any other fails before it is
/// sent, as `HTTP-request-denied`, which the module's `fetch` marks so
/// `retryingFetch` does not retry it.
#[derive(Debug, Clone, Default)]
pub struct Reaches {
    /// The hosts its package declares (`lf.reaches`): over HTTPS, on the
    /// default port, only.
    pub declared: Vec<String>,
    /// The origins its user lent every call of it: the base URL given at `listen-fire connect --base-url`,
    /// which is the install's. Each is that scheme, host and port only, on any path. The address in a
    /// credential's field is lent to the calls made with that credential only (`Calling::lent`).
    pub origins: Vec<Origin>,
    /// The credential field whose address its user lends each call made with that credential
    /// (`lf.addressField`): a field the module may not rewrite itself, since that would lend it another address.
    pub address_field: Option<String>,
    /// Whether its package declares `lf.reachesAnyHost`: it cannot name the hosts it reaches, so any
    /// host is let through over HTTPS on the default port, as a declared host is. The scheme and port
    /// are still checked; the address a name resolves to is not, as for a declared host.
    pub any_host: bool,
}

/// A scheme, host and port: what an address its user gives lends a module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    scheme: String,
    host: String,
    port: u16,
}

impl Origin {
    /// The origin of `url` (`http://127.0.0.1:8080/v1`), with its scheme's default port when it writes
    /// none (or an empty one); None for a URL with no host, of a scheme other than http and https, or whose
    /// port is not a number from 1 to 65535.
    pub fn of(url: &str) -> Option<Origin> {
        Origin::of_uri(&url.parse().ok()?)
    }

    fn of_uri(uri: &http::Uri) -> Option<Origin> {
        let scheme = uri.scheme_str()?.to_ascii_lowercase();
        let default = match scheme.as_str() {
            "http" => 80,
            "https" => 443,
            _ => return None,
        };
        // The http crate takes any text after the host's colon and reads a port it cannot parse as none at all.
        let port = match written_port(uri.authority()?.as_str()) {
            None | Some("") => default,
            Some(written) => written.parse::<u16>().ok().filter(|port| *port != 0)?,
        };
        Some(Origin { host: normal_host(uri.host()?)?, port, scheme })
    }
}

/// A host in the one form it is compared in: lower case, and an IPv6 literal written as `std::net::Ipv6Addr`
/// writes it, so `[0:0:0:0:0:0:0:1]` and `[::1]` are one host. A literal that does not parse (a zone id
/// included) is None: it lends nothing and reaches nothing. An IPv4 address inside an IPv6 literal stays an
/// IPv6 host.
fn normal_host(host: &str) -> Option<String> {
    let Some(inner) = host.strip_prefix('[') else { return Some(host.to_ascii_lowercase()) };
    let address: std::net::Ipv6Addr = inner.strip_suffix(']')?.parse().ok()?;
    Some(format!("[{address}]"))
}

/// Whether `uri` holds a user name or password. Such a request is never sent: the platform's own fetch refuses
/// it with a message that repeats the address, and a module may build one from a stored address.
pub fn holds_user_info(uri: &http::Uri) -> bool {
    uri.authority().is_some_and(|authority| authority.as_str().contains('@'))
}

/// What is said, naming only the origin, of a request or file URL that holds a user name or password.
const USER_INFO_NOT_SENT: &str = "a URL with a user name or password is not sent";

/// What the host tells a module's log when it refuses a request whose address holds a user name or password:
/// the origin only, never the user name, the password, the path or the query.
fn refused_user_info(uri: &http::Uri) -> String {
    let to = Origin::of_uri(uri).map_or_else(|| "an address that is not an http or https URL with a host".to_owned(), |origin| origin.to_string());
    format!("listen-fire refused this module's request to {to}: {USER_INFO_NOT_SENT}")
}

/// The text an authority writes after its host's colon, if it writes one.
fn written_port(authority: &str) -> Option<&str> {
    let host_and_port = authority.rsplit_once('@').map_or(authority, |(_, rest)| rest);
    let after_host = host_and_port.rsplit_once(']').map_or(host_and_port, |(_, rest)| rest);
    after_host.split_once(':').map(|(_, port)| port)
}

/// Written as a browser writes an origin: the port only when it is not its scheme's own.
impl std::fmt::Display for Origin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Origin { scheme, host, port } = self;
        match (scheme.as_str(), port) {
            ("http", 80) | ("https", 443) => write!(f, "{scheme}://{host}"),
            _ => write!(f, "{scheme}://{host}:{port}"),
        }
    }
}

impl Reaches {
    /// Whether a request to `uri` may go out, made by the call whose credential lends `call` (None for a
    /// request that names no call in flight, or a call whose credential lends nothing).
    fn allow(&self, uri: &http::Uri, call: Option<&Origin>) -> bool {
        let Some(origin) = Origin::of_uri(uri) else { return false };
        let https_default = origin.scheme == "https" && origin.port == 443;
        let lent_origin = self.origins.contains(&origin) || call == Some(&origin);
        lent_origin || (https_default && (self.any_host || self.declared.iter().any(|allowed| normal_host(allowed).as_deref() == Some(origin.host.as_str()))))
    }
}

/// The origin the call a request names was lent by its credential: none when the request names no call in
/// flight, so a request of no call reaches only what every call of the module may.
fn lent_to_the_call(live: &Live, named: Option<u64>) -> Option<Origin> {
    let live = live.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    named.and_then(|id| live.get(&id)).and_then(|call| call.lent.clone())
}

/// What the host tells a module's log when it refuses a request: the module's own error says only
/// that the host refused, so its author learns here what would let it through.
fn refused_request(uri: &http::Uri, reaches: &Reaches, named: Option<u64>) -> String {
    let to = Origin::of_uri(uri).map_or_else(|| "an address that is not an http or https URL with a host".to_owned(), |origin| origin.to_string());
    let why = match (&reaches.address_field, named) {
        (None, _) => "it is not a host its package lists (lf.reaches) nor an address its user gave it. A module that reads its address from a credential field names that field in its package as lf.addressField.".to_owned(),
        (Some(field), Some(_)) => format!("it is not a host its package lists (lf.reaches) nor the address in {} of the credential this call is made with.", json_string(field)),
        (Some(field), None) => format!(
            "it names no call, so it may reach only the hosts its package lists (lf.reaches). The address in {} is lent to the calls made with its credential, whose requests name their call when sent through ctx.fetch.",
            json_string(field)
        ),
    };
    format!("listen-fire refused this module's request to {to}: {why}")
}

/// Which contract a component is loaded for: an adapter's (plain, or keeping
/// state, as its imports say), or the role whose interface it exports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Contract {
    Adapter,
    Role { export: String },
}

impl Contract {
    fn name(&self) -> &str {
        match self {
            Contract::Adapter => "adapter",
            Contract::Role { export } => export,
        }
    }
}

/// How a component is loaded and run.
#[derive(Debug, Clone)]
pub struct Loading {
    pub reaches: Reaches,
    /// The API root the module calls in place of its provider's (a served
    /// module's `MODULE_BASE_URL_OVERRIDE`): `ctx.config.baseUrlOverride`.
    pub base_url_override: Option<String>,
    /// How long one call may take: a served module's `callTimeout`.
    pub call_deadline: Duration,
    /// Where compiled code is kept between programs, keyed by the
    /// component's bytes and the engine's settings. None compiles on every
    /// load; a cache that cannot be used does too.
    pub cache_dir: Option<PathBuf>,
    pub contract: Contract,
    /// What the module is lent of `lf:module/net`. No default: every loader
    /// says what it lends.
    pub connecting: Connecting,
    /// What the module is lent of `lf:module/host-models`.
    pub models: AskingModels,
    /// The most memory one instance may have (`MEMORY_LIMIT`).
    pub memory_limit: usize,
    /// What the module's package declares of state and files. No default: every loader says it, so
    /// the compiler finds a path that forgets to.
    pub declared: Declared,
    /// The module's name, as a refusal of one of its requests says it.
    pub module: String,
    /// The most bytes one call may send to a vendor, counted with the bytes it moves as files
    /// (`BYTES_PER_CALL`). Lowered by the tests.
    pub sent_limit: u64,
    /// What a counted call's requests are held to while they wait for a place.
    pub request_bounds: RequestBounds,
    /// The most calls one instance runs at once; a call past it waits its turn in the order sent, while its
    /// caller's own wait runs on. None: no bound.
    pub calls_at_once: Option<usize>,
    /// The most calls that may wait for a place at once; a call that arrives with that many already waiting is refused
    /// at once (`ComponentError::Busy`), so a module that holds its places cannot make the host hold any number of
    /// envelopes. None: no bound.
    pub calls_waiting: Option<usize>,
    /// Set only by `listen-fire modules test`, in the project it makes, for the module it tests. None everywhere else.
    pub withholding: Option<Withholding>,
}

/// What `listen-fire modules test` asks of the module it tests: lend it only `Reaches::origins` (the address it was
/// given) and an origin a call is lent, withhold the hosts its package declares and `reachesAnyHost`, and write each
/// request refused as one line of JSON to `log`. The kit reads the file, because a module may catch the refusal and
/// answer anyway.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Withholding {
    pub log: PathBuf,
    /// The addresses the kit lends a connection to beside the origin of `base_url_override`, of those the loading lends.
    pub connections: Vec<Address>,
}

/// A module's withholding as loaded: the file, and the hosts it would be lent outside the kit, which a line says.
struct Withheld {
    log: PathBuf,
    declared: Reaches,
    /// The lines that could not be written since a call last took them, and the first reason: the next call to end fails for them.
    unwritten: Mutex<Option<(usize, String)>>,
    /// What a connect may reach of what the loading lends: the origin of `base_url_override` and `Withholding::connections`.
    connections: Vec<Address>,
}

impl Withheld {
    /// The line for one request withheld: its scheme, host, port and path, never its query (which may carry a key), user
    /// info or fragment; an address with no origin is `unparsed`, with nothing copied from it. Its method, and whether it
    /// would have been lent outside the kit's project.
    fn line(&self, method: &http::Method, uri: &http::Uri, call: Option<&Origin>) -> String {
        let address = Origin::of_uri(uri).map_or_else(|| UNPARSED.to_owned(), |origin| format!("{origin}{}", uri.path()));
        let line = serde_json::json!({ "url": address, "method": method.as_str(), "declared": self.declared.allow(uri, call) });
        format!("{line}\n")
    }

    fn lends_connection(&self, host: &str, port: u16) -> bool {
        self.connections.iter().any(|address| address.port == port && address.host.trim_start_matches('[').trim_end_matches(']').eq_ignore_ascii_case(host))
    }

    /// The line for one connect withheld, as a request's: its host and port (all of its address), and whether the loading lends it.
    fn connection_line(&self, host: &str, port: u16, declared: bool) -> String {
        let line = serde_json::json!({ "url": format!("{host}:{port}"), "method": "CONNECT", "declared": declared });
        format!("{line}\n")
    }

    /// Writes `line`; a line that cannot be written is kept as unwritten, for the call that ends next to fail on.
    fn write(&self, line: &str) -> std::io::Result<()> {
        use std::io::Write;
        let written = (|| {
            if let Some(folder) = self.log.parent() {
                std::fs::create_dir_all(folder)?;
            }
            std::fs::OpenOptions::new().create(true).append(true).open(&self.log)?.write_all(line.as_bytes())
        })();
        if let Err(e) = &written {
            let mut unwritten = self.unwritten.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let (count, _) = unwritten.get_or_insert_with(|| (0, e.to_string()));
            *count += 1;
        }
        written
    }

    /// The failure for the lines not written since the last call took them, if any.
    fn take_unwritten(&self) -> Option<ComponentError> {
        let (count, why) = self.unwritten.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take()?;
        Some(ComponentError::Unrecorded(format!(
            "listen-fire withheld {count} request{} of this module and could not write {} to {} ({why}), so listen-fire modules test cannot judge this call",
            if count == 1 { "" } else { "s" },
            if count == 1 { "it" } else { "them" },
            self.log.display()
        )))
    }
}

/// What a withheld line holds for an address the host cannot read an origin from.
const UNPARSED: &str = "unparsed";

/// What the host tells a module's log when it withholds a request in the kit's project.
fn withheld_request(uri: &http::Uri) -> String {
    let to = Origin::of_uri(uri).map_or_else(|| "an address that is not an http or https URL with a host".to_owned(), |origin| origin.to_string());
    format!("listen-fire refused this module's request to {to}: listen-fire modules test lends the module it tests only the origin of the address it was given (base_url_override)")
}

/// Whether a module's package declares one capability the host lends per call. The component's
/// imports do not say it (a files component imports the handle's interface too), so the host that
/// read the package says it here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Declaration {
    /// Each call is lent what its lending carries.
    Declared,
    /// Not declared: every call's lending of it is replaced by this refusal.
    NotDeclared(String),
}

/// What a module's package declares of the capabilities lent per call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Declared {
    pub state: Declaration,
    pub files: Declaration,
}

impl Loading {
    /// An adapter reaching `reaches`, its package declaring `declared`, with a served module's
    /// default `callTimeout`, no cache and no connection.
    pub fn new(reaches: Reaches, declared: Declared) -> Self {
        Self {
            reaches,
            base_url_override: None,
            call_deadline: Duration::from_secs(300),
            cache_dir: None,
            contract: Contract::Adapter,
            connecting: Connecting::Refused(LENDS_ONLY_TO_A_ROLE.to_owned()),
            models: AskingModels::Refused(MODELS_ONLY_TO_A_ROLE.to_owned()),
            memory_limit: MEMORY_LIMIT,
            declared,
            module: "this module".to_owned(),
            sent_limit: BYTES_PER_CALL,
            request_bounds: RequestBounds::default(),
            calls_at_once: None,
            calls_waiting: None,
            withholding: None,
        }
    }
}

/// What a module's instances are made from: the compiled component, the
/// hosts it may reach and what the module reads of its user's configuration.
struct Loaded {
    engine: Engine,
    linker: Linker<Guest>,
    component: Component,
    reaches: Arc<Reaches>,
    base_url_override: Option<String>,
    deadline: Duration,
    logs: Arc<Mutex<Logs>>,
    capabilities: Capabilities,
    contract: Contract,
    connecting: Arc<Connecting>,
    models: Arc<AskingModels>,
    memory_limit: usize,
    declared: Declared,
    tables: Mutex<Tables>,
    /// Shared by every module made from the same compile (`lending`, `restarting`).
    instances: Arc<Instances>,
    /// Set by `stop`: this module's instance ends at once and none starts after.
    stopping: Arc<Stopping>,
    module: Arc<str>,
    sent_limit: u64,
    request_bounds: RequestBounds,
    calls_at_once: Option<usize>,
    calls_waiting: Option<usize>,
    withheld: Option<Arc<Withheld>>,
}

/// A stop asked of a module (by its host) or of one instance (the oldest of too many old ones): read by
/// the epoch check of a guest that is running, and awaited in each instance's loop for one that is waiting.
struct Stopping(watch::Sender<bool>);

impl Default for Stopping {
    fn default() -> Self {
        Stopping(watch::channel(false).0)
    }
}

impl Stopping {
    fn stop(&self) {
        self.0.send_replace(true);
    }

    fn is_stopped(&self) -> bool {
        *self.0.borrow()
    }

    async fn stopped(&self) {
        // The sender is `self`, so the wait ends only by the stop.
        let _ = self.0.subscribe().wait_for(|stopped| *stopped).await;
    }
}

/// The most old instances of one module (every module made from one compile) left to finish their calls
/// in flight; an instance on which a call ran past its deadline is old. When one more would be, the oldest
/// is stopped at once.
const OLD_COPIES_PER_MODULE: usize = 2;

/// When each call in flight on one instance must end, so the epoch check can tell a call that ran past
/// its deadline while its guest code still runs. A call that waited for its turn ends at its deadline
/// counted from when it was sent.
#[derive(Clone, Default)]
struct CallsInFlight(Arc<Mutex<HashMap<u64, Instant>>>);

impl CallsInFlight {
    fn began(&self, id: u64, left: Duration) {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).insert(id, Instant::now() + left);
    }

    fn ended(&self, id: u64) {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).remove(&id);
    }

    /// There are calls in flight, and every one of them is past its deadline: none is left to wait for.
    fn every_one_past(&self) -> bool {
        let calls = self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        !calls.is_empty() && calls.values().all(|ends| Instant::now() > *ends)
    }

    fn is_past(&self, id: u64) -> bool {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).get(&id).is_some_and(|ends| Instant::now() >= *ends)
    }
}

/// How many instances the modules of one compile have made, how many still run, and the old ones among
/// them (`OLD_COPIES_PER_MODULE`), oldest first.
#[derive(Default)]
struct Instances {
    made: std::sync::atomic::AtomicUsize,
    alive: std::sync::atomic::AtomicUsize,
    old: Mutex<std::collections::VecDeque<Old>>,
    /// The calls waiting for a place on an instance of these modules, held with their envelopes.
    waiting: std::sync::atomic::AtomicUsize,
}

/// What an instance's loop has counted into `Instances::waiting`, taken back when the loop ends.
struct WaitingCount<'a> {
    instances: &'a Instances,
    shown: usize,
}

impl WaitingCount<'_> {
    fn set(&mut self, now: usize) {
        if now >= self.shown {
            self.instances.waiting.fetch_add(now - self.shown, Ordering::SeqCst);
        } else {
            self.instances.waiting.fetch_sub(self.shown - now, Ordering::SeqCst);
        }
        self.shown = now;
    }
}

impl Drop for WaitingCount<'_> {
    fn drop(&mut self) {
        self.set(0);
    }
}

/// An old instance, by the number it was made under, and its own stop.
struct Old {
    made: usize,
    stop: Arc<Stopping>,
}

/// `Instances`, read at one moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InstanceCount {
    pub made: usize,
    pub alive: usize,
}

/// One running instance, counted in `alive` until its task ends, however it ends, and among the old ones
/// from when it is made old until then.
struct Running {
    instances: Arc<Instances>,
    made: usize,
}

impl Running {
    fn start(instances: &Arc<Instances>) -> Running {
        let made = instances.made.fetch_add(1, Ordering::SeqCst);
        instances.alive.fetch_add(1, Ordering::SeqCst);
        Running { instances: instances.clone(), made }
    }

    /// This instance is old, stopped by `stop` if more than `OLD_COPIES_PER_MODULE` are; the oldest is stopped then.
    fn made_old(&self, stop: Arc<Stopping>) {
        let mut old = self.instances.old.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        old.push_back(Old { made: self.made, stop });
        while old.len() > OLD_COPIES_PER_MODULE {
            if let Some(oldest) = old.pop_front() {
                oldest.stop.stop();
            }
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.instances.alive.fetch_sub(1, Ordering::SeqCst);
        self.instances.old.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).retain(|old| old.made != self.made);
    }
}

/// The connection table of every instance still alive, so dropping the
/// module closes their connections even when no instance's loop runs again;
/// and whether it was dropped, so no instance starts after.
#[derive(Default)]
struct Tables {
    alive: Vec<Weak<net::Table>>,
    dropped: bool,
}

impl Loaded {
    /// A new instance's table; none once the module was dropped.
    fn table(&self) -> Option<Arc<net::Table>> {
        let mut tables = self.tables.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if tables.dropped {
            return None;
        }
        let table = net::Table::withholding(self.connecting.clone(), self.withheld.clone());
        tables.alive.retain(|table| table.strong_count() > 0);
        tables.alive.push(Arc::downgrade(&table));
        Some(table)
    }
}

/// A compiled component and the one instance its calls share.
pub struct ComponentModule {
    loaded: Rc<Loaded>,
    driver: RefCell<Option<mpsc::UnboundedSender<Job>>>,
}

/// What a module made again from the same compile is lent, and where its log lines go.
struct Again {
    connecting: Arc<Connecting>,
    models: Arc<AskingModels>,
    logs: Arc<Mutex<Logs>>,
}

/// One component to compile, and what its errors say was being done.
struct Compiling<'a> {
    bytes: &'a [u8],
    doing: &'a str,
    loading: Loading,
}

/// One call of `handle`.
pub struct Calling<'a> {
    pub tenant: &'a str,
    pub envelope: &'a [u8],
    /// A header every request the call sends through the module's `ctx.fetch`
    /// carries. A request the module sends with the global `fetch` names no
    /// call, so it carries none.
    pub header: Option<(HeaderName, HeaderValue)>,
    /// The module state the call's handle reaches, for a component that keeps state.
    pub lending: Lending,
    /// The files the call's handle reaches, for a component that moves files. No default: every
    /// caller says what it lends.
    pub files: FilesLending,
    /// What the call's web requests ask before they are sent. No default: every caller says what it counts.
    pub limits: RequestLimits,
    /// The origin the call's credential lends it: the scheme, host and port of the address in the field the
    /// module's package names (`Reaches::address_field`), read from the credential the call is made with. Only
    /// this call's requests may reach it. No default: every caller says what it lends.
    pub lent: Option<Origin>,
}

/// What one call asks of the instance.
struct Asked {
    tenant: String,
    envelope: String,
    header: Option<(HeaderName, HeaderValue)>,
    lending: Lending,
    files: FilesLending,
    limits: RequestLimits,
    lent: Option<Origin>,
}

/// One call waiting for the instance.
struct Job {
    asked: Asked,
    /// When the caller sent it: its deadline counts from here, queue wait included.
    sent: Instant,
    answer: oneshot::Sender<Result<String, ComponentError>>,
}

fn utf8(envelope: &[u8]) -> Result<String, ComponentError> {
    String::from_utf8(envelope.to_vec()).map_err(|e| ComponentError::Crashed(format!("the envelope is not UTF-8: {e}")))
}

/// The calls in flight that were given a header, by the id each was lent.
type Lent = Arc<Mutex<HashMap<String, LentCall>>>;

/// One call lent an id: the header its requests go out with, and the signal that cuts its requests still
/// waiting for an answer once the call passes its deadline.
struct LentCall {
    header: (HeaderName, HeaderValue),
    past_deadline: watch::Sender<bool>,
}

impl LentCall {
    fn new(header: (HeaderName, HeaderValue)) -> Self {
        LentCall { header, past_deadline: watch::channel(false).0 }
    }
}

/// The calls in flight on an instance, by the number each was given.
type Live = Arc<Mutex<HashMap<u64, LiveCall>>>;

/// How a call in flight ended, for the requests it still has waiting.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ending {
    Open,
    Returned,
    PastDeadline,
}

/// One call in flight: what it has counted, and the signal that ends the requests it still has waiting.
struct LiveCall {
    counted: Counted,
    ending: watch::Sender<Ending>,
    limits: RequestLimits,
    began: Instant,
    /// The places of this call that ask its gate at once.
    asking: Arc<Semaphore>,
    /// The places of this call's requests waiting for a place at once, asking or not.
    waiting: Arc<Semaphore>,
    /// The origin its credential lends it (`Calling::lent`).
    lent: Option<Origin>,
}

impl LiveCall {
    fn new(counted: Counted, ending: watch::Sender<Ending>, limits: RequestLimits, bounds: RequestBounds) -> Self {
        let (asking, waiting) = (Arc::new(Semaphore::new(bounds.asking_per_call)), Arc::new(Semaphore::new(bounds.waiting_per_call)));
        LiveCall { counted, ending, limits, began: Instant::now(), asking, waiting, lent: None }
    }
}

/// The calls a request is charged to, and the signals that end it. A request ends with the call it is
/// charged to, or with the last of several.
struct Charged {
    counted: Vec<Counted>,
    endings: Vec<watch::Receiver<Ending>>,
}

/// What a request is counted against.
enum Belongs {
    /// No call is in flight.
    NoCall,
    Charged(Charged),
}

/// The call a request is charged to: the one its `lf-call` header names when that call is in flight on this
/// instance, else the one call in flight, else (a missing header, or one naming no call in flight, with
/// several in flight) every call in flight. A module that names a call of its own instance moves its bytes
/// between its own calls' totals only, so the most it can send stays the sum of its calls' totals.
fn whose_request(live: &Live, named: Option<u64>) -> Belongs {
    let live = live.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let charged = |calls: Vec<&LiveCall>| Charged { counted: calls.iter().map(|call| call.counted.clone()).collect(), endings: calls.iter().map(|call| call.ending.subscribe()).collect() };
    if let Some(call) = named.and_then(|id| live.get(&id)) {
        return Belongs::Charged(charged(vec![call]));
    }
    match live.len() {
        0 => Belongs::NoCall,
        _ => Belongs::Charged(charged(live.values().collect())),
    }
}

/// Why a request that names no call is refused when several calls with different limits are in flight.
const NAMES_NO_CALL_UNDER_LIMITS: &str = "listen-fire refused this request: it names no call, and calls counted under different limits are in flight";

/// Why a request is refused when no call is in flight to count it under.
const NO_CALL_TO_COUNT_UNDER: &str = "listen-fire refused this request: no call of this module is in flight to count it under";

/// What a request asks before it is sent.
enum Gating {
    NotCounted,
    Counted(Placing),
    Refused(&'static str),
    /// The call it would ask under already has this many requests waiting for a place.
    TooManyWaiting(usize),
}

/// The gate a request asks, the asking places of the call it asks under, and when that call ends.
struct Placing {
    gate: Arc<dyn RequestGate>,
    asking: Arc<Semaphore>,
    call_ends: Instant,
    most_wait: Duration,
    /// The ending of the call it asks under, whose ticket holds its place.
    ending: watch::Receiver<Ending>,
    /// Its place among the call's requests waiting for a place, given back once it is placed or refused.
    _waiting: OwnedSemaphorePermit,
}

/// The limits a request is counted under: those of the call it names when that call is in flight, else of the
/// one call in flight, else of the calls in flight when they all share one gate key (or none is counted).
/// Calls with different keys, or some counted and some not, leave an unnamed request refused: a guess would
/// charge another credential's limits.
fn gating_of(live: &Live, named: Option<u64>, deadline: Duration, bounds: RequestBounds) -> Gating {
    let live = live.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let calls: Vec<&LiveCall> = match named.and_then(|id| live.get(&id)) {
        Some(call) => vec![call],
        None => live.values().collect(),
    };
    // A second net: `whose_request` refused a request of no call already; one whose call ended since lands here.
    if calls.is_empty() {
        return Gating::Refused(NO_CALL_TO_COUNT_UNDER);
    }
    let gates: Vec<(&Arc<dyn RequestGate>, &LiveCall)> = calls
        .iter()
        .filter_map(|call| match &call.limits {
            RequestLimits::Counted(gate) => Some((gate, *call)),
            RequestLimits::NotCounted => None,
        })
        .collect();
    let Some((first, _)) = gates.first() else { return Gating::NotCounted };
    if gates.len() != calls.len() || gates.iter().any(|(gate, _)| gate.key() != first.key()) {
        return Gating::Refused(NAMES_NO_CALL_UNDER_LIMITS);
    }
    // The request ends with the last of the calls it may belong to, so it asks under that one.
    let (gate, last) = gates.iter().max_by_key(|(_, call)| call.began).copied().unwrap_or(gates[0]);
    let Ok(waiting) = last.waiting.clone().try_acquire_owned() else { return Gating::TooManyWaiting(bounds.waiting_per_call) };
    Gating::Counted(Placing { gate: gate.clone(), asking: last.asking.clone(), call_ends: last.began + deadline, most_wait: bounds.most_wait, ending: last.ending.subscribe(), _waiting: waiting })
}

impl Placing {
    /// A place from the gate, waited for until the earlier of `most_wait` from now and the call's end.
    /// The request takes one of its call's asking places first, within the same wait. The gate's own wait is
    /// held to the same time: a gate that waits past it is dropped, and a place it grants after is dropped with it.
    async fn ask(self) -> Result<Box<dyn Admitted>, NotAdmitted> {
        // A wait a host set too long to add to now is cut by the call's end alone.
        let by = Instant::now().checked_add(self.most_wait).map_or(self.call_ends, |most| most.min(self.call_ends));
        let waited = |text: &str| NotAdmitted::PastCeiling(format!("listen-fire stopped waiting for a place for this request: {text}"));
        let turn = tokio::time::timeout_at(by.into(), self.asking.acquire()).await.map_err(|_| waited("the module's other requests were still asking"))?;
        let _asking = turn.map_err(|_| NotAdmitted::LimiterFailed("the call's asking places were closed".to_owned()))?;
        tokio::time::timeout_at(by.into(), self.gate.admit(by)).await.map_err(|_| waited("its limits gave it no place in time"))?
    }
}

/// The call id a request names in its `lf-call` header: exactly one value, written as the decimal digits of an
/// id with no sign, space or leading zero. Any other writing names no call, so no reading of it can name a
/// call other than the one the plain digits would.
fn named_call(headers: &http::HeaderMap) -> Option<u64> {
    let mut values = headers.get_all(CALL_HEADER).iter();
    let (Some(value), None) = (values.next(), values.next()) else { return None };
    let text = value.to_str().ok()?;
    let canonical = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()) && (text == "0" || !text.starts_with('0'));
    if canonical { text.parse().ok() } else { None }
}

fn no_live_call(host: &str, module: &str) -> String {
    format!("a request to {host} was made by work that belongs to no call of \"{module}\"")
}

/// What a request's headers say its body's length is: none, one, or two that disagree.
enum LengthHeaders {
    None,
    Length(u64),
    Disagree,
}

fn declared_length(headers: &http::HeaderMap) -> LengthHeaders {
    let mut lengths = headers.get_all(http::header::CONTENT_LENGTH).iter().filter_map(|value| value.to_str().ok()?.trim().parse::<u64>().ok());
    match (lengths.next(), lengths.next()) {
        (None, _) => LengthHeaders::None,
        (Some(length), None) => LengthHeaders::Length(length),
        (Some(first), Some(second)) if first == second && lengths.all(|length| length == first) => LengthHeaders::Length(first),
        (Some(_), Some(_)) => LengthHeaders::Disagree,
    }
}

const LENGTHS_DISAGREE: &str = "listen-fire refused this request: its headers declare two lengths for the body that disagree";

/// Held while a chunk is checked against every call's count and then added to each, so no other request
/// sees a count that holds a chunk some other call's count then refused. It is one lock for the process
/// because a chunk may be charged to calls that other chunks are charged to in other combinations, so no
/// lock per call set could cover two overlapping sets; the hold is one comparison per chunk.
static CHARGING: Mutex<()> = Mutex::new(());

/// Adds `n` bytes to each call's count when every one of them stays within `limit`, and says which calls
/// it would have put over. A chunk that would put any call over is added to none, and no count is ever
/// raised and given back.
fn charge(counted: &[Counted], n: u64, limit: u64) -> Vec<bool> {
    let _one_step = CHARGING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let over: Vec<bool> = counted.iter().map(|call| call.sent.load(Ordering::Relaxed).checked_add(n).is_none_or(|moved| moved > limit)).collect();
    if !over.contains(&true) {
        for call in counted {
            call.sent.fetch_add(n, Ordering::Relaxed);
        }
    }
    over
}

/// Counts the bytes of a request's body as they leave, against the call's total. A chunk that would pass
/// `limit` is not passed on: the body fails, and the cut is recorded for the call.
struct Counting {
    body: wasmtime_wasi_http::WasiBody,
    counted: Vec<Counted>,
    limit: u64,
    host: String,
    cut: bool,
}

impl http_body::Body for Counting {
    type Data = bytes::Bytes;
    type Error = wasmtime_wasi_http::Error;

    fn poll_frame(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<http_body::Frame<Self::Data>, Self::Error>>> {
        if self.cut {
            return Poll::Ready(Some(Err(wasmtime_wasi_http::Error::InternalError(Some(files::bytes_a_call())))));
        }
        let framed = Pin::new(&mut self.body).poll_frame(cx);
        let Poll::Ready(Some(Ok(frame))) = &framed else { return framed };
        let Some(data) = frame.data_ref() else { return framed };
        let over = charge(&self.counted, data.len() as u64, self.limit);
        if over.contains(&true) {
            self.cut = true;
            for (call, over) in self.counted.iter().zip(over) {
                let cut = CutShort { file: self.host.clone(), reason: files::bytes_a_call(), kind: CutKind::UploadLimit };
                if over {
                    call.cut_short.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).get_or_insert(cut);
                }
            }
            return Poll::Ready(Some(Err(wasmtime_wasi_http::Error::InternalError(Some(files::bytes_a_call())))));
        }
        framed
    }

    fn is_end_stream(&self) -> bool {
        !self.cut && self.body.is_end_stream()
    }

    fn size_hint(&self) -> http_body::SizeHint {
        self.body.size_hint()
    }
}

/// What a request refused for a call that has ended says.
const CALL_ENDED: &str = "listen-fire refused this request: the call it was made for has ended";
/// What a request cut when its call passed its deadline says.
const CALL_PAST_DEADLINE: &str = "listen-fire stopped this request: the call it was made for passed its deadline";

/// Every interface the component in `bytes` exports, by its whole name
/// (compiling it, or reading it compiled from `cache_dir`).
pub fn exports_of(bytes: &[u8], cache_dir: Option<&Path>) -> Result<Vec<String>, ComponentError> {
    let engine = engine(cache_dir)?;
    let component = Component::from_binary(&engine, bytes).map_err(|e| ComponentError::load("compiling the component", e))?;
    Ok(component.component_type().exports(&engine).map(|(name, _)| name.to_owned()).collect())
}

/// Every interface the component imports, by its whole name.
pub fn imports_of(bytes: &[u8], cache_dir: Option<&Path>) -> Result<Vec<String>, ComponentError> {
    let engine = engine(cache_dir)?;
    let component = Component::from_binary(&engine, bytes).map_err(|e| ComponentError::load("compiling the component", e))?;
    Ok(component.component_type().imports(&engine).map(|(name, _)| name.to_owned()).collect())
}

/// The engine for components compiled into `cache_dir` (or none), its epoch
/// ticked by one thread; one per directory for the whole program.
fn engine(cache_dir: Option<&Path>) -> Result<Engine, ComponentError> {
    static ENGINES: Mutex<Option<HashMap<Option<PathBuf>, Engine>>> = Mutex::new(None);
    let mut engines = ENGINES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let engines = engines.get_or_insert_with(HashMap::new);
    if let Some(engine) = engines.get(&cache_dir.map(Path::to_path_buf)) {
        return Ok(engine.clone());
    }
    let mut config = Config::new();
    config.wasm_component_model_async(true);
    config.epoch_interruption(true);
    // A cache it cannot open costs only the compile it would have saved.
    config.cache(cache_dir.and_then(|dir| Cache::new(CacheConfig::new().with_directory(dir).clone()).ok()));
    let engine = Engine::new(&config).map_err(|e| ComponentError::load("configuring wasmtime", e))?;
    let ticked = engine.weak();
    std::thread::Builder::new()
        .name("lf-wasm-epoch".into())
        .spawn(move || {
            while let Some(engine) = ticked.upgrade() {
                engine.increment_epoch();
                drop(engine);
                std::thread::sleep(EPOCH_TICK);
            }
        })
        .map_err(|e| ComponentError::Load(format!("starting the epoch thread: {e}")))?;
    engines.insert(cache_dir.map(Path::to_path_buf), engine.clone());
    Ok(engine)
}

impl ComponentModule {
    /// Compiles the component at `path` (or reads it compiled from the
    /// cache); its outbound requests may reach `loading.reaches` and no
    /// other host.
    pub fn load(path: &Path, loading: Loading) -> Result<Self, ComponentError> {
        let compiling = format!("compiling {}", path.display());
        let bytes = std::fs::read(path)
            .with_context(|| format!("failed to read input file: {}", path.display()))
            .map_err(|e| ComponentError::load(&compiling, e))?;
        Self::compile(Compiling { bytes: &bytes, doing: &compiling, loading })
    }

    /// `load`, from a component's bytes already in memory: a host that
    /// checked the bytes it read loads those, never the file again.
    pub fn load_bytes(bytes: &[u8], loading: Loading) -> Result<Self, ComponentError> {
        Self::compile(Compiling { bytes, doing: "compiling the component", loading })
    }

    fn compile(compiling: Compiling<'_>) -> Result<Self, ComponentError> {
        let Compiling { bytes, doing, loading } = compiling;
        let Loading { reaches, base_url_override, call_deadline, cache_dir, contract, connecting, models, memory_limit, declared, module, sent_limit, request_bounds, calls_at_once, calls_waiting, withholding } = loading;
        let (reaches, withheld) = match withholding {
            None => (reaches, None),
            Some(Withholding { log, connections }) => {
                let overridden = base_url_override.as_deref().and_then(Origin::of).map(|origin| Address { host: origin.host, port: origin.port });
                let connections = overridden.into_iter().chain(connections).collect();
                (Reaches { declared: Vec::new(), any_host: false, ..reaches.clone() }, Some(Arc::new(Withheld { log, declared: reaches, unwritten: Mutex::default(), connections })))
            }
        };
        match (&contract, &connecting) {
            (Contract::Adapter, Connecting::To(_)) => return Err(ComponentError::Load(LENDS_ONLY_TO_A_ROLE.to_owned())),
            (Contract::Adapter, Connecting::Refused(_)) | (Contract::Role { .. }, _) => {}
        }
        match (&contract, &models) {
            (Contract::Adapter, AskingModels::To(_)) => return Err(ComponentError::Load(MODELS_ONLY_TO_A_ROLE.to_owned())),
            (Contract::Adapter, AskingModels::Refused(_)) | (Contract::Role { .. }, _) => {}
        }
        let engine = engine(cache_dir.as_deref())?;
        let component = Component::from_binary(&engine, bytes).map_err(|e| ComponentError::load(doing, e))?;
        let capabilities = state::capabilities_in(&engine, &component)?;
        let mut linker = Linker::new(&engine);
        // QuickJS itself is built against WASI 0.2; the module's own imports are 0.3.
        wasmtime_wasi::p2::add_to_linker_async(&mut linker).map_err(|e| ComponentError::load("linking WASI 0.2", e))?;
        wasmtime_wasi::p3::add_to_linker(&mut linker).map_err(|e| ComponentError::load("linking WASI 0.3", e))?;
        wasmtime_wasi_http::p3::add_to_linker(&mut linker).map_err(|e| ComponentError::load("linking wasi:http 0.3", e))?;
        linker
            .instance(HOST)
            .and_then(|mut host| {
                host.func_wrap(
                    "log",
                    |mut store: wasmtime::StoreContextMut<'_, Guest>, (level, message): (String, String)| {
                        store.data_mut().logs.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).push(level, message);
                        Ok(())
                    },
                )?;
                host.func_wrap("base-url-override", |store: wasmtime::StoreContextMut<'_, Guest>, (): ()| {
                    Ok((store.data().base_url_override.clone(),))
                })
            })
            .map_err(|e| ComponentError::load("linking lf:module/host", e))?;
        state::link(&mut linker).map_err(|e| ComponentError::load(&format!("linking {}", state::CALL_SCOPE), e))?;
        files::link(&mut linker).map_err(|e| ComponentError::load(&format!("linking {}", files::CALL_FILES), e))?;
        net::link(&mut linker).map_err(|e| ComponentError::load(&format!("linking {}", net::NET), e))?;
        host_models::link(&mut linker).map_err(|e| ComponentError::load(&format!("linking {HOST_MODELS}"), e))?;
        let loaded = Loaded {
            engine,
            linker,
            component,
            reaches: Arc::new(reaches),
            base_url_override,
            deadline: call_deadline,
            logs: Arc::default(),
            capabilities,
            contract,
            connecting: Arc::new(connecting),
            models: Arc::new(models),
            memory_limit,
            declared,
            tables: Mutex::default(),
            instances: Arc::default(),
            stopping: Arc::default(),
            module: module.into(),
            sent_limit,
            request_bounds,
            calls_at_once,
            calls_waiting,
            withheld,
        };
        Ok(Self { loaded: Rc::new(loaded), driver: RefCell::new(None) })
    }

    /// The same compiled component, its instances lent `connecting`: a host that learns what to
    /// lend only from what the module answers compiles it once. Instances of this module are not
    /// shared with it; each is started at its first call.
    pub fn lending(&self, connecting: Connecting) -> Result<Self, ComponentError> {
        let loaded = &self.loaded;
        match (&loaded.contract, &connecting) {
            (Contract::Adapter, Connecting::To(_)) => return Err(ComponentError::Load(LENDS_ONLY_TO_A_ROLE.to_owned())),
            (Contract::Adapter, Connecting::Refused(_)) | (Contract::Role { .. }, _) => {}
        }
        Ok(self.made_again(Again { connecting: Arc::new(connecting), models: loaded.models.clone(), logs: Arc::default() }))
    }

    /// The same compiled component, its instances lent `models` in place of what this module lends, and
    /// the rest as this module lends it: a host's way to start a fresh instance with a door of its own.
    /// The instance running now is not shared with it, and its log lines are taken with the new one's.
    pub fn restarting(&self, models: AskingModels) -> Result<Self, ComponentError> {
        let loaded = &self.loaded;
        match (&loaded.contract, &models) {
            (Contract::Adapter, AskingModels::To(_)) => return Err(ComponentError::Load(MODELS_ONLY_TO_A_ROLE.to_owned())),
            (Contract::Adapter, AskingModels::Refused(_)) | (Contract::Role { .. }, _) => {}
        }
        Ok(self.made_again(Again { connecting: loaded.connecting.clone(), models: Arc::new(models), logs: loaded.logs.clone() }))
    }

    fn made_again(&self, again: Again) -> Self {
        let Again { connecting, models, logs } = again;
        let loaded = &self.loaded;
        let made = Loaded {
            engine: loaded.engine.clone(),
            linker: loaded.linker.clone(),
            component: loaded.component.clone(),
            reaches: loaded.reaches.clone(),
            base_url_override: loaded.base_url_override.clone(),
            deadline: loaded.deadline,
            logs,
            capabilities: loaded.capabilities,
            contract: loaded.contract.clone(),
            connecting,
            models,
            memory_limit: loaded.memory_limit,
            declared: loaded.declared.clone(),
            tables: Mutex::default(),
            instances: loaded.instances.clone(),
            stopping: Arc::default(),
            module: loaded.module.clone(),
            sent_limit: loaded.sent_limit,
            request_bounds: loaded.request_bounds,
            calls_at_once: loaded.calls_at_once,
            calls_waiting: loaded.calls_waiting,
            withheld: loaded.withheld.clone(),
        };
        Self { loaded: Rc::new(made), driver: RefCell::new(None) }
    }

    /// Stops this module's instance now: guest code running is interrupted at the next tick of the
    /// engine's epoch, a guest waiting is dropped with its instance, and every call in flight on it fails.
    /// No instance of this module starts after; a module made from it (`restarting`) starts its own.
    pub fn stop(&self) {
        self.loaded.stopping.stop();
        self.driver.borrow_mut().take();
    }

    /// How many instances this module, and every module made from its compile, made, and how many still run.
    pub fn instances(&self) -> InstanceCount {
        let instances = &self.loaded.instances;
        InstanceCount { made: instances.made.load(Ordering::SeqCst), alive: instances.alive.load(Ordering::SeqCst) }
    }

    /// How many calls wait for a place on an instance of this module, or of any module made from its compile.
    pub fn calls_waiting(&self) -> usize {
        self.loaded.instances.waiting.load(Ordering::SeqCst)
    }

    /// Calls `handle` once with one adapter-protocol envelope, on the
    /// module's instance (started now if none is running), and answers the
    /// module's answer envelope. Must run inside a `LocalSet`. It lends no
    /// module state.
    pub async fn call(&self, tenant: &str, envelope: &[u8]) -> Result<Vec<u8>, ComponentError> {
        let files = FilesLending::Refused("this call is lent no files".to_owned());
        self.call_with(Calling { tenant, envelope, header: None, lending: Lending::refusing("this call lends no module state"), files, limits: RequestLimits::NotCounted, lent: None }).await
    }

    /// `call`, whose requests carry `calling.header` when it has one, and
    /// whose handle reaches `calling.lending` when the component keeps state.
    pub async fn call_with(&self, calling: Calling<'_>) -> Result<Vec<u8>, ComponentError> {
        match self.loaded.contract {
            Contract::Adapter => {}
            Contract::Role { .. } => return Err(self.loaded_for_another()),
        }
        let Calling { tenant, envelope, header, lending, files, limits, lent } = calling;
        let lending = match &self.loaded.declared.state {
            Declaration::NotDeclared(why) => Lending { state: StateAccess::Refused(why.clone()), run: lending.run },
            Declaration::Declared => lending,
        };
        let files = match &self.loaded.declared.files {
            Declaration::NotDeclared(why) => FilesLending::Refused(why.clone()),
            Declaration::Declared => files,
        };
        self.send(Asked { tenant: tenant.to_owned(), envelope: utf8(envelope)?, header, lending, files, limits, lent }).await
    }

    /// Calls the role's `handle` once with one slot request, on the module's
    /// instance (started now if none is running), and answers the module's
    /// answer. Must run inside a `LocalSet`.
    pub async fn call_role(&self, envelope: &[u8]) -> Result<Vec<u8>, ComponentError> {
        match self.loaded.contract {
            Contract::Adapter => return Err(self.loaded_for_another()),
            Contract::Role { .. } => {}
        }
        let lending = Lending::refusing("a module that fills a role keeps no module state");
        let files = FilesLending::Refused("a module that fills a role is lent no files".to_owned());
        self.send(Asked { tenant: String::new(), envelope: utf8(envelope)?, header: None, lending, files, limits: RequestLimits::NotCounted, lent: None }).await
    }

    fn loaded_for_another(&self) -> ComponentError {
        ComponentError::Load(format!("this module was loaded for the {} contract", self.loaded.contract.name()))
    }

    async fn send(&self, asked: Asked) -> Result<Vec<u8>, ComponentError> {
        let (answer, answered) = oneshot::channel();
        self.instance().send(Job { asked, sent: Instant::now(), answer }).unwrap_or_else(|unsent| {
            let _ = unsent.0.answer.send(Err(ComponentError::Crashed("the instance stopped".to_owned())));
        });
        let answer = match answered.await {
            Ok(answer) => answer.map(String::into_bytes),
            Err(_) => Err(ComponentError::Crashed("the instance stopped before it answered".to_owned())),
        };
        match self.loaded.withheld.as_ref().and_then(|withheld| withheld.take_unwritten()) {
            Some(unrecorded) => Err(unrecorded),
            None => answer,
        }
    }

    /// Whether calls of this module are lent files: its component imports them and its package
    /// declared `files` (`Loading::declared`).
    pub fn keeps_files(&self) -> bool {
        match self.loaded.declared.files {
            Declaration::Declared => self.loaded.capabilities.files,
            Declaration::NotDeclared(_) => false,
        }
    }

    /// Whether calls of this module are lent module state: its component has the handle for it and its
    /// package declared state (`Loading::declared`).
    pub fn keeps_state(&self) -> bool {
        match self.loaded.declared.state {
            Declaration::Declared => self.loaded.capabilities.call_handle,
            Declaration::NotDeclared(_) => false,
        }
    }

    /// What the component takes from its host, read from its imports.
    pub fn capabilities(&self) -> Capabilities {
        self.loaded.capabilities
    }

    /// Every interface the component exports, by its whole name, as `exports_of` reads them.
    pub fn exports(&self) -> Vec<String> {
        self.loaded.component.component_type().exports(&self.loaded.engine).map(|(name, _)| name.to_owned()).collect()
    }

    /// The hosts the module was loaded to reach.
    pub fn reaches(&self) -> &Reaches {
        &self.loaded.reaches
    }

    /// Whether the module could itself reach `uri` through `wasi:http`, in a call whose credential lends
    /// `call`: an http or https URL to a host it may reach. A URL the module hands its host to fetch (a
    /// file's) is fetched only when this holds for the call that answered it, so the host never reaches
    /// further for it than that call could.
    pub fn may_reach(&self, uri: &http::Uri, call: Option<&Origin>) -> bool {
        let web = uri.scheme() == Some(&http::uri::Scheme::HTTP) || uri.scheme() == Some(&http::uri::Scheme::HTTPS);
        web && self.loaded.reaches.allow(uri, call)
    }

    /// The lines logged so far, by every instance, oldest first, at most `LOG_LINES` and a line that
    /// counts those dropped; taking them empties the log.
    pub fn take_logs(&self) -> Vec<LogLine> {
        self.loaded.logs.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take()
    }

    /// The running instance's queue, or a fresh instance's when the last one
    /// stopped.
    fn instance(&self) -> mpsc::UnboundedSender<Job> {
        let mut driver = self.driver.borrow_mut();
        if self.loaded.stopping.is_stopped() {
            // A closed queue: the call is answered that the instance stopped.
            return mpsc::unbounded_channel().0;
        }
        if let Some(jobs) = driver.as_ref().filter(|jobs| !jobs.is_closed()) {
            return jobs.clone();
        }
        let (jobs, queue) = mpsc::unbounded_channel();
        tokio::task::spawn_local(drive(self.loaded.clone(), queue));
        *driver = Some(jobs.clone());
        jobs
    }
}

impl Drop for ComponentModule {
    fn drop(&mut self) {
        let alive = {
            let mut tables = self.loaded.tables.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            tables.dropped = true;
            std::mem::take(&mut tables.alive)
        };
        for table in alive.iter().filter_map(Weak::upgrade) {
            table.close(Closed::Unloaded);
        }
    }
}

/// How a call ended, for the instance.
enum Ended {
    /// Answered: the instance carries on.
    Done,
    /// Past its deadline while it waited: the instance takes no new call, and ends as the calls still on it do.
    PastDeadline,
    /// The instance is no use any more: every other call in flight on it fails with this.
    Fatal(ComponentError),
}

/// When the instance's own loop last had a turn. The loop is polled whenever
/// no guest code is running; while one guest call keeps the thread, it is
/// not, so this stands still.
#[derive(Clone)]
struct Turns(Arc<Mutex<Instant>>);

impl Turns {
    fn now() -> Self {
        Self(Arc::new(Mutex::new(Instant::now())))
    }

    fn mark(&self) {
        *self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Instant::now();
    }

    fn since(&self) -> Duration {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).elapsed()
    }
}

/// `inner`, marking each turn the instance's loop is given.
struct Marking<F> {
    turns: Turns,
    inner: Pin<Box<F>>,
}

impl<F: Future> Future for Marking<F> {
    type Output = F::Output;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<F::Output> {
        self.turns.mark();
        self.inner.as_mut().poll(cx)
    }
}

/// One instance, serving the queue until a call is fatal to it, every sender is gone, or a call on it
/// passed its deadline; then serving the calls still in flight until they end.
async fn drive(loaded: Rc<Loaded>, mut queue: mpsc::UnboundedReceiver<Job>) {
    let Some(first) = queue.recv().await else { return };
    let Some(table) = loaded.table() else {
        return refuse_all(first, queue, ComponentError::Crashed("the module was dropped before its instance started".to_owned())).await;
    };
    // A start that waits on a host call is not stopped by the epoch check,
    // which counts only a guest that keeps the thread.
    let started = tokio::time::timeout(loaded.deadline, instantiate(&loaded, table.clone())).await.unwrap_or(Err(ComponentError::TimedOut(loaded.deadline)));
    let (mut store, entry) = match started {
        Ok(started) => started,
        Err(error) => {
            table.close(Closed::Unloaded);
            return refuse_all(first, queue, error).await;
        }
    };
    // Dropped with the store as this task ends, or as its task set is dropped.
    let running = Running::start(&loaded.instances);
    let running_instances = loaded.instances.clone();
    // The answers owed, kept outside the instance's run so a failing run
    // still answers each of them with why.
    let owed: Rc<RefCell<HashMap<u64, oneshot::Sender<Result<String, ComponentError>>>>> = Rc::default();
    let deadline = loaded.deadline;
    let (turns, stopped, lent) = (store.data().turns.clone(), store.data().stopped.clone(), store.data().hooks.lent.clone());
    let out_of_memory = store.data().memory.passed.clone();
    let ever_lent = store.data().hooks.ever_lent.clone();
    let live = store.data().hooks.live.clone();
    let handles = store.data().handles.clone();
    let logs = loaded.logs.clone();
    let calls_in_flight = store.data().calls.clone();
    let stopping = loaded.stopping.clone();
    let own_stop = store.data().own_stop.clone();
    let base_url_override = loaded.base_url_override.as_deref();
    let memory_limit = loaded.memory_limit;
    let request_bounds = loaded.request_bounds;
    let calls_at_once = loaded.calls_at_once;
    let calls_waiting = loaded.calls_waiting;
    // Whether the module's own code trapped, which its connections are closed for, whatever else held.
    let trapped = std::cell::Cell::new(false);
    let failed = |trap: &wasmtime::Error| {
        if stopping.is_stopped() {
            return stopped_by_its_host();
        }
        if own_stop.is_stopped() {
            return another_ran_past(deadline);
        }
        match (stopped.load(Ordering::Relaxed), out_of_memory.load(Ordering::Relaxed)) {
            (true, _) => ComponentError::TimedOut(deadline),
            (false, true) => ComponentError::OutOfMemory(memory_limit),
            (false, false) => {
                trapped.set(true);
                ComponentError::Crashed(trap.root_cause().to_string())
            }
        }
    };
    // Whether a call on it passed its deadline, so its connections are closed for that reason as it ends.
    let old = std::cell::Cell::new(false);
    // Calls waiting for a place, kept outside the instance's run like `owed`, so an instance that ends answers them with why.
    let mut backlog = std::collections::VecDeque::new();
    let run = {
        let queue = &mut queue;
        let waiting = &mut backlog;
        let owed = owed.clone();
        let stopping = stopping.clone();
        let own_stop = own_stop.clone();
        let calls_in_flight = calls_in_flight.clone();
        let (failed, running, old) = (&failed, &running, &old);
        store.run_concurrent(async move |accessor| {
            let serving = async {
                let mut next_id = 0u64;
                let mut in_flight = FuturesUnordered::new();
                let mut call = |job: Job, left: Duration| {
                    let Job { asked: Asked { tenant, envelope, header, lending, files, limits, lent: lent_origin }, answer, .. } = job;
                    let id = next_id;
                    next_id += 1;
                    owed.borrow_mut().insert(id, answer);
                    let owed = owed.clone();
                    let lent = lent.clone();
                    let ever_lent = ever_lent.clone();
                    let counted = Counted::default();
                    let ending = watch::channel(Ending::Open).0;
                    let live = live.clone();
                    live.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).insert(id, LiveCall { lent: lent_origin, ..LiveCall::new(counted.clone(), ending.clone(), limits, request_bounds) });
                    // Every call is told its id, lent a header or not. The user's base address goes with it, as a
                    // module built before calls were named reads it from here, and only from here, once it is told an id.
                    if let Some(header) = header {
                        ever_lent.store(true, Ordering::Relaxed);
                        lent.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).insert(id.to_string(), LentCall::new(header));
                    }
                    let envelope = with_host_part(&envelope, &id.to_string(), base_url_override);
                    let opened = match entry {
                        Entry::Plain(_) | Entry::Role(_) => None,
                        Entry::Scoped(_) => handles.open(lending, files, logs.clone(), counted.clone()),
                    };
                    let calls_in_flight = calls_in_flight.clone();
                    calls_in_flight.began(id, left);
                    async move {
                        let called = match (entry, &opened) {
                            (Entry::Plain(handle), _) => tokio::time::timeout(left, handle.call_concurrent(accessor, (tenant, envelope))).await,
                            (Entry::Role(handle), _) => tokio::time::timeout(left, handle.call_concurrent(accessor, (envelope,))).await,
                            (Entry::Scoped(handle), Some(opened)) => {
                                tokio::time::timeout(left, handle.call_concurrent(accessor, (opened.handle(), tenant, envelope))).await
                            }
                            // Fatal, so the next call starts a fresh instance,
                            // which numbers its handles afresh.
                            (Entry::Scoped(_), None) => Ok(Err(wasmtime::format_err!("this instance has lent every handle number it has"))),
                        };
                        let cut_short = counted.cut_short.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
                        // A call past its time limit closes its handle saying so: a `put` it was
                        // waiting on is told the time was met.
                        match (&called, opened) {
                            (Err(_), Some(opened)) => opened.passed_its_time(deadline),
                            (Ok(_), opened) | (Err(_), opened @ None) => drop(opened),
                        }
                        calls_in_flight.ended(id);
                        live.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).remove(&id);
                        ending.send_replace(if called.is_err() { Ending::PastDeadline } else { Ending::Returned });
                        let ended = lent.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).remove(&id.to_string());
                        // A call that answered may leave a request of its own to end; one past its deadline may not.
                        if let (Err(_), Some(ended)) = (&called, ended) {
                            ended.past_deadline.send_replace(true);
                        }
                        let (answer, ended) = match called {
                            Ok(Ok((answer,))) => match cut_short {
                                Some(cut) if answers_failure(&answer) => (Err(ComponentError::FailedAfterReadCutShort { answer, cut }), Ended::Done),
                                Some(cut) => (Err(ComponentError::ReadCutShort(cut)), Ended::Done),
                                None => (Ok(answer), Ended::Done),
                            },
                            Ok(Err(trap)) => {
                                let why = failed(&trap);
                                let others = match &why {
                                    ComponentError::TimedOut(_) | ComponentError::WaitedOut(_) => another_ran_past(deadline),
                                    ComponentError::Load(_) | ComponentError::Crashed(_) | ComponentError::OutOfMemory(_) | ComponentError::Busy { .. } | ComponentError::NotSent(_) | ComponentError::ReadCutShort(_) | ComponentError::FailedAfterReadCutShort { .. } | ComponentError::Unrecorded(_) => {
                                        ComponentError::Crashed("an earlier call crashed the instance".to_owned())
                                    }
                                };
                                (Err(why), Ended::Fatal(others))
                            }
                            // Its guest is waiting, not running: its code may run on while the calls
                            // still on the instance do, and no longer.
                            Err(_) => (Err(ComponentError::TimedOut(deadline)), Ended::PastDeadline),
                        };
                        if let Some(owed) = owed.borrow_mut().remove(&id) {
                            let _ = owed.send(answer);
                        }
                        ended
                    }
                };
                // Calls past the bound wait here, in the order sent. A call's deadline counts from when it was sent.
                // The call that started the instance is timed from when the instance is made: the start has its own time limit.
                waiting.push_back(Job { sent: Instant::now(), ..first });
                // Once every sender is gone, or a call passed its deadline (the queue is closed then), the instance
                // serves the calls in flight and those already sent, then ends.
                let mut open = true;
                let mut counted = WaitingCount { instances: &running_instances, shown: 0 };
                loop {
                    sweep(waiting, deadline);
                    while calls_at_once.is_none_or(|most| in_flight.len() < most) {
                        let Some(job) = waiting.pop_front() else { break };
                        if let Some((job, left)) = turn_of(job, deadline) {
                            in_flight.push(call(job, left));
                        }
                    }
                    counted.set(waiting.len());
                    if !open && in_flight.is_empty() && waiting.is_empty() {
                        return ComponentError::Crashed("the instance stopped".to_owned());
                    }
                    // A waiting call ends at its own deadline, whether or not a place has freed by then.
                    let next_expiry = waiting.iter().map(|job| job.sent + deadline).min();
                    tokio::select! {
                        biased;
                        () = stopping.stopped() => {
                            queue.close();
                            return stopped_by_its_host();
                        }
                        () = own_stop.stopped() => {
                            queue.close();
                            return another_ran_past(deadline);
                        }
                        () = async {
                            match next_expiry {
                                Some(at) => tokio::time::sleep_until(tokio::time::Instant::from_std(at)).await,
                                None => std::future::pending().await,
                            }
                        } => {}
                        job = queue.recv(), if open => match job {
                            Some(job) => {
                                sweep(waiting, deadline);
                                match calls_waiting.filter(|most| waiting.len() >= *most) {
                                    Some(_) => {
                                        let _ = job.answer.send(Err(ComponentError::Busy { running: in_flight.len(), waiting: waiting.len() }));
                                    }
                                    None => waiting.push_back(job),
                                }
                            }
                            None => open = false,
                        },
                        Some(ended) = in_flight.next(), if !in_flight.is_empty() => match ended {
                            Ended::Fatal(why) => {
                                queue.close();
                                return why;
                            }
                            Ended::PastDeadline if !old.get() => {
                                old.set(true);
                                // The module's next call starts a fresh instance; one sent before this was seen is served here, in its turn.
                                queue.close();
                                running.made_old(own_stop.clone());
                            }
                            Ended::PastDeadline | Ended::Done => {}
                        }
                    }
                }
            };
            Marking { turns, inner: Box::pin(serving) }.await
        })
    };
    let why = match run.await {
        Ok(why) => why,
        Err(trap) => failed(&trap),
    };
    table.close(match (trapped.get(), old.get()) {
        (true, _) => Closed::Trapped,
        (false, true) => Closed::TimeLimit,
        (false, false) => Closed::Unloaded,
    });
    // A call that waited for a place, or was sent as the instance ended, is answered with the reason, not left to a dropped channel.
    queue.close();
    while let Ok(job) = queue.try_recv() {
        backlog.push_back(job);
    }
    let never_sent = ComponentError::NotSent(why.to_string());
    for job in backlog {
        let _ = job.answer.send(Err(never_sent.clone()));
    }
    for (id, owed) in owed.borrow_mut().drain() {
        // A call that had itself run out its time is told so, whatever ended the instance.
        let answer = if calls_in_flight.is_past(id) { ComponentError::TimedOut(deadline) } else { why.clone() };
        let _ = owed.send(Err(answer));
    }
}

/// What the other calls in flight on an instance are answered when one call on it ran past `deadline`.
fn another_ran_past(deadline: Duration) -> ComponentError {
    ComponentError::Crashed(format!("another call on this copy of the module ran past its {}s deadline, so the copy was stopped", deadline.as_secs_f64()))
}

/// What the calls in flight on an instance its host stopped are answered.
fn stopped_by_its_host() -> ComponentError {
    ComponentError::Crashed("listen-fire stopped this copy of the module".to_owned())
}

/// Whether `answer` is an envelope that says the call failed. One that is not an envelope is not
/// taken for a failure.
fn answers_failure(answer: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(answer).ok().and_then(|envelope| envelope.get("ok").and_then(serde_json::Value::as_bool)) == Some(false)
}

/// Takes out of the waiting calls each whose caller is gone, and answers each past its deadline as `turn_of` does,
/// so none holds its envelope until a place frees. The others keep their order.
fn sweep(waiting: &mut std::collections::VecDeque<Job>, deadline: Duration) {
    for job in std::mem::take(waiting) {
        if let Some((job, _)) = turn_of(job, deadline) {
            waiting.push_back(job);
        }
    }
}

/// A queued call at its turn: its caller is gone, or its deadline (counted from when it was sent) has ended, and
/// it is dropped with what it carried and never run; else it runs, for the time its deadline has left.
fn turn_of(job: Job, deadline: Duration) -> Option<(Job, Duration)> {
    if job.answer.is_closed() {
        return None;
    }
    let left = deadline.saturating_sub(job.sent.elapsed());
    if left.is_zero() {
        let _ = job.answer.send(Err(ComponentError::WaitedOut(deadline)));
        return None;
    }
    Some((job, left))
}

/// Answers `first` and every call queued behind it with `error`; no instance serves them.
async fn refuse_all(first: Job, mut queue: mpsc::UnboundedReceiver<Job>, error: ComponentError) {
    let _ = first.answer.send(Err(error.clone()));
    queue.close();
    while let Some(job) = queue.recv().await {
        let _ = job.answer.send(Err(error.clone()));
    }
}

/// The `handle` a component exports: the plain adapter's; for a component
/// that keeps state, the one that also takes the call's handle; or a role's,
/// which takes the slot request alone.
#[derive(Clone, Copy)]
enum Entry {
    Plain(TypedFunc<(String, String), (String,)>),
    Scoped(TypedFunc<(Resource<state::CallCtx>, String, String), (String,)>),
    Role(TypedFunc<(String,), (String,)>),
}

/// A fresh instance with its own memory, and its `handle`.
async fn instantiate(loaded: &Loaded, net: Arc<net::Table>) -> Result<(Store<Guest>, Entry), ComponentError> {
    let guest = Guest {
        table: ResourceTable::new(),
        wasi: WasiCtx::builder().build(),
        http: WasiHttpCtx::new(),
        hooks: Hooks { reaches: loaded.reaches.clone(), lent: Lent::default(), ever_lent: Arc::default(), live: Live::default(), module: loaded.module.clone(), sent_limit: loaded.sent_limit, deadline: loaded.deadline, bounds: loaded.request_bounds, logs: loaded.logs.clone(), withheld: loaded.withheld.clone() },
        logs: loaded.logs.clone(),
        base_url_override: loaded.base_url_override.clone(),
        turns: Turns::now(),
        stopped: Arc::default(),
        calls: CallsInFlight::default(),
        stopping: loaded.stopping.clone(),
        own_stop: Arc::default(),
        handles: Arc::default(),
        net,
        models: host_models::Asking::new(loaded.models.clone()),
        memory: Memory { most: loaded.memory_limit, passed: Arc::default() },
    };
    let mut store = Store::new(&loaded.engine, guest);
    store.limiter(|guest| &mut guest.memory);
    // Every tick a running guest yields to the runtime, so a module that
    // computes for long cannot hold the thread. A running guest traps, and
    // the instance goes with it, once its host stopped the module or this
    // instance, once it has run a whole deadline without once waiting (the
    // instance's loop had no turn), or once every call in flight on it is past
    // its deadline (no call's own timer is polled while the guest runs), as
    // none is left to wait for. A call merely waiting is timed by its own timer.
    let deadline = loaded.deadline;
    store.set_epoch_deadline(1);
    store.epoch_deadline_callback(move |store| {
        let guest = store.data();
        let stopped = guest.stopping.is_stopped() || guest.own_stop.is_stopped();
        if stopped || guest.turns.since() > deadline || guest.calls.every_one_past() {
            guest.stopped.store(true, Ordering::Relaxed);
            return Ok(UpdateDeadline::Interrupt);
        }
        Ok(UpdateDeadline::Yield(1))
    });
    let instance = loaded
        .linker
        .instantiate_async(&mut store, &loaded.component)
        .await
        .map_err(|e| ComponentError::load("instantiating", e))?;
    let exported = match (&loaded.contract, loaded.capabilities.call_handle) {
        (Contract::Adapter, true) => state::SCOPED_ADAPTER,
        (Contract::Adapter, false) => ADAPTER,
        (Contract::Role { export }, _) => export.as_str(),
    };
    let handle = instance
        .get_export_index(&mut store, None, exported)
        .and_then(|adapter| instance.get_export_index(&mut store, Some(&adapter), HANDLE))
        .ok_or_else(|| ComponentError::Load(format!("the component exports no {exported}#{HANDLE}")))?;
    let reading = |e| ComponentError::load(&format!("reading {exported}#{HANDLE}"), e);
    let entry = match (&loaded.contract, loaded.capabilities.call_handle) {
        (Contract::Adapter, true) => Entry::Scoped(instance.get_typed_func(&mut store, handle).map_err(reading)?),
        (Contract::Adapter, false) => Entry::Plain(instance.get_typed_func(&mut store, handle).map_err(reading)?),
        (Contract::Role { .. }, _) => Entry::Role(instance.get_typed_func(&mut store, handle).map_err(reading)?),
    };
    Ok((store, entry))
}

/// The store's state: WASI's, the hosts the module may reach, and what the
/// host lends it.
struct Guest {
    table: ResourceTable,
    wasi: WasiCtx,
    http: WasiHttpCtx,
    hooks: Hooks,
    logs: Arc<Mutex<Logs>>,
    base_url_override: Option<String>,
    turns: Turns,
    /// Set once a running guest was interrupted.
    stopped: Arc<AtomicBool>,
    calls: CallsInFlight,
    stopping: Arc<Stopping>,
    /// This instance's own stop: it is the oldest of too many old ones.
    own_stop: Arc<Stopping>,
    /// The handles of the calls in flight that keep state.
    handles: Arc<state::Handles>,
    /// The instance's lent connections.
    net: Arc<net::Table>,
    /// The instance's lent model calls.
    models: host_models::Asking,
    memory: Memory,
}

/// Holds an instance's memory to `most` bytes. A growth past it traps the instance, so the call fails
/// by name and the next call starts a fresh instance, rather than the guest's allocator failing in a
/// way the guest may not report.
struct Memory {
    most: usize,
    passed: Arc<AtomicBool>,
}

impl wasmtime::ResourceLimiter for Memory {
    fn memory_growing(&mut self, _current: usize, desired: usize, _maximum: Option<usize>) -> wasmtime::Result<bool> {
        if desired > self.most {
            self.passed.store(true, Ordering::Relaxed);
            return Err(wasmtime::format_err!("the instance asked for {desired} bytes of memory, past its {} bytes", self.most));
        }
        Ok(true)
    }

    fn table_growing(&mut self, _current: usize, _desired: usize, _maximum: Option<usize>) -> wasmtime::Result<bool> {
        Ok(true)
    }
}

impl WasiView for Guest {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView { ctx: &mut self.wasi, table: &mut self.table }
    }
}

impl WasiHttpView for Guest {
    fn http(&mut self) -> WasiHttpCtxView<'_> {
        WasiHttpCtxView { ctx: &mut self.http, table: &mut self.table, hooks: &mut self.hooks }
    }
}

struct Hooks {
    reaches: Arc<Reaches>,
    lent: Lent,
    /// Set when this instance first lends a header and never cleared: from then on a request naming
    /// a call that is not in flight is refused, even one naming an id that has since left `lent`
    /// (a call past its deadline keeps running).
    ever_lent: Arc<AtomicBool>,
    /// Every call in flight on this instance, lent a header or not: what a request's body is counted against.
    live: Live,
    module: Arc<str>,
    sent_limit: u64,
    /// How long a call lasts: its requests ask for a place no later than that.
    deadline: Duration,
    /// How long a counted request waits for a place, and how many of one call ask at once.
    bounds: RequestBounds,
    /// Where a refusal to place a request is told to the module.
    logs: Arc<Mutex<Logs>>,
    /// Set only in the kit's own project (`Loading::withholding`).
    withheld: Option<Arc<Withheld>>,
}

/// Whose a request is, by the `lf-call` header a call's `ctx.fetch` names its id in.
enum Whose {
    /// No call's in particular: it names none, or names a call in flight that was lent no header, and
    /// goes out as it is.
    Unnamed,
    /// A call in flight's, lent a header: it goes out with that call's header, and is cut if the call passes its deadline.
    InFlight(watch::Receiver<bool>),
    /// A call that has ended (or an id this instance never lent), on an instance that lends headers: it is refused.
    Ended,
}

/// What an instance knows of its calls when a request names one.
struct Calls<'a> {
    lent: &'a Lent,
    live: &'a Live,
    ever_lent: &'a AtomicBool,
}

/// Takes the `lf-call` header off a request, whatever it holds, and puts in its place the header its call was
/// lent, when it was lent one. A request naming a call in flight that was lent none is an ordinary request.
/// Once the instance has lent any header, a request naming a call that is not in flight (or writing the
/// name some other way) is refused; before then it goes out as an ordinary request.
fn swap_call_header(headers: &mut http::HeaderMap, calls: &Calls<'_>) -> Whose {
    let named = named_call(headers);
    if headers.remove(CALL_HEADER).is_none() {
        return Whose::Unnamed;
    }
    if let Some(id) = named {
        let lent = calls.lent.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(call) = lent.get(&id.to_string()) {
            let (name, value) = call.header.clone();
            headers.insert(name, value);
            return Whose::InFlight(call.past_deadline.subscribe());
        }
        drop(lent);
        if calls.live.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).contains_key(&id) {
            return Whose::Unnamed;
        }
    }
    if calls.ever_lent.load(Ordering::Relaxed) { Whose::Ended } else { Whose::Unnamed }
}

/// `envelope` (a JSON object) with the host part lending the call `id`, and
/// the user's base URL: a module lent a part reads its base URL there.
fn with_host_part(envelope: &str, id: &str, base_url_override: Option<&str>) -> String {
    let Some(members) = envelope.trim_start().strip_prefix('{') else { return envelope.to_owned() };
    let base_url = base_url_override.map(|url| format!(r#","baseUrlOverride":{}"#, json_string(url))).unwrap_or_default();
    let more = if members.trim_start().starts_with('}') { "" } else { "," };
    format!(r#"{{"{HOST_PART}":{{"call":{}{base_url}}}{more}{members}"#, json_string(id))
}

fn json_string(text: &str) -> String {
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push('"');
    for c in text.chars() {
        match c {
            '"' => quoted.push_str("\\\""),
            '\\' => quoted.push_str("\\\\"),
            c if u32::from(c) < 0x20 => quoted.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

type Io = Box<dyn Future<Output = wasmtime_wasi_http::Result<()>> + Send>;
type Sent = Box<dyn Future<Output = wasmtime_wasi_http::Result<(http::Response<WasiBody>, Io)>> + Send>;

impl WasiHttpHooks for Hooks {
    // `HttpRequestDenied` comes from here alone: wasmtime's own send path
    // never answers it, so the module reads it as this refusal and no other.
    fn send_request(
        &mut self,
        mut request: http::Request<WasiBody>,
        options: Option<RequestOptions>,
        processed: Io,
    ) -> Sent {
        let named = named_call(request.headers());
        let call = lent_to_the_call(&self.live, named);
        if !self.reaches.allow(request.uri(), call.as_ref()) {
            let mut logs = self.logs.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            match &self.withheld {
                None => logs.push("warn".to_owned(), refused_request(request.uri(), &self.reaches, named)),
                Some(withheld) => {
                    logs.push("warn".to_owned(), withheld_request(request.uri()));
                    if let Err(e) = withheld.write(&withheld.line(request.method(), request.uri(), call.as_ref())) {
                        logs.push("warn".to_owned(), format!("listen-fire could not write the refused request to {}: {e}", withheld.log.display()));
                    }
                }
            }
            return Box::new(async { Err(wasmtime_wasi_http::Error::HttpRequestDenied) });
        }
        if holds_user_info(request.uri()) {
            self.logs.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).push("warn".to_owned(), refused_user_info(request.uri()));
            return Box::new(async { Err(wasmtime_wasi_http::Error::HttpRequestDenied) });
        }
        let host = request.uri().host().unwrap_or_default().to_owned();
        let declared = match declared_length(request.headers()) {
            LengthHeaders::None => None,
            LengthHeaders::Length(declared) => Some(declared),
            LengthHeaders::Disagree => return Box::new(async { Err(wasmtime_wasi_http::Error::InternalError(Some(LENGTHS_DISAGREE.to_owned()))) }),
        };
        // What is counted is the body's bytes. The address and the headers are not.
        let Charged { counted, endings } = match whose_request(&self.live, named) {
            Belongs::NoCall => {
                let refused = no_live_call(&host, &self.module);
                return Box::new(async move { Err(wasmtime_wasi_http::Error::InternalError(Some(refused))) });
            }
            Belongs::Charged(charged) => charged,
        };
        let left = counted.iter().map(|call| self.sent_limit.saturating_sub(call.sent.load(Ordering::Relaxed))).min().unwrap_or(0);
        if declared.is_some_and(|declared| declared > left) {
            // Nothing was sent, so this is a refusal and no cut: the call does not owe a "may have applied".
            return Box::new(async { Err(wasmtime_wasi_http::Error::InternalError(Some(files::bytes_a_call()))) });
        }
        // Every body is counted whatever length it declares: a declared length is the module's word.
        let limit = self.sent_limit;
        request = request.map(|body| http_body_util::BodyExt::boxed_unsync(Counting { body, counted, limit, host, cut: false }));
        let mut ends = Ends { endings, past_deadline: None, placed_under: None };
        match swap_call_header(request.headers_mut(), &Calls { lent: &self.lent, live: &self.live, ever_lent: &self.ever_lent }) {
            Whose::Unnamed => {}
            Whose::Ended => return Box::new(async { Err(wasmtime_wasi_http::Error::InternalError(Some(CALL_ENDED.to_owned()))) }),
            Whose::InFlight(past_deadline) => ends.past_deadline = Some(past_deadline),
        }
        let placing = match gating_of(&self.live, named, self.deadline, self.bounds) {
            Gating::NotCounted => None,
            Gating::Counted(placing) => Some(placing),
            Gating::Refused(refused) => return Box::new(async move { Err(wasmtime_wasi_http::Error::InternalError(Some(refused.to_owned()))) }),
            Gating::TooManyWaiting(most) => {
                let refused = format!("listen-fire refused this request at once, unsent: {most} requests of its call were already waiting for a place");
                self.logs.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).push("warn".to_owned(), refused);
                return Box::new(async { Err(wasmtime_wasi_http::Error::ConnectionLimitReached) });
            }
        };
        Box::new(sent_when_placed(Sending { request, options, processed }, placing, ends, self.logs.clone()))
    }
}

/// The signals that end a request: each call it is charged to returning or passing its deadline (the
/// request ends with the last of several), the deadline of the call whose lent header it went out with,
/// and the end of the call it asked a place under.
#[derive(Clone)]
struct Ends {
    endings: Vec<watch::Receiver<Ending>>,
    past_deadline: Option<watch::Receiver<bool>>,
    /// A counted request's place is on the ticket of the call it asked under, and that ticket ends with the
    /// call, giving the place back: the request ends then, though another call it is charged to runs on.
    placed_under: Option<watch::Receiver<Ending>>,
}

impl Ends {
    /// Resolves when the request is to end, with what it is then told. A sender gone without a word is an end.
    async fn ended(&mut self) -> &'static str {
        let calls = futures::future::join_all(self.endings.iter_mut().map(async |ending| ending.wait_for(|ending| *ending != Ending::Open).await.map_or(Ending::Returned, |ended| *ended)));
        let deadline = async {
            match self.past_deadline.as_mut() {
                Some(past_deadline) => past_deadline.wait_for(|past| *past).await.is_ok(),
                None => false,
            }
        };
        let placed_under = async {
            match self.placed_under.as_mut() {
                Some(ending) => Some(ending.wait_for(|ending| *ending != Ending::Open).await.map_or(Ending::Returned, |ended| *ended)),
                None => None,
            }
        };
        tokio::select! {
            ended = calls => if ended.contains(&Ending::PastDeadline) { CALL_PAST_DEADLINE } else { CALL_ENDED },
            true = deadline => CALL_PAST_DEADLINE,
            Some(ended) = placed_under => if ended == Ending::PastDeadline { CALL_PAST_DEADLINE } else { CALL_ENDED },
        }
    }
}

/// A request ready to go out.
struct Sending {
    request: http::Request<WasiBody>,
    options: Option<RequestOptions>,
    processed: Io,
}

/// `sending`, sent once its call's gate has given it a place (when the call is counted). The wait ends with the
/// calls the request belongs to; a request the gate refuses is never sent and fails as a connection limit
/// reached, its reason in the module's log. The place is released when the request fails or is dropped, and
/// is told the answer's status when its head arrives.
async fn sent_when_placed(sending: Sending, placing: Option<Placing>, mut ends: Ends, logs: Arc<Mutex<Logs>>) -> wasmtime_wasi_http::Result<(http::Response<WasiBody>, Io)> {
    let place = match placing {
        None => None,
        Some(placing) => {
            ends.placed_under = Some(placing.ending.clone());
            let placed = tokio::select! {
                placed = placing.ask() => placed,
                said = ends.ended() => return Err(wasmtime_wasi_http::Error::InternalError(Some(said.to_owned()))),
            };
            match placed {
                Ok(place) => Some(place),
                Err(refused) => {
                    logs.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).push("warn".to_owned(), refused.text().to_owned());
                    return Err(wasmtime_wasi_http::Error::ConnectionLimitReached);
                }
            }
        }
    };
    let Sending { request, options, processed } = sending;
    let sent = Pin::from(wasmtime_wasi_http::default_hooks().send_request(request, options, processed));
    ending_with_its_calls(sent, ends, place).await
}

/// `sent`, and the connection that carries its body and its answer, cut when the calls it belongs to end:
/// the body stops, the connection is dropped and nothing is counted after.
async fn ending_with_its_calls(sent: Pin<Sent>, mut ends: Ends, place: Option<Box<dyn Admitted>>) -> wasmtime_wasi_http::Result<(http::Response<WasiBody>, Io)> {
    let mut for_io = ends.clone();
    let (response, io) = tokio::select! {
        sent = sent => sent?,
        said = ends.ended() => return Err(wasmtime_wasi_http::Error::InternalError(Some(said.to_owned()))),
    };
    if let Some(place) = place {
        let retry_after = response.headers().get(http::header::RETRY_AFTER).and_then(|value| value.to_str().ok());
        place.answered(response.status().as_u16(), retry_after);
    }
    let io = Pin::from(io);
    let io: Io = Box::new(async move {
        tokio::select! {
            done = io => done,
            said = for_io.ended() => Err(wasmtime_wasi_http::Error::InternalError(Some(said.to_owned()))),
        }
    });
    Ok((response, io))
}

#[cfg(test)]
mod tests {
    use super::{
        Belongs, Calls, Counted, Ending, Gating, LOG_LINE_BYTES, LOG_LINES, LengthHeaders, Lent, LentCall, Live, LiveCall, Logs, Origin, Reaches, RequestBounds, RequestLimits, Whose, charge, declared_length, named_call, swap_call_header, whose_request,
        gating_of, holds_user_info, lent_to_the_call, refused_request, refused_user_info, with_host_part, ComponentError, FilesLending, Job, Lending, Withheld, turn_of,
    };

    #[test]
    fn a_withheld_line_holds_the_origin_and_path_only_and_an_address_with_no_origin_holds_nothing_of_it() {
        let withheld = Withheld { log: std::path::PathBuf::from("kit-withheld.jsonl"), declared: Reaches { declared: vec!["api.x".into()], origins: Vec::new(), address_field: None, any_host: false }, unwritten: std::sync::Mutex::default(), connections: Vec::new() };
        let line = |uri: &str| {
            let line: serde_json::Value = serde_json::from_str(&withheld.line(&http::Method::POST, &uri.parse::<http::Uri>().unwrap(), None)).unwrap();
            line["url"].as_str().unwrap().to_owned()
        };
        assert_eq!(line("https://user:pass@api.x/v1/m?key=SECRET"), "https://api.x/v1/m");
        assert_eq!(line("https://api.x:99999/v1?key=SECRET"), "unparsed", "a port no origin holds");
        assert_eq!(line("ftp://api.x/v1?key=SECRET"), "unparsed", "a scheme other than http and https");
    }
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use tokio::sync::watch;

    fn headers(call: &str) -> http::HeaderMap {
        let mut headers = http::HeaderMap::new();
        headers.insert("lf-call", call.parse().unwrap());
        headers
    }

    fn lent_one() -> Lent {
        let lent = Lent::default();
        lent.lock().unwrap().insert("7".to_owned(), LentCall::new((http::HeaderName::from_static("x-listen-fire-kit-call"), "7 describe".parse().unwrap())));
        lent
    }

    /// A call can end between `whose_request` placing a request under it and `gating_of` reading the calls
    /// again: with none left in flight, the request is refused rather than sent without a gate.
    #[test]
    fn a_request_with_no_call_in_flight_to_count_it_under_is_refused() {
        let second = std::time::Duration::from_secs(1);
        let none = live_ids(&[]);
        assert!(matches!(gating_of(&none, None, second, RequestBounds::default()), Gating::Refused(_)), "an unnamed request");
        assert!(matches!(gating_of(&none, Some(7), second, RequestBounds::default()), Gating::Refused(_)), "a request naming a call that ended");
        // One call not counted is in flight: its request is not counted, so the refusals above are for no call.
        assert!(matches!(gating_of(&live_ids(&[7]), None, second, RequestBounds::default()), Gating::NotCounted));
    }

    /// A gate that never answers; how many asks of it are still alive.
    struct NeverAnswers(Arc<AtomicUsize>);

    /// One ask of a `NeverAnswers` gate, counted while it lives.
    struct Asked(Arc<AtomicUsize>);

    impl Drop for Asked {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::SeqCst);
        }
    }

    impl super::RequestGate for NeverAnswers {
        fn key(&self) -> &str {
            "k"
        }
        fn admit(&self, _: std::time::Instant) -> std::pin::Pin<Box<dyn Future<Output = Result<Box<dyn super::Admitted>, super::NotAdmitted>> + Send>> {
            self.0.fetch_add(1, Ordering::SeqCst);
            let asked = Asked(self.0.clone());
            Box::pin(async move {
                let _asked = asked;
                std::future::pending().await
            })
        }
    }

    /// A module stops waiting for a request's answer only by cancelling the host's `send`, and wasmtime then
    /// drops the host's future (`wasmtime` `concurrent.rs`, `subtask_cancel`: `handle.abort()`). Dropped while
    /// it waits for a place, the future gives back at once the gate's ask, the call's asking place and its
    /// waiting place.
    #[test]
    fn a_request_dropped_while_it_waits_for_a_place_leaves_nothing_asking() {
        use http_body_util::BodyExt;
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            let alive = Arc::new(AtomicUsize::new(0));
            let gate: Arc<dyn super::RequestGate> = Arc::new(NeverAnswers(alive.clone()));
            let live = Live::default();
            let ending = watch::channel(Ending::Open).0;
            live.lock().unwrap().insert(1, LiveCall::new(Counted::default(), ending.clone(), RequestLimits::Counted(gate), RequestBounds::default()));
            let Gating::Counted(placing) = gating_of(&live, Some(1), std::time::Duration::from_secs(600), RequestBounds::default()) else { panic!("not counted") };
            let (asking, waiting) = {
                let calls = live.lock().unwrap();
                (calls[&1].asking.clone(), calls[&1].waiting.clone())
            };
            let body: super::WasiBody = http_body_util::Empty::new().map_err(|never: std::convert::Infallible| match never {}).boxed_unsync();
            let sending = super::Sending { request: http::Request::get("http://127.0.0.1:1/x").body(body).unwrap(), options: None, processed: Box::new(async { Ok(()) }) };
            let ends = super::Ends { endings: vec![ending.subscribe()], past_deadline: None, placed_under: None };
            let sent = super::sent_when_placed(sending, Some(placing), ends, Arc::default());
            let mut sent = Box::pin(sent);
            assert!(tokio::time::timeout(std::time::Duration::from_millis(50), sent.as_mut()).await.is_err(), "the request did not wait for its place");
            assert_eq!(alive.load(Ordering::SeqCst), 1, "it did not ask the gate");
            assert_eq!((asking.available_permits(), waiting.available_permits()), (super::ASKING_PER_CALL - 1, super::REQUESTS_WAITING_PER_CALL - 1));
            drop(sent);
            assert_eq!(alive.load(Ordering::SeqCst), 0, "the gate is still being asked");
            assert_eq!((asking.available_permits(), waiting.available_permits()), (super::ASKING_PER_CALL, super::REQUESTS_WAITING_PER_CALL));
        });
    }

    /// A gate that refuses every request.
    struct Refuses;

    impl super::RequestGate for Refuses {
        fn key(&self) -> &str {
            "k"
        }
        fn admit(&self, _: std::time::Instant) -> std::pin::Pin<Box<dyn Future<Output = Result<Box<dyn super::Admitted>, super::NotAdmitted>> + Send>> {
            Box::pin(async { Err(super::NotAdmitted::PastCeiling("the next place opens too late".to_owned())) })
        }
    }

    /// The host itself, not only the kit's mapping of it, answers a request its gate refuses with the WASI
    /// error `ConnectionLimitReached`, the reason in the module's log, and nothing is sent.
    #[test]
    fn a_request_its_gate_refuses_fails_as_a_connection_limit_reached_with_the_reason_in_the_modules_log() {
        use http_body_util::BodyExt;
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            let gate: Arc<dyn super::RequestGate> = Arc::new(Refuses);
            let live = Live::default();
            let ending = watch::channel(Ending::Open).0;
            live.lock().unwrap().insert(1, LiveCall::new(Counted::default(), ending.clone(), RequestLimits::Counted(gate), RequestBounds::default()));
            let Gating::Counted(placing) = gating_of(&live, Some(1), std::time::Duration::from_secs(600), RequestBounds::default()) else { panic!("not counted") };
            let body: super::WasiBody = http_body_util::Empty::new().map_err(|never: std::convert::Infallible| match never {}).boxed_unsync();
            let sending = super::Sending { request: http::Request::get("http://127.0.0.1:1/x").body(body).unwrap(), options: None, processed: Box::new(async { Ok(()) }) };
            let ends = super::Ends { endings: vec![ending.subscribe()], past_deadline: None, placed_under: None };
            let logs = Arc::new(std::sync::Mutex::new(Logs::default()));
            let refused = super::sent_when_placed(sending, Some(placing), ends, logs.clone()).await.err().expect("a refused request is not sent");
            assert!(matches!(refused, wasmtime_wasi_http::Error::ConnectionLimitReached), "{refused}");
            let said = logs.lock().unwrap().take();
            assert!(said.iter().any(|line| line.message.contains("the next place opens too late")), "the log held {} lines", said.len());
        });
    }

    fn live_ids(ids: &[u64]) -> Live {
        let live = Live::default();
        for id in ids {
            live.lock().unwrap().insert(*id, LiveCall::new(Counted::default(), watch::channel(Ending::Open).0, RequestLimits::NotCounted, RequestBounds::default()));
        }
        live
    }

    fn swapped(sent: &mut http::HeaderMap, lent: &Lent, live: &Live, ever_lent: bool) -> Whose {
        swap_call_header(sent, &Calls { lent, live, ever_lent: &AtomicBool::new(ever_lent) })
    }

    #[test]
    fn a_request_naming_a_lent_id_goes_out_with_the_kits_header_alone() {
        let mut sent = headers("7");
        assert!(matches!(swapped(&mut sent, &lent_one(), &live_ids(&[7]), true), Whose::InFlight(_)));
        assert!(sent.get("lf-call").is_none());
        assert_eq!(sent.get("x-listen-fire-kit-call").unwrap(), "7 describe");
    }

    #[test]
    fn a_request_naming_an_id_no_longer_lent_is_refused() {
        let mut sent = headers("8");
        assert!(matches!(swapped(&mut sent, &lent_one(), &live_ids(&[7]), true), Whose::Ended));
        assert!(sent.is_empty());
    }

    #[test]
    fn a_request_naming_a_call_in_flight_that_was_lent_no_header_is_an_ordinary_request_without_the_name() {
        let mut sent = headers("5");
        assert!(matches!(swapped(&mut sent, &lent_one(), &live_ids(&[5, 7]), true), Whose::Unnamed));
        assert!(sent.is_empty());
    }

    #[test]
    fn an_instance_that_never_lent_an_id_still_takes_the_modules_lf_call_off_every_request() {
        let mut sent = headers("7");
        assert!(matches!(swapped(&mut sent, &Lent::default(), &live_ids(&[7]), false), Whose::Unnamed));
        assert!(sent.is_empty());
        let mut sent = headers("99");
        assert!(matches!(swapped(&mut sent, &Lent::default(), &Live::default(), false), Whose::Unnamed));
        assert!(sent.is_empty());
    }

    #[test]
    fn every_casing_and_every_value_of_the_header_is_removed() {
        let mut sent = http::HeaderMap::new();
        sent.append("LF-Call", "1".parse().unwrap());
        sent.append("lf-call", "2".parse().unwrap());
        assert!(matches!(swapped(&mut sent, &Lent::default(), &live_ids(&[1, 2]), false), Whose::Unnamed));
        assert!(sent.is_empty());
    }

    #[test]
    fn a_name_not_written_as_plain_digits_or_given_twice_names_no_call() {
        for odd in [" 4", "4 ", "+4", "04", "-4", "", "4.0", "0x4", "١"] {
            let mut sent = headers(odd);
            assert_eq!(named_call(&sent), None, "{odd:?}");
            let live = live_ids(&[4]);
            assert!(matches!(swapped(&mut sent, &Lent::default(), &live, false), Whose::Unnamed), "{odd:?}");
            assert!(sent.is_empty(), "{odd:?}");
        }
        let mut twice = headers("4");
        twice.append("lf-call", "5".parse().unwrap());
        assert_eq!(named_call(&twice), None);
        assert_eq!(named_call(&headers("0")), Some(0));
        assert_eq!(named_call(&headers("4")), Some(4));
    }

    #[test]
    fn an_odd_name_on_an_instance_that_lends_headers_is_refused_never_charged_to_another_call() {
        let mut sent = headers("+7");
        assert!(matches!(swapped(&mut sent, &lent_one(), &live_ids(&[7]), true), Whose::Ended));
    }

    #[test]
    fn the_host_part_is_lent_first_with_the_users_base_url_quoted() {
        assert_eq!(with_host_part(r#"{"method":"m"}"#, "3", None), r#"{"lfHost":{"call":"3"},"method":"m"}"#);
        assert_eq!(with_host_part(" {}", "0", Some("http://127.0.0.1:9/a\"b")), r#"{"lfHost":{"call":"0","baseUrlOverride":"http://127.0.0.1:9/a\"b"}}"#);
    }

    fn lent(urls: &[&str]) -> Vec<Origin> {
        urls.iter().map(|url| Origin::of(url).unwrap()).collect()
    }

    fn reaches() -> Reaches {
        Reaches { declared: vec!["api.airtable.com".into()], origins: lent(&["http://127.0.0.1:5123"]), address_field: None, any_host: false }
    }

    #[test]
    fn a_declared_host_is_reached_over_https_on_the_default_port_only() {
        let allow = |uri: &str| reaches().allow(&uri.parse().unwrap(), None);
        assert!(allow("https://api.airtable.com/v0/meta"));
        assert!(allow("https://API.airtable.com:443/v0/meta"));
        assert!(!allow("http://api.airtable.com/v0/meta"));
        assert!(!allow("https://api.airtable.com:8443/v0/meta"));
        assert!(!allow("https://api.airtable.com./v0/meta"));
    }

    fn reaches_any_host() -> Reaches {
        Reaches { declared: vec!["api.attio.com".into()], origins: lent(&["http://127.0.0.1:5123"]), address_field: None, any_host: true }
    }

    #[test]
    fn a_module_that_reaches_any_host_is_allowed_any_host_over_https_on_the_default_port() {
        let allow = |uri: &str| reaches_any_host().allow(&uri.parse().unwrap(), None);
        assert!(allow("https://api.attio.com/v2/files/1/download"));
        assert!(allow("https://files.example/signed?token=1"));
        assert!(allow("https://FILES.example:443/signed"));
        assert!(allow("https://10.0.0.5/"), "the address a name resolves to is not checked, as for a declared host");
        assert!(allow("https://[::1]/"));
        assert!(!reaches().allow(&"https://files.example/signed".parse().unwrap(), None), "a module that does not declare it names every host");
        let none_named = Reaches { declared: Vec::new(), ..reaches_any_host() };
        assert!(none_named.allow(&"https://files.example/signed".parse().unwrap(), None), "the flag alone lets a host through");
        let nothing = Reaches { declared: Vec::new(), origins: Vec::new(), address_field: None, any_host: false };
        assert!(!nothing.allow(&"https://files.example/signed".parse().unwrap(), None), "an empty list still means no host");
    }

    #[test]
    fn a_module_that_reaches_any_host_is_refused_http_and_other_ports() {
        let allow = |uri: &str| reaches_any_host().allow(&uri.parse().unwrap(), None);
        assert!(!allow("http://files.example/signed"));
        assert!(!allow("http://files.example:443/signed"));
        assert!(!allow("https://files.example:8443/signed"));
        assert!(!allow("https://files.example:80/signed"));
        assert!(!allow("http://api.attio.com/v2"));
        assert!(!allow("/signed"));
        assert!(allow("http://127.0.0.1:5123/attio"), "the address its user lent stays reached on its own scheme and port");
        assert!(!allow("http://127.0.0.1:5124/attio"), "another port of the lent host is not lent");
        assert!(!allow("https://127.0.0.1:5123/attio"), "another scheme on the lent host and port is not lent");
    }

    /// The cases every program that runs a module's requests is held to, Rust's and Node's alike.
    #[test]
    fn the_shared_reach_cases_hold() {
        let table: serde_json::Value = serde_json::from_str(include_str!("../../../packages/engine-contracts/conformance/module-reach.json")).unwrap();
        let hosts = |case: &serde_json::Value, field: &str| -> Vec<String> { case[field].as_array().unwrap().iter().map(|host| host.as_str().unwrap().to_owned()).collect() };
        let origins = |case: &serde_json::Value| -> Vec<Origin> { hosts(case, "origins").iter().map(|url| Origin::of(url).unwrap_or_else(|| panic!("{url} is not an origin"))).collect() };
        let cases = table["cases"].as_array().unwrap();
        assert!(!cases.is_empty());
        let differs: Vec<String> = cases
            .iter()
            .filter_map(|case| {
                let url = case["url"].as_str().unwrap();
                let reaches = Reaches { declared: hosts(case, "declared"), origins: origins(case), address_field: None, any_host: case["anyHost"].as_bool().unwrap() };
                let call = case.get("callOrigin").and_then(serde_json::Value::as_str).map(|url| Origin::of(url).unwrap_or_else(|| panic!("{url} is not an origin")));
                let allowed = url.parse::<http::Uri>().is_ok_and(|uri| reaches.allow(&uri, call.as_ref()));
                (allowed != case["allowed"].as_bool().unwrap()).then(|| format!("{url} ({}): allowed is {allowed}", case["comment"].as_str().unwrap()))
            })
            .collect();
        assert!(differs.is_empty(), "{} of the shared reach cases differ:\n{}", differs.len(), differs.join("\n"));
    }

    /// The edges of the host check, each a row: the address a module asks for, and whether it is let
    /// through. A declared host is compared whole, without case, over HTTPS on port 443; an address
    /// its user lent is compared by scheme, host and port. A URL `http` cannot read is refused.
    #[test]
    fn the_host_check_at_its_edges() {
        let reaches = Reaches { declared: vec!["api.openai.com".into()], origins: lent(&["http://127.0.0.1:9"]), address_field: None, any_host: false };
        let rows: [(&str, bool); 19] = [
            ("https://api.openai.com/v1/chat", true),
            ("https://API.OpenAI.COM/v1/chat", true),
            ("https://api.openai.com:443/v1/chat", true),
            ("https://api.openai.com.evil.example/v1/chat", false),
            ("https://evilapi.openai.com/v1/chat", false),
            ("https://evil.example/api.openai.com", false),
            ("https://api.openai.com@evil.example/", false),
            ("https://user:pass@api.openai.com/v1/chat", true),
            ("https://api.openai.com./v1/chat", false),
            ("https://api.openai.com:8443/v1/chat", false),
            ("http://api.openai.com/v1/chat", false),
            ("http://api.openai.com:443/v1/chat", false),
            ("http://127.0.0.1:9/x", true),
            ("http://user:pass@127.0.0.1:9/x", true),
            ("http://127.0.0.1:10/x", false),
            ("https://127.0.0.1:9/x", false),
            ("https://127.0.0.1.evil.example/x", false),
            ("http://localhost:9/x", false),
            ("/v1/chat", false),
        ];
        let seen: Vec<(&str, bool)> = rows.iter().map(|(uri, _)| (*uri, uri.parse::<http::Uri>().is_ok_and(|uri| reaches.allow(&uri, None)))).collect();
        assert_eq!(seen, rows);
    }

    /// A role module's base address override lends its origin: that scheme, host and port (the scheme's
    /// default when none is written), on any path, and nothing else of the host.
    #[test]
    fn an_overrides_origin_at_its_edges() {
        let reaches = Reaches {
            declared: vec!["api.openai.com".into()],
            origins: ["http://127.0.0.1:8080/v1", "https://Proxy.Example/v1"].iter().filter_map(|url| Origin::of(url)).collect(),
            address_field: None,
            any_host: false,
        };
        let rows: [(&str, bool); 15] = [
            ("http://127.0.0.1:8080/v1/chat", true),
            ("http://127.0.0.1:8080/admin/console", true),
            ("http://127.0.0.1:8080", true),
            ("http://127.0.0.1:9/v1/chat", false),
            ("http://127.0.0.1/v1/chat", false),
            ("https://127.0.0.1:8080/v1/chat", false),
            ("http://localhost:8080/v1/chat", false),
            ("https://proxy.example/v1", true),
            ("https://proxy.example:443/other", true),
            ("https://PROXY.example/v1", true),
            ("http://proxy.example/v1", false),
            ("http://proxy.example:443/v1", false),
            ("https://proxy.example:8443/v1", false),
            ("https://api.openai.com/v1/chat", true),
            ("http://api.openai.com/v1/chat", false),
        ];
        let seen: Vec<(&str, bool)> = rows.iter().map(|(uri, _)| (*uri, uri.parse::<http::Uri>().is_ok_and(|uri| reaches.allow(&uri, None)))).collect();
        assert_eq!(seen, rows);
        assert_eq!(Origin::of("ftp://127.0.0.1:21/"), None);
        assert_eq!(Origin::of("/v1"), None);
    }

    /// An IPv6 literal is one host however it is written, on both sides of every comparison.
    #[test]
    fn an_ipv6_literal_is_one_host_however_it_is_written() {
        let same = |a: &str, b: &str| {
            let (a, b) = (Origin::of(a).unwrap_or_else(|| panic!("{a} is not an origin")), Origin::of(b).unwrap_or_else(|| panic!("{b} is not an origin")));
            assert_eq!(a, b);
            assert_eq!(a.to_string(), b.to_string());
        };
        same("https://[0:0:0:0:0:0:0:1]:8443", "https://[::1]:8443");
        same("https://[2001:0db8::1]", "https://[2001:db8::1]");
        same("https://[2001:DB8::1]/x", "https://[2001:db8:0:0:0:0:0:1]/y");
        assert_eq!(Origin::of("https://[0:0:0:0:0:0:0:1]:8443").unwrap().to_string(), "https://[::1]:8443");
        assert_ne!(Origin::of("https://[::1]:8443"), Origin::of("https://[::2]:8443"));
        // An IPv4 address inside an IPv6 literal is still an IPv6 host.
        assert_ne!(Origin::of("http://[::ffff:127.0.0.1]:9"), Origin::of("http://127.0.0.1:9"));
        assert!(Origin::of("http://[::ffff:127.0.0.1]:9").is_some());
        // A literal that does not parse, a zone id included, lends nothing.
        assert_eq!(Origin::of("http://[fe80::1%25en0]:9/"), None);
        assert_eq!(Origin::of("http://[not:an:address]:9/"), None);

        let lent = |url: &str| Reaches { declared: Vec::new(), origins: Origin::of(url).into_iter().collect(), address_field: None, any_host: false };
        // What a credential lends, typed long, reaches the request the URL libraries write short, and the other way round.
        assert!(lent("http://[0:0:0:0:0:0:0:1]:9001/mcp").allow(&"http://[::1]:9001/x".parse().unwrap(), None));
        assert!(lent("http://[::1]:9001/mcp").allow(&"http://[0:0:0:0:0:0:0:1]:9001/x".parse().unwrap(), None));
        assert!(!lent("http://[::1]:9001/mcp").allow(&"http://[::2]:9001/x".parse().unwrap(), None));
        assert!(!lent("http://[::ffff:127.0.0.1]:9001/mcp").allow(&"http://127.0.0.1:9001/x".parse().unwrap(), None));
        let call = Origin::of("http://[0:0:0:0:0:0:0:1]:9001/mcp");
        assert!(Reaches::default().allow(&"http://[::1]:9001/x".parse().unwrap(), call.as_ref()));
        // The declared hosts of a package are read the same way.
        let declared = Reaches { declared: vec!["[0:0:0:0:0:0:0:1]".to_owned()], origins: Vec::new(), address_field: None, any_host: false };
        assert!(declared.allow(&"https://[::1]/x".parse().unwrap(), None));
        let unparsed = Reaches { declared: vec!["[fe80::1%25en0]".to_owned()], origins: Vec::new(), address_field: None, any_host: false };
        assert!(!unparsed.allow(&"https://[fe80::1]/x".parse().unwrap(), None));
    }

    #[test]
    fn the_refusal_of_a_user_name_or_password_names_the_origin_only() {
        let said = refused_user_info(&"https://ann:hunter2@api.example:8443/path/x?key=secret-query".parse().unwrap());
        assert_eq!(said, "listen-fire refused this module's request to https://api.example:8443: a URL with a user name or password is not sent");
        for held in ["ann", "hunter2", "/path", "secret-query"] {
            assert!(!said.contains(held), "{said}");
        }
    }

    #[test]
    fn a_url_with_a_user_name_or_password_is_known_by_its_authority_only() {
        for held in ["https://user:pw@api.example/x?k=v", "http://someone@127.0.0.1:9/", "https://:pw@api.example/"] {
            assert!(holds_user_info(&held.parse().unwrap()), "{held}");
        }
        for clean in ["https://api.example/a@b", "https://api.example/x?mail=a@b", "http://[::1]:9/"] {
            assert!(!holds_user_info(&clean.parse().unwrap()), "{clean}");
        }
    }

    /// An address a person types is read by the parser that reads each request, so what is printed as lent
    /// and what is let through cannot differ: a user name and password are no part of it, and an address that
    /// parser cannot read lends nothing.
    #[test]
    fn an_address_is_read_as_a_request_is() {
        let rows: [(&str, Option<&str>); 23] = [
            ("http://127.0.0.1:9001/mcp", Some("http://127.0.0.1:9001")),
            // I5: a port that is no port lends nothing, rather than the scheme's own.
            ("http://10.0.0.5:99999/", None),
            ("http://10.0.0.5:0/", None),
            ("http://10.0.0.5:abc/", None),
            ("http://[::1]:65536/", None),
            ("http://10.0.0.5:/", Some("http://10.0.0.5")),
            ("http://10.0.0.5:65535/", Some("http://10.0.0.5:65535")),
            ("http://10.0.0.5:0080/", Some("http://10.0.0.5")),
            ("http://me:hunter2@127.0.0.1:9001/", Some("http://127.0.0.1:9001")),
            ("HTTP://LocalHost:9", Some("http://localhost:9")),
            ("http://127.0.0.1:80/", Some("http://127.0.0.1")),
            ("https://mcp.example:443/", Some("https://mcp.example")),
            ("http://mcp.example:443/", Some("http://mcp.example:443")),
            ("https://mcp.example./", Some("https://mcp.example.")),
            ("http://[::1]:9/", Some("http://[::1]:9")),
            ("http://127.0.0.1\\x/", None),
            ("http://%31%32%37.0.0.1:9/", None),
            ("http://bücher.example/", None),
            ("file:///etc/passwd", None),
            ("http:///x", None),
            ("http://", None),
            ("127.0.0.1:9", None),
            ("http://a b/", None),
        ];
        let seen: Vec<(&str, Option<String>)> = rows.iter().map(|(typed, _)| (*typed, Origin::of(typed).map(|origin| origin.to_string()))).collect();
        assert_eq!(seen, rows.iter().map(|(typed, shown)| (*typed, shown.map(str::to_owned))).collect::<Vec<_>>());
        let reaches = Reaches { declared: Vec::new(), origins: lent(&["http://me:hunter2@127.0.0.1:9001/mcp"]), address_field: None, any_host: false };
        assert!(reaches.allow(&"http://127.0.0.1:9001/other".parse().unwrap(), None));
        assert!(reaches.allow(&"http://someone@127.0.0.1:9001/".parse().unwrap(), None), "a request's user name is no part of where it goes");
        assert!(!reaches.allow(&"http://127.0.0.1:9002/".parse().unwrap(), None));
    }

    /// I5: a request to a declared host whose port is not a port is refused, not read as the default port.
    #[test]
    fn a_request_whose_port_is_no_port_is_refused() {
        let reaches = Reaches { declared: vec!["api.example".into()], origins: lent(&["http://10.0.0.5"]), address_field: None, any_host: true };
        for uri in ["https://api.example:99999/", "https://api.example:0/", "http://10.0.0.5:99999/", "https://files.example:70000/"] {
            assert!(!reaches.allow(&uri.parse().unwrap(), None), "{uri}");
        }
    }

    #[test]
    fn a_refused_request_tells_the_log_what_would_let_it_through_and_no_more_of_the_address() {
        let unnamed = Reaches::default();
        let named = Reaches { address_field: Some("baseUrl".to_owned()), ..Reaches::default() };
        let secret: http::Uri = "http://me:hunter2@127.0.0.1:9/secret?key=1".parse().unwrap();
        assert_eq!(
            refused_request(&secret, &unnamed, Some(1)),
            "listen-fire refused this module's request to http://127.0.0.1:9: it is not a host its package lists (lf.reaches) nor an address its user gave it. A module that reads its address from a credential field names that field in its package as lf.addressField."
        );
        assert_eq!(
            refused_request(&secret, &named, Some(1)),
            "listen-fire refused this module's request to http://127.0.0.1:9: it is not a host its package lists (lf.reaches) nor the address in \"baseUrl\" of the credential this call is made with."
        );
        assert_eq!(
            refused_request(&secret, &named, None),
            "listen-fire refused this module's request to http://127.0.0.1:9: it names no call, so it may reach only the hosts its package lists (lf.reaches). The address in \"baseUrl\" is lent to the calls made with its credential, whose requests name their call when sent through ctx.fetch."
        );
        assert!(refused_request(&"/relative".parse().unwrap(), &unnamed, None).starts_with("listen-fire refused this module's request to an address that is not an http or https URL with a host:"));
    }

    /// I1: a credential's address is lent to the calls made with that credential, never to another call of
    /// the same instance, nor to a request that names no call. The install's own origin is every call's.
    #[test]
    fn a_request_reaches_the_address_of_the_call_it_names_and_no_other_calls() {
        let (a, b) = ("http://127.0.0.1:9001/", "http://127.0.0.1:9002/");
        let live = Live::default();
        for (id, lent) in [(1, Origin::of(a)), (2, Origin::of(b)), (3, None)] {
            live.lock().unwrap().insert(id, LiveCall { lent, ..LiveCall::new(Counted::default(), watch::channel(Ending::Open).0, RequestLimits::NotCounted, RequestBounds::default()) });
        }
        let reaches = Reaches { declared: vec!["api.example".into()], origins: lent(&["http://127.0.0.1:9009"]), address_field: Some("baseUrl".into()), any_host: false };
        let may = |named: Option<u64>, uri: &str| reaches.allow(&uri.parse().unwrap(), lent_to_the_call(&live, named).as_ref());
        let rows: Vec<(Option<u64>, &str, bool)> = vec![
            (Some(1), a, true),
            (Some(1), b, false),
            (Some(2), b, true),
            (Some(2), a, false),
            (Some(3), a, false),
            (None, a, false),
            (None, b, false),
            (Some(99), a, false),
            (None, "https://api.example/x", true),
            (None, "http://127.0.0.1:9009/x", true),
            (Some(1), "http://127.0.0.1:9009/x", true),
        ];
        let seen: Vec<(Option<u64>, &str, bool)> = rows.iter().map(|(named, uri, _)| (*named, *uri, may(*named, uri))).collect();
        assert_eq!(seen, rows);
        // A call's lend changes with the credential it is made with, on the same instance: nothing is loaded again.
        live.lock().unwrap().get_mut(&1).unwrap().lent = Origin::of("http://127.0.0.1:9003");
        assert!(may(Some(1), "http://127.0.0.1:9003/"));
        assert!(!may(Some(1), a));
    }

    #[test]
    fn a_module_keeps_at_most_its_lines_for_a_call_each_cut_to_the_most_a_line_holds_and_says_how_many_it_dropped() {
        let mut logs = Logs::default();
        for n in 0..LOG_LINES + 5 {
            logs.push("info".to_owned(), format!("line {n}"));
        }
        let lines = logs.take();
        assert_eq!(lines.len(), LOG_LINES + 1);
        assert_eq!(lines[LOG_LINES - 1].message, format!("line {}", LOG_LINES - 1));
        assert_eq!((lines[LOG_LINES].level.as_str(), lines[LOG_LINES].message.as_str()), ("warn", "5 more lines were dropped: listen-fire keeps at most 1000 lines of a module's for each call"));
        assert!(logs.take().is_empty(), "the count starts again after a taking");
        logs.push("info".to_owned(), format!("{}é{}", "a".repeat(LOG_LINE_BYTES - 1), "b".repeat(100)));
        let cut = &logs.take()[0].message;
        assert_eq!(cut, &format!("{} [cut: the line was {} bytes; listen-fire keeps the first {LOG_LINE_BYTES}]", "a".repeat(LOG_LINE_BYTES - 1), LOG_LINE_BYTES + 101));
    }

    #[test]
    fn the_users_own_address_is_reached_on_its_own_scheme_and_port_only() {
        let allow = |uri: &str| reaches().allow(&uri.parse().unwrap(), None);
        assert!(allow("http://127.0.0.1:5123/airtable"));
        assert!(!allow("https://127.0.0.1/airtable"));
        assert!(!allow("https://127.0.0.1:5123/airtable"));
        assert!(!allow("http://127.0.0.1/airtable"));
        assert!(!allow("http://localhost:5123/airtable"));
    }

    #[test]
    fn a_chunk_that_puts_any_call_over_is_charged_to_none() {
        let (near, far) = (Counted::default(), Counted::default());
        near.sent.store(900, Ordering::Relaxed);
        let calls = [near.clone(), far.clone()];
        assert_eq!(charge(&calls, 200, 1_000), vec![true, false], "only the call it would put over is named");
        assert_eq!((near.sent.load(Ordering::Relaxed), far.sent.load(Ordering::Relaxed)), (900, 0));
        assert_eq!(charge(&calls, 100, 1_000), vec![false, false]);
        assert_eq!((near.sent.load(Ordering::Relaxed), far.sent.load(Ordering::Relaxed)), (1_000, 100));
    }

    #[test]
    fn a_count_is_never_seen_raised_by_a_chunk_that_another_call_refused() {
        let (open, full) = (Counted::default(), Counted::default());
        full.sent.store(1_000, Ordering::Relaxed);
        let refused = std::thread::spawn({
            let calls = [open.clone(), full.clone()];
            move || (0..20_000).for_each(|_| assert_eq!(charge(&calls, 10, 1_000), vec![false, true]))
        });
        for _ in 0..20_000 {
            assert_eq!(open.sent.load(Ordering::Relaxed), 0, "the refused chunk was counted, even for a moment");
        }
        refused.join().unwrap();
    }

    fn live_calls(ids: &[u64]) -> (Live, Vec<Counted>) {
        let live = Live::default();
        let counted: Vec<Counted> = ids.iter().map(|_| Counted::default()).collect();
        for (id, counted) in ids.iter().zip(&counted) {
            live.lock().unwrap().insert(*id, LiveCall::new(counted.clone(), watch::channel(Ending::Open).0, RequestLimits::NotCounted, RequestBounds::default()));
        }
        (live, counted)
    }

    fn charged_to(belongs: Belongs) -> usize {
        match belongs {
            Belongs::NoCall => 0,
            Belongs::Charged(charged) => charged.counted.len(),
        }
    }

    #[test]
    fn a_request_is_charged_to_the_live_call_it_names_else_to_the_one_live_call_else_to_every_live_call() {
        let (live, counted) = live_calls(&[3, 4]);
        assert_eq!(charged_to(whose_request(&live, Some(4))), 1);
        match whose_request(&live, Some(4)) {
            Belongs::Charged(charged) => assert!(std::sync::Arc::ptr_eq(&charged.counted[0].sent, &counted[1].sent), "the call it names, and no other"),
            Belongs::NoCall => panic!("a call is live"),
        }
        assert_eq!(charged_to(whose_request(&live, Some(9))), 2, "an id no call has is no claim");
        assert_eq!(charged_to(whose_request(&live, None)), 2);
        let (one, _) = live_calls(&[5]);
        assert_eq!(charged_to(whose_request(&one, None)), 1);
        assert_eq!(charged_to(whose_request(&one, Some(9))), 1);
        assert_eq!(charged_to(whose_request(&Live::default(), Some(3))), 0);
    }

    #[test]
    fn the_call_a_request_names_is_the_number_in_its_lf_call_header() {
        assert_eq!(named_call(&headers("12")), Some(12));
        assert_eq!(named_call(&headers("twelve")), None);
        assert_eq!(named_call(&http::HeaderMap::new()), None);
    }

    #[test]
    fn two_length_headers_that_disagree_are_a_refusal_and_two_that_agree_are_one_length() {
        let lengths = |values: &[&str]| {
            let mut headers = http::HeaderMap::new();
            for value in values {
                headers.append(http::header::CONTENT_LENGTH, value.parse().unwrap());
            }
            declared_length(&headers)
        };
        assert!(matches!(lengths(&[]), LengthHeaders::None));
        assert!(matches!(lengths(&["0"]), LengthHeaders::Length(0)));
        assert!(matches!(lengths(&["7", "7"]), LengthHeaders::Length(7)));
        assert!(matches!(lengths(&["0", "7"]), LengthHeaders::Disagree));
        assert!(matches!(lengths(&["7", "7", "8"]), LengthHeaders::Disagree));
    }

    fn queued(sent: std::time::Instant) -> (Job, tokio::sync::oneshot::Receiver<Result<String, ComponentError>>) {
        let (answer, answered) = tokio::sync::oneshot::channel();
        let asked = super::Asked {
            tenant: String::new(),
            envelope: "{}".to_owned(),
            header: None,
            lending: Lending::refusing("no state"),
            files: FilesLending::Refused("no files".to_owned()),
            limits: RequestLimits::NotCounted,
            lent: None,
        };
        (Job { asked, sent, answer }, answered)
    }

    /// A call whose deadline ended while it waited is answered as timed out waiting, never run.
    #[test]
    fn a_queued_call_past_its_deadline_is_answered_waited_out_and_not_run() {
        let deadline = std::time::Duration::from_secs(2);
        let (job, mut answered) = queued(std::time::Instant::now() - std::time::Duration::from_secs(3));
        assert!(turn_of(job, deadline).is_none());
        assert_eq!(answered.try_recv().unwrap(), Err(ComponentError::WaitedOut(deadline)));
    }

    /// A call whose caller left is dropped at its turn, with no answer to send.
    #[test]
    fn a_queued_call_whose_caller_left_is_dropped_not_run() {
        let (job, answered) = queued(std::time::Instant::now());
        drop(answered);
        assert!(turn_of(job, std::time::Duration::from_secs(2)).is_none());
    }

    /// A call that waited half its deadline runs for the other half.
    #[test]
    fn a_queued_call_that_waited_half_its_deadline_runs_for_the_other_half() {
        let deadline = std::time::Duration::from_secs(10);
        let (job, _answered) = queued(std::time::Instant::now() - std::time::Duration::from_secs(5));
        let (_, left) = turn_of(job, deadline).unwrap();
        assert!(left <= std::time::Duration::from_secs(5) && left > std::time::Duration::from_millis(4900), "{left:?}");
    }
}
