//! The secrets host family (module-runtime secrets/family.ts): where a credential's fields are read from,
//! written back to and refreshed through, whatever stores them (a plain or
//! SOPS file, the environment). A store implements `SecretsBackend`; every
//! caller goes through the one `SecretsFamily`, so the rules a refresh keeps
//! are stated once:
//!
//! - A write-back names the version it was computed from, and is refused when
//!   the stored credential has moved on (compare-and-swap).
//! - A refresh runs at most once at a time per credential: in this process by
//!   sharing the one in flight, across processes by the store's lease on that
//!   credential (a secrets file's is the entry's own lock file beside it; a
//!   secrets module's is `secrets.lock`, so two listen-fire processes never
//!   refresh one credential at once). The refresher runs only if the stored
//!   credential is still the one the caller found stale.
//! - A store whose write rewrites every entry (a secrets file) is also held
//!   whole, but only for a reread or a write, never across the exchange: a
//!   refresh of one credential does not hold up another's.
//! - A store that could not keep a rotated token refuses before the token is
//!   spent.
//! - No secret value reaches a warning or an error message.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::rc::Rc;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

/// A credential's fields, every value a string (`expires_at` an ISO time).
pub type Fields = BTreeMap<String, String>;

/// A credential as stored, with the version a write-back must name.
#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    pub fields: Fields,
    /// Opaque; changes whenever the stored credential changes.
    pub version: String,
}

impl Record {
    pub fn of(fields: Fields) -> Record {
        let version = content_version(&fields);
        Record { fields, version }
    }
}

pub enum WriteBack {
    Written(Record),
    /// Kept for this process only (the environment); `why` names no value.
    NotPersisted { record: Record, why: String },
    Conflict(Record),
    Missing,
}

/// What a store implements. `reference` is the store's own name for a
/// credential: its name in a secrets file.
pub trait SecretsBackend {
    fn resolve(&self, reference: &str) -> Result<Option<Record>, String>;
    /// Merge `fields` over the stored ones, if the stored version is still `expected`.
    fn write_back(&self, reference: &str, fields: &Fields, expected: &str) -> Result<WriteBack, String>;
    /// Hold `reference` against every other holder of the store, other
    /// processes included; waits while another holds it. A module's lease
    /// lapses `ttl_ms` after it is granted, so a holder that died lets go then;
    /// a secrets file's lock ends with its holder's handle. A store only this
    /// process holds grants at once and holds nothing.
    fn lock<'a>(&'a self, _reference: &'a str, _ttl_ms: u64) -> LocalFuture<'a, Result<Lease, String>> {
        Box::pin(async { Ok(Lease::none()) })
    }
    fn unlock(&self, _reference: &str, _lease: Lease) {}
    /// Hold the whole store for one reread or write of a credential `lock` holds, released when the lease is
    /// dropped: a store whose write rewrites every credential holds it so no other credential's write is lost.
    /// One that writes each credential apart holds nothing.
    fn lock_whole(&self) -> LocalFuture<'_, Result<Lease, String>> {
        Box::pin(async { Ok(Lease::none()) })
    }
    /// Refuse, before a refresh spends a refresh token, when a write-back could not be stored.
    fn assert_writable(&self, _reference: &str) -> Result<(), String> {
        Ok(())
    }
}

/// A credential held by `lock` until `unlock`: the module's token for it, or
/// a secrets file's lock (released when dropped).
#[derive(Default)]
pub struct Lease {
    pub token: String,
    /// Held until the lease is dropped.
    _file: Option<FileLock>,
}

impl Lease {
    pub fn none() -> Lease {
        Lease::default()
    }

    pub fn of_token(token: String) -> Lease {
        Lease { token, _file: None }
    }

    pub fn of_file(lock: FileLock) -> Lease {
        Lease { token: lock.lock.display().to_string(), _file: Some(lock) }
    }
}

/// The family's refusals, by the TypeScript error each stands for.
#[derive(Debug, Clone, PartialEq)]
pub enum SecretError {
    Missing(String),
    Conflict(String),
    RefreshFailed { reference: String, detail: String },
    /// A call was refused as the credential stood (`refusal`, as the module
    /// said it), and the refresh that would have let it be retried failed.
    RefusedUnrefreshed { reference: String, refusal: String, detail: String },
    /// The store itself failed (sops could not run, the lock stayed held).
    Store(String),
}

impl SecretError {
    pub fn message(&self) -> String {
        match self {
            SecretError::Missing(reference) => format!("credential \"{reference}\" is not stored"),
            SecretError::Conflict(reference) => format!("credential \"{reference}\" changed since it was read; the write-back was refused"),
            SecretError::RefreshFailed { reference, detail } => format!("refreshing credential \"{reference}\" failed: {detail}"),
            SecretError::RefusedUnrefreshed { reference, refusal, detail } => {
                format!("credential \"{reference}\" was refused — {refusal} — and refreshing it failed: {detail}")
            }
            SecretError::Store(message) => message.clone(),
        }
    }

    /// The TypeScript error's `name`.
    pub fn name(&self) -> &'static str {
        match self {
            SecretError::Missing(_) => "SecretMissing",
            SecretError::Conflict(_) => "SecretVersionConflict",
            SecretError::RefreshFailed { .. } | SecretError::RefusedUnrefreshed { .. } => "SecretRefreshFailed",
            SecretError::Store(_) => "Error",
        }
    }
}

impl From<SecretError> for String {
    fn from(error: SecretError) -> String {
        error.message()
    }
}

pub type LocalFuture<'a, T> = Pin<Box<dyn Future<Output = T> + 'a>>;

/// Computes the fields a refresh changes from the credential as stored.
pub type Refresher<'a> = dyn Fn(Record) -> LocalFuture<'a, Result<Fields, RefreshFailure>> + 'a;

/// Why a refresh failed, and the fields to write on the entry all the same: a
/// `jwtBearer` credential's attempt and its failure, which every process reads
/// before it makes another (crate::jwt_bearer).
#[derive(Debug, Clone, PartialEq)]
pub struct RefreshFailure {
    pub why: String,
    pub written: Fields,
}

impl From<String> for RefreshFailure {
    fn from(why: String) -> RefreshFailure {
        RefreshFailure { why, written: Fields::new() }
    }
}

impl From<&str> for RefreshFailure {
    fn from(why: &str) -> RefreshFailure {
        RefreshFailure::from(why.to_string())
    }
}

type Flight = Rc<RefCell<Option<Result<Record, SecretError>>>>;

/// The marker of a refresh in flight. If the refresh's future is dropped (a call's time limit, a run given up), the
/// marker is cleared and the callers that wait on it are told it was cut off, rather than polling for ever.
struct Flying<'a> {
    flights: &'a RefCell<HashMap<String, Flight>>,
    reference: &'a str,
    flight: &'a Flight,
}

impl Drop for Flying<'_> {
    fn drop(&mut self) {
        let mut outcome = self.flight.borrow_mut();
        if outcome.is_none() {
            *outcome = Some(Err(SecretError::RefreshFailed { reference: self.reference.to_string(), detail: "the refresh was cut off before it finished".to_string() }));
        }
        self.flights.borrow_mut().remove(self.reference);
    }
}

pub struct SecretsFamily {
    backend: Box<dyn SecretsBackend>,
    cache: RefCell<HashMap<String, Record>>,
    flights: RefCell<HashMap<String, Flight>>,
    /// Credentials whose lock this process holds now.
    held: Rc<RefCell<HashSet<String>>>,
    warned: RefCell<HashSet<String>>,
    warn: Box<dyn Fn(&str)>,
    /// The last attempt at a `jwtBearer` token per credential, as this process made it: the store may not
    /// hold it (a write that failed or met a conflict, an entry from the environment).
    attempts: RefCell<HashMap<String, Fields>>,
}

/// A credential's field naming who holds its webhooks (crate::subscriptions).
pub const WEBHOOK_HOLDERS_FIELD: &str = "webhook_holders";

const POLL: Duration = Duration::from_millis(20);
/// How long a lock is waited for, and how long a secrets module's lease is asked for: each follows the token
/// call's time limit (crate::token_settings), so a caller waiting for an entry outwaits one whole exchange and a
/// module's lease does not lapse inside one. A secrets file's lock has no lease: it ends with its holder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LockTiming {
    pub wait: Duration,
    pub lease: Duration,
}

/// Beyond the token call itself, the longest a lock is rightly held: the reread, the write, a `sops` run.
const HOLD_MARGIN: Duration = Duration::from_secs(5);
const WAIT_FLOOR: Duration = Duration::from_secs(10);
const LEASE_FLOOR: Duration = Duration::from_secs(30);

impl LockTiming {
    pub fn for_call_timeout(call_timeout_ms: u64) -> LockTiming {
        let longest_hold = Duration::from_millis(call_timeout_ms) + HOLD_MARGIN;
        LockTiming { wait: WAIT_FLOOR.max(longest_hold), lease: LEASE_FLOOR.max(longest_hold * 2) }
    }

    /// As this process's token call time limit sets them.
    pub fn now() -> LockTiming {
        LockTiming::for_call_timeout(crate::token_settings::settings().call_timeout_ms)
    }

    /// The lease as a module's ttl: a holder that never lets go loses the lease then.
    pub fn lease_ttl_ms(self) -> u64 {
        u64::try_from(self.lease.as_millis()).unwrap_or(u64::MAX)
    }
}

pub const POLL_EVERY: Duration = POLL;

impl SecretsFamily {
    pub fn new(backend: Box<dyn SecretsBackend>, warn: Box<dyn Fn(&str)>) -> SecretsFamily {
        SecretsFamily {
            backend,
            cache: RefCell::new(HashMap::new()),
            flights: RefCell::new(HashMap::new()),
            held: Rc::new(RefCell::new(HashSet::new())),
            warned: RefCell::new(HashSet::new()),
            warn,
            attempts: RefCell::new(HashMap::new()),
        }
    }

    /// The credential, from the cache when it has been read before.
    pub fn resolve(&self, reference: &str) -> Result<Record, SecretError> {
        let cached = self.cache.borrow().get(reference).cloned();
        match cached {
            Some(record) => Ok(record),
            None => self.fresh(reference),
        }
    }

    /// The credential as this family last read or wrote it, if it has.
    pub fn cached(&self, reference: &str) -> Option<Record> {
        self.cache.borrow().get(reference).cloned()
    }

    /// Store `fields` over the credential at `expected`; a conflict when it has moved on.
    pub async fn write_back(&self, reference: &str, fields: &Fields, expected: &str) -> Result<Record, SecretError> {
        let _held = self.lock(reference).await?;
        let _whole = self.lock_whole().await?;
        let outcome = self.backend.write_back(reference, fields, expected).map_err(SecretError::Store)?;
        self.settle(reference, outcome, fields.values())
    }

    /// Store `fields` over whatever is stored now, under the lock, unless the
    /// credential stored now is another sign-in than `sent`, the record
    /// `fields` came back from: a new sign-in writes a new state id, and an
    /// older sign-in's token must not land beside it, where calls would send
    /// it and be lent the new sign-in's state. Whether it was written; a
    /// dropped update is said as a warning.
    pub async fn update_same_sign_in(&self, reference: &str, fields: &Fields, sent: &Record) -> Result<bool, SecretError> {
        let _held = self.lock(reference).await?;
        let _whole = self.lock_whole().await?;
        let current = self.fresh(reference)?;
        if another_sign_in(sent, &current) {
            (self.warn)(&format!("credential \"{reference}\" was signed in again while a call made with the earlier sign-in ran, so the credential update that call answered is not written"));
            return Ok(false);
        }
        let outcome = self.backend.write_back(reference, fields, &current.version).map_err(SecretError::Store)?;
        self.settle(reference, outcome, fields.values()).map(|_| true)
    }

    /// Refresh the credential the caller found stale at `seen_version`.
    pub async fn refresh(&self, reference: &str, seen_version: &str, refresher: &Refresher<'_>) -> Result<Record, SecretError> {
        let in_flight = self.flights.borrow().get(reference).cloned();
        if let Some(flight) = in_flight {
            loop {
                if let Some(outcome) = flight.borrow().clone() {
                    return outcome;
                }
                tokio::time::sleep(POLL).await;
            }
        }
        let flight: Flight = Rc::new(RefCell::new(None));
        self.flights.borrow_mut().insert(reference.to_string(), flight.clone());
        let flying = Flying { flights: &self.flights, reference, flight: &flight };
        let outcome = self.refresh_now(reference, seen_version, refresher).await;
        *flight.borrow_mut() = Some(outcome.clone());
        drop(flying);
        outcome
    }

    async fn refresh_now(&self, reference: &str, seen_version: &str, refresher: &Refresher<'_>) -> Result<Record, SecretError> {
        let _held = self.lock(reference).await?;
        let (seen, current) = {
            let _whole = self.lock_whole().await?;
            self.backend.assert_writable(reference).map_err(SecretError::Store)?;
            (self.cached(reference).filter(|record| record.version == seen_version), self.fresh(reference)?)
        };
        // Somebody refreshed it since the caller read it: theirs is the answer.
        // A runner renewing its hold on a webhook moves the version every few
        // minutes and refreshes nothing, so its token is still to be refreshed.
        if current.version != seen_version && !seen.is_some_and(|seen| differs_only_in_holders(&seen.fields, &current.fields)) {
            return Ok(current);
        }
        let changed = match refresher(self.with_later_attempt(reference, current.clone())).await {
            Ok(changed) => {
                self.remember_attempt(reference, &changed);
                changed
            }
            Err(RefreshFailure { why, written }) => {
                let detail = redact_secrets(&why, secret_values(&current.fields));
                if !written.is_empty() {
                    let marked: Fields = written.into_iter().map(|(field, value)| (field, redact_secrets(&value, secret_values(&current.fields)))).collect();
                    self.remember_attempt(reference, &marked);
                    let _whole = self.lock_whole().await?;
                    match self.backend.write_back(reference, &marked, &current.version) {
                        Ok(outcome) => {
                            let _ = self.settle(reference, outcome, secret_values(&current.fields));
                        }
                        Err(why) => (self.warn)(&redact_secrets(&why, secret_values(&current.fields))),
                    }
                }
                return Err(SecretError::RefreshFailed { reference: reference.to_string(), detail });
            }
        };
        // The token call may outlast the lease, and the provider has rotated the
        // token by now: a renewal that moved the version meanwhile must not cost
        // the only refresh token it still takes.
        let mut against = current.version.clone();
        let mut read = current.fields.clone();
        let _whole = self.lock_whole().await?;
        let outcome = loop {
            match self.backend.write_back(reference, &changed, &against).map_err(SecretError::Store)? {
                WriteBack::Conflict(now) if differs_only_in_holders(&read, &now.fields) => {
                    against = now.version;
                    read = now.fields;
                }
                outcome => break outcome,
            }
        };
        self.settle(reference, outcome, current.fields.values().chain(changed.values()))
    }

    /// `current` with this process's own last attempt in place of the stored one, when that is the later.
    fn with_later_attempt(&self, reference: &str, mut current: Record) -> Record {
        let remembered = self.attempts.borrow().get(reference).cloned();
        let Some(remembered) = remembered else { return current };
        let at = |fields: &Fields| fields.get(crate::oauth2::TOKEN_ATTEMPTED_AT_FIELD).and_then(|at| parse_instant_ms(at));
        if at(&remembered) > at(&current.fields) {
            current.fields.extend(remembered);
        }
        current
    }

    fn remember_attempt(&self, reference: &str, written: &Fields) {
        let marker: Fields = written.iter().filter(|(field, _)| ATTEMPT_MARKER.contains(&field.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect();
        if !marker.is_empty() {
            self.attempts.borrow_mut().insert(reference.to_string(), marker);
        }
    }

    fn fresh(&self, reference: &str) -> Result<Record, SecretError> {
        match self.backend.resolve(reference).map_err(SecretError::Store)? {
            Some(record) => {
                self.cache.borrow_mut().insert(reference.to_string(), record.clone());
                Ok(record)
            }
            None => {
                self.cache.borrow_mut().remove(reference);
                Err(SecretError::Missing(reference.to_string()))
            }
        }
    }

    fn settle<'v>(&self, reference: &str, outcome: WriteBack, values: impl Iterator<Item = &'v String>) -> Result<Record, SecretError> {
        match outcome {
            WriteBack::Written(record) => {
                self.cache.borrow_mut().insert(reference.to_string(), record.clone());
                Ok(record)
            }
            WriteBack::NotPersisted { record, why } => {
                self.cache.borrow_mut().insert(reference.to_string(), record.clone());
                if self.warned.borrow_mut().insert(reference.to_string()) {
                    (self.warn)(&redact_secrets(&why, values));
                }
                Ok(record)
            }
            WriteBack::Conflict(current) => {
                self.cache.borrow_mut().insert(reference.to_string(), current);
                Err(SecretError::Conflict(reference.to_string()))
            }
            WriteBack::Missing => {
                self.cache.borrow_mut().remove(reference);
                Err(SecretError::Missing(reference.to_string()))
            }
        }
    }

    async fn lock_whole(&self) -> Result<Lease, SecretError> {
        self.backend.lock_whole().await.map_err(SecretError::Store)
    }

    /// This credential's lock: against this process's other callers, then
    /// against every other process through the store's lease.
    async fn lock(&self, reference: &str) -> Result<Held<'_>, SecretError> {
        while self.held.borrow().contains(reference) {
            tokio::time::sleep(POLL).await;
        }
        self.held.borrow_mut().insert(reference.to_string());
        let mut held = Held { reference: reference.to_string(), set: self.held.clone(), lease: None, backend: self.backend.as_ref() };
        held.lease = Some(self.backend.lock(reference, LockTiming::now().lease_ttl_ms()).await.map_err(SecretError::Store)?);
        Ok(held)
    }
}

/// The values a refresh's texts are redacted of: every field's but the host's own token fields: the attempt
/// marker, already redacted, which a failure inside the gap repeats, and the pin, whose key field name a
/// failure names.
fn secret_values(fields: &Fields) -> impl Iterator<Item = &String> {
    fields.iter().filter(|(field, _)| !crate::oauth2::TOKEN_HOST_FIELDS.contains(&field.as_str())).map(|(_, value)| value)
}

/// The two fields that mark a `jwtBearer` credential's last attempt at a token and its failure.
const ATTEMPT_MARKER: [&str; 2] = [crate::oauth2::TOKEN_ATTEMPTED_AT_FIELD, crate::oauth2::TOKEN_LAST_FAILURE_FIELD];

fn differs_only_in_holders(seen: &Fields, current: &Fields) -> bool {
    let others = |fields: &'_ Fields| fields.iter().filter(|(k, _)| *k != WEBHOOK_HOLDERS_FIELD).map(|(k, v)| (k.clone(), v.clone())).collect::<Vec<_>>();
    others(seen) == others(current)
}

struct Held<'b> {
    reference: String,
    set: Rc<RefCell<HashSet<String>>>,
    lease: Option<Lease>,
    backend: &'b dyn SecretsBackend,
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        if let Some(lease) = self.lease.take() {
            self.backend.unlock(&self.reference, lease);
        }
        self.set.borrow_mut().remove(&self.reference);
    }
}

/// A lock on a file beside a secrets file, `<file>.lock` for the whole file and one per entry for the entry: an
/// advisory lock the operating system holds on this open handle. It ends when the handle closes, so a holder
/// that died has let go, and a live holder is never taken over. The file itself stays, empty, for the next holder.
pub struct FileLock {
    lock: PathBuf,
    held: std::fs::File,
}

impl FileLock {
    /// The whole file's lock: held for one reread or write, and around an entry's whole change.
    pub async fn whole(path: &Path) -> Result<FileLock, String> {
        let mut name = path.as_os_str().to_owned();
        name.push(".lock");
        FileLock::at(PathBuf::from(name), LockTiming::now().wait, &|| path.display().to_string()).await
    }

    /// One entry's lock, `<file>.<digest of the entry's name>.lock`: held for a refresh, its exchange included,
    /// and around the entry's whole change; waited for up to `wait`. The name is a digest because an entry's
    /// name may hold any character.
    pub async fn entry(path: &Path, reference: &str, wait: Duration) -> Result<FileLock, String> {
        let digest = Sha256::digest(reference.as_bytes());
        let short: String = digest.iter().take(8).map(|byte| format!("{byte:02x}")).collect();
        let mut name = path.as_os_str().to_owned();
        name.push(format!(".{short}.lock"));
        FileLock::at(PathBuf::from(name), wait, &|| format!("credential \"{reference}\" in {}", path.display())).await
    }

    async fn at(lock: PathBuf, wait: Duration, held: &dyn Fn() -> String) -> Result<FileLock, String> {
        let file = open_private(&lock).map_err(|e| format!("{}: {e}", lock.display()))?;
        let started = Instant::now();
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(FileLock { lock, held: file }),
                Err(std::fs::TryLockError::WouldBlock) => {}
                // Ruling: refused rather than run unlocked, which could make two exchanges for one entry.
                Err(std::fs::TryLockError::Error(e)) => return Err(lock_refused(&held(), &lock, &e)),
            }
            if started.elapsed() > wait {
                return Err(format!("{} stayed locked by another listen-fire for {}s ({})", held(), wait.as_secs(), lock.display()));
            }
            tokio::time::sleep(POLL).await;
        }
    }
}

/// What a lock the system refused says: only its "no locks here" is worded as the folder's; any other error is
/// itself, since an interrupted or failed call says nothing about the folder.
fn lock_refused(held: &str, lock: &Path, e: &std::io::Error) -> String {
    match locks_unsupported(e) {
        true => format!("{held} cannot be locked: the secrets file's folder does not support file locks ({}: {e})", lock.display()),
        false => format!("{held} cannot be locked ({}: {e})", lock.display()),
    }
}

fn locks_unsupported(e: &std::io::Error) -> bool {
    #[cfg(unix)]
    if let Some(code) = e.raw_os_error() {
        return [libc::ENOLCK, libc::ENOTSUP, libc::EOPNOTSUPP, libc::ENOSYS].contains(&code);
    }
    e.kind() == std::io::ErrorKind::Unsupported
}

impl Drop for FileLock {
    fn drop(&mut self) {
        let _ = self.held.unlock();
    }
}

/// Created readable by its owner only, as the secrets file is, so another user cannot open and hold it.
fn open_private(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(false);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

// ── Using a credential for one call ─────────────────────────────────────────

pub const REFRESH_WINDOW_MS: i64 = 30_000;

/// True when `expires_at` is within `window_ms` of now, or unreadable. A
/// credential that names no expiry is never stale by time.
pub fn expires_within(fields: &Fields, window_ms: i64, now_ms: i64) -> bool {
    let Some(at) = fields.get("expires_at") else { return false };
    match parse_instant_ms(at) {
        Some(ms) => ms - now_ms <= window_ms,
        None => true,
    }
}

/// An ISO instant as `Date.parse` reads the forms listen-fire writes and people write.
pub fn parse_instant_ms(text: &str) -> Option<i64> {
    if let Ok(t) = text.parse::<jiff::Timestamp>() {
        return Some(t.as_millisecond());
    }
    // A date alone is midnight UTC, as `Date.parse` reads it.
    jiff::civil::Date::strptime("%Y-%m-%d", text).ok().and_then(|d| d.to_zoned(jiff::tz::TimeZone::UTC).ok()).map(|z| z.timestamp().as_millisecond())
}

/// `new Date(ms).toISOString()`.
pub fn iso_instant(ms: i64) -> String {
    crate::store::iso_at(ms)
}

pub fn now_ms() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

/// Run one call with a credential: refreshed first when it expires within the
/// window, and refreshed once more and retried when the call fails as
/// `refusal` says (answering what the refusal said). A refresh that then fails
/// says the refusal too, so what the provider said is not lost to it. Without
/// a refresher, the call runs as it stands.
pub async fn with_secret<T, E, F, Fut>(
    family: &SecretsFamily,
    reference: &str,
    refresher: Option<&Refresher<'_>>,
    refusal: impl Fn(&E) -> Option<String>,
    mut call: F,
) -> Result<T, E>
where
    E: From<SecretError>,
    F: FnMut(Record) -> Fut,
    Fut: Future<Output = Result<T, E>>,
{
    let mut record = family.resolve(reference)?;
    let Some(refresher) = refresher else { return call(record).await };
    if expires_within(&record.fields, REFRESH_WINDOW_MS, now_ms()) {
        record = family.refresh(reference, &record.version, refresher).await?;
    }
    match call(record).await {
        Err(error) => {
            let Some(refused) = refusal(&error) else { return Err(error) };
            // The record the call used: an update during it moved the cache on.
            let seen = family.resolve(reference)?.version;
            let record = match family.refresh(reference, &seen, refresher).await {
                Ok(record) => record,
                Err(SecretError::RefreshFailed { reference, detail }) => {
                    return Err(SecretError::RefusedUnrefreshed { reference, refusal: refused, detail }.into());
                }
                Err(other) => return Err(other.into()),
            };
            call(record).await
        }
        answered => answered,
    }
}

// ── Versions and redaction ─────────────────────────────────────────────────

/// A version for a store that keeps the fields themselves: a hash of them,
/// order-independent (`contentVersion`).
pub fn content_version(fields: &Fields) -> String {
    let sorted: Vec<(&String, &String)> = fields.iter().collect();
    let text = serde_json::to_string(&sorted).unwrap_or_default();
    let digest = Sha256::digest(text.as_bytes());
    digest.iter().take(16).map(|b| format!("{b:02x}")).collect()
}

const REDACTED: &str = "[redacted]";
/// Values this short are not worth hiding and would mangle ordinary words.
const MIN_REDACTED_LENGTH: usize = 4;

/// `text` with every occurrence of each value replaced, longest first.
pub fn redact_secrets<'v>(text: &str, values: impl Iterator<Item = &'v String>) -> String {
    let mut values: Vec<&String> = values.filter(|v| v.chars().count() >= MIN_REDACTED_LENGTH).collect();
    values.sort_by_key(|v| std::cmp::Reverse(v.len()));
    let mut out = text.to_string();
    for value in values {
        out = out.replace(value.as_str(), REDACTED);
    }
    out
}

/// Whether `current` is another sign-in than `sent`: only two ids that both
/// exist and differ say so. A credential given its first id meanwhile is the
/// same sign-in, and its rotated token must still be kept.
fn another_sign_in(sent: &Record, current: &Record) -> bool {
    match (crate::secrets::state_id_of(&sent.fields), crate::secrets::state_id_of(&current.fields)) {
        (Some(sent), Some(current)) => sent != current,
        (None, _) | (_, None) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// Ruling F-2: only the system's own "no locks here" is worded as the folder not supporting locks.
    #[test]
    fn only_a_system_without_locks_is_worded_as_a_folder_without_locks() {
        let lock = Path::new("/s/secrets.yaml.lock");
        let folder = "the secrets file's folder does not support file locks";
        for unsupported in [libc::ENOLCK, libc::ENOTSUP, libc::EOPNOTSUPP, libc::ENOSYS] {
            let refused = lock_refused("credential \"gh\" in /s/secrets.yaml", lock, &std::io::Error::from_raw_os_error(unsupported));
            assert!(refused.contains(folder), "{refused}");
        }
        assert!(lock_refused("x", lock, &std::io::Error::from(std::io::ErrorKind::Unsupported)).contains(folder));
        for other in [libc::EIO, libc::EINTR, libc::EBADF] {
            let e = std::io::Error::from_raw_os_error(other);
            assert_eq!(lock_refused("credential \"gh\" in /s/secrets.yaml", lock, &e), format!("credential \"gh\" in /s/secrets.yaml cannot be locked (/s/secrets.yaml.lock: {e})"));
        }
    }

    /// A store in memory, as the engine's vault.
    struct Memory {
        records: Rc<RefCell<HashMap<String, Fields>>>,
        read_only: bool,
    }

    impl SecretsBackend for Memory {
        fn resolve(&self, reference: &str) -> Result<Option<Record>, String> {
            Ok(self.records.borrow().get(reference).cloned().map(Record::of))
        }
        fn write_back(&self, reference: &str, fields: &Fields, expected: &str) -> Result<WriteBack, String> {
            let Some(now) = self.resolve(reference)? else { return Ok(WriteBack::Missing) };
            if now.version != expected {
                return Ok(WriteBack::Conflict(now));
            }
            let mut merged = now.fields.clone();
            merged.extend(fields.clone());
            // A read-only store keeps it for this process, as the environment does.
            self.records.borrow_mut().insert(reference.to_string(), merged.clone());
            if self.read_only {
                return Ok(WriteBack::NotPersisted { record: Record::of(merged), why: format!("credential \"{reference}\" cannot be written back") });
            }
            Ok(WriteBack::Written(Record::of(merged)))
        }
    }

    fn fields(pairs: &[(&str, &str)]) -> Fields {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn family(read_only: bool, warnings: Rc<RefCell<Vec<String>>>) -> SecretsFamily {
        family_over(Rc::default(), read_only, warnings)
    }

    /// A family over `records`, which the test may change behind its back.
    fn family_over(records: Rc<RefCell<HashMap<String, Fields>>>, read_only: bool, warnings: Rc<RefCell<Vec<String>>>) -> SecretsFamily {
        records.borrow_mut().insert("acme".to_string(), fields(&[("access_token", "a0"), ("refresh_token", "r0")]));
        SecretsFamily::new(Box::new(Memory { records, read_only }), Box::new(move |m| warnings.borrow_mut().push(m.to_string())))
    }

    fn block_on<F: Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(future)
    }

    /// A caller waiting for the same entry outwaits one whole exchange, and a module's lease outlasts one: both
    /// follow the token call's time limit, the present numbers their floor.
    #[test]
    fn the_locks_wait_and_a_modules_lease_follow_the_token_calls_time_limit() {
        let at = |call_timeout_ms: u64| {
            let timing = LockTiming::for_call_timeout(call_timeout_ms);
            (timing.wait.as_millis(), timing.lease.as_millis())
        };
        assert_eq!(at(1), (10_000, 30_000), "the floors");
        assert_eq!(at(10_000), (15_000, 30_000), "the default time limit: a waiter outwaits the whole exchange");
        assert_eq!(at(60_000), (65_000, 130_000));
        for call_timeout_ms in [1, 10_000, 24_999, 25_000, 60_000, 600_000] {
            let (wait, lease) = at(call_timeout_ms);
            assert!(wait > u128::from(call_timeout_ms) && lease > wait, "{call_timeout_ms}: wait {wait}, lease {lease}");
        }
    }

    #[test]
    fn a_refresh_cut_off_clears_its_marker_so_the_next_caller_refreshes() {
        block_on(async {
            let f = family(false, Rc::default());
            let seen = f.resolve("acme").unwrap().version;
            let never: &Refresher<'_> = &|_| Box::pin(std::future::pending());
            let cut = tokio::time::timeout(Duration::from_millis(50), f.refresh("acme", &seen, never)).await;
            assert!(cut.is_err(), "the refresh was cut off by the time limit");
            let again: &Refresher<'_> = &|_| Box::pin(async { Ok(fields(&[("access_token", "a1")])) });
            let refreshed = tokio::time::timeout(Duration::from_secs(2), f.refresh("acme", &seen, again)).await.expect("no marker is left to wait on").unwrap();
            assert_eq!(refreshed.fields["access_token"], "a1");
        });
    }

    #[test]
    fn an_update_from_an_earlier_sign_in_is_dropped_and_said() {
        block_on(async {
            let warnings: Rc<RefCell<Vec<String>>> = Rc::default();
            let f = family(false, warnings.clone());
            let first = f.write_back("acme", &fields(&[("lf_state_id", "old")]), &f.resolve("acme").unwrap().version).await.unwrap();
            // Another field changes: the same sign-in, so the update lands over it.
            f.write_back("acme", &fields(&[("note", "n")]), &first.version).await.unwrap();
            assert!(f.update_same_sign_in("acme", &fields(&[("access_token", "a1")]), &first).await.unwrap());
            assert_eq!(f.resolve("acme").unwrap().fields["access_token"], "a1");
            // A new sign-in writes a new state id: the earlier one's update is dropped.
            let now = f.resolve("acme").unwrap();
            f.write_back("acme", &fields(&[("lf_state_id", "new"), ("access_token", "a-new")]), &now.version).await.unwrap();
            assert!(!f.update_same_sign_in("acme", &fields(&[("access_token", "a-old")]), &first).await.unwrap());
            assert_eq!(f.resolve("acme").unwrap().fields["access_token"], "a-new");
            assert_eq!(
                *warnings.borrow(),
                vec!["credential \"acme\" was signed in again while a call made with the earlier sign-in ran, so the credential update that call answered is not written".to_string()]
            );
        });
    }

    #[test]
    fn an_update_is_dropped_only_when_both_sign_ins_have_ids_and_they_differ() {
        for (sent, stored, written) in [(None, Some("b"), true), (Some(""), Some("b"), true), (Some("a"), Some("a"), true), (Some("a"), Some("b"), false), (Some("a"), None, true)] {
            block_on(async {
                let records: Rc<RefCell<HashMap<String, Fields>>> = Rc::default();
                let f = family_over(records.clone(), false, Rc::default());
                let with_id = |id: Option<&str>| fields(&id.map_or(Vec::new(), |id| vec![("lf_state_id", id)]));
                let seen = f.resolve("acme").unwrap();
                let sent_record = f.write_back("acme", &with_id(sent), &seen.version).await.unwrap();
                // Meanwhile an operator's command changed the entry: its version moved.
                let mut stored_fields = sent_record.fields.clone();
                stored_fields.remove("lf_state_id");
                stored_fields.extend(with_id(stored));
                stored_fields.insert("note".into(), "moved".into());
                records.borrow_mut().insert("acme".into(), stored_fields);
                assert_eq!(f.update_same_sign_in("acme", &fields(&[("access_token", "a1")]), &sent_record).await.unwrap(), written, "{sent:?} then {stored:?}");
                assert_eq!(f.resolve("acme").unwrap().fields["access_token"] == "a1", written, "{sent:?} then {stored:?}");
            });
        }
    }

    #[test]
    fn a_write_back_at_a_moved_version_is_a_conflict() {
        block_on(async {
            let f = family(false, Rc::default());
            let seen = f.resolve("acme").unwrap();
            let after = f.write_back("acme", &fields(&[("access_token", "a1")]), &seen.version).await.unwrap();
            assert_eq!(after.fields["refresh_token"], "r0");
            let late = f.write_back("acme", &fields(&[("access_token", "a2")]), &seen.version).await.unwrap_err();
            assert_eq!(late, SecretError::Conflict("acme".into()));
            assert_eq!(f.resolve("acme").unwrap().fields["access_token"], "a1");
        });
    }

    #[test]
    fn two_concurrent_refreshes_call_the_refresher_once() {
        block_on(async {
            let f = family(false, Rc::default());
            let calls = Cell::new(0);
            let refresher = |_current: Record| -> LocalFuture<'_, Result<Fields, RefreshFailure>> {
                calls.set(calls.get() + 1);
                Box::pin(async {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    Ok(fields(&[("access_token", "a1")]))
                })
            };
            let seen = f.resolve("acme").unwrap().version;
            let (one, two) = tokio::join!(f.refresh("acme", &seen, &refresher), f.refresh("acme", &seen, &refresher));
            assert_eq!(calls.get(), 1);
            assert_eq!(one.unwrap().fields["access_token"], "a1");
            assert_eq!(two.unwrap().fields["access_token"], "a1");
        });
    }

    #[test]
    fn a_runner_renewing_its_hold_on_a_webhook_does_not_pass_for_a_refresh() {
        block_on(async {
            let f = family(false, Rc::default());
            let calls = Cell::new(0);
            let refresher = |_current: Record| -> LocalFuture<'_, Result<Fields, RefreshFailure>> {
                calls.set(calls.get() + 1);
                Box::pin(async { Ok(fields(&[("access_token", "a1")])) })
            };
            let seen = f.resolve("acme").unwrap().version;
            let renewed = fields(&[(WEBHOOK_HOLDERS_FIELD, "{}")]);
            assert!(matches!(f.backend.write_back("acme", &renewed, &seen).unwrap(), WriteBack::Written(_)));
            let refreshed = f.refresh("acme", &seen, &refresher).await.unwrap();
            assert_eq!((calls.get(), refreshed.fields["access_token"].as_str()), (1, "a1"), "its token was still to be refreshed");
            assert_eq!(refreshed.fields[WEBHOOK_HOLDERS_FIELD], "{}", "and the hold is kept");

            // Another's refresh is one: its token is the answer, as ever.
            let seen = refreshed.version;
            let theirs = fields(&[("access_token", "theirs")]);
            assert!(matches!(f.backend.write_back("acme", &theirs, &seen).unwrap(), WriteBack::Written(_)));
            let answered = f.refresh("acme", &seen, &refresher).await.unwrap();
            assert_eq!((calls.get(), answered.fields["access_token"].as_str()), (1, "theirs"));
        });
    }

    /// A token call outlasting the credential's lease: another runner's renewal
    /// writes the holders, and the provider has already rotated the token.
    #[test]
    fn a_write_back_conflicting_only_on_the_holders_keeps_the_rotated_token() {
        block_on(async {
            let f = family(false, Rc::default());
            let refresher = |current: Record| -> LocalFuture<'_, Result<Fields, RefreshFailure>> {
                let renewed = fields(&[(WEBHOOK_HOLDERS_FIELD, "{\"edge\":{}}")]);
                assert!(matches!(f.backend.write_back("acme", &renewed, &current.version).unwrap(), WriteBack::Written(_)));
                Box::pin(async { Ok(fields(&[("refresh_token", "r1")])) })
            };
            let seen = f.resolve("acme").unwrap().version;
            let refreshed = f.refresh("acme", &seen, &refresher).await.unwrap();
            assert_eq!(refreshed.fields["refresh_token"], "r1", "the rotated token is the only one the provider still takes");
            assert_eq!(refreshed.fields[WEBHOOK_HOLDERS_FIELD], "{\"edge\":{}}", "and the renewal is kept");
            assert_eq!(f.backend.resolve("acme").unwrap().unwrap().fields["refresh_token"], "r1");
        });
    }

    #[test]
    fn a_write_back_conflicting_on_anything_else_is_still_refused() {
        block_on(async {
            let f = family(false, Rc::default());
            let refresher = |current: Record| -> LocalFuture<'_, Result<Fields, RefreshFailure>> {
                let theirs = fields(&[("refresh_token", "theirs")]);
                assert!(matches!(f.backend.write_back("acme", &theirs, &current.version).unwrap(), WriteBack::Written(_)));
                Box::pin(async { Ok(fields(&[("refresh_token", "mine")])) })
            };
            let seen = f.resolve("acme").unwrap().version;
            assert_eq!(f.refresh("acme", &seen, &refresher).await.unwrap_err(), SecretError::Conflict("acme".into()));
            assert_eq!(f.backend.resolve("acme").unwrap().unwrap().fields["refresh_token"], "theirs");
        });
    }

    #[test]
    fn a_failed_refresh_names_no_secret_and_a_read_only_store_warns_once() {
        block_on(async {
            let warnings: Rc<RefCell<Vec<String>>> = Rc::default();
            let f = family(true, warnings.clone());
            let echo = |current: Record| -> LocalFuture<'_, Result<Fields, RefreshFailure>> {
                Box::pin(async move { Err(format!("invalid_grant for {}", current.fields["refresh_token"]).into()) })
            };
            let seen = f.resolve("acme").unwrap().version;
            let failed = f.refresh("acme", &seen, &echo).await.unwrap_err();
            assert_eq!(failed.message(), "refreshing credential \"acme\" failed: invalid_grant for r0", "r0 is too short to redact");
            let first = f.write_back("acme", &fields(&[("access_token", "a1")]), &seen).await.unwrap();
            f.write_back("acme", &fields(&[("access_token", "a2")]), &first.version).await.unwrap();
            assert_eq!(warnings.borrow().len(), 1);
            assert_eq!(redact_secrets("token sekrit-1 and sekrit-12", [&"sekrit-1".to_string(), &"sekrit-12".to_string()].into_iter()), "token [redacted] and [redacted]");
        });
    }

    #[test]
    fn expiry_reads_iso_instants_and_dates() {
        let at = |s: &str| fields(&[("expires_at", s)]);
        let now = parse_instant_ms("2026-01-01T00:00:00Z").unwrap();
        assert!(expires_within(&at("2000-01-01T00:00:00Z"), REFRESH_WINDOW_MS, now));
        assert!(!expires_within(&at("2026-01-01T01:00:00.000Z"), REFRESH_WINDOW_MS, now));
        assert!(expires_within(&at("not a time"), REFRESH_WINDOW_MS, now));
        assert!(!expires_within(&Fields::new(), REFRESH_WINDOW_MS, now));
        assert_eq!(iso_instant(now + 1500), "2026-01-01T00:00:01.500Z");
        assert_eq!(parse_instant_ms("2026-01-01"), Some(now));
    }
}
