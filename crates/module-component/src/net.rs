//! The lent connection: `lf:module/net`, a byte connection to an address the
//! operator gave in the module's settings. Only a module that fills a role is
//! lent connections, and every loader says what it lends.
//!
//! The host owns every socket and every TLS session. An instance's
//! connections live in its table (`Table`), which the instance's loop closes
//! when one of its calls passes its time limit and when the instance ends,
//! and which the module closes when it is dropped.

use std::collections::HashMap;
use std::net::{IpAddr, Shutdown, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadHalf, WriteHalf};
use tokio::net::TcpStream;
use tokio::sync::{Semaphore, SemaphorePermit, oneshot, watch};
use tokio::task::JoinHandle;
use tokio_rustls::rustls::pki_types::ServerName;
use wasmtime::component::{Accessor, Linker, Resource, ResourceType};

use super::Guest;

pub const NET: &str = "lf:module/net@0.1.0";
pub const CONNECTIONS_PER_MODULE: usize = 16;
pub const CONNECTING_PER_MODULE: usize = 4;
pub const CONNECTING_IN_PROCESS: usize = 8;
pub const CONNECT_WITHIN: Duration = Duration::from_secs(10);
pub const TLS_WITHIN: Duration = Duration::from_secs(10);
pub const WRITE_BYTES: usize = 1_048_576;
pub const READ_BYTES: u32 = 65_536;
pub const NAME_BYTES: usize = 253;

/// Why a module that does not fill a role is lent no connection.
pub const LENDS_ONLY_TO_A_ROLE: &str = "listen-fire lends connections only to a module that fills a role";

const READ_WAITING: &str = "a read is already waiting on this connection";
const WRITE_UNDER_WAY: &str = "a write is already under way on this connection";
const ALREADY_TLS: &str = "this connection already uses TLS";
const TLS_NOT_IDLE: &str = "TLS can start only while no read or write is under way on this connection";
const TLS_STARTING: &str = "TLS is starting on this connection";
const TLS_FAILED: &str = "TLS did not start on this connection, so it is closed";
const NUMBERS_USED: &str = "this instance has opened every connection number it has";
const HOLDS: &str = "this module holds 16 connections, the most one module may";
const OPENING: &str = "this module is opening 4 connections already, the most one module may at once";

/// Connects and TLS handshakes under way in the whole process. A permit is
/// claimed in a task the runtime polls, never in a host function's own future,
/// which runs only while its instance's loop is polled.
static OPENING_IN_PROCESS: Semaphore = Semaphore::const_new(CONNECTING_IN_PROCESS);

/// Name lookups under way in the whole process, counted apart from the
/// connects: the system may hold a lookup long after its connect was let go.
const LOOKUPS_IN_PROCESS: usize = 8;
static LOOKING_UP_IN_PROCESS: Semaphore = Semaphore::const_new(LOOKUPS_IN_PROCESS);
const LOOKING_UP: &str = "listen-fire is looking up 8 names already, the most it does at once";

/// Why the host closed an instance's connections.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Closed {
    TimeLimit,
    Trapped,
    Unloaded,
}

impl Closed {
    fn text(self) -> &'static str {
        match self {
            Closed::TimeLimit => "this connection was closed by listen-fire: a call passed its time limit",
            Closed::Trapped => "this connection was closed by listen-fire: the module's copy trapped",
            Closed::Unloaded => "this connection was closed by listen-fire: the module was unloaded",
        }
    }
}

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
    within: Within,
}

/// How long a connect and a TLS handshake may take.
#[derive(Debug, Clone, Copy)]
pub struct Within {
    pub connect: Duration,
    pub tls: Duration,
}

impl Connects {
    pub fn new(addresses: Vec<Address>, tls: Arc<tokio_rustls::rustls::ClientConfig>) -> Self {
        Self { addresses, tls, within: Within { connect: CONNECT_WITHIN, tls: TLS_WITHIN } }
    }

    /// For tests that would wait out the real limits.
    #[doc(hidden)]
    pub fn with_limits(self, within: Within) -> Self {
        Self { within, ..self }
    }

    fn allows(&self, host: &str, port: u16) -> bool {
        let host = unbracketed(host);
        self.addresses.iter().any(|address| address.port == port && unbracketed(&address.host).eq_ignore_ascii_case(host))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address {
    pub host: String,
    pub port: u16,
}

/// `[::1]` as `::1`: one pair of brackets, as a URL writes an IPv6 address.
fn unbracketed(host: &str) -> &str {
    host.strip_prefix('[').and_then(|inner| inner.strip_suffix(']')).unwrap_or(host)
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

fn name_size(name: &str) -> Result<(), String> {
    match name.len() {
        1..=NAME_BYTES => Ok(()),
        n => Err(format!("a host is 1 to {NAME_BYTES} bytes; this one is {n}")),
    }
}

trait Duplex: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Duplex for T {}
type Stream = Box<dyn Duplex>;

/// Where one connection stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Plain,
    Upgrading,
    Tls,
    /// A TLS handshake failed: the socket went with it.
    Broken,
    Closed(Closed),
}

impl Phase {
    fn holds_a_socket(self) -> bool {
        match self {
            Phase::Plain | Phase::Upgrading | Phase::Tls => true,
            Phase::Broken | Phase::Closed(_) => false,
        }
    }

    /// Why no read or write can go on, if none can.
    fn refusal(self) -> Option<&'static str> {
        match self {
            Phase::Plain | Phase::Tls => None,
            Phase::Upgrading => Some(TLS_STARTING),
            Phase::Broken => Some(TLS_FAILED),
            Phase::Closed(closed) => Some(closed.text()),
        }
    }
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// One lent connection: two halves, each behind its own lock, so a read
/// waiting for the peer does not hold up a write (a driver such as
/// tokio-postgres always keeps a read waiting).
struct Conn {
    read: tokio::sync::Mutex<Option<ReadHalf<Stream>>>,
    write: tokio::sync::Mutex<Option<WriteHalf<Stream>>>,
    phase: Mutex<Phase>,
    /// A second handle on the socket, so closing reaches it while a read,
    /// a write or a handshake holds the stream.
    shutter: Mutex<Option<std::net::TcpStream>>,
    closed: watch::Sender<bool>,
}

impl Conn {
    fn new(opened: Opened) -> Self {
        let (read, write) = tokio::io::split(Box::new(opened.stream) as Stream);
        Self {
            read: tokio::sync::Mutex::new(Some(read)),
            write: tokio::sync::Mutex::new(Some(write)),
            phase: Mutex::new(Phase::Plain),
            shutter: Mutex::new(Some(opened.shutter)),
            closed: watch::channel(false).0,
        }
    }

    fn phase(&self) -> Phase {
        *locked(&self.phase)
    }

    fn shut(&self) {
        if let Some(shutter) = locked(&self.shutter).take() {
            let _ = shutter.shutdown(Shutdown::Both);
        }
    }

    /// Shuts both directions of the socket, wakes every read and write
    /// waiting on it, and lets the stream go where no one holds it.
    fn close(&self, closed: Closed) {
        {
            let mut phase = locked(&self.phase);
            if let Phase::Closed(_) = *phase {
                return;
            }
            *phase = Phase::Closed(closed);
        }
        self.shut();
        self.closed.send_replace(true);
        if let Ok(mut read) = self.read.try_lock() {
            read.take();
        }
        if let Ok(mut write) = self.write.try_lock() {
            write.take();
        }
    }

    /// A handshake failed and took the stream with it.
    fn broken(&self) {
        {
            let mut phase = locked(&self.phase);
            if *phase != Phase::Upgrading {
                return;
            }
            *phase = Phase::Broken;
        }
        self.shut();
    }

    /// Resolves once the connection is closed.
    async fn closing(&self) {
        let mut closed = self.closed.subscribe();
        let _ = closed.wait_for(|closed| *closed).await;
    }

    fn closed_text(&self) -> &'static str {
        self.phase().refusal().unwrap_or(Closed::Unloaded.text())
    }
}

/// One instance's connections.
pub(crate) struct Table {
    connecting: Arc<Connecting>,
    /// Set only in the kit's own project: a connect is refused, and written to the kit's file, unless to an address the kit lends.
    withheld: Option<Arc<super::Withheld>>,
    state: Mutex<State>,
    /// The number of closings so far, moved on under the state's lock: a
    /// connect under way when its instance's connections were closed is
    /// closed as it opens.
    closings: watch::Sender<u64>,
}

#[derive(Default)]
struct State {
    /// Connection numbers count up and are never reused.
    next: u32,
    entries: HashMap<u32, Arc<Conn>>,
    connecting: usize,
    handshaking: usize,
    last_closed: Option<Closed>,
}

impl Table {
    pub(crate) fn new(connecting: Arc<Connecting>) -> Arc<Self> {
        Self::withholding(connecting, None)
    }

    pub(crate) fn withholding(connecting: Arc<Connecting>, withheld: Option<Arc<super::Withheld>>) -> Arc<Self> {
        Arc::new(Self { connecting, withheld, state: Mutex::default(), closings: watch::channel(0).0 })
    }

    /// In the kit's project, writes down a connect refused, and refuses one the loading would lend but the kit does not.
    fn kit_refuses(&self, host: &str, port: u16, lent_outside_the_kit: bool) -> Option<String> {
        let withheld = self.withheld.as_ref()?;
        if lent_outside_the_kit && withheld.lends_connection(unbracketed(host), port) {
            return None;
        }
        let _ = withheld.write(&withheld.connection_line(&shown(host), port, lent_outside_the_kit));
        Some(format!("{}:{port}: listen-fire modules test lends the module it tests no connection but to the address it was given (base_url_override)", shown(host)))
    }

    /// Closes every connection the instance has, and every connect under way.
    /// Once unloaded, the table opens nothing more.
    pub(crate) fn close(&self, closed: Closed) {
        let entries: Vec<Arc<Conn>> = {
            let mut state = locked(&self.state);
            if state.last_closed == Some(Closed::Unloaded) {
                return;
            }
            state.last_closed = Some(closed);
            self.closings.send_modify(|closings| *closings += 1);
            state.entries.values().cloned().collect()
        };
        for conn in entries {
            conn.close(closed);
        }
    }

    fn conn(&self, rep: u32) -> Result<Arc<Conn>, String> {
        locked(&self.state).entries.get(&rep).cloned().ok_or_else(|| Closed::Unloaded.text().to_owned())
    }

    /// The module let go of a connection.
    fn forget(&self, rep: u32) {
        let conn = locked(&self.state).entries.remove(&rep);
        if let Some(conn) = conn {
            conn.close(Closed::Unloaded);
        }
    }

    fn opening(self: &Arc<Self>, kind: Kind) -> Result<Opening, String> {
        let mut state = locked(&self.state);
        if let Some(Closed::Unloaded) = state.last_closed {
            return Err(Closed::Unloaded.text().to_owned());
        }
        match kind {
            Kind::Connect => {
                let open = state.entries.values().filter(|conn| conn.phase().holds_a_socket()).count();
                if open + state.connecting >= CONNECTIONS_PER_MODULE {
                    return Err(HOLDS.to_owned());
                }
            }
            Kind::Handshake => {}
        }
        if state.connecting + state.handshaking >= CONNECTING_PER_MODULE {
            return Err(OPENING.to_owned());
        }
        match kind {
            Kind::Connect => state.connecting += 1,
            Kind::Handshake => state.handshaking += 1,
        }
        Ok(Opening { table: self.clone(), kind, closings: *self.closings.borrow() })
    }

    /// A connection just opened, numbered; or closed at once if the
    /// instance's connections were closed while it opened.
    fn admit(&self, opening: &Opening, opened: Opened) -> Result<u32, String> {
        let mut state = locked(&self.state);
        if *self.closings.borrow() != opening.closings {
            return Err(state.last_closed.unwrap_or(Closed::Unloaded).text().to_owned());
        }
        let rep = state.next;
        state.next = rep.checked_add(1).ok_or(NUMBERS_USED)?;
        state.entries.insert(rep, Arc::new(Conn::new(opened)));
        Ok(rep)
    }

    /// Resolves at the instance's next closing after `since`.
    async fn next_closing(&self, since: u64) -> &'static str {
        let mut closings = self.closings.subscribe();
        let _ = closings.wait_for(|closings| *closings != since).await;
        locked(&self.state).last_closed.unwrap_or(Closed::Unloaded).text()
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Connect,
    Handshake,
}

/// One connect or handshake, counted as under way until dropped.
struct Opening {
    table: Arc<Table>,
    kind: Kind,
    closings: u64,
}

impl Drop for Opening {
    fn drop(&mut self) {
        let mut state = locked(&self.table.state);
        match self.kind {
            Kind::Connect => state.connecting -= 1,
            Kind::Handshake => state.handshaking -= 1,
        }
    }
}

/// A task that is stopped when its handle is let go.
struct Aborting<T>(JoinHandle<Result<T, String>>);

impl<T> Drop for Aborting<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl<T> Aborting<T> {
    async fn join(&mut self) -> Result<T, String> {
        match (&mut self.0).await {
            Ok(done) => done,
            Err(stopped) if stopped.is_panic() => std::panic::resume_unwind(stopped.into_panic()),
            Err(stopped) => Err(stopped.to_string()),
        }
    }
}

struct Opened {
    stream: TcpStream,
    shutter: std::net::TcpStream,
}

/// Where a connect goes: an address is its own answer; a name holds one of
/// the process's lookups from the start, so a connect that would start a
/// ninth is refused at once.
enum Target {
    Address(SocketAddr),
    Name { host: String, looking: SemaphorePermit<'static> },
}

impl Target {
    fn of(host: String, port: u16) -> Result<Self, String> {
        if let Ok(ip) = host.parse::<IpAddr>() {
            return Ok(Target::Address(SocketAddr::new(ip, port)));
        }
        let looking = LOOKING_UP_IN_PROCESS.try_acquire().map_err(|_| LOOKING_UP.to_owned())?;
        Ok(Target::Name { host, looking })
    }
}

/// Looks `host` up and connects to `port` within `within`, under a permit
/// from the process's cap. The wait for the permit counts against `within`.
async fn open(host: String, port: u16, within: Duration) -> Result<Opened, String> {
    let at = format!("{}:{port}", shown(&host));
    let target = Target::of(host, port).map_err(|e| format!("{at}: {e}"))?;
    let reaching = async {
        let _permit = OPENING_IN_PROCESS.acquire().await.map_err(|e| e.to_string())?;
        let addresses = match target {
            Target::Address(address) => vec![address],
            Target::Name { host, looking } => lookup(host, port, looking).await?,
        };
        let mut last = None;
        for address in addresses {
            match TcpStream::connect(address).await {
                Ok(stream) => return Ok(stream),
                Err(e) => last = Some(e.to_string()),
            }
        }
        Err(last.unwrap_or_else(|| "the name has no address".to_owned()))
    };
    let stream = match tokio::time::timeout(within, reaching).await {
        Ok(Ok(stream)) => stream,
        Ok(Err(e)) => return Err(format!("{at}: {e}")),
        Err(_) => return Err(format!("{at} did not accept a connection within {} s", within.as_secs())),
    };
    let _ = stream.set_nodelay(true);
    let with_shutter = || -> std::io::Result<Opened> {
        let stream = stream.into_std()?;
        let shutter = stream.try_clone()?;
        Ok(Opened { stream: TcpStream::from_std(stream)?, shutter })
    };
    with_shutter().map_err(|e| format!("{at}: {e}"))
}

/// The addresses the name `host` names, looked up on a thread of its own
/// that takes the lookup's permit with it: a lookup the system keeps waiting
/// holds up no runtime (a runtime waits for its blocking pool when it is
/// dropped) and counts against the lookups until it ends. The connect's own
/// permit stays with the connect, so a connect let go gives it back at once.
async fn lookup(host: String, port: u16, looking: SemaphorePermit<'static>) -> Result<Vec<SocketAddr>, String> {
    let (found, answer) = oneshot::channel();
    std::thread::Builder::new()
        .name("lf-net-lookup".into())
        .spawn(move || {
            let _looking = looking;
            let _ = found.send(resolve(&host, port).map_err(|e| e.to_string()));
        })
        .map_err(|e| e.to_string())?;
    answer.await.map_err(|_| "the lookup stopped".to_owned())?
}

/// The system's resolver. The tests put one in its place that can be held.
#[cfg(not(test))]
fn resolve(host: &str, port: u16) -> std::io::Result<Vec<SocketAddr>> {
    std::net::ToSocketAddrs::to_socket_addrs(&(host, port)).map(Iterator::collect)
}

#[cfg(test)]
use tests::resolve;

/// The checks of `connect`, in order: the host's size; what the module is
/// lent; the address, compared as text; the connections open; the connects
/// under way. Nothing is looked up, counted or locked before the address is
/// compared.
async fn connect(table: Arc<Table>, host: String, port: u16) -> Result<u32, String> {
    name_size(&host)?;
    let connects = match &*table.connecting {
        Connecting::Refused(why) => {
            table.kit_refuses(&host, port, false);
            return Err(why.clone());
        }
        Connecting::To(connects) => connects,
    };
    if !connects.allows(&host, port) {
        table.kit_refuses(&host, port, false);
        return Err(format!("{}:{port} is not an address in this module's settings", shown(&host)));
    }
    if let Some(refused) = table.kit_refuses(&host, port, true) {
        return Err(refused);
    }
    let opening = table.opening(Kind::Connect)?;
    let mut task = Aborting(tokio::spawn(open(unbracketed(&host).to_owned(), port, connects.within.connect)));
    let opened = tokio::select! {
        opened = task.join() => opened?,
        closed = table.next_closing(opening.closings) => return Err(closed.to_owned()),
    };
    table.admit(&opening, opened)
}

async fn write(table: Arc<Table>, rep: u32, bytes: Vec<u8>) -> Result<(), String> {
    if !(1..=WRITE_BYTES).contains(&bytes.len()) {
        return Err(format!("a write is 1 to {WRITE_BYTES} bytes; this one is {}", bytes.len()));
    }
    let conn = table.conn(rep)?;
    if let Some(why) = conn.phase().refusal() {
        return Err(why.to_owned());
    }
    let mut half = conn.write.try_lock().map_err(|_| WRITE_UNDER_WAY.to_owned())?;
    let Some(writing) = half.as_mut() else { return Err(conn.closed_text().to_owned()) };
    let written = tokio::select! {
        written = async { writing.write_all(&bytes).await?; writing.flush().await } => written.map_err(|e| e.to_string()),
        () = conn.closing() => Err(conn.closed_text().to_owned()),
    };
    if let Phase::Closed(_) = conn.phase() {
        half.take();
        return Err(conn.closed_text().to_owned());
    }
    written
}

async fn read(table: Arc<Table>, rep: u32, max: u32) -> Result<Vec<u8>, String> {
    if !(1..=READ_BYTES).contains(&max) {
        return Err(format!("a read asks for 1 to {READ_BYTES} bytes; this one asks for {max}"));
    }
    let conn = table.conn(rep)?;
    if let Some(why) = conn.phase().refusal() {
        return Err(why.to_owned());
    }
    let mut half = conn.read.try_lock().map_err(|_| READ_WAITING.to_owned())?;
    let Some(reading) = half.as_mut() else { return Err(conn.closed_text().to_owned()) };
    let mut buffer = vec![0u8; max as usize];
    let read = tokio::select! {
        read = reading.read(&mut buffer) => read.map_err(|e| e.to_string()),
        () = conn.closing() => Err(conn.closed_text().to_owned()),
    };
    if let Phase::Closed(_) = conn.phase() {
        half.take();
        return Err(conn.closed_text().to_owned());
    }
    buffer.truncate(read?);
    Ok(buffer)
}

/// How a handshake ended other than in TLS.
enum Unfinished {
    Failed(String),
    Slow(Duration),
}

async fn start_tls(table: Arc<Table>, rep: u32, server_name: String) -> Result<(), String> {
    name_size(&server_name)?;
    let conn = table.conn(rep)?;
    match conn.phase() {
        Phase::Plain => {}
        Phase::Tls => return Err(ALREADY_TLS.to_owned()),
        phase @ (Phase::Upgrading | Phase::Broken | Phase::Closed(_)) => return Err(phase.refusal().unwrap_or(TLS_STARTING).to_owned()),
    }
    let with = shown(&server_name);
    let failed = |why: String| format!("TLS with {with}: {}", shown(&why));
    let (Ok(mut reading), Ok(mut writing)) = (conn.read.try_lock(), conn.write.try_lock()) else { return Err(TLS_NOT_IDLE.to_owned()) };
    let server = ServerName::try_from(server_name).map_err(|e| failed(e.to_string()))?;
    let Connecting::To(connects) = &*table.connecting else { return Err(Closed::Unloaded.text().to_owned()) };
    let opening = table.opening(Kind::Handshake)?;
    let (Some(read_half), Some(write_half)) = (reading.take(), writing.take()) else { return Err(conn.closed_text().to_owned()) };
    *locked(&conn.phase) = Phase::Upgrading;
    drop((reading, writing));
    let plain = read_half.unsplit(write_half);
    let (connector, within) = (tokio_rustls::TlsConnector::from(connects.tls.clone()), connects.within.tls);
    // The wait for the process's permit counts against the handshake's limit.
    let mut task = Aborting(tokio::spawn(async move {
        let handshake = async {
            let _permit = OPENING_IN_PROCESS.acquire().await.map_err(|e| Unfinished::Failed(e.to_string()))?;
            connector.connect(server, plain).await.map_err(|e| Unfinished::Failed(e.to_string()))
        };
        Ok(tokio::time::timeout(within, handshake).await.unwrap_or(Err(Unfinished::Slow(within))))
    }));
    let upgraded = tokio::select! {
        upgraded = task.join() => upgraded.map_err(Unfinished::Failed).and_then(|upgraded| upgraded),
        () = conn.closing() => return Err(conn.closed_text().to_owned()),
    };
    drop(opening);
    let tls = upgraded.map_err(|unfinished| {
        conn.broken();
        match unfinished {
            Unfinished::Failed(why) => failed(why),
            Unfinished::Slow(within) => format!("TLS with {with} did not finish within {} s", within.as_secs()),
        }
    })?;
    let (read_half, write_half) = tokio::io::split(Box::new(tls) as Stream);
    let (mut reading, mut writing) = (conn.read.lock().await, conn.write.lock().await);
    let mut phase = locked(&conn.phase);
    match *phase {
        Phase::Upgrading => {
            *reading = Some(read_half);
            *writing = Some(write_half);
            *phase = Phase::Tls;
            Ok(())
        }
        Phase::Plain | Phase::Tls | Phase::Broken | Phase::Closed(_) => Err(phase.refusal().unwrap_or(Closed::Unloaded.text()).to_owned()),
    }
}

/// The host's side of the `connection` resource: its number names an entry
/// in the instance's table.
pub(crate) struct Connection;

type Answer<T> = wasmtime::Result<(Result<T, String>,)>;

fn table_of(accessor: &Accessor<Guest>) -> Arc<Table> {
    accessor.with(|mut access| access.get().net.clone())
}

/// Links `net`; a component that does not import it is unaffected.
pub(crate) fn link(linker: &mut Linker<Guest>) -> wasmtime::Result<()> {
    let mut net = linker.instance(NET)?;
    net.resource("connection", ResourceType::host::<Connection>(), |store, rep| {
        store.data().net.forget(rep);
        Ok(())
    })?;
    net.func_wrap_concurrent("connect", |accessor: &Accessor<Guest>, (host, port): (String, u16)| {
        let table = table_of(accessor);
        Box::pin(async move { Answer::<Resource<Connection>>::Ok((connect(table, host, port).await.map(Resource::new_own),)) })
    })?;
    net.func_wrap_concurrent("[method]connection.write", |accessor: &Accessor<Guest>, (this, bytes): (Resource<Connection>, Vec<u8>)| {
        let table = table_of(accessor);
        Box::pin(async move { Answer::<()>::Ok((write(table, this.rep(), bytes).await,)) })
    })?;
    net.func_wrap_concurrent("[method]connection.read", |accessor: &Accessor<Guest>, (this, max): (Resource<Connection>, u32)| {
        let table = table_of(accessor);
        Box::pin(async move { Answer::<Vec<u8>>::Ok((read(table, this.rep(), max).await,)) })
    })?;
    net.func_wrap_concurrent("[method]connection.start-tls", |accessor: &Accessor<Guest>, (this, server_name): (Resource<Connection>, String)| {
        let table = table_of(accessor);
        Box::pin(async move { Answer::<()>::Ok((start_tls(table, this.rep(), server_name).await,)) })
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Address, Connecting, Connects, Table, Within, connect, shown, unbracketed};
    use std::net::{SocketAddr, ToSocketAddrs};
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::{Duration, Instant};

    /// A name whose lookup stands still until the test lets it go.
    const STILL: &str = "stands.still.test";

    /// Lookups of `STILL` under way, and whether they may end.
    static HELD: Mutex<(usize, bool)> = Mutex::new((0, false));
    static LET_GO: Condvar = Condvar::new();

    pub(super) fn resolve(host: &str, port: u16) -> std::io::Result<Vec<SocketAddr>> {
        if host != STILL {
            return (host, port).to_socket_addrs().map(Iterator::collect);
        }
        let mut held = HELD.lock().unwrap();
        held.0 += 1;
        held = LET_GO.wait_while(held, |held| !held.1).unwrap();
        held.0 -= 1;
        Err(std::io::Error::other("the test let the lookup go"))
    }

    fn held() -> usize {
        HELD.lock().unwrap().0
    }

    fn let_go() {
        HELD.lock().unwrap().1 = true;
        LET_GO.notify_all();
    }

    async fn until(what: &str, done: impl Fn() -> bool) {
        let waiting = async {
            while !done() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(5), waiting).await.unwrap_or_else(|_| panic!("{what} within 5 s"));
    }

    fn no_roots() -> Arc<tokio_rustls::rustls::ClientConfig> {
        let provider = Arc::new(tokio_rustls::rustls::crypto::ring::default_provider());
        let tls = tokio_rustls::rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(tokio_rustls::rustls::RootCertStore::empty())
            .with_no_client_auth();
        Arc::new(tls)
    }

    #[test]
    fn lookups_the_system_holds_up_hold_up_no_other_connect_and_a_ninth_is_refused() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let addresses = vec![Address { host: STILL.into(), port }, Address { host: "127.0.0.1".into(), port }];
            let instance = |connect: Duration| Table::new(Arc::new(Connecting::To(Connects::new(addresses.clone(), no_roots()).with_limits(Within { connect, tls: connect }))));
            // Two instances, four connects each, to a name whose lookup stands still.
            let (first, second) = (instance(Duration::from_secs(1)), instance(Duration::from_secs(1)));
            let looking: Vec<_> = [&first, &second].into_iter().flat_map(|table| (0..4).map(|_| tokio::spawn(connect(table.clone(), STILL.into(), port)))).collect();
            until("8 lookups under way", || held() == 8).await;
            // While those 8 connects are under way they hold the process's cap:
            // a connect to an address waits.
            let other = instance(Duration::from_secs(5));
            let plain = tokio::spawn(connect(other.clone(), "127.0.0.1".into(), port));
            tokio::time::sleep(Duration::from_millis(300)).await;
            assert!(!plain.is_finished(), "a connect began while 8 were under way");
            for looked in looking {
                assert_eq!(looked.await.unwrap(), Err(format!("{STILL}:{port} did not accept a connection within 1 s")));
            }
            // Let go at their time limit, they hold up no one, though the
            // system still holds their lookups.
            let opened = tokio::time::timeout(Duration::from_secs(2), plain).await.expect("the connect to an address waited on lookups that were let go");
            assert_eq!(opened.unwrap(), Ok(0));
            assert_eq!(held(), 8);
            let started = Instant::now();
            assert_eq!(
                connect(other.clone(), STILL.into(), port).await,
                Err(format!("{STILL}:{port}: listen-fire is looking up 8 names already, the most it does at once"))
            );
            assert!(started.elapsed() < Duration::from_millis(500), "refused after {:?}", started.elapsed());
            let_go();
            until("the held lookups end", || held() == 0).await;
        });
    }

    #[test]
    fn shown_escapes_control_and_invisible_characters_and_cuts_at_120() {
        assert_eq!(shown("db.example.com\n\u{1b}[2K\u{202e}"), "db.example.com\\u{a}\\u{1b}[2K\\u{202e}");
        assert_eq!(shown(&"x".repeat(500)), format!("{}…", "x".repeat(120)));
        assert_eq!(shown(&"y".repeat(120)), "y".repeat(120));
    }

    #[test]
    fn an_address_is_compared_as_text_with_case_and_one_pair_of_brackets_ignored() {
        let provider = Arc::new(tokio_rustls::rustls::crypto::ring::default_provider());
        let tls = tokio_rustls::rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(tokio_rustls::rustls::RootCertStore::empty())
            .with_no_client_auth();
        let connects = Connects::new(
            vec![Address { host: "DB.example.com".into(), port: 5432 }, Address { host: "::1".into(), port: 5432 }, Address { host: "[fe80::1]".into(), port: 1 }],
            Arc::new(tls),
        );
        assert!(connects.allows("db.example.com", 5432));
        assert!(!connects.allows("db.example.com", 5433));
        assert!(!connects.allows("db.example.com.", 5432));
        assert!(connects.allows("::1", 5432));
        assert!(connects.allows("[::1]", 5432));
        assert!(!connects.allows("[[::1]]", 5432));
        assert!(connects.allows("fe80::1", 1));
        assert!(!connects.allows("127.0.0.1", 5432));
        assert_eq!(unbracketed("[::1"), "[::1");
    }
}
