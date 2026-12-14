//! Module state in the project's database: the keys and JSON values a module
//! keeps, named by a credential's state id and the module's package, with the
//! limits that keep one module from filling the database. Two tables, the
//! same in SQLite (`.lf/state.db`) and Postgres (`lf`, migration 20):
//!
//!   module_state        one row per key, in the order keys were first written
//!   module_state_usage  one row per state: its key count, its bytes (keys
//!                       plus values) and the place the next new key takes
//!
//! Every write is one transaction that locks and reads the state's usage row
//! before it reads the key (so two writers of one state take turns), checks
//! every limit against the totals the write would leave, then writes the key
//! and the usage row together, so the usage row is always what the keys add up
//! to. Every query takes its values as bound parameters.

use std::sync::{Arc, Mutex, MutexGuard, RwLock};

use module_component::{StateAt, StateEntry, StateError, StatePage, StateStore, Swap, check_key, check_value, same_json};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};

use crate::backend::StoreSpec;

/// A page stops before the entry that would take it past this many bytes,
/// unless that entry is its first.
const PAGE_BYTES: usize = 1_048_576;
/// Rows read from the database at a time while a page fills.
const PAGE_BATCH: usize = 256;
/// A SQLite state file has one tenant.
const LOCAL_TENANT: &str = "local";

/// The three totals a state, a module and a tenant may hold. The defaults are
/// the design's; a test opens a store with lower ones.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub state_keys: u64,
    pub state_bytes: u64,
    pub module_bytes: u64,
    pub tenant_bytes: u64,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { state_keys: 10_000, state_bytes: 16_777_216, module_bytes: 67_108_864, tenant_bytes: 268_435_456 }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct StateSummary {
    pub state_id: String,
    pub module: String,
    pub keys: u64,
    pub bytes: u64,
}

/// What a state's usage row holds.
struct Usage {
    keys: i64,
    bytes: i64,
    next_place: i64,
}

impl Usage {
    const EMPTY: Usage = Usage { keys: 0, bytes: 0, next_place: 1 };
}

/// One stored entry and where it sits in the list order.
struct Placed {
    place: i64,
    entry: StateEntry,
}

/// The rows of one tenant inside one transaction: the only thing that differs
/// between the databases, so the limits and the list order are written once.
trait Rows {
    /// The state's usage row; the Postgres one is locked until the transaction ends.
    fn usage(&self, at: &StateAt) -> Result<Usage, StateError>;
    fn save_usage(&self, at: &StateAt, usage: &Usage) -> Result<(), StateError>;
    fn value(&self, at: &StateAt, key: &str) -> Result<Option<String>, StateError>;
    /// Writes the key; a key already there keeps the place it has.
    fn upsert(&self, at: &StateAt, key: &str, value: &str, place: i64) -> Result<(), StateError>;
    fn remove(&self, at: &StateAt, key: &str) -> Result<bool, StateError>;
    fn after(&self, at: &StateAt, matching: Matching<'_>) -> Result<Vec<Placed>, StateError>;
    fn module_bytes(&self, module: &str) -> Result<i64, StateError>;
    fn tenant_bytes(&self) -> Result<i64, StateError>;
    fn states(&self) -> Result<Vec<StateSummary>, StateError>;
    fn entries_of(&self, state_id: &str) -> Result<Vec<(String, StateEntry)>, StateError>;
    fn delete_state(&self, state_id: &str) -> Result<Deleted, StateError>;
    fn delete_module(&self, module: &str) -> Result<Deleted, StateError>;
}

/// What deleting a state id removed: its keys, and its usage rows (one per
/// module), which a state whose keys were all deleted keeps.
#[derive(Debug, PartialEq, Eq)]
pub struct Deleted {
    pub keys: u64,
    pub states: u64,
}

impl Deleted {
    pub fn anything(&self) -> bool {
        self.keys > 0 || self.states > 0
    }
}

struct Matching<'a> {
    prefix: &'a str,
    after: i64,
    limit: usize,
}

enum Mode {
    Read,
    Write,
}

enum Backend {
    /// A state file that does not exist: every read finds nothing.
    Nothing,
    Sqlite(Mutex<Connection>),
    #[cfg(feature = "postgres")]
    Postgres { client: Mutex<tokio_postgres::Client>, tenant: String },
}

pub struct ModuleStateStore {
    backend: Backend,
    limits: Limits,
    /// Opened by a command that only looks (`check`): every write is refused,
    /// whatever the backend would allow.
    reads_only: bool,
}

impl ModuleStateStore {
    pub fn open(spec: &StoreSpec) -> Result<ModuleStateStore, String> {
        ModuleStateStore::open_with_limits(spec, Limits::default())
    }

    pub fn open_with_limits(spec: &StoreSpec, limits: Limits) -> Result<ModuleStateStore, String> {
        let backend = match spec {
            StoreSpec::Sqlite(path) => {
                let db = Connection::open(path).map_err(sqlite_failed)?;
                db.execute_batch("pragma journal_mode = wal; pragma busy_timeout = 5000;").map_err(sqlite_failed)?;
                db.execute_batch(SQLITE_SCHEMA).map_err(sqlite_failed)?;
                Backend::Sqlite(Mutex::new(db))
            }
            StoreSpec::Postgres { url, tenant } => Self::connect_postgres(url, tenant, Mode::Write)?.ok_or_else(no_tables)?,
            StoreSpec::Module { name, .. } => return Err(format!("the store module \"{name}\" keeps no module state")),
        };
        Ok(ModuleStateStore { backend, limits, reads_only: false })
    }

    /// As `open`, for a command that deletes: none when the database holds no
    /// module state tables (a SQLite file nobody wrote, a Postgres schema not
    /// migrated to them), since then it holds no state to delete. A database
    /// that cannot be reached is still an error.
    pub fn open_to_delete(spec: &StoreSpec) -> Result<Option<ModuleStateStore>, String> {
        match spec {
            StoreSpec::Sqlite(path) if !path.exists() => Ok(None),
            StoreSpec::Sqlite(_) | StoreSpec::Module { .. } => ModuleStateStore::open(spec).map(Some),
            StoreSpec::Postgres { url, tenant } => {
                Ok(Self::connect_postgres(url, tenant, Mode::Write)?.map(|backend| ModuleStateStore { backend, limits: Limits::default(), reads_only: false }))
            }
        }
    }

    /// As `open`, but for a command that only looks: a SQLite file that does
    /// not exist reads as empty and is not created, and every write is refused.
    pub fn open_reading(spec: &StoreSpec) -> Result<ModuleStateStore, String> {
        let backend = match spec {
            StoreSpec::Sqlite(path) if !path.exists() => Backend::Nothing,
            StoreSpec::Sqlite(path) => {
                let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(sqlite_failed)?;
                db.busy_timeout(std::time::Duration::from_millis(5000)).map_err(sqlite_failed)?;
                // A state file written before module state has no tables.
                let present = db
                    .query_row("select 1 from sqlite_master where type = 'table' and name = 'module_state_usage'", [], |_| Ok(()))
                    .optional()
                    .map_err(sqlite_failed)?
                    .is_some();
                if present { Backend::Sqlite(Mutex::new(db)) } else { Backend::Nothing }
            }
            StoreSpec::Postgres { url, tenant } => Self::connect_postgres(url, tenant, Mode::Read)?.ok_or_else(no_tables)?,
            StoreSpec::Module { .. } => return ModuleStateStore::open(spec),
        };
        Ok(ModuleStateStore { backend, limits: Limits::default(), reads_only: true })
    }

    pub fn reads_only(&self) -> bool {
        self.reads_only
    }

    #[cfg(feature = "postgres")]
    /// None when the schema has no module state tables yet.
    fn connect_postgres(url: &str, tenant: &str, mode: Mode) -> Result<Option<Backend>, String> {
        let client = crate::pg_store::connect_client(url).map_err(|e| e.to_string())?;
        // The database refuses a write too, not only this store's own check.
        if let Mode::Read = mode {
            pg::run(&client, "set session characteristics as transaction read only")?;
        }
        let present = crate::pg_store::block_on(client.query_opt("select to_regclass('lf.module_state_usage')::text", &[])).map_err(|e| crate::pg_store::failed(e).to_string())?;
        let ready = present.is_some_and(|row| row.get::<_, Option<String>>(0).is_some());
        Ok(ready.then(|| Backend::Postgres { client: Mutex::new(client), tenant: tenant.to_string() }))
    }

    #[cfg(not(feature = "postgres"))]
    fn connect_postgres(_url: &str, _tenant: &str, _mode: Mode) -> Result<Option<Backend>, String> {
        Err("this listen-fire was built without the `postgres` feature, so it cannot keep module state in Postgres".into())
    }

    /// Every state of this tenant that holds a key.
    pub fn states(&self) -> Result<Vec<StateSummary>, String> {
        self.within(Mode::Read, |rows| rows.states()).map_err(|error| error.to_string())
    }

    /// The entries of one state, each with the module that holds it, in list order.
    pub fn entries_of(&self, state_id: &str) -> Result<Vec<(String, StateEntry)>, String> {
        self.within(Mode::Read, |rows| rows.entries_of(state_id)).map_err(|error| error.to_string())
    }

    /// Deletes the state in every module of this store's tenant.
    pub fn delete_state(&self, state_id: &str) -> Result<Deleted, String> {
        self.within(Mode::Write, |rows| rows.delete_state(state_id)).map_err(|error| error.to_string())
    }

    /// Deletes every state the module keeps, under every state id, in this store's tenant.
    pub fn delete_module(&self, module: &str) -> Result<Deleted, String> {
        self.within(Mode::Write, |rows| rows.delete_module(module)).map_err(|error| error.to_string())
    }

    fn within<T>(&self, mode: Mode, work: impl FnOnce(&dyn Rows) -> Result<T, StateError>) -> Result<T, StateError> {
        if let (Mode::Write, true) = (&mode, self.reads_only) {
            return Err(StateError::Refused(READS_ONLY.into()));
        }
        match &self.backend {
            Backend::Nothing => work(&NoRows),
            Backend::Sqlite(db) => {
                let mut db = lock(db);
                let behavior = match mode {
                    Mode::Read => TransactionBehavior::Deferred,
                    Mode::Write => TransactionBehavior::Immediate,
                };
                let tx = db.transaction_with_behavior(behavior).map_err(sqlite_fault)?;
                let done = work(&SqliteRows { db: &tx });
                match done {
                    Ok(value) => tx.commit().map(|()| value).map_err(sqlite_fault),
                    Err(error) => Err(error),
                }
            }
            #[cfg(feature = "postgres")]
            Backend::Postgres { client, tenant } => {
                let client = lock(client);
                let begun = pg::Begun::begin(&client).map_err(StateError::Failed)?;
                let value = work(&pg::PgRows { client: &client, tenant })?;
                begun.commit().map(|()| value).map_err(StateError::Failed)
            }
        }
    }

    fn write(&self, at: &StateAt, change: Write<'_>) -> Result<bool, StateError> {
        check_key(change.key).map_err(StateError::Refused)?;
        if let Some(value) = change.value {
            check_value(change.key, value).map_err(StateError::Refused)?;
        }
        self.within(Mode::Write, |rows| {
            // The usage row is locked before the key is read: a key read first
            // could change under a concurrent writer, so a compare would pass
            // twice and the counts would drift.
            let mut usage = rows.usage(at)?;
            let current = rows.value(at, change.key)?;
            if let Some(guard) = change.only_if {
                let found = match (&current, guard) {
                    (None, None) => true,
                    (Some(stored), Some(expected)) => same_json(stored, expected),
                    (None, Some(_)) | (Some(_), None) => false,
                };
                if !found {
                    return Ok(false);
                }
            }
            let Some(value) = change.value else {
                // A delete frees what the key held; deleting what was never written changes nothing.
                if let Some(old) = current {
                    rows.remove(at, change.key)?;
                    usage.keys -= 1;
                    usage.bytes -= entry_bytes(change.key, &old);
                    rows.save_usage(at, &usage)?;
                }
                return Ok(true);
            };
            let place = if current.is_some() { 0 } else { usage.next_place };
            let (keys, bytes) = match &current {
                Some(old) => (usage.keys, usage.bytes - entry_bytes(change.key, old) + entry_bytes(change.key, value)),
                None => (usage.keys + 1, usage.bytes + entry_bytes(change.key, value)),
            };
            self.check_totals(rows, at, Totals { keys, bytes, was: usage.bytes })?;
            rows.upsert(at, change.key, value, place)?;
            usage.keys = keys;
            usage.bytes = bytes;
            if current.is_none() {
                usage.next_place += 1;
            }
            rows.save_usage(at, &usage)?;
            Ok(true)
        })
    }

    fn check_totals(&self, rows: &dyn Rows, at: &StateAt, totals: Totals) -> Result<(), StateError> {
        let Limits { state_keys, state_bytes, module_bytes, tenant_bytes } = self.limits;
        let (keys, bytes) = (totals.keys, totals.bytes);
        if keys > i64::try_from(state_keys).unwrap_or(i64::MAX) || bytes > i64::try_from(state_bytes).unwrap_or(i64::MAX) {
            return Err(StateError::Refused(format!(
                "this credential's state for {} would hold {keys} keys and {bytes} bytes; one state may hold {state_keys} keys and {state_bytes} bytes",
                at.module
            )));
        }
        let grown = bytes - totals.was;
        if grown <= 0 {
            return Ok(());
        }
        // No lock across the tenant: two states written at once may each pass a total their sum exceeds, by at most one value each, because locking it would queue every module's writes behind one another.
        let module = rows.module_bytes(&at.module)? + grown;
        if module > i64::try_from(module_bytes).unwrap_or(i64::MAX) {
            return Err(StateError::Refused(format!("{} would hold {module} bytes of this tenant's module state; one module may hold {module_bytes}", at.module)));
        }
        let tenant = rows.tenant_bytes()? + grown;
        if tenant > i64::try_from(tenant_bytes).unwrap_or(i64::MAX) {
            return Err(StateError::Refused(format!("this tenant's module state would hold {tenant} bytes; it may hold {tenant_bytes}")));
        }
        Ok(())
    }
}

/// What a state would hold after a write, and what it held before.
struct Totals {
    keys: i64,
    bytes: i64,
    was: i64,
}

/// One change: `value` none deletes; `only_if` some is a compare, holding
/// what the key must hold (none: it must be unset).
struct Write<'a> {
    key: &'a str,
    value: Option<&'a str>,
    only_if: Option<Option<&'a str>>,
}

fn entry_bytes(key: &str, value: &str) -> i64 {
    i64::try_from(key.len() + value.len()).unwrap_or(i64::MAX)
}

impl StateStore for ModuleStateStore {
    fn get(&self, at: &StateAt, key: &str) -> Result<Option<String>, StateError> {
        check_key(key).map_err(StateError::Refused)?;
        self.within(Mode::Read, |rows| rows.value(at, key))
    }

    fn set(&self, at: &StateAt, key: &str, value: &str) -> Result<(), StateError> {
        self.write(at, Write { key, value: Some(value), only_if: None }).map(|_| ())
    }

    fn delete(&self, at: &StateAt, key: &str) -> Result<(), StateError> {
        self.write(at, Write { key, value: None, only_if: None }).map(|_| ())
    }

    fn entries(&self, at: &StateAt, prefix: &str, after: Option<&str>) -> Result<StatePage, StateError> {
        let mut cursor = match after {
            None => 0,
            Some(text) => text.parse::<i64>().map_err(|_| StateError::Refused(format!("\"{text}\" is not a cursor this module state gave")))?,
        };
        self.within(Mode::Read, |rows| {
            let mut entries = Vec::new();
            let mut size = 0usize;
            loop {
                let batch = rows.after(at, Matching { prefix, after: cursor, limit: PAGE_BATCH })?;
                let full = batch.len() == PAGE_BATCH;
                for Placed { place, entry } in batch {
                    let grown = size + entry.key.len() + entry.value.len();
                    if grown > PAGE_BYTES && !entries.is_empty() {
                        // This entry opens the next page, so there is one.
                        return Ok(StatePage { entries, next: Some(cursor.to_string()) });
                    }
                    size = grown;
                    entries.push(entry);
                    cursor = place;
                }
                if !full {
                    return Ok(StatePage { entries, next: None });
                }
            }
        })
    }

    fn compare_and_set(&self, at: &StateAt, change: Swap<'_>) -> Result<bool, StateError> {
        self.write(at, Write { key: change.key, value: Some(change.value), only_if: Some(change.expected) })
    }
}

static SLOT: RwLock<Option<Arc<ModuleStateStore>>> = RwLock::new(None);

/// The store the project's session opened, for the calls that lend state;
/// none until one is installed.
pub fn slot() -> Option<Arc<ModuleStateStore>> {
    SLOT.read().unwrap_or_else(|p| p.into_inner()).clone()
}

pub fn install(store: Arc<ModuleStateStore>) {
    *SLOT.write().unwrap_or_else(|p| p.into_inner()) = Some(store);
}

/// For a store that failed to open: the slot must not keep the one an earlier
/// session in this process installed, which may allow what this one would not.
pub fn uninstall() {
    *SLOT.write().unwrap_or_else(|p| p.into_inner()) = None;
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|p| p.into_inner())
}

// ── A state file that does not exist ───────────────────────────────────

struct NoRows;

impl Rows for NoRows {
    fn usage(&self, _: &StateAt) -> Result<Usage, StateError> {
        Ok(Usage::EMPTY)
    }
    fn save_usage(&self, _: &StateAt, _: &Usage) -> Result<(), StateError> {
        Err(StateError::Refused(NOTHING_TO_WRITE.into()))
    }
    fn value(&self, _: &StateAt, _: &str) -> Result<Option<String>, StateError> {
        Ok(None)
    }
    fn upsert(&self, _: &StateAt, _: &str, _: &str, _: i64) -> Result<(), StateError> {
        Err(StateError::Refused(NOTHING_TO_WRITE.into()))
    }
    fn remove(&self, _: &StateAt, _: &str) -> Result<bool, StateError> {
        Ok(false)
    }
    fn after(&self, _: &StateAt, _: Matching<'_>) -> Result<Vec<Placed>, StateError> {
        Ok(Vec::new())
    }
    fn module_bytes(&self, _: &str) -> Result<i64, StateError> {
        Ok(0)
    }
    fn tenant_bytes(&self) -> Result<i64, StateError> {
        Ok(0)
    }
    fn states(&self) -> Result<Vec<StateSummary>, StateError> {
        Ok(Vec::new())
    }
    fn entries_of(&self, _: &str) -> Result<Vec<(String, StateEntry)>, StateError> {
        Ok(Vec::new())
    }
    fn delete_state(&self, _: &str) -> Result<Deleted, StateError> {
        Ok(Deleted { keys: 0, states: 0 })
    }
    fn delete_module(&self, _: &str) -> Result<Deleted, StateError> {
        Ok(Deleted { keys: 0, states: 0 })
    }
}

const NOTHING_TO_WRITE: &str = "this state file was opened to read only";
fn no_tables() -> String {
    "this database's lf schema has no module state tables: set the store up with `listen-fire connect store=@builtin/postgres` (it creates and migrates the schema)".into()
}

const READS_ONLY: &str = "this module state store was opened to read only";

// ── SQLite ─────────────────────────────────────────────────────────────

const SQLITE_SCHEMA: &str = "
create table if not exists module_state (
  team_id text not null, state_id text not null, module text not null, key text not null,
  value text not null, place integer not null,
  primary key (team_id, state_id, module, key)
);
create index if not exists module_state_place on module_state (team_id, state_id, module, place);
create table if not exists module_state_usage (
  team_id text not null, state_id text not null, module text not null,
  keys integer not null, bytes integer not null, next_place integer not null,
  primary key (team_id, state_id, module)
);";

fn sqlite_failed(error: rusqlite::Error) -> String {
    format!("the module state store failed: {error}")
}

fn sqlite_fault(error: rusqlite::Error) -> StateError {
    StateError::Failed(error.to_string())
}

struct SqliteRows<'a> {
    db: &'a Connection,
}

impl Rows for SqliteRows<'_> {
    fn usage(&self, at: &StateAt) -> Result<Usage, StateError> {
        let found = self
            .db
            .query_row(
                "select keys, bytes, next_place from module_state_usage where team_id = ?1 and state_id = ?2 and module = ?3",
                rusqlite::params![LOCAL_TENANT, at.state_id, at.module],
                |row| Ok(Usage { keys: row.get(0)?, bytes: row.get(1)?, next_place: row.get(2)? }),
            )
            .optional()
            .map_err(sqlite_fault)?;
        Ok(found.unwrap_or(Usage::EMPTY))
    }

    fn save_usage(&self, at: &StateAt, usage: &Usage) -> Result<(), StateError> {
        self.db
            .execute(
                "insert into module_state_usage (team_id, state_id, module, keys, bytes, next_place) values (?1, ?2, ?3, ?4, ?5, ?6)
                 on conflict (team_id, state_id, module) do update set keys = excluded.keys, bytes = excluded.bytes, next_place = excluded.next_place",
                rusqlite::params![LOCAL_TENANT, at.state_id, at.module, usage.keys, usage.bytes, usage.next_place],
            )
            .map(|_| ())
            .map_err(sqlite_fault)
    }

    fn value(&self, at: &StateAt, key: &str) -> Result<Option<String>, StateError> {
        self.db
            .query_row(
                "select value from module_state where team_id = ?1 and state_id = ?2 and module = ?3 and key = ?4",
                rusqlite::params![LOCAL_TENANT, at.state_id, at.module, key],
                |row| row.get(0),
            )
            .optional()
            .map_err(sqlite_fault)
    }

    fn upsert(&self, at: &StateAt, key: &str, value: &str, place: i64) -> Result<(), StateError> {
        self.db
            .execute(
                "insert into module_state (team_id, state_id, module, key, value, place) values (?1, ?2, ?3, ?4, ?5, ?6)
                 on conflict (team_id, state_id, module, key) do update set value = excluded.value",
                rusqlite::params![LOCAL_TENANT, at.state_id, at.module, key, value, place],
            )
            .map(|_| ())
            .map_err(sqlite_fault)
    }

    fn remove(&self, at: &StateAt, key: &str) -> Result<bool, StateError> {
        self.db
            .execute(
                "delete from module_state where team_id = ?1 and state_id = ?2 and module = ?3 and key = ?4",
                rusqlite::params![LOCAL_TENANT, at.state_id, at.module, key],
            )
            .map(|n| n > 0)
            .map_err(sqlite_fault)
    }

    fn after(&self, at: &StateAt, matching: Matching<'_>) -> Result<Vec<Placed>, StateError> {
        let limit = i64::try_from(matching.limit).unwrap_or(i64::MAX);
        let mut statement = self
            .db
            .prepare(
                "select place, key, value from module_state
                 where team_id = ?1 and state_id = ?2 and module = ?3 and place > ?4 and substr(key, 1, length(?5)) = ?5
                 order by place limit ?6",
            )
            .map_err(sqlite_fault)?;
        let rows = statement
            .query_map(rusqlite::params![LOCAL_TENANT, at.state_id, at.module, matching.after, matching.prefix, limit], |row| {
                Ok(Placed { place: row.get(0)?, entry: StateEntry { key: row.get(1)?, value: row.get(2)? } })
            })
            .map_err(sqlite_fault)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(sqlite_fault)
    }

    fn module_bytes(&self, module: &str) -> Result<i64, StateError> {
        self.db
            .query_row(
                "select coalesce(sum(bytes), 0) from module_state_usage where team_id = ?1 and module = ?2",
                rusqlite::params![LOCAL_TENANT, module],
                |row| row.get(0),
            )
            .map_err(sqlite_fault)
    }

    fn tenant_bytes(&self) -> Result<i64, StateError> {
        self.db
            .query_row("select coalesce(sum(bytes), 0) from module_state_usage where team_id = ?1", rusqlite::params![LOCAL_TENANT], |row| row.get(0))
            .map_err(sqlite_fault)
    }

    fn states(&self) -> Result<Vec<StateSummary>, StateError> {
        let mut statement = self
            .db
            .prepare("select state_id, module, keys, bytes from module_state_usage where team_id = ?1 and keys > 0 order by state_id, module")
            .map_err(sqlite_fault)?;
        let rows = statement
            .query_map(rusqlite::params![LOCAL_TENANT], |row| {
                Ok(StateSummary { state_id: row.get(0)?, module: row.get(1)?, keys: row.get(2)?, bytes: row.get(3)? })
            })
            .map_err(sqlite_fault)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(sqlite_fault)
    }

    fn entries_of(&self, state_id: &str) -> Result<Vec<(String, StateEntry)>, StateError> {
        let mut statement = self
            .db
            .prepare("select module, key, value from module_state where team_id = ?1 and state_id = ?2 order by module, place")
            .map_err(sqlite_fault)?;
        let rows = statement
            .query_map(rusqlite::params![LOCAL_TENANT, state_id], |row| Ok((row.get(0)?, StateEntry { key: row.get(1)?, value: row.get(2)? })))
            .map_err(sqlite_fault)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(sqlite_fault)
    }

    fn delete_state(&self, state_id: &str) -> Result<Deleted, StateError> {
        // The usage row goes first, as in the Postgres delete, where the order is what
        // keeps it from deadlocking a writer. Here `BEGIN IMMEDIATE` lets one writer
        // in at a time, so the order changes no outcome; it keeps the two backends alike.
        let states = self.db.execute("delete from module_state_usage where team_id = ?1 and state_id = ?2", rusqlite::params![LOCAL_TENANT, state_id]).map_err(sqlite_fault)?;
        let keys = self.db.execute("delete from module_state where team_id = ?1 and state_id = ?2", rusqlite::params![LOCAL_TENANT, state_id]).map_err(sqlite_fault)?;
        Ok(Deleted { keys: keys as u64, states: states as u64 })
    }

    fn delete_module(&self, module: &str) -> Result<Deleted, StateError> {
        // The usage rows first, as `delete_state` does and for the same reason: the Postgres order.
        let states = self.db.execute("delete from module_state_usage where team_id = ?1 and module = ?2", rusqlite::params![LOCAL_TENANT, module]).map_err(sqlite_fault)?;
        let keys = self.db.execute("delete from module_state where team_id = ?1 and module = ?2", rusqlite::params![LOCAL_TENANT, module]).map_err(sqlite_fault)?;
        Ok(Deleted { keys: keys as u64, states: states as u64 })
    }
}

// ── Postgres ───────────────────────────────────────────────────────────

#[cfg(feature = "postgres")]
mod pg {
    use tokio_postgres::types::ToSql;
    use tokio_postgres::{Client, Row};

    use super::{Deleted, Matching, Placed, Rows, StateAt, StateEntry, StateError, StateSummary, Usage};
    use crate::pg_store::{block_on, failed};

    type Params<'a> = [&'a (dyn ToSql + Sync)];

    pub(super) fn run(client: &Client, statement: &str) -> Result<(), String> {
        block_on(client.batch_execute(statement)).map_err(|e| failed(e).to_string())
    }

    /// A transaction begun on one client, rolled back when it is dropped
    /// uncommitted: an error, an early return or a panic inside it must never
    /// leave it open, or the next call would run inside it and could commit
    /// what this one half wrote.
    pub(super) struct Begun<'a> {
        client: &'a Client,
        ended: bool,
    }

    impl<'a> Begun<'a> {
        pub(super) fn begin(client: &'a Client) -> Result<Begun<'a>, String> {
            run(client, "begin")?;
            Ok(Begun { client, ended: false })
        }

        pub(super) fn commit(mut self) -> Result<(), String> {
            self.ended = true;
            run(self.client, "commit")
        }
    }

    impl Drop for Begun<'_> {
        fn drop(&mut self) {
            if !self.ended {
                let _ = run(self.client, "rollback");
            }
        }
    }

    pub(super) struct PgRows<'a> {
        pub client: &'a Client,
        pub tenant: &'a str,
    }

    impl PgRows<'_> {
        fn query(&self, sql: &str, params: &Params<'_>) -> Result<Vec<Row>, StateError> {
            block_on(self.client.query(sql, params)).map_err(|e| StateError::Failed(failed(e).to_string()))
        }

        fn execute(&self, sql: &str, params: &Params<'_>) -> Result<u64, StateError> {
            block_on(self.client.execute(sql, params)).map_err(|e| StateError::Failed(failed(e).to_string()))
        }

        fn sum(&self, sql: &str, params: &Params<'_>) -> Result<i64, StateError> {
            Ok(self.query(sql, params)?.first().map_or(0, |row| row.get(0)))
        }

        /// A delete of the states whose usage rows it locked first, in one order every delete takes, so
        /// each writer of them has committed or waits for it. One statement, so one snapshot: a state
        /// whose first write commits meanwhile is left whole, its row and its keys, for a later delete.
        /// In two, the first write could commit between them and keep a row counting a key the second took.
        fn deleted(&self, sql: &str, params: &Params<'_>) -> Result<Deleted, StateError> {
            let rows = self.query(sql, params)?;
            let row = rows.first().ok_or_else(|| StateError::Failed("a delete returned no count".into()))?;
            let count = |n: i64| u64::try_from(n).map_err(|_| StateError::Failed(format!("a delete counted {n} rows")));
            Ok(Deleted { keys: count(row.get(0))?, states: count(row.get(1))? })
        }
    }

    impl Rows for PgRows<'_> {
        fn usage(&self, at: &StateAt) -> Result<Usage, StateError> {
            // One statement that locks the row whether it makes it or finds it, and waits out a delete
            // under way: made first and locked after, a row a delete takes between the two is no
            // longer locked, and a second writer makes a fresh one beside this writer's count.
            let rows = self.query(
                "insert into lf.module_state_usage as u (team_id, state_id, module, keys, bytes, next_place) values ($1::text::uuid, $2::text, $3::text, 0, 0, 1)
                 on conflict (team_id, state_id, module) do update set next_place = u.next_place
                 returning u.keys, u.bytes, u.next_place",
                &[&self.tenant, &at.state_id, &at.module],
            )?;
            let row = rows.first().ok_or_else(|| StateError::Failed("the upsert of a usage row returned no row".into()))?;
            Ok(Usage { keys: row.get(0), bytes: row.get(1), next_place: row.get(2) })
        }

        fn save_usage(&self, at: &StateAt, usage: &Usage) -> Result<(), StateError> {
            self.execute(
                "insert into lf.module_state_usage (team_id, state_id, module, keys, bytes, next_place) values ($1::text::uuid, $2::text, $3::text, $4::int8, $5::int8, $6::int8)
                 on conflict (team_id, state_id, module) do update set keys = excluded.keys, bytes = excluded.bytes, next_place = excluded.next_place",
                &[&self.tenant, &at.state_id, &at.module, &usage.keys, &usage.bytes, &usage.next_place],
            )
            .map(|_| ())
        }

        fn value(&self, at: &StateAt, key: &str) -> Result<Option<String>, StateError> {
            let rows = self.query(
                "select value from lf.module_state where team_id = $1::text::uuid and state_id = $2::text and module = $3::text and key = $4::text",
                &[&self.tenant, &at.state_id, &at.module, &key],
            )?;
            Ok(rows.first().map(|row| row.get(0)))
        }

        fn upsert(&self, at: &StateAt, key: &str, value: &str, place: i64) -> Result<(), StateError> {
            self.execute(
                "insert into lf.module_state (team_id, state_id, module, key, value, place) values ($1::text::uuid, $2::text, $3::text, $4::text, $5::text, $6::int8)
                 on conflict (team_id, state_id, module, key) do update set value = excluded.value",
                &[&self.tenant, &at.state_id, &at.module, &key, &value, &place],
            )
            .map(|_| ())
        }

        fn remove(&self, at: &StateAt, key: &str) -> Result<bool, StateError> {
            self.execute(
                "delete from lf.module_state where team_id = $1::text::uuid and state_id = $2::text and module = $3::text and key = $4::text",
                &[&self.tenant, &at.state_id, &at.module, &key],
            )
            .map(|n| n > 0)
        }

        fn after(&self, at: &StateAt, matching: Matching<'_>) -> Result<Vec<Placed>, StateError> {
            let limit = i64::try_from(matching.limit).unwrap_or(i64::MAX);
            let rows = self.query(
                "select place, key, value from lf.module_state
                 where team_id = $1::text::uuid and state_id = $2::text and module = $3::text and place > $4::int8 and left(key, char_length($5::text)) = $5::text
                 order by place limit $6::int8",
                &[&self.tenant, &at.state_id, &at.module, &matching.after, &matching.prefix, &limit],
            )?;
            Ok(rows.iter().map(|row| Placed { place: row.get(0), entry: StateEntry { key: row.get(1), value: row.get(2) } }).collect())
        }

        fn module_bytes(&self, module: &str) -> Result<i64, StateError> {
            self.sum("select coalesce(sum(bytes), 0)::int8 from lf.module_state_usage where team_id = $1::text::uuid and module = $2::text", &[&self.tenant, &module])
        }

        fn tenant_bytes(&self) -> Result<i64, StateError> {
            self.sum("select coalesce(sum(bytes), 0)::int8 from lf.module_state_usage where team_id = $1::text::uuid", &[&self.tenant])
        }

        fn states(&self) -> Result<Vec<StateSummary>, StateError> {
            let rows = self.query(
                "select state_id, module, keys, bytes from lf.module_state_usage where team_id = $1::text::uuid and keys > 0 order by state_id, module",
                &[&self.tenant],
            )?;
            let count = |n: i64| u64::try_from(n).map_err(|_| StateError::Failed(format!("a usage row counts {n}")));
            rows.iter()
                .map(|row| Ok(StateSummary { state_id: row.get(0), module: row.get(1), keys: count(row.get(2))?, bytes: count(row.get(3))? }))
                .collect()
        }

        fn entries_of(&self, state_id: &str) -> Result<Vec<(String, StateEntry)>, StateError> {
            let rows = self.query(
                "select module, key, value from lf.module_state where team_id = $1::text::uuid and state_id = $2::text order by module, place",
                &[&self.tenant, &state_id],
            )?;
            Ok(rows.iter().map(|row| (row.get(0), StateEntry { key: row.get(1), value: row.get(2) })).collect())
        }

        fn delete_state(&self, state_id: &str) -> Result<Deleted, StateError> {
            let locked = self.query(
                "select module from lf.module_state_usage where team_id = $1::text::uuid and state_id = $2::text order by state_id, module for update",
                &[&self.tenant, &state_id],
            )?;
            let modules: Vec<String> = locked.iter().map(|row| row.get(0)).collect();
            self.deleted(
                "with gone_keys as (
                   delete from lf.module_state where team_id = $1::text::uuid and state_id = $2::text and module = any($3::text[]) returning 1
                 ), gone_states as (
                   delete from lf.module_state_usage where team_id = $1::text::uuid and state_id = $2::text and module = any($3::text[]) returning 1
                 )
                 select (select count(*) from gone_keys)::int8, (select count(*) from gone_states)::int8",
                &[&self.tenant, &state_id, &modules],
            )
        }

        fn delete_module(&self, module: &str) -> Result<Deleted, StateError> {
            let locked = self.query(
                "select state_id from lf.module_state_usage where team_id = $1::text::uuid and module = $2::text order by state_id, module for update",
                &[&self.tenant, &module],
            )?;
            let state_ids: Vec<String> = locked.iter().map(|row| row.get(0)).collect();
            self.deleted(
                "with gone_keys as (
                   delete from lf.module_state where team_id = $1::text::uuid and module = $2::text and state_id = any($3::text[]) returning 1
                 ), gone_states as (
                   delete from lf.module_state_usage where team_id = $1::text::uuid and module = $2::text and state_id = any($3::text[]) returning 1
                 )
                 select (select count(*) from gone_keys)::int8, (select count(*) from gone_states)::int8",
                &[&self.tenant, &module, &state_ids],
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use module_component::{StateAt, StateStore, Swap};
    use std::collections::HashMap;
    use serde_json::Value;
    use serde_json::value::RawValue;

    trait Refusal {
        /// The refusal's text; anything else fails the test.
        fn refused(self) -> String;
    }

    impl<T: std::fmt::Debug> Refusal for Result<T, StateError> {
        fn refused(self) -> String {
            match self {
                Err(StateError::Refused(why)) => why,
                other => panic!("expected a refusal, got {other:?}"),
            }
        }
    }

    fn at(state_id: &str, module: &str) -> StateAt {
        StateAt { state_id: state_id.into(), module: module.into() }
    }

    fn temp_spec() -> StoreSpec {
        let dir = std::env::temp_dir().join(format!("lf-module-state-{}", crate::store::uuid()));
        std::fs::create_dir_all(&dir).unwrap();
        StoreSpec::Sqlite(dir.join("state.db"))
    }

    fn keys_of(page: &module_component::StatePage) -> Vec<&str> {
        page.entries.iter().map(|e| e.key.as_str()).collect()
    }

    /// What the usage row of a state says must be what its entries add up to.
    fn assert_usage_matches_entries(store: &ModuleStateStore, state_id: &str, module: &str) {
        let held: Vec<_> = store.entries_of(state_id).unwrap().into_iter().filter(|(m, _)| m == module).collect();
        let keys = held.len() as u64;
        let bytes: u64 = held.iter().map(|(_, e)| (e.key.len() + e.value.len()) as u64).sum();
        let summary = store.states().unwrap().into_iter().find(|s| s.state_id == state_id && s.module == module);
        match summary {
            Some(s) => assert_eq!((s.keys, s.bytes), (keys, bytes), "usage of {state_id} {module}"),
            None => assert_eq!((keys, bytes), (0, 0), "no usage row for {state_id} {module}"),
        }
    }

    /// Everything that holds under the default limits, for any backend.
    fn cases(store: &ModuleStateStore) {
        let a = at(&crate::store::uuid(), "@acme/keeper");

        assert_eq!(store.get(&a, "nothing").unwrap(), None);
        store.set(&a, "k", "{\"n\":1}").unwrap();
        assert_eq!(store.get(&a, "k").unwrap().as_deref(), Some("{\"n\":1}"));

        let p = at(&crate::store::uuid(), "@acme/order");
        for key in ["p/1", "q/1", "p/2"] {
            store.set(&p, key, "1").unwrap();
        }
        store.set(&p, "p/1", "2").unwrap();
        store.delete(&p, "p/2").unwrap();
        store.set(&p, "p/2", "3").unwrap();
        let page = store.entries(&p, "p/", None).unwrap();
        assert_eq!(keys_of(&page), ["p/1", "p/2"]);
        assert_eq!(page.entries[0].value, "2");
        assert_eq!(page.next, None);

        let pre = at(&crate::store::uuid(), "@acme/prefix");
        for key in ["a%b", "a_b", "aXb", "a\\b", "é/1", "e/1"] {
            store.set(&pre, key, "1").unwrap();
        }
        assert_eq!(keys_of(&store.entries(&pre, "a%", None).unwrap()), ["a%b"]);
        assert_eq!(keys_of(&store.entries(&pre, "a_", None).unwrap()), ["a_b"]);
        assert_eq!(keys_of(&store.entries(&pre, "a\\", None).unwrap()), ["a\\b"]);
        assert_eq!(keys_of(&store.entries(&pre, "é/", None).unwrap()), ["é/1"]);
        assert_eq!(store.entries(&pre, "", None).unwrap().entries.len(), 6);

        // Entries of 262,144 bytes (a key of 2, a value of 262,142): four make
        // exactly 1 MiB, which a page holds; the fifth would pass it.
        let big = at(&crate::store::uuid(), "@acme/pages");
        let value = format!("\"{}\"", "x".repeat(262_140));
        for i in 0..6 {
            store.set(&big, &format!("k{i}"), &value).unwrap();
        }
        let first = store.entries(&big, "", None).unwrap();
        assert_eq!(keys_of(&first), ["k0", "k1", "k2", "k3"]);
        let second = store.entries(&big, "", first.next.as_deref()).unwrap();
        assert_eq!(keys_of(&second), ["k4", "k5"]);
        assert_eq!(second.next, None);
        // One byte more each, and the fourth would pass 1 MiB: the page stops before it.
        let over = at(&crate::store::uuid(), "@acme/pages");
        let value = format!("\"{}\"", "x".repeat(262_141));
        for i in 0..4 {
            store.set(&over, &format!("k{i}"), &value).unwrap();
        }
        let first = store.entries(&over, "", None).unwrap();
        assert_eq!(keys_of(&first), ["k0", "k1", "k2"]);
        assert_eq!(keys_of(&store.entries(&over, "", first.next.as_deref()).unwrap()), ["k3"]);
        assert!(store.entries(&big, "", Some("nonsense")).is_err());

        let cases: Vec<HashMap<String, Box<RawValue>>> = serde_json::from_str(include_str!("../../../packages/module-kit/__test__/fixtures/kv_compare_cases.json")).unwrap();
        let c = at(&crate::store::uuid(), "@acme/compare");
        for (i, case) in cases.iter().enumerate() {
            let key = format!("case-{i}");
            if let Some(stored) = case.get("stored") {
                store.set(&c, &key, stored.get()).unwrap();
            }
            let expected = case.get("expected").map(|e| e.get());
            let same = case["same"].get() == "true";
            let wrote = store.compare_and_set(&c, Swap { key: &key, expected, value: "\"swapped\"" }).unwrap();
            assert_eq!(wrote, same, "case {i}: {case:?}");
            assert_eq!(store.get(&c, &key).unwrap().as_deref() == Some("\"swapped\""), same, "case {i}");
        }

        // An expected text the parser refuses matches nothing, as in the Node kit
        // (`module_state.unit.test.ts`): `1e400` once matched a stored `null` there.
        let unreadable = at(&crate::store::uuid(), "@acme/unreadable");
        let too_deep = format!("{}{}", "[".repeat(129), "]".repeat(129));
        let pairs = [("null", "1e400"), ("[null]", "[1e400]"), ("{\"a\":null}", "{\"a\":-1e999}"), ("\"x\"", "\"\\ud800\""), ("[[1]]", too_deep.as_str()), ("1", "{")];
        for (i, (stored, expected)) in pairs.into_iter().enumerate() {
            let key = format!("pair-{i}");
            store.set(&unreadable, &key, stored).unwrap();
            assert!(!store.compare_and_set(&unreadable, Swap { key: &key, expected: Some(expected), value: "\"swapped\"" }).unwrap(), "stored {stored}, expected {expected}");
            assert_eq!(store.get(&unreadable, &key).unwrap().as_deref(), Some(stored));
        }

        let l = at(&crate::store::uuid(), "@acme/limits");
        assert_eq!(store.set(&l, "", "1").refused(), "a module state key is 1 to 512 bytes; this one is 0");
        assert_eq!(store.set(&l, &"k".repeat(513), "1").refused(), "a module state key is 1 to 512 bytes; this one is 513");
        store.set(&l, &"k".repeat(512), "1").unwrap();
        assert_eq!(store.get(&l, &"k".repeat(513)).refused(), "a module state key is 1 to 512 bytes; this one is 513");
        let too_big = format!("\"{}\"", "x".repeat(262_143));
        assert_eq!(
            store.set(&l, "v", &too_big).refused(),
            "the value of \"v\" is 262145 bytes; a module state value may be at most 262144 bytes"
        );
        store.set(&l, "v", &format!("\"{}\"", "x".repeat(262_142))).unwrap();
        assert_eq!(store.set(&l, "j", "{").refused(), "the value of \"j\" is not JSON");
        assert_eq!(store.set(&l, "j", "").refused(), "the value of \"j\" is not JSON");
        assert_eq!(
            store.compare_and_set(&l, Swap { key: "j", expected: None, value: "{" }).refused(),
            "the value of \"j\" is not JSON"
        );
        assert_eq!(store.get(&l, "j").unwrap(), None);
        let nested = |levels: usize| format!("{}{}", "[".repeat(levels), "]".repeat(levels));
        store.set(&l, "deep", &nested(128)).unwrap();
        let too_deep = "the value of \"deep\" is nested more than 128 levels deep; a module state value may nest at most 128";
        assert_eq!(store.set(&l, "deep", &nested(129)).refused(), too_deep);
        assert_eq!(store.set(&l, "deep", &format!("{}1{}", "{\"a\":".repeat(129), "}".repeat(129))).refused(), too_deep);
        assert_eq!(store.set(&l, "deep", &"[".repeat(262_144)).refused(), too_deep);
        store.set(&l, "deep", &format!("[\"{}\"]", "[{".repeat(200))).unwrap();
        // Inside a string a backslash escapes the next byte, so `\"` does not end it and `\\"` does: the
        // scan must neither count the brackets after the first nor miss the ones after the second.
        store.set(&l, "deep", &format!("[\"\\\"{}\"]", "[".repeat(200))).unwrap();
        store.set(&l, "deep", &format!("{{\"a\":\"\\\\\",\"b\":{}}}", nested(127))).unwrap();
        assert_eq!(store.set(&l, "deep", &format!("{{\"a\":\"\\\\\",\"b\":{}}}", nested(128))).refused(), too_deep);
        assert!(serde_json::from_str::<Value>(&nested(128)).is_err(), "the parser's own limit is below 128, as `check_value` says");

        let full = at(&crate::store::uuid(), "@acme/full");
        for i in 0..10_000 {
            store.set(&full, &i.to_string(), "1").unwrap();
        }
        let refused = store.set(&full, "one-more", "1").refused();
        assert!(refused.starts_with("this credential's state for @acme/full would hold 10001 keys and "), "{refused}");
        assert!(refused.ends_with("; one state may hold 10000 keys and 16777216 bytes"), "{refused}");
        store.set(&full, "5", "2").unwrap();
        assert_usage_matches_entries(store, &full.state_id, "@acme/full");

        let r = at(&crate::store::uuid(), "@acme/recount");
        store.set(&r, "k", "\"short\"").unwrap();
        assert_usage_matches_entries(store, &r.state_id, &r.module);
        store.set(&r, "k", "\"a much longer value than the first\"").unwrap();
        assert_usage_matches_entries(store, &r.state_id, &r.module);
        store.set(&r, "k", "\"a much longer value than the first\"").unwrap();
        assert_usage_matches_entries(store, &r.state_id, &r.module);
        store.delete(&r, "never-written").unwrap();
        assert_usage_matches_entries(store, &r.state_id, &r.module);
        assert!(!store.compare_and_set(&r, Swap { key: "k", expected: Some("1"), value: "2" }).unwrap());
        assert!(!store.compare_and_set(&r, Swap { key: "other", expected: Some("1"), value: "2" }).unwrap());
        assert_usage_matches_entries(store, &r.state_id, &r.module);
        assert!(store.set(&r, "k2", "{").is_err());
        assert!(store.set(&r, &"k".repeat(600), "1").is_err());
        assert_usage_matches_entries(store, &r.state_id, &r.module);
        store.delete(&r, "k").unwrap();
        assert_usage_matches_entries(store, &r.state_id, &r.module);

        let id = crate::store::uuid();
        let (one, two) = (at(&id, "@acme/one"), at(&id, "@acme/two"));
        let other = at(&crate::store::uuid(), "@acme/one");
        store.set(&one, "shared", "1").unwrap();
        assert_eq!(store.get(&two, "shared").unwrap(), None);
        assert_eq!(store.get(&other, "shared").unwrap(), None);
        store.set(&two, "shared", "2").unwrap();
        store.set(&other, "shared", "3").unwrap();
        assert_eq!(store.get(&one, "shared").unwrap().as_deref(), Some("1"));
        assert_eq!(store.entries(&two, "", None).unwrap().entries.len(), 1);
        assert_eq!(store.entries_of(&id).unwrap().len(), 2);
        assert_eq!(store.delete_state(&id).unwrap(), Deleted { keys: 2, states: 2 });
        assert_eq!(store.get(&one, "shared").unwrap(), None);
        assert_eq!(store.get(&other, "shared").unwrap().as_deref(), Some("3"));
        assert!(store.entries_of(&id).unwrap().is_empty());
        assert!(store.states().unwrap().iter().all(|s| s.state_id != id));
        store.set(&one, "again", "1").unwrap();
        assert_eq!(keys_of(&store.entries(&one, "", None).unwrap()), ["again"]);

        // A state whose last key was deleted keeps its usage row, and deleting the id removes it.
        let emptied = at(&crate::store::uuid(), "@acme/emptied");
        store.set(&emptied, "k", "1").unwrap();
        store.delete(&emptied, "k").unwrap();
        assert_eq!(store.delete_state(&emptied.state_id).unwrap(), Deleted { keys: 0, states: 1 });
        assert!(!store.delete_state(&emptied.state_id).unwrap().anything());

        // Deleting a module's states reaches every state id it holds and no other module's.
        let (kept, mine) = (at(&crate::store::uuid(), "@acme/kept"), at(&crate::store::uuid(), "@acme/mine"));
        let mine_too = at(&crate::store::uuid(), "@acme/mine");
        let mine_emptied = at(&crate::store::uuid(), "@acme/mine");
        store.set(&kept, "k", "1").unwrap();
        store.set(&mine, "a", "1").unwrap();
        store.set(&mine, "b", "2").unwrap();
        store.set(&mine_too, "a", "3").unwrap();
        store.set(&mine_emptied, "a", "4").unwrap();
        store.delete(&mine_emptied, "a").unwrap();
        assert_eq!(store.delete_module("@acme/mine").unwrap(), Deleted { keys: 3, states: 3 });
        assert_eq!(store.get(&mine, "a").unwrap(), None);
        assert_eq!(store.get(&mine_too, "a").unwrap(), None);
        assert!(store.states().unwrap().iter().all(|s| s.module != "@acme/mine"));
        assert_eq!(store.get(&kept, "k").unwrap().as_deref(), Some("1"));
        assert!(!store.delete_module("@acme/mine").unwrap().anything());
        assert!(!store.delete_module("@acme/never-kept").unwrap().anything());
    }

    #[test]
    fn the_store_keeps_state_in_sqlite() {
        cases(&ModuleStateStore::open(&temp_spec()).unwrap());
    }

    #[test]
    fn a_state_survives_the_store_being_opened_again() {
        let spec = temp_spec();
        let a = at(&crate::store::uuid(), "@acme/keeper");
        ModuleStateStore::open(&spec).unwrap().set(&a, "k", "1").unwrap();
        assert_eq!(ModuleStateStore::open(&spec).unwrap().get(&a, "k").unwrap().as_deref(), Some("1"));
        assert_eq!(ModuleStateStore::open_reading(&spec).unwrap().get(&a, "k").unwrap().as_deref(), Some("1"));
    }

    #[test]
    fn a_state_file_that_does_not_exist_reads_as_empty_and_is_not_created() {
        let spec = temp_spec();
        let StoreSpec::Sqlite(path) = &spec else { unreachable!() };
        let store = ModuleStateStore::open_reading(&spec).unwrap();
        let a = at(&crate::store::uuid(), "@acme/keeper");
        assert_eq!(store.get(&a, "k").unwrap(), None);
        let page = store.entries(&a, "", None).unwrap();
        assert!(page.entries.is_empty() && page.next.is_none());
        assert!(store.states().unwrap().is_empty());
        assert!(store.entries_of("x").unwrap().is_empty());
        assert_eq!(store.delete_state("x").unwrap_err(), "this module state store was opened to read only");
        assert_eq!(store.delete(&a, "k").refused(), "this module state store was opened to read only");
        assert!(!path.exists());
    }

    #[test]
    fn a_state_file_nobody_wrote_has_nothing_to_delete_and_is_not_created() {
        let spec = temp_spec();
        let StoreSpec::Sqlite(path) = &spec else { unreachable!() };
        assert!(ModuleStateStore::open_to_delete(&spec).unwrap().is_none());
        assert!(!path.exists());
    }

    #[test]
    fn a_store_opened_to_read_refuses_every_write() {
        let spec = temp_spec();
        let a = at(&crate::store::uuid(), "@acme/keeper");
        ModuleStateStore::open(&spec).unwrap().set(&a, "k", "1").unwrap();
        let store = ModuleStateStore::open_reading(&spec).unwrap();
        assert!(store.reads_only());
        let refused = "this module state store was opened to read only";
        assert_eq!(store.set(&a, "k", "2").refused(), refused);
        assert_eq!(store.delete(&a, "k").refused(), refused);
        assert_eq!(store.delete(&a, "never").refused(), refused);
        assert_eq!(store.compare_and_set(&a, module_component::Swap { key: "k", expected: Some("1"), value: "3" }).refused(), refused);
        assert_eq!(store.delete_state(&a.state_id).unwrap_err(), refused);
        assert_eq!(store.delete_module("@acme/keeper").unwrap_err(), refused);
        assert_eq!(store.get(&a, "k").unwrap().as_deref(), Some("1"));
    }

    /// A failure of the database is a failure, never a refusal, so the module is not told the database's own error.
    #[test]
    fn a_sqlite_store_that_fails_says_it_failed_and_a_refusal_is_still_a_refusal() {
        let spec = temp_spec();
        let store = ModuleStateStore::open(&spec).unwrap();
        let a = at(&crate::store::uuid(), "@acme/keeper");
        store.set(&a, "k", "1").unwrap();
        let StoreSpec::Sqlite(path) = &spec else { unreachable!() };
        Connection::open(path).unwrap().execute_batch("drop table module_state").unwrap();
        assert_eq!(store.get(&a, "k"), Err(StateError::Failed("no such table: module_state".into())));
        assert!(matches!(store.set(&a, "k", "2"), Err(StateError::Failed(_))));
        assert_eq!(store.set(&a, "k", "{").refused(), "the value of \"k\" is not JSON");
        assert_eq!(store.entries_of(&a.state_id).unwrap_err(), "the module state store failed: no such table: module_state");
    }

    #[test]
    fn a_store_module_keeps_no_module_state() {
        let spec = StoreSpec::Module { name: "acme-store".into(), process: crate::core::ProcessModule { dir: Default::default(), command: Vec::new(), env: Default::default(), url: None, auth_field: None }, settings: Default::default() };
        assert_eq!(ModuleStateStore::open(&spec).err().unwrap(), "the store module \"acme-store\" keeps no module state");
    }

    #[test]
    fn the_byte_limits_refuse_with_their_texts() {
        let limits = Limits { state_keys: 10_000, state_bytes: 100, module_bytes: 150, tenant_bytes: 250 };
        let store = ModuleStateStore::open_with_limits(&temp_spec(), limits).unwrap();
        // Each entry is 42 bytes: a 2 byte key and a 40 byte value.
        let value = format!("\"{}\"", "x".repeat(38));
        let (s1, s2, s3) = (crate::store::uuid(), crate::store::uuid(), crate::store::uuid());
        store.set(&at(&s1, "@acme/a"), "k1", &value).unwrap();
        store.set(&at(&s1, "@acme/a"), "k2", &value).unwrap();
        assert_eq!(
            store.set(&at(&s1, "@acme/a"), "k3", &value).refused(),
            "this credential's state for @acme/a would hold 3 keys and 126 bytes; one state may hold 10000 keys and 100 bytes"
        );
        assert_usage_matches_entries(&store, &s1, "@acme/a");

        store.set(&at(&s2, "@acme/a"), "k1", &value).unwrap();
        assert_eq!(
            store.set(&at(&s2, "@acme/a"), "k2", &value).refused(),
            "@acme/a would hold 168 bytes of this tenant's module state; one module may hold 150"
        );
        assert_usage_matches_entries(&store, &s2, "@acme/a");

        store.set(&at(&s1, "@acme/b"), "k1", &value).unwrap();
        store.set(&at(&s1, "@acme/b"), "k2", &value).unwrap();
        assert_eq!(
            store.set(&at(&s3, "@acme/c"), "k1", &value).refused(),
            "this tenant's module state would hold 252 bytes; it may hold 250"
        );
        assert_usage_matches_entries(&store, &s3, "@acme/c");
        store.delete(&at(&s1, "@acme/b"), "k2").unwrap();
        store.set(&at(&s3, "@acme/c"), "k1", &value).unwrap();
    }

    #[cfg(feature = "postgres")]
    #[test]
    #[ignore = "needs a Postgres database: set LF_TEST_POSTGRES_URL"]
    fn the_store_keeps_state_in_postgres() {
        let url = postgres_url();
        with_tenants(&url, 1, |tenants| cases(&postgres_store(&url, &tenants[0], Limits::default())));
    }

    #[test]
    #[cfg(feature = "postgres")]
    #[ignore = "needs a Postgres database: set LF_TEST_POSTGRES_URL"]
    fn a_panic_inside_a_postgres_store_call_leaves_no_transaction_open() {
        let url = postgres_url();
        with_tenants(&url, 1, |tenants| {
            let store = postgres_store(&url, &tenants[0], Limits::default());
            let a = at(&crate::store::uuid(), "@acme/panics");
            let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                store
                    .within(Mode::Write, |rows| -> Result<(), StateError> {
                        rows.upsert(&a, "ghost", "1", 1)?;
                        panic!("the store call panicked half way through its write");
                    })
                    .unwrap();
            }));
            assert!(panicked.is_err());
            // Run inside the panicked transaction, this write's commit would save the ghost too.
            store.set(&a, "real", "1").unwrap();
            assert_eq!(store.get(&a, "ghost").unwrap(), None);
            assert_eq!(keys_of(&store.entries(&a, "", None).unwrap()), ["real"]);
        });
    }

    #[cfg(feature = "postgres")]
    fn postgres_url() -> String {
        let url = std::env::var("LF_TEST_POSTGRES_URL").unwrap_or_else(|_| panic!("set LF_TEST_POSTGRES_URL"));
        crate::pg_store::PgStore::migrate(&url).map_err(|e| e.to_string()).unwrap();
        url
    }

    #[cfg(feature = "postgres")]
    fn postgres_store(url: &str, tenant: &str, limits: Limits) -> ModuleStateStore {
        ModuleStateStore::open_with_limits(&StoreSpec::Postgres { url: url.into(), tenant: tenant.into() }, limits).unwrap()
    }

    #[cfg(feature = "postgres")]
    fn sql(url: &str) -> tokio_postgres::Client {
        crate::pg_store::connect_client(url).map_err(|e| e.to_string()).unwrap()
    }

    /// Runs `work` with fresh tenants, then deletes every row they hold,
    /// usage rows with no keys included, whether or not the work held.
    #[cfg(feature = "postgres")]
    fn with_tenants(url: &str, count: usize, work: impl FnOnce(&[String])) {
        let tenants: Vec<String> = (0..count).map(|_| uuid::Uuid::new_v4().to_string()).collect();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&tenants)));
        let client = sql(url);
        for tenant in &tenants {
            for table in ["delete from lf.module_state where team_id = $1::text::uuid", "delete from lf.module_state_usage where team_id = $1::text::uuid"] {
                crate::pg_store::block_on(client.execute(table, &[tenant])).unwrap();
            }
        }
        if let Err(failure) = result {
            std::panic::resume_unwind(failure);
        }
    }

    /// The usage row as stored, beside a recount of the state's entries.
    #[cfg(feature = "postgres")]
    fn usage_and_recount(client: &tokio_postgres::Client, tenant: &str, at: &StateAt) -> ((i64, i64), (i64, i64)) {
        let params: [&(dyn tokio_postgres::types::ToSql + Sync); 3] = [&tenant, &at.state_id, &at.module];
        let usage = crate::pg_store::block_on(client.query_opt(
            "select keys, bytes from lf.module_state_usage where team_id = $1::text::uuid and state_id = $2::text and module = $3::text",
            &params,
        ))
        .unwrap()
        .map_or((0, 0), |row| (row.get(0), row.get(1)));
        let recount = crate::pg_store::block_on(client.query_one(
            "select count(*)::int8, coalesce(sum(octet_length(key) + octet_length(value)), 0)::int8 from lf.module_state
             where team_id = $1::text::uuid and state_id = $2::text and module = $3::text",
            &params,
        ))
        .unwrap();
        (usage, (recount.get(0), recount.get(1)))
    }

    #[cfg(feature = "postgres")]
    #[test]
    #[ignore = "needs a Postgres database: set LF_TEST_POSTGRES_URL"]
    fn two_connections_racing_a_compare_in_postgres_never_both_win() {
        let url = postgres_url();
        with_tenants(&url, 1, |tenants| {
            let stores = [postgres_store(&url, &tenants[0], Limits::default()), postgres_store(&url, &tenants[0], Limits::default())];
            let a = at(&crate::store::uuid(), "@acme/race");
            stores[0].set(&a, "n", "0").unwrap();
            let barrier = std::sync::Barrier::new(2);
            for round in 0..300 {
                let (expected, value) = (round.to_string(), (round + 1).to_string());
                let won: Vec<bool> = std::thread::scope(|scope| {
                    let racers: Vec<_> = stores
                        .iter()
                        .map(|store| {
                            let (a, barrier, expected, value) = (&a, &barrier, &expected, &value);
                            scope.spawn(move || {
                                barrier.wait();
                                store.compare_and_set(a, Swap { key: "n", expected: Some(expected), value }).unwrap()
                            })
                        })
                        .collect();
                    racers.into_iter().map(|racer| racer.join().unwrap()).collect()
                });
                assert_eq!(won.iter().filter(|w| **w).count(), 1, "round {round}: {won:?}");
            }
            assert_eq!(stores[0].get(&a, "n").unwrap().as_deref(), Some("300"));
        });
    }

    #[cfg(feature = "postgres")]
    #[test]
    #[ignore = "needs a Postgres database: set LF_TEST_POSTGRES_URL"]
    fn concurrent_first_writes_and_deletes_in_postgres_keep_the_usage_row_true() {
        let url = postgres_url();
        with_tenants(&url, 1, |tenants| {
            let stores = [postgres_store(&url, &tenants[0], Limits::default()), postgres_store(&url, &tenants[0], Limits::default())];
            let client = sql(&url);
            let barrier = std::sync::Barrier::new(2);
            for round in 0..100 {
                let a = at(&crate::store::uuid(), "@acme/counts");
                std::thread::scope(|scope| {
                    for (i, store) in stores.iter().enumerate() {
                        let (a, barrier) = (&a, &barrier);
                        scope.spawn(move || {
                            // Different sizes, so a key counted twice shows in the bytes too.
                            let value = format!("\"{}\"", "x".repeat(10 + i * 7));
                            barrier.wait();
                            store.set(a, "shared", &value).unwrap();
                            store.set(a, &format!("own-{i}"), &value).unwrap();
                            barrier.wait();
                            store.delete(a, "shared").unwrap();
                            store.delete(a, &format!("own-{}", 1 - i)).unwrap();
                        });
                    }
                });
                let (usage, recount) = usage_and_recount(&client, &tenants[0], &a);
                assert_eq!(usage, recount, "round {round}");
                assert_eq!(recount, (0, 0), "round {round}");
            }
        });
    }

    /// Each round a state's id is deleted while two writers write it: one
    /// module of it already has a usage row, the other is written for the
    /// first time, and the writers take the two in opposite orders.
    fn race_deletes_against_writes(stores: &[ModuleStateStore; 3], drift: impl Fn() -> Vec<String>) {
        let barrier = std::sync::Barrier::new(3);
        for round in 0..300 {
            let state_id = crate::store::uuid();
            let (held, fresh) = (at(&state_id, "@acme/held"), at(&state_id, "@acme/fresh"));
            stores[0].set(&held, "before", "1").unwrap();
            std::thread::scope(|scope| {
                let (held, fresh, barrier, state_id) = (&held, &fresh, &barrier, &state_id);
                scope.spawn(move || {
                    barrier.wait();
                    stores[0].delete_state(state_id).unwrap();
                });
                for (writer, order) in [(1, [held, fresh]), (2, [fresh, held])] {
                    scope.spawn(move || {
                        // Different sizes, so a key counted twice shows in the bytes too.
                        let value = format!("\"{}\"", "x".repeat(10 + writer * 7));
                        barrier.wait();
                        for place in order {
                            stores[writer].set(place, &format!("by-{writer}"), &value).unwrap();
                        }
                    });
                }
            });
            assert_eq!(drift(), Vec::<String>::new(), "round {round}");
        }
    }

    /// Every way a tenant's usage rows can disagree with its keys: a row
    /// whose counts are not its keys' (keys with no usage row included), two
    /// keys of a state at one place, a key at or past its state's next place.
    const DRIFT: [&str; 3] = [
        "select 'counts ' || coalesce(u.state_id, s.state_id) || ' ' || coalesce(u.module, s.module) from
           (select * from {usage} where team_id = {tenant}) u
           full join (select state_id, module, count(*) as keys, sum({bytes}(key) + {bytes}(value)) as bytes from {keys} where team_id = {tenant} group by state_id, module) s
           on u.state_id = s.state_id and u.module = s.module
         where coalesce(u.keys, 0) <> coalesce(s.keys, 0) or coalesce(u.bytes, 0) <> coalesce(s.bytes, 0)",
        "select 'place ' || state_id || ' ' || module || ' ' || place from {keys} where team_id = {tenant} group by state_id, module, place having count(*) > 1",
        "select 'next place ' || s.state_id || ' ' || s.module || ' ' || s.key from {keys} s join {usage} u
           on u.team_id = s.team_id and u.state_id = s.state_id and u.module = s.module
         where s.team_id = {tenant} and s.place >= u.next_place",
    ];

    /// How one database spells what `DRIFT` reads.
    struct Spelling<'a> {
        usage: &'a str,
        keys: &'a str,
        tenant: &'a str,
        /// The function that counts a text's UTF-8 bytes.
        bytes: &'a str,
    }

    fn drift_sql(spelling: Spelling<'_>) -> impl Iterator<Item = String> {
        DRIFT
            .map(|sql| sql.replace("{usage}", spelling.usage).replace("{keys}", spelling.keys).replace("{tenant}", spelling.tenant).replace("{bytes}", spelling.bytes))
            .into_iter()
    }

    #[test]
    fn a_state_deleted_while_it_is_written_in_sqlite_keeps_its_usage_rows_true() {
        let spec = temp_spec();
        let stores = [(); 3].map(|()| ModuleStateStore::open(&spec).unwrap());
        let StoreSpec::Sqlite(path) = &spec else { unreachable!() };
        let db = Connection::open(path).unwrap();
        race_deletes_against_writes(&stores, || {
            drift_sql(Spelling { usage: "module_state_usage", keys: "module_state", tenant: "'local'", bytes: "length" })
                .flat_map(|sql| db.prepare(&sql).unwrap().query_map([], |row| row.get::<_, String>(0)).unwrap().collect::<rusqlite::Result<Vec<_>>>().unwrap())
                .collect()
        });
    }

    #[cfg(feature = "postgres")]
    #[test]
    #[ignore = "needs a Postgres database: set LF_TEST_POSTGRES_URL"]
    fn a_state_deleted_while_it_is_written_in_postgres_keeps_its_usage_rows_true() {
        let url = postgres_url();
        with_tenants(&url, 1, |tenants| {
            let stores = [(); 3].map(|()| postgres_store(&url, &tenants[0], Limits::default()));
            let client = sql(&url);
            race_deletes_against_writes(&stores, || postgres_drift(&client, &tenants[0]));
        });
    }

    #[cfg(feature = "postgres")]
    fn postgres_drift(client: &tokio_postgres::Client, tenant: &str) -> Vec<String> {
        drift_sql(Spelling { usage: "lf.module_state_usage", keys: "lf.module_state", tenant: "$1::text::uuid", bytes: "octet_length" })
            .flat_map(|sql| crate::pg_store::block_on(client.query(&sql, &[&tenant])).unwrap())
            .map(|row| row.get::<_, String>(0))
            .collect()
    }

    /// A connection of the test's own that holds locks to stop a store's
    /// statement where an interleaving needs it.
    #[cfg(feature = "postgres")]
    struct Holder {
        client: tokio_postgres::Client,
        pid: i32,
    }

    #[cfg(feature = "postgres")]
    impl Holder {
        fn open(url: &str) -> Holder {
            let client = sql(url);
            let pid = crate::pg_store::block_on(client.query_one("select pg_backend_pid()", &[])).unwrap().get(0);
            Holder { client, pid }
        }

        fn run(&self, statement: &str, params: &[&(dyn tokio_postgres::types::ToSql + Sync)]) {
            crate::pg_store::block_on(self.client.execute(statement, params)).unwrap();
        }
    }

    /// The connections that wait for a lock one of `pids` holds.
    #[cfg(feature = "postgres")]
    fn blocked_by(observer: &tokio_postgres::Client, pids: &[i32]) -> Vec<i32> {
        crate::pg_store::block_on(observer.query("select pid from pg_stat_activity where pg_blocking_pids(pid) && $1::int4[]", &[&pids]))
            .unwrap()
            .iter()
            .map(|row| row.get(0))
            .collect()
    }

    /// Waits until a connection waits for a lock one of `pids` holds, or `done`; the connections waiting.
    #[cfg(feature = "postgres")]
    fn until_blocked(observer: &tokio_postgres::Client, pids: &[i32], done: impl Fn() -> bool) -> Vec<i32> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            let waiting = blocked_by(observer, pids);
            if !waiting.is_empty() || done() {
                return waiting;
            }
            assert!(std::time::Instant::now() < deadline, "no connection waited for {pids:?}");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    /// A writer whose state's usage row is deleted after it made sure the row
    /// exists must still lock the row it then counts in, or a second writer
    /// makes a fresh row beside it and both keys take place 1.
    #[cfg(feature = "postgres")]
    #[test]
    #[ignore = "needs a Postgres database: set LF_TEST_POSTGRES_URL"]
    fn a_writer_whose_usage_row_is_deleted_under_it_in_postgres_still_holds_the_row_it_counts_in() {
        let url = postgres_url();
        with_tenants(&url, 1, |tenants| {
            let tenant = &tenants[0];
            let stores = [(); 2].map(|()| postgres_store(&url, tenant, Limits::default()));
            let (deleter, key_holder, observer) = (Holder::open(&url), Holder::open(&url), sql(&url));
            let held = at(&crate::store::uuid(), "@acme/held");
            stores[0].set(&held, "before", "1").unwrap();
            let params: [&(dyn tokio_postgres::types::ToSql + Sync); 3] = [tenant, &held.state_id, &held.module];
            deleter.run("begin", &[]);
            deleter.run("select 1 from lf.module_state_usage where team_id = $1::text::uuid and state_id = $2::text and module = $3::text for update", &params);
            std::thread::scope(|scope| {
                let first = scope.spawn(|| stores[0].set(&held, "first", "\"one\"").unwrap());
                until_blocked(&observer, &[deleter.pid], || false);
                // The first writer's key, begun and not committed, stops it again once it has read its usage.
                key_holder.run("begin", &[]);
                key_holder.run("insert into lf.module_state (team_id, state_id, module, key, value, place) values ($1::text::uuid, $2::text, $3::text, 'first', '0', 0)", &params);
                deleter.run("delete from lf.module_state where team_id = $1::text::uuid and state_id = $2::text and module = $3::text", &params);
                deleter.run("delete from lf.module_state_usage where team_id = $1::text::uuid and state_id = $2::text and module = $3::text", &params);
                deleter.run("commit", &[]);
                let first_writer = until_blocked(&observer, &[key_holder.pid], || false);
                let second = scope.spawn(|| stores[1].set(&held, "second", "\"two\"").unwrap());
                // The second writer either finishes beside the first or waits for the first's usage row.
                until_blocked(&observer, &first_writer, || second.is_finished());
                key_holder.run("rollback", &[]);
                first.join().unwrap();
                second.join().unwrap();
            });
            assert_eq!(postgres_drift(&observer, tenant), Vec::<String>::new());
        });
    }

    /// A delete that removes the usage rows and the keys in two statements
    /// lets a state's first write commit between them: its key goes, its
    /// usage row stays and counts it.
    #[cfg(feature = "postgres")]
    #[test]
    #[ignore = "needs a Postgres database: set LF_TEST_POSTGRES_URL"]
    fn a_first_write_committed_while_its_state_is_deleted_in_postgres_is_kept_or_deleted_whole() {
        let url = postgres_url();
        with_tenants(&url, 1, |tenants| {
            let tenant = &tenants[0];
            let stores = [(); 2].map(|()| postgres_store(&url, tenant, Limits::default()));
            let (holder, observer) = (Holder::open(&url), sql(&url));
            let state_id = crate::store::uuid();
            let (held, fresh) = (at(&state_id, "@acme/held"), at(&state_id, "@acme/fresh"));
            stores[0].set(&held, "before", "1").unwrap();
            holder.run("begin", &[]);
            holder.run(
                "select 1 from lf.module_state_usage where team_id = $1::text::uuid and state_id = $2::text and module = $3::text for update",
                &[tenant, &held.state_id, &held.module],
            );
            std::thread::scope(|scope| {
                let delete = scope.spawn(|| stores[0].delete_state(&state_id).unwrap());
                until_blocked(&observer, &[holder.pid], || false);
                stores[1].set(&fresh, "k", "1").unwrap();
                holder.run("commit", &[]);
                delete.join().unwrap();
            });
            assert_eq!(postgres_drift(&observer, tenant), Vec::<String>::new());
        });
    }

    #[cfg(feature = "postgres")]
    #[test]
    #[ignore = "needs a Postgres database: set LF_TEST_POSTGRES_URL"]
    fn a_postgres_store_that_fails_says_it_failed_and_a_refusal_is_still_a_refusal() {
        let url = postgres_url();
        // Not a uuid: every statement's cast of it fails in the database.
        let store = postgres_store(&url, "not-a-tenant", Limits::default());
        let a = at(&crate::store::uuid(), "@acme/keeper");
        let failed = StateError::Failed("postgres: invalid input syntax for type uuid: \"not-a-tenant\"".into());
        assert_eq!(store.get(&a, "k"), Err(failed.clone()));
        assert_eq!(store.set(&a, "k", "1"), Err(failed.clone()));
        assert_eq!(store.set(&a, "k", "{").refused(), "the value of \"k\" is not JSON");
        assert_eq!(store.delete_state(&a.state_id).unwrap_err(), failed.to_string());
        // The failed transaction was rolled back, so the connection still answers.
        assert_eq!(store.get(&a, "k"), Err(failed));
    }

    #[cfg(feature = "postgres")]
    #[test]
    #[ignore = "needs a Postgres database: set LF_TEST_POSTGRES_URL"]
    fn two_tenants_in_postgres_never_see_each_others_state() {
        let url = postgres_url();
        with_tenants(&url, 2, |tenants| {
            let tight = Limits { module_bytes: 100, tenant_bytes: 100, ..Limits::default() };
            let (x, y) = (postgres_store(&url, &tenants[0], tight), postgres_store(&url, &tenants[1], tight));
            let a = at(&crate::store::uuid(), "@acme/shared");
            // 2 + 80 bytes in each tenant: under 100 alone, past it if the other's counted.
            let value = format!("\"{}\"", "x".repeat(78));
            x.set(&a, "k1", &value).unwrap();
            assert_eq!(y.get(&a, "k1").unwrap(), None);
            assert!(y.entries(&a, "", None).unwrap().entries.is_empty());
            assert!(y.entries_of(&a.state_id).unwrap().is_empty());
            assert!(y.states().unwrap().is_empty());
            assert!(!y.compare_and_set(&a, Swap { key: "k1", expected: Some(&value), value: "1" }).unwrap());
            y.set(&a, "k1", &value).unwrap();
            assert_eq!(
                y.set(&at(&crate::store::uuid(), "@acme/other"), "k", &format!("\"{}\"", "x".repeat(18))).refused(),
                "this tenant's module state would hold 103 bytes; it may hold 100"
            );
            assert_eq!(x.get(&a, "k1").unwrap().as_deref(), Some(value.as_str()));
            assert_eq!(x.states().unwrap(), [StateSummary { state_id: a.state_id.clone(), module: a.module.clone(), keys: 1, bytes: 82 }]);
            y.delete(&a, "k1").unwrap();
            assert_eq!(x.get(&a, "k1").unwrap().as_deref(), Some(value.as_str()));
        });
    }

    #[cfg(feature = "postgres")]
    #[test]
    #[ignore = "needs a Postgres database: set LF_TEST_POSTGRES_URL"]
    fn deleting_a_state_in_postgres_leaves_another_tenants_state_of_the_same_id_alone() {
        let url = postgres_url();
        with_tenants(&url, 2, |tenants| {
            let (x, y) = (postgres_store(&url, &tenants[0], Limits::default()), postgres_store(&url, &tenants[1], Limits::default()));
            let a = at(&crate::store::uuid(), "@acme/shared");
            x.set(&a, "k1", "1").unwrap();
            y.set(&a, "k1", "2").unwrap();
            y.set(&a, "k2", "3").unwrap();
            assert_eq!(x.delete_state(&a.state_id).unwrap(), Deleted { keys: 1, states: 1 });
            assert_eq!(x.get(&a, "k1").unwrap(), None);
            assert!(x.states().unwrap().is_empty());
            assert_eq!(y.get(&a, "k1").unwrap().as_deref(), Some("2"));
            assert_eq!(y.get(&a, "k2").unwrap().as_deref(), Some("3"));
            assert_eq!(y.states().unwrap(), [StateSummary { state_id: a.state_id.clone(), module: a.module.clone(), keys: 2, bytes: 6 }]);
        });
    }

    #[cfg(feature = "postgres")]
    #[test]
    #[ignore = "needs a Postgres database: set LF_TEST_POSTGRES_URL"]
    fn deleting_a_module_in_postgres_leaves_another_tenants_state_of_the_module_alone() {
        let url = postgres_url();
        with_tenants(&url, 2, |tenants| {
            let (x, y) = (postgres_store(&url, &tenants[0], Limits::default()), postgres_store(&url, &tenants[1], Limits::default()));
            let a = at(&crate::store::uuid(), "@acme/shared");
            x.set(&a, "k1", "1").unwrap();
            y.set(&a, "k1", "2").unwrap();
            assert_eq!(x.delete_module("@acme/shared").unwrap(), Deleted { keys: 1, states: 1 });
            assert!(x.states().unwrap().is_empty());
            assert_eq!(y.get(&a, "k1").unwrap().as_deref(), Some("2"));
        });
    }

    #[cfg(feature = "postgres")]
    #[test]
    #[ignore = "needs a Postgres database: set LF_TEST_POSTGRES_URL"]
    fn migration_20_applies_on_a_fresh_postgres_database_once() {
        let url = std::env::var("LF_TEST_POSTGRES_URL").unwrap_or_else(|_| panic!("set LF_TEST_POSTGRES_URL"));
        // A database name cannot be a bound parameter; this one is a generated uuid.
        let name = format!("lf_fresh_{}", uuid::Uuid::new_v4().simple());
        let admin = sql(&url);
        crate::pg_store::block_on(admin.batch_execute(&format!("create database {name}"))).unwrap();
        let mut fresh = url::Url::parse(&url).unwrap();
        fresh.set_path(&name);
        let fresh = fresh.to_string();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let applied = crate::pg_store::PgStore::migrate(&fresh).map_err(|e| e.to_string()).unwrap();
            assert!(applied.contains(&20), "{applied:?}");
            let tables = |client: &tokio_postgres::Client| -> Vec<String> {
                crate::pg_store::block_on(client.query(
                    "select table_name::text from information_schema.tables where table_schema = 'lf' and table_name like 'module_state%' order by 1",
                    &[],
                ))
                .unwrap()
                .iter()
                .map(|row| row.get(0))
                .collect()
            };
            let client = sql(&fresh);
            assert_eq!(tables(&client), ["module_state", "module_state_usage"]);
            assert_eq!(crate::pg_store::PgStore::migrate(&fresh).map_err(|e| e.to_string()).unwrap(), Vec::<i32>::new());
            assert_eq!(tables(&client), ["module_state", "module_state_usage"]);
            let twenty: i64 = crate::pg_store::block_on(client.query_one("select count(*) from lf.schema_migration where version = 20", &[])).unwrap().get(0);
            assert_eq!(twenty, 1);
            let store = postgres_store(&fresh, &uuid::Uuid::new_v4().to_string(), Limits::default());
            let a = at(&crate::store::uuid(), "@acme/fresh");
            store.set(&a, "k", "1").unwrap();
            assert_eq!(store.get(&a, "k").unwrap().as_deref(), Some("1"));
        }));
        crate::pg_store::block_on(admin.batch_execute(&format!("drop database {name} with (force)"))).unwrap();
        if let Err(failure) = result {
            std::panic::resume_unwind(failure);
        }
    }
}
