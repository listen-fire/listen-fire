//! Files, lent to a component one call at a time. A component that moves files imports
//! `lf:module/call-files`, whose `put` and `read` take the call's handle (`state::CallCtx`) and move
//! a file's bytes as a stream, at most `CHUNK` bytes at a time, through a `FileStore` the host's
//! caller provides. Each limit is checked before the work it limits; a call lent nothing is
//! answered its refusal. When the call returns or passes its time limit the handle closes: every
//! stream of it is closed, every half written file removed, and the bytes it held of the host's
//! budget given back.

use std::future::poll_fn;
use std::pin::Pin;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use futures::Stream;
use futures::future::BoxFuture;
use serde_json::Value;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, watch};
use wasmtime::component::{Accessor, Destination, Linker, Resource, Source, StreamConsumer, StreamProducer, StreamReader, StreamResult, VecBuffer};
use wasmtime::{AsContextMut, StoreContextMut};

use super::Guest;
use super::state::CallCtx;

pub(crate) const CALL_FILES: &str = "lf:module/call-files@0.1.0";

/// The most bytes one file may hold.
pub const FILE_BYTES: u64 = 104_857_600;
/// The most files one call may store and read, together. A file refused after it was counted
/// still counts.
pub const FILES_PER_CALL: u32 = 200;
/// The most bytes of files one call may store and read, together.
pub const BYTES_PER_CALL: u64 = 1_073_741_824;
/// The bytes of files the whole process may hold at once, every call's streams together. A stream
/// that would pass it waits for another to end, until its own call ends.
pub const IN_FLIGHT_BYTES: usize = 268_435_456;
/// The most bytes moved at once, either way.
pub const CHUNK: usize = 65_536;
/// What one stream holds at most, and so reserves of the budget for its whole life: the chunk the
/// module handed over and the one the store works on (`put`), or the chunk the module has not yet
/// taken and the one the store reads next (`read`).
pub const STREAM_HOLDS: usize = 2 * CHUNK;
/// The longest file value `read` takes, and its deepest nesting: it is parsed before it is
/// compared, and a parser with no depth limit of its own would follow a deep one down the stack.
pub const FILE_VALUE_BYTES: usize = 65_536;
pub const FILE_VALUE_DEPTH: usize = 32;

const ENDED: &str = "this call has ended";

/// A file's bytes as a store takes or gives them: chunks in order, then the end. An error ends
/// the stream.
pub type FileBytes = Pin<Box<dyn Stream<Item = Result<Vec<u8>, String>> + Send>>;

/// Where files are kept. Every function names the tenant whose file it is.
pub trait FileStore: Send + Sync {
    /// Begins storing `putting.body` as a file of `tenant`. The file is half written, and named
    /// by `Storing::part`, until `Storing::stored` answers its file value. An error in the body is
    /// a refusal the store answers `stored` with.
    fn put(&self, tenant: &str, putting: Putting) -> Result<Storing, String>;
    /// The bytes of the file `file` (a file value) of `tenant`, in chunks of at most `CHUNK` bytes.
    fn open(&self, tenant: &str, file: &Value) -> BoxFuture<'static, Result<FileBytes, String>>;
    /// Removes the half written file `part` of `tenant`, if it is there. Called with the `stored`
    /// future of it already dropped, and after `stored` answered an error. It runs where a call's
    /// handle closes, so it hands slow work elsewhere rather than wait for it.
    fn remove(&self, tenant: &str, part: &str);
}

pub struct Putting {
    pub name: String,
    pub content_type: String,
    /// The size the module declared. The host refuses a body that does not match it before the
    /// store sees its end.
    pub size: Option<u64>,
    pub body: FileBytes,
}

pub struct Storing {
    /// Names the half written file to `FileStore::remove`.
    pub part: String,
    /// The stored file's value, as JSON, once every byte is stored.
    pub stored: BoxFuture<'static, Result<String, String>>,
}

/// What one call may do with files.
pub enum FilesLending {
    /// Nothing: `put` and `read` answer this.
    Refused(String),
    Lent(LentFiles),
}

impl FilesLending {
    /// Lends nothing to a call of `method`.
    pub fn not_lent(method: &str) -> FilesLending {
        FilesLending::Refused(format!("files are not lent to a \"{method}\" call"))
    }
}

pub struct LentFiles {
    pub store: Arc<dyn FileStore>,
    pub tenant: String,
    /// The file values the call may read besides those it stores: the ones in its arguments.
    pub readable: Vec<Value>,
    /// The budget of bytes in flight the call's streams reserve from (`InFlight::host_wide`).
    pub in_flight: InFlight,
}

/// A budget of bytes in flight. Each stream reserves `STREAM_HOLDS` of it for its whole life, and
/// waits while there is not that much left.
#[derive(Clone)]
pub struct InFlight {
    free: Arc<Semaphore>,
    most: usize,
}

impl InFlight {
    /// The process's budget of `IN_FLIGHT_BYTES`, one for every call lent files.
    pub fn host_wide() -> InFlight {
        static HOST: OnceLock<InFlight> = OnceLock::new();
        HOST.get_or_init(|| InFlight::of(IN_FLIGHT_BYTES)).clone()
    }

    /// A budget of `most` bytes of its own. One under `STREAM_HOLDS` lets no stream start.
    pub fn of(most: usize) -> InFlight {
        InFlight { free: Arc::new(Semaphore::new(most)), most }
    }

    /// The bytes streams hold of it now.
    pub fn held(&self) -> usize {
        self.most - self.free.available_permits()
    }

    async fn reserve(&self) -> Result<OwnedSemaphorePermit, String> {
        // The semaphore is never closed, so this waits until it has the bytes.
        self.free.clone().acquire_many_owned(STREAM_HOLDS as u32).await.map_err(|_| ENDED.to_owned())
    }
}

fn over_the_file_limit(name: &str) -> String {
    format!("the file \"{name}\" is over the limit of {FILE_BYTES} bytes")
}

fn past_the_time_limit(name: &str, limit: Duration) -> String {
    format!("the file \"{name}\" was still being stored when this call's time limit of {}s passed", limit.as_secs_f64())
}

fn files_a_call() -> String {
    format!("this call stored {FILES_PER_CALL} files, the most one call may")
}

fn bytes_a_call() -> String {
    format!("this call moved {BYTES_PER_CALL} bytes of files, the most one call may")
}

fn not_readable(file: &Value) -> String {
    format!("the file {file} is not in this call's arguments and was not stored by this call")
}

fn not_as_declared(name: &str, declared: u64, arrived: Option<u64>) -> String {
    let arrived = arrived.map_or_else(|| "more".to_owned(), |arrived| arrived.to_string());
    format!("the file \"{name}\" was declared to be {declared} bytes, but {arrived} arrived")
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Why a call's handle closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Closing {
    Open,
    Returned,
    PassedItsTime(Duration),
}

/// What a function the module was waiting on is answered when the handle closes: a `put` that
/// was storing `storing` says the time limit was met.
fn closed_text(closing: Closing, storing: Option<&str>) -> String {
    match (closing, storing) {
        (Closing::PassedItsTime(limit), Some(name)) => past_the_time_limit(name, limit),
        (Closing::PassedItsTime(_), None) | (Closing::Returned | Closing::Open, _) => ENDED.to_owned(),
    }
}

/// The files part of one call's handle.
pub(crate) struct CallFiles {
    lending: FilesLending,
    files: AtomicU32,
    bytes: Arc<AtomicU64>,
    stored: Mutex<Vec<Value>>,
    /// Every stream the call opened; none once the handle closed, so none opens after.
    streams: Mutex<Option<Vec<Moving>>>,
    closing: watch::Sender<Closing>,
}

enum Moving {
    In(Arc<Mutex<Option<HeldPut>>>),
    Out(Arc<Mutex<Option<HeldRead>>>),
}

/// What the host holds of one `put` while it runs; dropped as it ends or as the handle closes.
struct HeldPut {
    // Fields drop in order: the store's work on the file stops before its file is removed.
    stored: BoxFuture<'static, Result<String, String>>,
    from_module: Arc<Handoff>,
    part: Part,
    _budget: OwnedSemaphorePermit,
}

impl Drop for HeldPut {
    fn drop(&mut self) {
        // The module's stream is closed on its next write.
        self.from_module.end(End::Closed);
    }
}

/// A half written file, removed when dropped unless it was finished.
struct Part {
    store: Arc<dyn FileStore>,
    tenant: String,
    part: Option<String>,
}

impl Drop for Part {
    fn drop(&mut self) {
        if let Some(part) = self.part.take() {
            self.store.remove(&self.tenant, &part);
        }
    }
}

/// What the host holds of one `read` while it runs.
struct HeldRead {
    bytes: FileBytes,
    /// A chunk the module has not yet taken all of, and how much of it it took.
    pending: Option<(Vec<u8>, usize)>,
    sent: u64,
    _budget: OwnedSemaphorePermit,
}

/// What a call's lending lends a stream.
struct Lent {
    store: Arc<dyn FileStore>,
    tenant: String,
    in_flight: InFlight,
}

pub(crate) struct PutAsked {
    pub(crate) name: String,
    pub(crate) content_type: String,
    pub(crate) size: Option<u64>,
}

impl CallFiles {
    pub(crate) fn new(lending: FilesLending) -> CallFiles {
        CallFiles {
            lending,
            files: AtomicU32::new(0),
            bytes: Arc::default(),
            stored: Mutex::default(),
            streams: Mutex::new(Some(Vec::new())),
            closing: watch::channel(Closing::Open).0,
        }
    }

    /// Closes every stream of the call, removes every half written file and gives back what they
    /// held of the budget; a function waiting is answered by `closing`.
    pub(crate) fn close(&self, closing: Closing) {
        self.closing.send_if_modified(|now| match *now {
            Closing::Open => {
                *now = closing;
                true
            }
            Closing::Returned | Closing::PassedItsTime(_) => false,
        });
        let open = lock(&self.streams).take().unwrap_or_default();
        for moving in open {
            match moving {
                Moving::In(held) => drop(lock(&held).take()),
                Moving::Out(held) => drop(lock(&held).take()),
            }
        }
    }

    async fn closed(&self) -> Closing {
        let mut closing = self.closing.subscribe();
        match closing.wait_for(|closing| *closing != Closing::Open).await {
            Ok(closing) => *closing,
            Err(_) => Closing::Returned,
        }
    }

    fn lent(&self) -> Result<Lent, String> {
        match &self.lending {
            FilesLending::Refused(why) => Err(why.clone()),
            FilesLending::Lent(lent) => match *self.closing.borrow() {
                Closing::Open => Ok(Lent { store: lent.store.clone(), tenant: lent.tenant.clone(), in_flight: lent.in_flight.clone() }),
                Closing::Returned | Closing::PassedItsTime(_) => Err(ENDED.to_owned()),
            },
        }
    }

    fn count_file(&self) -> Result<(), String> {
        self.files.try_update(Ordering::Relaxed, Ordering::Relaxed, |files| (files < FILES_PER_CALL).then_some(files + 1)).map(|_| ()).map_err(|_| files_a_call())
    }

    /// Whether the call may begin storing `asked`: each limit its declared size already passes,
    /// then its place among the call's files.
    fn admit_put(&self, asked: &PutAsked) -> Result<Lent, String> {
        let lent = self.lent()?;
        if let Some(size) = asked.size {
            if size > FILE_BYTES {
                return Err(over_the_file_limit(&asked.name));
            }
            if self.bytes.load(Ordering::Relaxed).saturating_add(size) > BYTES_PER_CALL {
                return Err(bytes_a_call());
            }
        }
        self.count_file()?;
        Ok(lent)
    }

    /// Whether the call may read `file`: a file value it was given or stored.
    fn admit_read(&self, file: &str) -> Result<(Lent, Value), String> {
        let lent = self.lent()?;
        let value = file_value(file)?;
        let given = match &self.lending {
            FilesLending::Lent(lent) => lent.readable.contains(&value),
            FilesLending::Refused(_) => false,
        };
        if !given && !lock(&self.stored).contains(&value) {
            return Err(not_readable(&value));
        }
        self.count_file()?;
        Ok((lent, value))
    }

    /// The stream's reservation of the budget, waited for until the handle closes.
    async fn reserve(&self, lent: &Lent, storing: Option<&str>) -> Result<OwnedSemaphorePermit, String> {
        tokio::select! {
            biased;
            closing = self.closed() => Err(closed_text(closing, storing)),
            reserved = lent.in_flight.reserve() => reserved,
        }
    }

    /// Keeps `moving` with the handle, so its closing drops it; refused once the handle closed.
    fn keep(&self, moving: Moving) -> Result<(), String> {
        let mut streams = lock(&self.streams);
        match streams.as_mut() {
            Some(streams) => {
                streams.push(moving);
                Ok(())
            }
            None => {
                drop(streams);
                match moving {
                    Moving::In(held) => drop(lock(&held).take()),
                    Moving::Out(held) => drop(lock(&held).take()),
                }
                Err(ENDED.to_owned())
            }
        }
    }

    /// Hands the store a body fed by the module's stream, and keeps what it holds with the handle.
    fn start_put(&self, lent: Lent, asked: PutAsked, budget: OwnedSemaphorePermit) -> Result<(Arc<Mutex<Option<HeldPut>>>, Arc<Handoff>), String> {
        let from_module = Arc::new(Handoff::new(&asked, self.bytes.clone()));
        let PutAsked { name, content_type, size } = asked;
        let putting = Putting { name, content_type, size, body: Box::pin(ToStore(from_module.clone())) };
        let Storing { part, stored } = lent.store.put(&lent.tenant, putting)?;
        let part = Part { store: lent.store, tenant: lent.tenant, part: Some(part) };
        let held = Arc::new(Mutex::new(Some(HeldPut { stored, from_module: from_module.clone(), part, _budget: budget })));
        self.keep(Moving::In(held.clone()))?;
        Ok((held, from_module))
    }

    /// The stored file's value, once the store has every byte; or why it was not stored.
    async fn finish_put(&self, held: &Arc<Mutex<Option<HeldPut>>>, from_module: &Handoff, name: &str) -> Result<String, String> {
        let storing = poll_fn(|cx| match lock(held).as_mut() {
            Some(put) => put.stored.as_mut().poll(cx).map(Some),
            None => Poll::Ready(None),
        });
        let answered = tokio::select! {
            answered = storing => answered,
            closing = self.closed() => return Err(closed_text(closing, Some(name))),
        };
        let taken = lock(held).take();
        match (answered, from_module.refusal(), taken) {
            (None, _, _) | (Some(_), _, None) => Err(closed_text(*self.closing.borrow(), Some(name))),
            (Some(_), Some(refused), Some(_)) => Err(refused),
            (Some(Err(failed)), None, Some(_)) => Err(failed),
            (Some(Ok(stored)), None, Some(mut put)) => {
                let value = serde_json::from_str::<Value>(&stored).map_err(|e| format!("the file store answered a file value that is not JSON: {e}"))?;
                put.part.part = None;
                lock(&self.stored).push(value);
                Ok(stored)
            }
        }
    }

    /// Opens `file` for the module to read, and keeps it with the handle.
    async fn open(&self, lent: Lent, file: &Value, budget: OwnedSemaphorePermit) -> Result<Arc<Mutex<Option<HeldRead>>>, String> {
        let bytes = tokio::select! {
            biased;
            closing = self.closed() => return Err(closed_text(closing, None)),
            opened = lent.store.open(&lent.tenant, file) => opened?,
        };
        let held = Arc::new(Mutex::new(Some(HeldRead { bytes, pending: None, sent: 0, _budget: budget })));
        self.keep(Moving::Out(held.clone()))?;
        Ok(held)
    }

    /// Counts `n` bytes against the call's bytes.
    fn count_bytes(bytes: &AtomicU64, n: u64) -> Result<(), String> {
        bytes
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |moved| moved.checked_add(n).filter(|&moved| moved <= BYTES_PER_CALL))
            .map(|_| ())
            .map_err(|_| bytes_a_call())
    }
}

impl Drop for CallFiles {
    fn drop(&mut self) {
        self.close(Closing::Returned);
    }
}

/// `file`, parsed, when it is short and shallow enough to parse.
fn file_value(file: &str) -> Result<Value, String> {
    if file.len() > FILE_VALUE_BYTES {
        return Err(format!("a file value is at most {FILE_VALUE_BYTES} bytes; this one is {}", file.len()));
    }
    if nesting(file) > FILE_VALUE_DEPTH {
        return Err(format!("a file value nests at most {FILE_VALUE_DEPTH} deep"));
    }
    serde_json::from_str(file).map_err(|e| format!("a file value is JSON, and this one is not: {e}"))
}

/// The deepest nesting of arrays and objects in `json`, outside its strings.
fn nesting(json: &str) -> usize {
    let (mut depth, mut deepest, mut in_string, mut escaped) = (0usize, 0usize, false, false);
    for byte in json.bytes() {
        match (in_string, escaped, byte) {
            (true, true, _) => escaped = false,
            (true, false, b'\\') => escaped = true,
            (true, false, b'"') => in_string = false,
            (true, false, _) => {}
            (false, _, b'"') => in_string = true,
            (false, _, b'[' | b'{') => {
                depth += 1;
                deepest = deepest.max(depth);
            }
            (false, _, b']' | b'}') => depth = depth.saturating_sub(1),
            (false, _, _) => {}
        }
    }
    deepest
}

/// How a module's stream ended, as the store is told.
#[derive(Clone)]
enum End {
    Whole,
    Refused(String),
    Closed,
}

/// One chunk at a time, from the module's stream to the store's body.
struct Handoff(Mutex<Handing>);

struct Handing {
    chunk: Option<Vec<u8>>,
    end: Option<End>,
    /// The store has been given the end.
    told: bool,
    arrived: u64,
    to_module: Option<Waker>,
    to_store: Option<Waker>,
    name: String,
    declared: Option<u64>,
    call_bytes: Arc<AtomicU64>,
}

impl Handoff {
    fn new(asked: &PutAsked, call_bytes: Arc<AtomicU64>) -> Handoff {
        Handoff(Mutex::new(Handing {
            chunk: None,
            end: None,
            told: false,
            arrived: 0,
            to_module: None,
            to_store: None,
            name: asked.name.clone(),
            declared: asked.size,
            call_bytes,
        }))
    }

    /// Ends the stream as `end`, unless it has ended.
    fn end(&self, end: End) {
        let mut handing = lock(&self.0);
        if handing.end.is_none() {
            handing.end = Some(end);
        }
        handing.wake_both();
    }

    fn refusal(&self) -> Option<String> {
        match &lock(&self.0).end {
            Some(End::Refused(refused)) => Some(refused.clone()),
            Some(End::Whole | End::Closed) | None => None,
        }
    }
}

impl Handing {
    fn wake_both(&mut self) {
        for waker in [self.to_module.take(), self.to_store.take()].into_iter().flatten() {
            waker.wake();
        }
    }

    /// Counts `n` more bytes of the file, or why they are refused.
    fn admit(&mut self, n: u64) -> Result<(), String> {
        let arrived = self.arrived + n;
        if arrived > FILE_BYTES {
            return Err(over_the_file_limit(&self.name));
        }
        if let Some(declared) = self.declared
            && arrived > declared
        {
            return Err(not_as_declared(&self.name, declared, None));
        }
        CallFiles::count_bytes(&self.call_bytes, n)?;
        self.arrived = arrived;
        Ok(())
    }
}

/// The host's end of a module's `put` stream.
struct FromModule(Arc<Handoff>);

impl<D> StreamConsumer<D> for FromModule {
    type Item = u8;

    fn poll_consume(self: Pin<&mut Self>, cx: &mut Context<'_>, store: StoreContextMut<'_, D>, src: Source<'_, u8>, finish: bool) -> Poll<wasmtime::Result<StreamResult>> {
        let mut handing = lock(&self.0.0);
        if handing.end.is_some() {
            return Poll::Ready(Ok(StreamResult::Dropped));
        }
        if handing.chunk.is_some() {
            if finish {
                return Poll::Ready(Ok(StreamResult::Cancelled));
            }
            handing.to_module = Some(cx.waker().clone());
            return Poll::Pending;
        }
        let mut src = src.as_direct(store);
        let offered = src.remaining()?;
        let n = offered.len().min(CHUNK);
        if n == 0 {
            return Poll::Ready(Ok(StreamResult::Completed));
        }
        if let Err(refused) = handing.admit(n as u64) {
            handing.end = Some(End::Refused(refused));
            handing.wake_both();
            return Poll::Ready(Ok(StreamResult::Dropped));
        }
        handing.chunk = Some(offered[..n].to_vec());
        src.mark_read(n);
        handing.wake_both();
        Poll::Ready(Ok(StreamResult::Completed))
    }
}

impl Drop for FromModule {
    // The module dropped its end: the file is whole, if it is the size declared.
    fn drop(&mut self) {
        let mut handing = lock(&self.0.0);
        if handing.end.is_none() {
            handing.end = Some(match handing.declared {
                Some(declared) if declared != handing.arrived => End::Refused(not_as_declared(&handing.name, declared, Some(handing.arrived))),
                Some(_) | None => End::Whole,
            });
        }
        handing.wake_both();
    }
}

/// The store's body of a `put`.
struct ToStore(Arc<Handoff>);

impl Stream for ToStore {
    type Item = Result<Vec<u8>, String>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let mut handing = lock(&self.0.0);
        if let Some(chunk) = handing.chunk.take() {
            handing.wake_both();
            return Poll::Ready(Some(Ok(chunk)));
        }
        if handing.told {
            return Poll::Ready(None);
        }
        let told = match &handing.end {
            None => {
                handing.to_store = Some(cx.waker().clone());
                return Poll::Pending;
            }
            Some(End::Whole) => None,
            Some(End::Refused(refused)) => Some(Err(refused.clone())),
            Some(End::Closed) => Some(Err(ENDED.to_owned())),
        };
        handing.told = true;
        Poll::Ready(told)
    }
}

/// The host's end of a module's `read` stream.
struct ToModule {
    held: Arc<Mutex<Option<HeldRead>>>,
    call_bytes: Arc<AtomicU64>,
}

impl<D> StreamProducer<D> for ToModule {
    type Item = u8;
    type Buffer = VecBuffer<u8>;

    fn poll_produce<'a>(self: Pin<&mut Self>, cx: &mut Context<'_>, mut store: StoreContextMut<'a, D>, dst: Destination<'a, u8, Self::Buffer>, finish: bool) -> Poll<wasmtime::Result<StreamResult>> {
        if dst.remaining(store.as_context_mut())? == Some(0) {
            return Poll::Ready(Ok(StreamResult::Completed));
        }
        let this = self.get_mut();
        let mut held = lock(&this.held);
        let next = match held.as_mut() {
            Some(read) => read.fill(cx, &this.call_bytes),
            None => Next::End,
        };
        match (next, finish) {
            (Next::Chunk, _) => {}
            (Next::Waiting, true) => return Poll::Ready(Ok(StreamResult::Cancelled)),
            (Next::Waiting, false) => return Poll::Pending,
            (Next::End, _) => {
                held.take();
                return Poll::Ready(Ok(StreamResult::Dropped));
            }
        }
        let Some((chunk, taken)) = held.as_mut().and_then(|read| read.pending.as_mut()) else {
            return Poll::Ready(Ok(StreamResult::Dropped));
        };
        let mut dst = dst.as_direct(store, CHUNK);
        let room = dst.remaining()?;
        let n = room.len().min(chunk.len() - *taken);
        room[..n].copy_from_slice(&chunk[*taken..*taken + n]);
        dst.mark_written(n);
        *taken += n;
        if *taken == chunk.len()
            && let Some(read) = held.as_mut()
        {
            read.pending = None;
        }
        Poll::Ready(Ok(StreamResult::Completed))
    }
}

/// What a read has for its module next.
enum Next {
    Chunk,
    Waiting,
    /// The file ended, failed, or met a limit: the module's stream ends.
    End,
}

impl HeldRead {
    /// A chunk pending for the module, asked of the store when there is none.
    fn fill(&mut self, cx: &mut Context<'_>, call_bytes: &AtomicU64) -> Next {
        while self.pending.is_none() {
            match self.bytes.as_mut().poll_next(cx) {
                Poll::Pending => return Next::Waiting,
                Poll::Ready(Some(Ok(chunk))) if chunk.is_empty() => {}
                Poll::Ready(Some(Ok(chunk))) => {
                    let n = chunk.len() as u64;
                    // A store's chunk over `CHUNK`, a file past `FILE_BYTES`, or the call's bytes used
                    // up: the module sees its stream end there.
                    if chunk.len() > CHUNK || self.sent + n > FILE_BYTES || CallFiles::count_bytes(call_bytes, n).is_err() {
                        return Next::End;
                    }
                    self.sent += n;
                    self.pending = Some((chunk, 0));
                }
                Poll::Ready(Some(Err(_)) | None) => return Next::End,
            }
        }
        Next::Chunk
    }
}

impl Drop for ToModule {
    // The module dropped its end: the file is closed and its budget given back.
    fn drop(&mut self) {
        lock(&self.held).take();
    }
}

fn files_of(accessor: &Accessor<Guest>, this: &Resource<CallCtx>) -> Option<Arc<CallFiles>> {
    let handles = accessor.with(|mut access| access.get().handles.clone());
    handles.files(this.rep())
}

async fn put(accessor: &Accessor<Guest>, this: Resource<CallCtx>, asked: PutAsked, mut body: StreamReader<u8>) -> wasmtime::Result<Result<String, String>> {
    let Some(call) = files_of(accessor, &this) else {
        body.close_with(accessor)?;
        return Ok(Err(ENDED.to_owned()));
    };
    let lent = match call.admit_put(&asked) {
        Ok(lent) => lent,
        Err(refused) => {
            body.close_with(accessor)?;
            return Ok(Err(refused));
        }
    };
    let budget = match call.reserve(&lent, Some(&asked.name)).await {
        Ok(budget) => budget,
        Err(refused) => {
            body.close_with(accessor)?;
            return Ok(Err(refused));
        }
    };
    let name = asked.name.clone();
    let (held, from_module) = match call.start_put(lent, asked, budget) {
        Ok(started) => started,
        Err(refused) => {
            body.close_with(accessor)?;
            return Ok(Err(refused));
        }
    };
    accessor.with(|mut access| body.pipe(&mut access, FromModule(from_module.clone())))?;
    Ok(call.finish_put(&held, &from_module, &name).await)
}

async fn read(accessor: &Accessor<Guest>, this: Resource<CallCtx>, file: String) -> wasmtime::Result<Result<StreamReader<u8>, String>> {
    let Some(call) = files_of(accessor, &this) else {
        return Ok(Err(ENDED.to_owned()));
    };
    let (lent, value) = match call.admit_read(&file) {
        Ok(admitted) => admitted,
        Err(refused) => return Ok(Err(refused)),
    };
    let budget = match call.reserve(&lent, None).await {
        Ok(budget) => budget,
        Err(refused) => return Ok(Err(refused)),
    };
    let held = match call.open(lent, &value, budget).await {
        Ok(held) => held,
        Err(refused) => return Ok(Err(refused)),
    };
    let producer = ToModule { held, call_bytes: call.bytes.clone() };
    let reader = accessor.with(|mut access| StreamReader::new(&mut access, producer))?;
    Ok(Ok(reader))
}

/// Links `call-files`; a component that does not import it is unaffected.
pub(crate) fn link(linker: &mut Linker<Guest>) -> wasmtime::Result<()> {
    let mut files = linker.instance(CALL_FILES)?;
    files.func_wrap_concurrent(
        "put",
        |accessor: &Accessor<Guest>, (this, name, content_type, size, body): (Resource<CallCtx>, String, String, Option<u64>, StreamReader<u8>)| {
            Box::pin(async move { Ok((put(accessor, this, PutAsked { name, content_type, size }, body).await?,)) })
        },
    )?;
    files.func_wrap_concurrent("read", |accessor: &Accessor<Guest>, (this, file): (Resource<CallCtx>, String)| {
        Box::pin(async move { Ok((read(accessor, this, file).await?,)) })
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::sync::{Arc, Mutex};
    use std::task::{Context, Waker};
    use std::time::Duration;

    use futures::future::BoxFuture;
    use serde_json::Value;

    use super::{CallFiles, Closing, FileBytes, FileStore, FilesLending, InFlight, LentFiles, PutAsked, Putting, STREAM_HOLDS, Storing, file_value, nesting};

    /// A store whose puts never finish and whose reads never give a byte; it says what it removed.
    #[derive(Default)]
    struct Never(Mutex<Vec<String>>);

    impl FileStore for Never {
        fn put(&self, _: &str, _: Putting) -> Result<Storing, String> {
            Ok(Storing { part: "part-1".to_owned(), stored: Box::pin(std::future::pending()) })
        }
        fn open(&self, _: &str, _: &Value) -> BoxFuture<'static, Result<FileBytes, String>> {
            Box::pin(async { Ok(Box::pin(futures::stream::pending()) as FileBytes) })
        }
        fn remove(&self, _: &str, part: &str) {
            self.0.lock().unwrap().push(part.to_owned());
        }
    }

    fn lent(store: &Arc<Never>, in_flight: &InFlight) -> CallFiles {
        CallFiles::new(FilesLending::Lent(LentFiles { store: store.clone(), tenant: "t".to_owned(), readable: vec![serde_json::json!({ "id": "f-1" })], in_flight: in_flight.clone() }))
    }

    fn asked() -> PutAsked {
        PutAsked { name: "a.bin".to_owned(), content_type: "application/octet-stream".to_owned(), size: None }
    }

    fn polled_once<F: Future>(future: F) -> std::pin::Pin<Box<F>> {
        let mut future = Box::pin(future);
        assert!(future.as_mut().poll(&mut Context::from_waker(Waker::noop())).is_pending());
        future
    }

    fn on_runtime<F: Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(future)
    }

    #[test]
    fn a_put_whose_future_is_dropped_holds_its_budget_until_its_handle_closes_and_then_holds_none() {
        on_runtime(async {
            let (store, in_flight) = (Arc::new(Never::default()), InFlight::of(STREAM_HOLDS));
            let call = lent(&store, &in_flight);
            let lent_files = call.admit_put(&asked()).unwrap();
            let budget = call.reserve(&lent_files, Some("a.bin")).await.unwrap();
            let (held, from_module) = call.start_put(lent_files, asked(), budget).unwrap();
            drop(polled_once(call.finish_put(&held, &from_module, "a.bin")));
            assert_eq!(in_flight.held(), STREAM_HOLDS, "the handle, not the dropped future, holds the stream");
            assert_eq!(*store.0.lock().unwrap(), Vec::<String>::new());
            drop(call);
            assert_eq!(in_flight.held(), 0);
            assert_eq!(*store.0.lock().unwrap(), vec!["part-1".to_owned()]);
            assert!(held.lock().unwrap().is_none());
        });
    }

    #[test]
    fn a_read_holds_its_budget_until_its_handle_closes() {
        on_runtime(async {
            let (store, in_flight) = (Arc::new(Never::default()), InFlight::of(STREAM_HOLDS));
            let call = lent(&store, &in_flight);
            let (lent_files, value) = call.admit_read(r#"{"id":"f-1"}"#).unwrap();
            let budget = call.reserve(&lent_files, None).await.unwrap();
            let held = call.open(lent_files, &value, budget).await.unwrap();
            assert_eq!(in_flight.held(), STREAM_HOLDS);
            call.close(Closing::Returned);
            assert_eq!(in_flight.held(), 0);
            assert!(held.lock().unwrap().is_none());
        });
    }

    #[test]
    fn a_stream_waiting_for_the_budget_is_answered_when_its_call_passes_its_time() {
        on_runtime(async {
            let (store, in_flight) = (Arc::new(Never::default()), InFlight::of(STREAM_HOLDS));
            let (first, second) = (lent(&store, &in_flight), lent(&store, &in_flight));
            let held = first.reserve(&first.admit_put(&asked()).unwrap(), Some("a.bin")).await.unwrap();
            let lent_files = second.admit_put(&asked()).unwrap();
            let mut waiting = polled_once(second.reserve(&lent_files, Some("b.bin")));
            second.close(Closing::PassedItsTime(Duration::from_secs(300)));
            let answered = std::future::poll_fn(|cx| waiting.as_mut().poll(cx).map(Some)).await;
            assert_eq!(answered.map(|reserved| reserved.map(drop)), Some(Err("the file \"b.bin\" was still being stored when this call's time limit of 300s passed".to_owned())));
            drop(held);
            assert_eq!(in_flight.held(), 0);
            assert_eq!(second.admit_put(&asked()).err(), Some("this call has ended".to_owned()));
        });
    }

    #[test]
    fn a_call_lent_nothing_is_refused_before_it_is_counted() {
        let call = CallFiles::new(FilesLending::not_lent("records.list"));
        assert_eq!(call.admit_put(&asked()).err(), Some("files are not lent to a \"records.list\" call".to_owned()));
        assert_eq!(call.admit_read(r#"{"id":"f-1"}"#).err(), Some("files are not lent to a \"records.list\" call".to_owned()));
        assert_eq!(call.files.load(std::sync::atomic::Ordering::Relaxed), 0);
    }

    #[test]
    fn nesting_counts_brackets_outside_strings_only() {
        assert_eq!(nesting(r#"{"id":"[[[[","a":[[1]]}"#), 3);
        assert_eq!(nesting(r#""\"[[""#), 0);
        assert_eq!(file_value(r#"{"b":1,"a":2}"#), file_value(r#"{"a":2,"b":1}"#));
    }
}
