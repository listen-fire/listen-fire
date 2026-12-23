//! The collector of stored files: it deletes files nothing can still use, and nothing else.
//!
//! It looks only at rows of the stored files table (crate::stored_files). A file with no row is never
//! touched. The one thing it removes that has no row is a plain file, more than a day old, in the folder
//! partial writes are made in (crate::documents), which holds nothing else.
//!
//! A stored file is kept while any of these holds, each alone enough: it is younger than a day; the run
//! that stored it is not known to be over (still running or parked, a status this listen-fire does not
//! know, or a run id that is not well formed); the database mentions it anywhere; nothing it can be searched
//! for is known (a file a files module named with an id that holds no run of 16 characters no JSON writer
//! escapes). A row that records no run is kept until it is a day old, and while something mentions it. A copy
//! made for a vendor to fetch goes a day after it was made, and a pending row (a put whose outcome was never
//! known) goes a day after it was written.
//!
//! "The database mentions it" is one scan, per collection, of every column of every table (the tables
//! and columns listed from the database's own catalog when the collection runs), in one read transaction held
//! only for that scan: each value is searched for the search terms of every candidate at once. A value
//! mentions a file when it contains any of that file's search terms anywhere. The table of stored files is the
//! one table left out: its rows are what is being decided about.
//!
//! A stored file is condemned on one collection (its row is marked with the time) and deleted on a later one
//! that is at least an hour after the mark and finds it collectable again.

use std::collections::HashMap;
use std::io::Write;
use std::time::Duration;

use rusqlite::Connection;

use crate::backend::StoreSpec;
use crate::documents::{Documents, operator_line};
use crate::stored_files::{COLUMNS, FileKind, PENDING_PREFIX, StoredFile, StoredFiles, sqlite_row};

/// How long a file is kept whatever else is true of it, and how long a vendor copy or a pending row lives.
pub const GRACE_MS: i64 = 24 * 60 * 60 * 1000;

/// A long running host starts a collection at most this often per database.
pub const BESIDE_THE_SWEEP_EVERY: Duration = Duration::from_secs(60 * 60);

/// The least a row stays condemned before a collection may delete it. A segment (one running stretch of a run)
/// holds a file value only in memory until it parks or ends, and runs for at most the host's segment limit
/// (`segment::DEFAULT_WALL_CLOCK_SECONDS` unless `MOVEMENT_MAX_SEGMENT_SECONDS` sets another), and a module
/// call in flight when the limit passes may take up to the call time limit more. A file that two scans a whole
/// segment apart both find unmentioned has no such holder left from before the first scan. What remains is a
/// mention made and removed between the two scans while a segment still holds the value at the second.
/// `condemned_for_ms` lengthens the wait to cover that when it is more than this. The database does not record
/// when a running segment began (the run's lease holds a token, its expiry and an arrival mark), so the limit
/// is read from this process's environment: every process on one database must run with the same setting.
pub const CONDEMNED_AT_LEAST_MS: i64 = 60 * 60 * 1000;

/// How long a row stays condemned on a host whose segments may run for `segment_limit` and whose module calls
/// may take `call_limit`.
fn condemned_for_ms(segment_limit: Duration, call_limit: Duration) -> i64 {
    let limit = i64::try_from(segment_limit.as_millis()).unwrap_or(i64::MAX);
    let call = i64::try_from(call_limit.as_millis()).unwrap_or(i64::MAX);
    CONDEMNED_AT_LEAST_MS.max(limit.saturating_mul(2).saturating_add(call))
}

/// No search term is shorter than this: a shorter id could occur by chance in unrelated text, so a file whose
/// id offers no term this long is never collected.
const SHORTEST_TERM: usize = 16;

/// A read walk's work is given the run id `read:<uuid>` (crate::runs::Session::read_positions). No table records
/// a walk in flight, so what protects a file stored in one is the age and the mention rules; once a day has
/// passed the id is a run with no record, as a deleted run's is.
const READ_WALK_PREFIX: &str = "read:";

/// A run's status, as the host writes it in the run's row (`parked`, `running`, `completed`, `failed`, and
/// `success`, which is how the hosted database spells `completed`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunStatus {
    Running,
    Parked,
    Completed,
    Failed,
}

impl RunStatus {
    fn named(text: &str) -> Option<RunStatus> {
        match text {
            "running" => Some(RunStatus::Running),
            "parked" => Some(RunStatus::Parked),
            "completed" | "success" => Some(RunStatus::Completed),
            "failed" => Some(RunStatus::Failed),
            _ => None,
        }
    }

    /// Whether the run has ended in a way that leaves nothing of it going on.
    fn is_over(self) -> bool {
        match self {
            RunStatus::Running | RunStatus::Parked => false,
            RunStatus::Completed | RunStatus::Failed => true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunState {
    /// The id is well formed and the database has no record of such a run.
    Missing,
    Known(RunStatus),
    /// A status this listen-fire does not know.
    Unknown,
}

/// A stored file's row and the time it was first found collectable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub file: StoredFile,
    pub condemned_at: Option<i64>,
}

/// A read transaction over the database.
pub trait Snapshot {
    /// The tenant's rows stored before `before`.
    fn rows_before(&self, tenant: &str, before: i64) -> Result<Vec<Row>, String>;
    /// `run_id` is well formed (a uuid).
    fn run(&self, tenant: &str, run_id: &str) -> Result<RunState, String>;
    /// Feeds every value of every column of every table to `finder`, until it is done.
    fn scan(&self, finder: &mut Finder) -> Result<(), String>;
}

/// What one collection reads and writes in the database.
pub struct Database {
    spec: StoreSpec,
    table: StoredFiles,
}

/// Held for as long as a collection runs: the second collector on one database is refused. The fields are
/// held only so that dropping them lets go.
#[allow(dead_code)]
pub enum Holding {
    File(std::fs::File),
    #[cfg(feature = "postgres")]
    Session(tokio_postgres::Client),
}

/// A file's lock lives as long as its open description, which a child process started meanwhile (a module's)
/// shares until it runs its program: the lock is let go here, not left to the close.
impl Drop for Holding {
    fn drop(&mut self) {
        if let Holding::File(file) = self {
            let _ = file.unlock();
        }
    }
}

fn another_holds() -> String {
    "another collector holds this database: only one runs at a time".to_string()
}

impl Database {
    pub fn open(spec: &StoreSpec) -> Result<Database, String> {
        Ok(Database { spec: spec.clone(), table: StoredFiles::open(spec)? })
    }

    /// One collector at a time: SQLite takes an exclusive lock on a file beside the database file (the
    /// database's own write lock is not held for a whole collection, since runs write meanwhile);
    /// Postgres takes an advisory lock on a connection of its own, which ends with the connection.
    pub fn hold(&self) -> Result<Holding, String> {
        let another = another_holds;
        match &self.spec {
            StoreSpec::Sqlite(path) => {
                let mut name = path.file_name().map(|n| n.to_os_string()).unwrap_or_default();
                name.push(".collecting");
                let file = std::fs::OpenOptions::new().create(true).append(true).open(path.with_file_name(name)).map_err(|e| format!("the collector's lock file: {e}"))?;
                match file.try_lock() {
                    Ok(()) => Ok(Holding::File(file)),
                    Err(std::fs::TryLockError::WouldBlock) => Err(another()),
                    Err(std::fs::TryLockError::Error(e)) => Err(format!("the collector's lock file: {e}")),
                }
            }
            #[cfg(feature = "postgres")]
            StoreSpec::Postgres { url, .. } => {
                let client = crate::pg_store::connect_client(url).map_err(|e| e.to_string())?;
                let row = crate::pg_store::block_on(client.query_one("select pg_try_advisory_lock(hashtextextended('lf.collect', 0))", &[])).map_err(|e| crate::pg_store::failed(e).to_string())?;
                if row.get::<_, bool>(0) { Ok(Holding::Session(client)) } else { Err(another()) }
            }
            #[cfg(not(feature = "postgres"))]
            StoreSpec::Postgres { .. } => Err("this listen-fire was built without the `postgres` feature".into()),
            StoreSpec::Module { name, .. } => Err(format!("the store module \"{name}\" keeps no table of stored files")),
        }
    }

    pub fn snapshot(&self) -> Result<Box<dyn Snapshot>, String> {
        match &self.spec {
            StoreSpec::Sqlite(path) => Ok(Box::new(SqliteSnapshot::open(path)?)),
            #[cfg(feature = "postgres")]
            StoreSpec::Postgres { url, .. } => Ok(Box::new(pg::PgSnapshot::open(url)?)),
            #[cfg(not(feature = "postgres"))]
            StoreSpec::Postgres { .. } => Err("this listen-fire was built without the `postgres` feature".into()),
            StoreSpec::Module { name, .. } => Err(format!("the store module \"{name}\" keeps no table of stored files")),
        }
    }

    /// Whether this process is the one that starts the collection of the tenant's files now: the database's
    /// record of the last start is older than `every`. Asked by a long running host, so that of any number of
    /// processes on one database only one collects in an hour.
    pub fn start_collection(&self, tenant: &str, now_ms: i64, every: Duration) -> Result<bool, String> {
        self.table.start_collection(tenant, now_ms, i64::try_from(every.as_millis()).unwrap_or(i64::MAX))
    }

    fn forget(&self, tenant: &str, file_id: &str) -> Result<bool, String> {
        self.table.forget(tenant, file_id)
    }
}

// ── What is a mention ──────────────────────────────────────────────────

/// The texts a file is searched for as; a value that holds any of them anywhere mentions the file. None when
/// nothing is known to search for, and then the file is never collected.
///
/// A file in the host's own store (`movement-files/<tenant>/<uuid>/<name>`) is searched for by its uuid: the host
/// drew it, and every spelling of the id holds it unchanged. A uuid is 36 characters of a fixed form, so it cannot
/// be a part of a longer id of that form.
///
/// A file in a files module has an id the module chose. It is searched for as written, as the host's own JSON
/// writer writes it, and, because another writer (a module keeping the id in its own state) may escape `/`, `&` or
/// non ASCII characters differently, by the longest run of characters no JSON writer escapes (ASCII letters and
/// digits, `-`, `_`, `.`) when that run is 16 characters or more. An id with no such run has no term, so it is
/// never collected.
fn terms_of(file_id: &str) -> Vec<String> {
    if let ["movement-files", _, folder, _] = file_id.split('/').collect::<Vec<_>>().as_slice()
        && uuid::Uuid::parse_str(folder).is_ok()
    {
        return vec![(*folder).to_string()];
    }
    let Some(run) = longest_unescaped_run(file_id).filter(|run| run.len() >= SHORTEST_TERM) else { return Vec::new() };
    let mut terms = vec![file_id.to_string(), run.to_string()];
    let written = crate::json::Js::str(file_id).to_json();
    if let Some(inner) = written.strip_prefix('"').and_then(|w| w.strip_suffix('"'))
        && inner != file_id
    {
        terms.push(inner.to_string());
    }
    terms.retain(|term| term.len() >= SHORTEST_TERM);
    terms.dedup();
    terms
}

fn longest_unescaped_run(text: &str) -> Option<&str> {
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    let mut best: Option<&str> = None;
    let mut start = None;
    for (at, c) in text.char_indices().chain(std::iter::once((text.len(), ' '))) {
        match (plain(c), start) {
            (true, None) => start = Some(at),
            (false, Some(from)) => {
                let run = &text[from..at];
                if best.is_none_or(|b| run.len() > b.len()) {
                    best = Some(run);
                }
                start = None;
            }
            _ => {}
        }
    }
    best
}

/// A hasher for a key that is already 16 bytes of text: one multiply and a fold.
#[derive(Default)]
struct Mix(u64);

impl std::hash::Hasher for Mix {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = (self.0 ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    fn write_u128(&mut self, key: u128) {
        let folded = (key as u64) ^ ((key >> 64) as u64).rotate_left(29);
        self.0 = folded.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }
}

type Prefixes = HashMap<u128, Vec<usize>, std::hash::BuildHasherDefault<Mix>>;

/// The search terms of a set of candidates, searched for in every value at once: the first 16 bytes of every
/// term are kept in a table, each 16 byte window of a value is looked up in it, and a hit is checked against the
/// whole term. A candidate whose term is found is struck from the set.
pub struct Finder {
    prefixes: Prefixes,
    terms: Vec<(Vec<u8>, usize)>,
    mentioned: Vec<bool>,
    left: usize,
}

fn window(bytes: &[u8]) -> u128 {
    let mut key = [0u8; SHORTEST_TERM];
    key.copy_from_slice(&bytes[..SHORTEST_TERM]);
    u128::from_le_bytes(key)
}

impl Finder {
    /// `terms[n]` are the terms of candidate `n`; each is at least 16 bytes.
    pub fn new(terms: &[Vec<String>]) -> Finder {
        let mut prefixes = Prefixes::default();
        let mut flat = Vec::new();
        for (owner, of_owner) in terms.iter().enumerate() {
            for term in of_owner {
                prefixes.entry(window(term.as_bytes())).or_default().push(flat.len());
                flat.push((term.as_bytes().to_vec(), owner));
            }
        }
        let left = terms.iter().filter(|of_owner| !of_owner.is_empty()).count();
        Finder { prefixes, terms: flat, mentioned: vec![false; terms.len()], left }
    }

    pub fn look(&mut self, value: &[u8]) {
        if value.len() < SHORTEST_TERM {
            return;
        }
        for at in 0..=(value.len() - SHORTEST_TERM) {
            if self.left == 0 {
                return;
            }
            let Some(hits) = self.prefixes.get(&window(&value[at..])) else { continue };
            for &hit in hits {
                let (term, owner) = &self.terms[hit];
                if !self.mentioned[*owner] && value[at..].starts_with(term) {
                    self.mentioned[*owner] = true;
                    self.left -= 1;
                }
            }
        }
    }

    /// Every candidate has been found: nothing more needs reading.
    pub fn is_done(&self) -> bool {
        self.left == 0
    }

    pub fn into_mentioned(self) -> Vec<bool> {
        self.mentioned
    }
}

fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

// ── SQLite ─────────────────────────────────────────────────────────────

struct SqliteSnapshot {
    db: Connection,
}

impl SqliteSnapshot {
    fn open(path: &std::path::Path) -> Result<SqliteSnapshot, String> {
        let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(read_failed)?;
        db.busy_timeout(Duration::from_secs(5)).map_err(read_failed)?;
        // The first read of a deferred transaction fixes what it sees.
        db.execute_batch("begin; select count(*) from sqlite_master;").map_err(read_failed)?;
        Ok(SqliteSnapshot { db })
    }
}

fn read_failed(e: rusqlite::Error) -> String {
    format!("the collector's read of the database failed: {e}")
}

impl Snapshot for SqliteSnapshot {
    fn rows_before(&self, tenant: &str, before: i64) -> Result<Vec<Row>, String> {
        let mut statement = self.db.prepare(&format!("select {COLUMNS}, condemned_at from stored_file where team_id = ?1 and stored_at < ?2 order by stored_at, file_id")).map_err(read_failed)?;
        let rows = statement.query_map(rusqlite::params![tenant, before], |row| Ok((sqlite_row(row)?, row.get::<_, Option<i64>>(8)?))).map_err(read_failed)?;
        rows.map(|row| {
            let (file, condemned_at) = row.map_err(read_failed)?;
            Ok(Row { file: file?, condemned_at })
        })
        .collect()
    }

    fn run(&self, _tenant: &str, run_id: &str) -> Result<RunState, String> {
        use rusqlite::OptionalExtension;
        let status: Option<String> = self.db.query_row("select status from run where id = ?1", [run_id], |row| row.get(0)).optional().map_err(read_failed)?;
        Ok(run_state_of(status.as_deref()))
    }

    fn scan(&self, finder: &mut Finder) -> Result<(), String> {
        use rusqlite::types::ValueRef;
        let mut tables = self.db.prepare("select name from sqlite_master where type = 'table' and substr(name, 1, 7) <> 'sqlite_' and name <> 'stored_file' order by name").map_err(read_failed)?;
        let names: Vec<String> = tables.query_map([], |row| row.get(0)).map_err(read_failed)?.collect::<Result<_, _>>().map_err(read_failed)?;
        for table in names {
            if finder.is_done() {
                break;
            }
            let mut read = self.db.prepare(&format!("select * from {}", quoted(&table))).map_err(read_failed)?;
            let width = read.column_count();
            let mut rows = read.query([]).map_err(read_failed)?;
            while let Some(row) = rows.next().map_err(read_failed)? {
                for column in 0..width {
                    match row.get_ref(column).map_err(read_failed)? {
                        ValueRef::Text(bytes) | ValueRef::Blob(bytes) => finder.look(bytes),
                        ValueRef::Integer(n) => finder.look(n.to_string().as_bytes()),
                        ValueRef::Real(x) => finder.look(x.to_string().as_bytes()),
                        ValueRef::Null => {}
                    }
                }
                if finder.is_done() {
                    break;
                }
            }
        }
        Ok(())
    }
}

fn run_state_of(status: Option<&str>) -> RunState {
    match status {
        None => RunState::Missing,
        Some(text) => RunStatus::named(text).map_or(RunState::Unknown, RunState::Known),
    }
}

// ── Postgres ───────────────────────────────────────────────────────────

#[cfg(feature = "postgres")]
mod pg {
    use super::{Finder, Row, RunState, Snapshot, run_state_of};
    use crate::pg_store::{block_on, failed};
    use crate::stored_files::pg::{COLUMNS, file_of};
    use tokio_postgres::Client;

    /// How many rows of a table are fetched at a time.
    const FETCH: usize = 1000;

    pub(super) struct PgSnapshot {
        client: Client,
    }

    fn read_failed(e: tokio_postgres::Error) -> String {
        format!("the collector's read of the database failed: {}", failed(e))
    }

    /// The scan reads multirange types from `pg_range.rngmultitypid`, which Postgres has from 14.
    const SCANS_FROM: i32 = 140_000;

    pub(super) fn needs_newer_postgres(server_version_num: i32) -> Option<String> {
        (server_version_num < SCANS_FROM).then(|| format!("the collector's scan needs Postgres 14 or newer and this database is {}.{}: no collection will delete anything on this database until it is upgraded", server_version_num / 10_000, server_version_num % 10_000))
    }

    /// A read of one table that failed, named: whatever the cause, a table the scan cannot read in full means no
    /// collection may delete anything.
    fn table_read_failed(schema: &str, table: &str, e: tokio_postgres::Error) -> String {
        let cause = failed(e).to_string();
        let hides_rows = cause.contains("row-level security");
        format!(
            "the collector cannot read every row and column of {}.{}{}: {cause}; no collection will delete anything on this database until the role the host connects as can read every row of it",
            super::quoted(schema),
            super::quoted(table),
            if hides_rows { ", because row level security hides rows from that role" } else { "" }
        )
    }

    impl PgSnapshot {
        pub(super) fn open(url: &str) -> Result<PgSnapshot, String> {
            let client = crate::pg_store::connect_client(url).map_err(|e| e.to_string())?;
            block_on(client.batch_execute("begin isolation level repeatable read read only")).map_err(read_failed)?;
            // With the setting on, a table whose policy hides rows from this role reads as fewer rows with no
            // error; off, Postgres raises an error for such a table, and the scan fails by name.
            block_on(client.batch_execute("set local row_security = off")).map_err(read_failed)?;
            // The first query of a repeatable read transaction fixes what it sees.
            block_on(client.query_one("select 1", &[])).map_err(read_failed)?;
            Ok(PgSnapshot { client })
        }
    }

    enum Held {
        Not,
        /// The column's value is bytea, or a domain over bytea: read as bytea it is the raw bytes.
        Whole,
        /// bytea inside an array, a composite or a range: its text form writes the bytes as hex.
        Inside,
    }

    /// What a type is made of, for finding bytea in it.
    enum Made {
        /// A domain: the type it is over.
        Over(u32),
        /// An array's element, a composite's fields, a range's or multirange's subtype.
        Of(Vec<u32>),
    }

    struct Types(std::collections::HashMap<u32, Made>);

    impl Types {
        /// Every domain, array, composite, range and multirange type of the database. Every other type is a
        /// plain one: its text form is what it holds.
        fn read(client: &Client) -> Result<Types, String> {
            let mut made = std::collections::HashMap::new();
            let kinds = block_on(client.query("select oid, typtype::text, typbasetype, typelem, typcategory::text from pg_type where typtype in ('d', 'c', 'r', 'm') or typcategory = 'A'", &[])).map_err(read_failed)?;
            for kind in &kinds {
                let (oid, typtype, base, element, category): (u32, String, u32, u32, String) = (kind.get(0), kind.get(1), kind.get(2), kind.get(3), kind.get(4));
                if typtype == "d" {
                    made.insert(oid, Made::Over(base));
                } else if category == "A" && element != 0 {
                    made.insert(oid, Made::Of(vec![element]));
                }
            }
            let fields = block_on(client.query("select t.oid, a.atttypid from pg_type t join pg_attribute a on a.attrelid = t.typrelid where t.typtype = 'c' and a.attnum > 0 and not a.attisdropped", &[])).map_err(read_failed)?;
            for field in &fields {
                let (oid, field_type): (u32, u32) = (field.get(0), field.get(1));
                match made.entry(oid).or_insert_with(|| Made::Of(Vec::new())) {
                    Made::Of(of) => of.push(field_type),
                    Made::Over(_) => {}
                }
            }
            let ranges = block_on(client.query("select rngtypid, rngmultitypid, rngsubtype from pg_range", &[])).map_err(read_failed)?;
            for range in &ranges {
                let (range_type, multirange_type, subtype): (u32, u32, u32) = (range.get(0), range.get(1), range.get(2));
                made.insert(range_type, Made::Of(vec![subtype]));
                made.insert(multirange_type, Made::Of(vec![subtype]));
            }
            Ok(Types(made))
        }

        /// What the type `oid` holds, following a domain to the type it is over.
        fn holds_bytea(&self, oid: u32) -> Held {
            const BYTEA: u32 = 17;
            // A type cannot contain itself in Postgres; the bound keeps a catalog this code misreads from looping.
            const DEEPEST: usize = 32;
            fn look(types: &Types, oid: u32, depth: usize) -> Held {
                if oid == BYTEA {
                    return Held::Whole;
                }
                match types.0.get(&oid) {
                    _ if depth > DEEPEST => Held::Inside,
                    None => Held::Not,
                    Some(Made::Over(base)) => look(types, *base, depth + 1),
                    Some(Made::Of(parts)) => {
                        if parts.iter().any(|part| !matches!(look(types, *part, depth + 1), Held::Not)) { Held::Inside } else { Held::Not }
                    }
                }
            }
            look(self, oid, 0)
        }
    }

    impl Snapshot for PgSnapshot {
        fn rows_before(&self, tenant: &str, before: i64) -> Result<Vec<Row>, String> {
            let rows = block_on(self.client.query(&format!("select {COLUMNS}, condemned_at from lf.stored_file where team_id = $1::text::uuid and stored_at < $2::int8 order by stored_at, file_id"), &[&tenant, &before])).map_err(read_failed)?;
            rows.iter().map(|row| Ok(Row { file: file_of(row)?, condemned_at: row.get::<_, Option<i64>>(8) })).collect()
        }

        fn run(&self, tenant: &str, run_id: &str) -> Result<RunState, String> {
            let rows = block_on(self.client.query("select status from lf.trigger_run where id::text = $1::text and team_id = $2::text::uuid", &[&run_id, &tenant])).map_err(read_failed)?;
            Ok(run_state_of(rows.first().map(|row| row.get::<_, String>(0)).as_deref()))
        }

        /// Every table and materialized view of every schema but the catalogs, from the catalog itself whatever
        /// the role may read, so that one it cannot read fails the scan by name instead of being left out. A plain
        /// view is not listed: its rows come from tables that are read. A partition is not listed: its rows are
        /// read once, through the partitioned table it belongs to. Read as the role the host connects as: a
        /// column that role cannot read fails the scan, which keeps everything.
        /// A column is read as written when its type is bytea or a domain over it (the raw bytes) or any type with no
        /// bytea in it (its text form: text kinds, json, jsonb, numbers, uuid, dates, enums, a composite or array of
        /// those). A column whose type holds bytea in an array, composite or range fails the scan by name.
        fn scan(&self, finder: &mut Finder) -> Result<(), String> {
            let version = block_on(self.client.query_one("select current_setting('server_version_num')::int4", &[])).map_err(read_failed)?;
            if let Some(refused) = needs_newer_postgres(version.get(0)) {
                return Err(refused);
            }
            let columns = block_on(self.client.query(
                "select n.nspname::text, c.relname::text, a.attname::text, a.atttypid::regtype::text, a.atttypid
                 from pg_attribute a join pg_class c on c.oid = a.attrelid join pg_namespace n on n.oid = c.relnamespace
                 where c.relkind in ('r', 'p', 'm') and not c.relispartition and a.attnum > 0 and not a.attisdropped
                   and n.nspname <> 'information_schema' and n.nspname !~ '^pg_' and not (n.nspname = 'lf' and c.relname = 'stored_file')
                 order by 1, 2, a.attnum",
                &[],
            ))
            .map_err(read_failed)?;
            let types = Types::read(&self.client)?;
            let mut tables: Vec<((String, String), Vec<(String, bool)>)> = Vec::new();
            for column in &columns {
                let (schema, table, name, kind, oid): (String, String, String, String, u32) = (column.get(0), column.get(1), column.get(2), column.get(3), column.get(4));
                let raw = match types.holds_bytea(oid) {
                    Held::Not => false,
                    Held::Whole => true,
                    Held::Inside => return Err(format!("the column {} of {}.{} has the type {kind}, which holds bytea in a form this collector cannot read as written: no collection will delete anything on this database until that column is changed or removed", super::quoted(&name), super::quoted(&schema), super::quoted(&table))),
                };
                match tables.last_mut() {
                    Some((at, found)) if *at == (schema.clone(), table.clone()) => found.push((name, raw)),
                    _ => tables.push(((schema, table), vec![(name, raw)])),
                }
            }
            for ((schema, table), columns) in tables {
                if finder.is_done() {
                    break;
                }
                let list: Vec<String> = columns.iter().map(|(name, bytes)| if *bytes { format!("{}::bytea", super::quoted(name)) } else { format!("{}::text", super::quoted(name)) }).collect();
                block_on(self.client.batch_execute(&format!("declare lf_scan no scroll cursor for select {} from {}.{}", list.join(", "), super::quoted(&schema), super::quoted(&table)))).map_err(|e| table_read_failed(&schema, &table, e))?;
                loop {
                    let rows = block_on(self.client.query(&format!("fetch {FETCH} from lf_scan"), &[])).map_err(|e| table_read_failed(&schema, &table, e))?;
                    for row in &rows {
                        for (at, (_, bytes)) in columns.iter().enumerate() {
                            if *bytes {
                                if let Some(value) = row.get::<_, Option<Vec<u8>>>(at) {
                                    finder.look(&value);
                                }
                            } else if let Some(value) = row.get::<_, Option<String>>(at) {
                                finder.look(value.as_bytes());
                            }
                        }
                    }
                    if rows.len() < FETCH || finder.is_done() {
                        break;
                    }
                }
                block_on(self.client.batch_execute("close lf_scan")).map_err(read_failed)?;
            }
            Ok(())
        }
    }
}

// ── The rule ───────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    RunOpen,
    RunUnknown,
    NoSearchTerm,
    Mentioned,
    VendorCopyExpired,
    PendingExpired,
    RunFinishedUnmentioned,
    RunRecordGoneUnmentioned,
    NoRunUnmentioned,
}

impl Why {
    fn says(self) -> &'static str {
        match self {
            Why::RunOpen => "the run that stored it is not finished",
            Why::RunUnknown => "the run that stored it is not known to be over (a status or an id this listen-fire cannot read)",
            Why::NoSearchTerm => "its id holds no run of 16 characters to search the database for, so it is never collected",
            Why::Mentioned => "the database mentions it",
            Why::VendorCopyExpired => "a copy for a vendor to fetch, made over 24 hours ago",
            Why::PendingExpired => "a put whose outcome was never known, over 24 hours ago",
            Why::RunFinishedUnmentioned => "its run finished and nothing mentions it",
            Why::RunRecordGoneUnmentioned => "its run's record is gone and nothing mentions it",
            Why::NoRunUnmentioned => "no run is recorded for it, it is over 24 hours old and nothing mentions it",
        }
    }
}

/// What this collection finds of one old enough row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Keep(Why),
    /// Collectable now; `needs_mark` is false for a vendor copy and a pending row, which go by age alone.
    Collect { why: Why, needs_mark: bool },
}

struct Judged {
    row: Row,
    verdict: Verdict,
}

/// Every old enough row's verdict. The rows, and the status of each run, are read in the snapshot given; the
/// scan for mentions is made in a snapshot of its own, opened after this one is let go.
fn judge(database: &Database, tenant: &str, now_ms: i64) -> Result<Vec<Judged>, String> {
    let (rows, after_the_run) = {
        let snapshot = database.snapshot()?;
        let rows = snapshot.rows_before(tenant, now_ms - GRACE_MS + 1)?;
        let mut states: HashMap<String, RunState> = HashMap::new();
        let mut after_the_run = Vec::with_capacity(rows.len());
        for row in &rows {
            after_the_run.push(match (&row.file.kind, &row.file.run) {
                (FileKind::VendorCopy, _) => Verdict::Collect { why: Why::VendorCopyExpired, needs_mark: false },
                (FileKind::Stored, _) if row.file.file_id.starts_with(PENDING_PREFIX) => Verdict::Collect { why: Why::PendingExpired, needs_mark: false },
                (FileKind::Stored, None) => Verdict::Collect { why: Why::NoRunUnmentioned, needs_mark: true },
                (FileKind::Stored, Some(run)) if uuid::Uuid::parse_str(run.strip_prefix(READ_WALK_PREFIX).unwrap_or(run)).is_err() => Verdict::Keep(Why::RunUnknown),
                (FileKind::Stored, Some(run)) => {
                    let state = match states.get(run) {
                        Some(state) => *state,
                        None => {
                            let state = snapshot.run(tenant, run)?;
                            states.insert(run.clone(), state);
                            state
                        }
                    };
                    match state {
                        RunState::Known(status) if !status.is_over() => Verdict::Keep(Why::RunOpen),
                        RunState::Known(_) => Verdict::Collect { why: Why::RunFinishedUnmentioned, needs_mark: true },
                        RunState::Missing => Verdict::Collect { why: Why::RunRecordGoneUnmentioned, needs_mark: true },
                        RunState::Unknown => Verdict::Keep(Why::RunUnknown),
                    }
                }
            });
        }
        (rows, after_the_run)
    };
    // Only a file that is collectable but for a mention is searched for.
    let mut searched = Vec::new();
    let mut terms = Vec::new();
    let mut verdicts = after_the_run;
    for (at, row) in rows.iter().enumerate() {
        if matches!(verdicts[at], Verdict::Collect { needs_mark: true, .. }) {
            let of_row = terms_of(&row.file.file_id);
            if of_row.is_empty() {
                verdicts[at] = Verdict::Keep(Why::NoSearchTerm);
            } else {
                searched.push(at);
                terms.push(of_row);
            }
        }
    }
    if !searched.is_empty() {
        let mut finder = Finder::new(&terms);
        database.snapshot()?.scan(&mut finder)?;
        for (found, at) in finder.into_mentioned().into_iter().zip(searched) {
            if found {
                verdicts[at] = Verdict::Keep(Why::Mentioned);
            }
        }
    }
    Ok(rows.into_iter().zip(verdicts).map(|(row, verdict)| Judged { row, verdict }).collect())
}

// ── A collection ───────────────────────────────────────────────────────

pub struct Collecting<'a> {
    pub database: &'a Database,
    pub documents: &'a Documents,
    pub tenant: &'a str,
    pub now_ms: i64,
    /// Lists what a collection would do, and does nothing: no lock is taken and no row is written.
    pub dry_run: bool,
    /// A host that collects every hour says nothing when there was nothing to say.
    pub speak_only_of_work: bool,
    /// How long one segment of a run may take on this host (`segment::segment_wall_clock`): the wait between
    /// marking a file and deleting it follows it.
    pub segment_limit: Duration,
    /// How long one module call may take (`callTimeout` in the project's `lf.yaml`). Whoever starts a collection
    /// reads it from the project: the wait is too short when it comes from a default.
    pub call_limit: Duration,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Collected {
    pub deleted: usize,
    pub bytes: u64,
    /// Old enough rows that stay: a run not over, a mention, or no search term.
    pub kept: usize,
    /// Rows collectable now that are not deleted yet: marked by this collection, or marked less than an hour ago.
    pub condemned: usize,
    pub failed: usize,
    /// Rows for files a files module holds, which offers no `files.delete`: left as they are.
    pub held_without_delete: usize,
    pub partial_writes: usize,
}

impl Collected {
    pub fn summary(&self, dry_run: bool) -> String {
        let verb = if dry_run { "would delete" } else { "deleted" };
        let mut line = format!(
            "{verb} {} stored file(s), {} byte(s), and {} partial write(s); {} kept, {} condemned, {} failed",
            self.deleted, self.bytes, self.partial_writes, self.kept, self.condemned, self.failed
        );
        if self.held_without_delete > 0 {
            line.push_str(&format!("; {} held in a files module that offers no files.delete were left", self.held_without_delete));
        }
        line
    }

    fn is_work(&self) -> bool {
        self.deleted + self.condemned + self.failed + self.held_without_delete + self.partial_writes > 0
    }
}

fn said(out: &mut dyn Write, line: &str) -> Result<(), String> {
    writeln!(out, "{}", operator_line(line)).map_err(|e| e.to_string())
}

fn minutes_until(at: i64, now_ms: i64) -> i64 {
    ((at - now_ms).max(0) + 59_999) / 60_000
}

/// One collection of the tenant's rows. A file's own failure is said and counted and the next file goes on; the
/// collection fails outright only when the database cannot be read, in which case nothing has been deleted.
pub fn collect(collecting: &Collecting<'_>, out: &mut dyn Write) -> Result<Collected, String> {
    let held = if collecting.dry_run { None } else { Some(collecting.database.hold()?) };
    collect_holding(collecting, out, held)
}

/// `collect`, with the one collector's lock already taken by the caller (none for a dry run).
fn collect_holding(collecting: &Collecting<'_>, out: &mut dyn Write, _one_collector: Option<Holding>) -> Result<Collected, String> {
    let Collecting { database, documents, tenant, now_ms, dry_run, speak_only_of_work, segment_limit, call_limit } = collecting;
    let (tenant, now_ms, dry_run) = (*tenant, *now_ms, *dry_run);
    let condemned_for = condemned_for_ms(*segment_limit, *call_limit);
    let judged = judge(database, tenant, now_ms)?;

    let mut done = Collected::default();
    let mut delete_now: Vec<&Judged> = Vec::new();
    let mut to_mark: Vec<&Judged> = Vec::new();
    let mut waiting: Vec<(&Judged, i64)> = Vec::new();
    let mut to_clear: Vec<String> = Vec::new();
    // A dry run asks the module nothing: it lists as if the module offered the delete.
    let delete_offered = if dry_run || !judged.iter().any(|j| matches!(j.verdict, Verdict::Collect { .. })) {
        true
    } else {
        match documents.module_offers("files.delete") {
            None => true,
            Some(offered) => offered?,
        }
    };
    let mut said_no_delete = false;
    for j in &judged {
        let id = &j.row.file.file_id;
        match j.verdict {
            Verdict::Keep(_) => {
                done.kept += 1;
                if j.row.condemned_at.is_some() {
                    to_clear.push(id.clone());
                }
            }
            Verdict::Collect { needs_mark, .. } => {
                let in_a_module_without_delete = !delete_offered && !id.starts_with(PENDING_PREFIX) && j.row.file.kind == FileKind::Stored;
                if in_a_module_without_delete {
                    done.held_without_delete += 1;
                    if j.row.condemned_at.is_some() {
                        to_clear.push(id.clone());
                    }
                    if !std::mem::replace(&mut said_no_delete, true) {
                        let name = documents.module_label().unwrap_or_default();
                        said(out, &format!("the files module \"{name}\" offers no files.delete, so nothing is deleted from it and no row for a file it holds is deleted"))?;
                    }
                    continue;
                }
                match (needs_mark, j.row.condemned_at) {
                    (false, _) => delete_now.push(j),
                    (true, Some(at)) if now_ms.saturating_sub(at) >= condemned_for => delete_now.push(j),
                    (true, Some(at)) => waiting.push((j, at)),
                    (true, None) => to_mark.push(j),
                }
            }
        }
    }
    done.condemned = waiting.len() + to_mark.len();

    if dry_run {
        for j in judged.iter().filter(|j| matches!(j.verdict, Verdict::Keep(Why::NoSearchTerm))) {
            said(out, &format!("would keep {} (tenant {tenant}): {}", j.row.file.file_id, Why::NoSearchTerm.says()))?;
        }
        for j in &delete_now {
            said(out, &format!("would delete {} (tenant {tenant}, {} bytes): {}", j.row.file.file_id, j.row.file.size, why_of(j).says()))?;
            done.deleted += 1;
            done.bytes += j.row.file.size;
        }
        for (j, at) in &waiting {
            said(out, &format!("condemned {} (tenant {tenant}, {} bytes): {}; deletable after {} (in {} minute(s))", j.row.file.file_id, j.row.file.size, why_of(j).says(), at + condemned_for, minutes_until(at + condemned_for, now_ms)))?;
        }
        for j in &to_mark {
            said(out, &format!("would be condemned {} (tenant {tenant}, {} bytes): {}; deletable by a collection {} minute(s) after the first", j.row.file.file_id, j.row.file.size, why_of(j).says(), condemned_for / 60_000))?;
        }
    } else {
        let ids = |of: &[&Judged]| of.iter().map(|j| j.row.file.file_id.clone()).collect::<Vec<_>>();
        database.table.acquit(tenant, &to_clear)?;
        database.table.condemn(tenant, &ids(&to_mark), now_ms)?;
        for j in &delete_now {
            let row = &j.row.file;
            // A pending row goes with the file an installed module may hold under its key; any other pending row names
            // no object this host can name, and only the row goes (Documents::delete_object).
            let in_the_store = documents.delete_object(tenant, row);
            if let Err(e) = in_the_store {
                done.failed += 1;
                said(out, &format!("could not delete {} (tenant {tenant}): {}; its row is kept", row.file_id, e.message()))?;
                continue;
            }
            if let Err(e) = database.forget(tenant, &row.file_id) {
                done.failed += 1;
                said(out, &format!("deleted {} from the store but not its row (tenant {tenant}): {e}; the next collection takes the row", row.file_id))?;
                continue;
            }
            said(out, &format!("deleted {} (tenant {tenant}, {} bytes): {}", row.file_id, row.size, why_of(j).says()))?;
            done.deleted += 1;
            done.bytes += row.size;
        }
    }
    for partial in documents.partial_writes(now_ms - GRACE_MS + 1) {
        if dry_run {
            said(out, &format!("would remove the partial write {}", partial.display()))?;
        } else if let Err(e) = documents.remove_partial(&partial) {
            done.failed += 1;
            said(out, &format!("could not remove the partial write {}: {e}", partial.display()))?;
            continue;
        } else {
            said(out, &format!("removed the partial write {}", partial.display()))?;
        }
        done.partial_writes += 1;
    }
    if !*speak_only_of_work || done.is_work() {
        said(out, &done.summary(dry_run))?;
    }
    Ok(done)
}

fn why_of(judged: &Judged) -> Why {
    match judged.verdict {
        Verdict::Keep(why) | Verdict::Collect { why, .. } => why,
    }
}

/// `listen-fire files collect [--dry-run]`: one collection of the project's store. It ends non zero when a file
/// could not be deleted, and says how many. The time is the machine's own.
pub async fn command(project: &crate::project::Project, spec: &StoreSpec, dry_run: bool, out: &mut dyn Write) -> Result<i32, String> {
    command_at(project, spec, dry_run, crate::limiter::now_ms(), out).await
}

async fn command_at(project: &crate::project::Project, spec: &StoreSpec, dry_run: bool, now_ms: i64, out: &mut dyn Write) -> Result<i32, String> {
    let tenant = match spec {
        StoreSpec::Sqlite(_) => crate::backend::SQLITE_TENANT,
        StoreSpec::Postgres { tenant, .. } => tenant,
        StoreSpec::Module { name, .. } => return Err(format!("the store module \"{name}\" keeps no table of stored files, so there is nothing to collect")),
    };
    let database = Database::open(spec)?;
    let env: Vec<(String, String)> = std::env::vars().collect();
    let secrets = crate::secrets::Secrets::open(project, &env)?;
    let module_named = matches!(project.core.files.fills, crate::core::Fills::Process(_) | crate::core::Fills::Installed(_));
    // A dry run does not start the files module: it asks it nothing.
    let module = if dry_run { None } else { crate::remote_slots::files(project, secrets.credentials())? };
    let documents = Documents::with_files_module(&project.lf_dir, module);
    if dry_run && module_named {
        said(out, &format!("a dry run asks the files module \"{}\" nothing: the files it holds are listed as if it offered files.delete", project.core.files.name))?;
    }
    let done = collect(&Collecting { database: &database, documents: &documents, tenant, now_ms, dry_run, speak_only_of_work: false, segment_limit: crate::segment::segment_wall_clock()?, call_limit: project.call_timeout }, out)?;
    Ok(if done.failed > 0 { 1 } else { 0 })
}

/// The collection a long running host starts beside its sweep of lost runs, on a thread of its own. Which host
/// does it and when is `Session::collect_beside` (crate::runs).
pub fn beside_the_sweep(spec: StoreSpec, documents: std::sync::Arc<Documents>, tenant: String, now_ms: i64, call_limit: Duration) -> std::thread::JoinHandle<()> {
    contained(
        move || {
            let database = Database::open(&spec)?;
            let segment_limit = crate::segment::segment_wall_clock()?;
            // The lock comes before the claim: a collector that holds the lock must not use up this hour's claim.
            let held = match database.hold() {
                Ok(held) => held,
                Err(why) if why == another_holds() => {
                    if let Some(line) = lock_found_held(&LOCK_FOUND_HELD_IN_A_ROW) {
                        eprintln!("listen-fire: {}", operator_line(&line));
                    }
                    return Ok(());
                }
                Err(why) => return Err(why),
            };
            LOCK_FOUND_HELD_IN_A_ROW.store(0, std::sync::atomic::Ordering::Relaxed);
            if !database.start_collection(&tenant, now_ms, BESIDE_THE_SWEEP_EVERY)? {
                return Ok(());
            }
            let mut lines = Vec::new();
            let collected = collect_holding(&Collecting { database: &database, documents: &documents, tenant: &tenant, now_ms, dry_run: false, speak_only_of_work: true, segment_limit, call_limit }, &mut lines, Some(held));
            for line in String::from_utf8_lossy(&lines).lines() {
                eprintln!("listen-fire: {line}");
            }
            let done = collected?;
            if done.failed > 0 { Err(format!("it left {} file(s) it could not delete", done.failed)) } else { Ok(()) }
        },
        |why| eprintln!("listen-fire: {}", operator_line(&format!("the collector of stored files: {why}"))),
    )
}

/// How many collections in a row this process skipped because another held the lock. Two workers on one
/// database meet at the lock now and then, which is normal and says nothing; a collector that holds it for hours
/// is not, and is said once.
static LOCK_FOUND_HELD_IN_A_ROW: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

const SAID_AFTER_HELD_IN_A_ROW: u32 = 3;

/// Counts one more skipped collection; the line to say when that is the third in a row, and never again for the
/// same streak.
fn lock_found_held(in_a_row: &std::sync::atomic::AtomicU32) -> Option<String> {
    let now = in_a_row.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    (now == SAID_AFTER_HELD_IN_A_ROW).then(|| format!("the collection of stored files was skipped {SAID_AFTER_HELD_IN_A_ROW} times in a row because another collector holds the lock on this database; it is not said again until one runs here"))
}

/// Runs `job` on a thread of its own. A failure, or a panic, is passed once to `say` and ends only that thread.
fn contained(job: impl FnOnce() -> Result<(), String> + Send + 'static, say: impl Fn(String) + Send + 'static) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || match std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)) {
        Ok(Ok(())) => {}
        Ok(Err(why)) => say(why),
        Err(panic) => say(panic.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| panic.downcast_ref::<String>().cloned()).unwrap_or_else(|| "it panicked".into())),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::documents::Rows;
    use crate::json::Js;
    use crate::obj;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    /// The clock every test injects: a collection is told the time, and nothing waits for it to pass.
    const NOW: i64 = 4_000_000_000_000;
    const HOUR: i64 = 60 * 60 * 1000;
    const MINUTE: i64 = 60 * 1000;
    const DEFAULT_CALL_LIMIT: Duration = crate::module_hosts::DEFAULT_CALL_TIMEOUT;
    const DEFAULT_SEGMENT_LIMIT: Duration = Duration::from_secs(crate::segment::DEFAULT_WALL_CLOCK_SECONDS);

    enum Sql {
        Sqlite(PathBuf),
        #[cfg(feature = "postgres")]
        Postgres(String),
    }

    /// A database and a store folder the test made, and the rows and files it put in them.
    struct Env {
        database: Database,
        documents: Documents,
        tenant: String,
        dir: PathBuf,
        sql: Sql,
        tables: Mutex<Vec<String>>,
        runs: Mutex<Vec<String>>,
        /// One collector at a time per database is the rule under test, so the cases that share one Postgres take turns.
        _turn: Option<std::sync::MutexGuard<'static, ()>>,
    }

    static POSTGRES_TURNS: Mutex<()> = Mutex::new(());

    fn lit(text: &str) -> String {
        format!("'{}'", text.replace('\'', "''"))
    }

    impl Env {
        fn sqlite() -> Env {
            let dir = std::env::temp_dir().join(format!("lf-collect-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("state.db");
            crate::store::Store::open(&path).unwrap();
            let spec = StoreSpec::Sqlite(path.clone());
            let documents = Documents::new(&dir).with_rows(Rows::Table(StoredFiles::open(&spec).unwrap()));
            Env { database: Database::open(&spec).unwrap(), documents, tenant: "local".into(), dir, sql: Sql::Sqlite(path), tables: Default::default(), runs: Default::default(), _turn: None }
        }

        #[cfg(feature = "postgres")]
        fn postgres() -> Env {
            let turn = POSTGRES_TURNS.lock().unwrap_or_else(|p| p.into_inner());
            let url = std::env::var("LF_TEST_POSTGRES_URL").unwrap_or_else(|_| panic!("set LF_TEST_POSTGRES_URL"));
            crate::pg_store::PgStore::migrate(&url).map_err(|e| e.to_string()).unwrap();
            let dir = std::env::temp_dir().join(format!("lf-collect-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).unwrap();
            let tenant = uuid::Uuid::new_v4().to_string();
            let spec = StoreSpec::Postgres { url: url.clone(), tenant: tenant.clone() };
            let documents = Documents::new(&dir).with_rows(Rows::Table(StoredFiles::open(&spec).unwrap()));
            Env { database: Database::open(&spec).unwrap(), documents, tenant, dir, sql: Sql::Postgres(url), tables: Default::default(), runs: Default::default(), _turn: Some(turn) }
        }

        fn exec(&self, sql: &str) {
            match &self.sql {
                Sql::Sqlite(path) => Connection::open(path).unwrap().execute_batch(sql).unwrap(),
                #[cfg(feature = "postgres")]
                Sql::Postgres(url) => {
                    let client = crate::pg_store::connect_client(url).map_err(|e| e.to_string()).unwrap();
                    crate::pg_store::block_on(client.batch_execute(sql)).unwrap();
                }
            }
        }

        fn is_postgres(&self) -> bool {
            !matches!(self.sql, Sql::Sqlite(_))
        }

        fn set_run(&self, id: &str, status: &str) {
            self.runs.lock().unwrap().push(id.to_string());
            match &self.sql {
                Sql::Sqlite(_) => self.exec(&format!("delete from run where id = {0}; insert into run (id, file, movement, status, started_at, input) values ({0}, 'f', 'm', {1}, '2000-01-01T00:00:00.000Z', '{{}}')", lit(id), lit(status))),
                #[cfg(feature = "postgres")]
                Sql::Postgres(_) => self.exec(&format!("delete from lf.trigger_run where id = {0}::uuid; insert into lf.trigger_run (id, team_id, trigger_id, trigger_type, status) values ({0}::uuid, {1}::uuid, 'm', 'manual', {2})", lit(id), lit(&self.tenant), lit(status))),
            }
        }

        fn drop_run(&self, id: &str) {
            match &self.sql {
                Sql::Sqlite(_) => self.exec(&format!("delete from run where id = {}", lit(id))),
                #[cfg(feature = "postgres")]
                Sql::Postgres(_) => self.exec(&format!("delete from lf.trigger_run where id = {}::uuid", lit(id))),
            }
        }

        /// A table no list in the code knows of, with one column holding text, or json where the database has it.
        fn add_table(&self, json: bool) -> String {
            let name = format!("lf_collect_{}", uuid::Uuid::new_v4().simple());
            let kind = if json && self.is_postgres() { "jsonb" } else { "text" };
            let schema = if self.is_postgres() { "public." } else { "" };
            self.exec(&format!("create table {schema}{name} (v {kind})"));
            self.tables.lock().unwrap().push(format!("{schema}{name}"));
            format!("{schema}{name}")
        }

        /// A table with one column of bytes.
        fn add_blob_table(&self) -> String {
            let name = format!("lf_collect_{}", uuid::Uuid::new_v4().simple());
            let (kind, schema) = if self.is_postgres() { ("bytea", "public.") } else { ("blob", "") };
            self.exec(&format!("create table {schema}{name} (v {kind})"));
            self.tables.lock().unwrap().push(format!("{schema}{name}"));
            format!("{schema}{name}")
        }

        fn mention_bytes(&self, table: &str, text: &str) {
            let value = if self.is_postgres() { format!("convert_to({}, 'UTF8')", lit(text)) } else { format!("cast({} as blob)", lit(text)) };
            self.exec(&format!("insert into {table} (v) values ({value})"));
        }

        fn mention(&self, table: &str, text: &str) {
            self.exec(&format!("insert into {table} (v) values ({})", lit(text)));
        }

        fn run_id(&self) -> String {
            uuid::Uuid::new_v4().to_string()
        }

        /// A file in the store folder with its row, `age_ms` old at `NOW`.
        fn stored(&self, name: &str, age_ms: i64, run: Option<&str>) -> StoredFile {
            let key = format!("movement-files/{}/{}/{name}", self.tenant, uuid::Uuid::new_v4());
            self.documents.write(&key, b"bytes").unwrap();
            let row = StoredFile { file_id: key, stored_at: NOW - age_ms, run: run.map(str::to_string), size: 5, from: None, kind: FileKind::Stored };
            self.database.table.record(&self.tenant, &row, u64::MAX).unwrap();
            row
        }

        fn copy_for_a_vendor(&self, age_ms: i64) -> StoredFile {
            let key = format!("exposed/{}", uuid::Uuid::new_v4());
            self.documents.write(&key, b"bytes").unwrap();
            let row = StoredFile { file_id: key, stored_at: NOW - age_ms, run: None, size: 5, from: None, kind: FileKind::VendorCopy };
            self.database.table.record(&self.tenant, &row, u64::MAX).unwrap();
            row
        }

        fn pending(&self, age_ms: i64) -> StoredFile {
            let row = StoredFile { file_id: format!("{PENDING_PREFIX}{}", uuid::Uuid::new_v4()), stored_at: NOW - age_ms, run: None, size: 7, from: None, kind: FileKind::Stored };
            self.database.table.record(&self.tenant, &row, u64::MAX).unwrap();
            row
        }

        fn exists(&self, row: &StoredFile) -> bool {
            self.dir.join("files").join(&row.file_id).exists()
        }

        fn rows(&self) -> Vec<Row> {
            self.database.snapshot().unwrap().rows_before(&self.tenant, i64::MAX).unwrap()
        }

        fn has_row(&self, row: &StoredFile) -> bool {
            self.rows().iter().any(|r| r.file.file_id == row.file_id)
        }

        fn mark_of(&self, row: &StoredFile) -> Option<i64> {
            self.rows().into_iter().find(|r| r.file.file_id == row.file_id).and_then(|r| r.condemned_at)
        }

        fn set_mark(&self, row: &StoredFile, at: i64) {
            self.database.table.condemn(&self.tenant, &[row.file_id.clone()], at).unwrap();
        }

        fn collect_at(&self, now_ms: i64, dry_run: bool) -> (Collected, String) {
            collect_in(self, &self.documents, now_ms, dry_run)
        }

        /// A collection that condemns, then one an hour and a minute later that deletes: the second one's count.
        fn collect(&self) -> Collected {
            self.collect_at(NOW, false);
            self.collect_at(NOW + HOUR + MINUTE, false).0
        }
    }

    impl Drop for Env {
        fn drop(&mut self) {
            #[cfg(feature = "postgres")]
            if let Sql::Postgres(_) = &self.sql {
                for table in self.tables.lock().unwrap().iter() {
                    self.exec(&format!("drop table if exists {table}"));
                }
                for run in self.runs.lock().unwrap().iter() {
                    self.drop_run(run);
                }
                self.exec(&format!("delete from lf.stored_file where team_id = {}::uuid; delete from lf.work where team_id = {}::uuid", lit(&self.tenant), lit(&self.tenant)));
            }
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// Each case runs against SQLite always and against Postgres when `LF_TEST_POSTGRES_URL` names a throwaway one.
    macro_rules! both {
        ($name:ident, $body:expr) => {
            mod $name {
                use super::*;
                #[test]
                fn in_sqlite() {
                    let body: fn(&Env) = $body;
                    body(&Env::sqlite());
                }
                #[cfg(feature = "postgres")]
                #[test]
                #[ignore = "needs a Postgres database: set LF_TEST_POSTGRES_URL"]
                fn in_postgres() {
                    let body: fn(&Env) = $body;
                    body(&Env::postgres());
                }
            }
        };
    }


    fn collect_in(env: &Env, documents: &Documents, now_ms: i64, dry_run: bool) -> (Collected, String) {
        let mut out = Vec::new();
        let collecting = Collecting { database: &env.database, documents, tenant: &env.tenant, now_ms, dry_run, speak_only_of_work: false, segment_limit: DEFAULT_SEGMENT_LIMIT, call_limit: DEFAULT_CALL_LIMIT };
        let done = collect(&collecting, &mut out).unwrap();
        (done, String::from_utf8(out).unwrap())
    }

    fn folder_of(file: &StoredFile) -> String {
        file.file_id.split('/').nth(2).unwrap().to_string()
    }

    fn finished_run(env: &Env) -> String {
        let run = env.run_id();
        env.set_run(&run, "completed");
        run
    }

    fn goes(env: &Env, file: &StoredFile) -> bool {
        !env.exists(file) && !env.has_row(file)
    }

    fn stays(env: &Env, file: &StoredFile) -> bool {
        env.exists(file) && env.has_row(file)
    }

    // ── The age and the run ──

    both!(a_file_nothing_keeps_is_condemned_on_one_collection_and_deleted_on_a_later_one_an_hour_after, |env| {
        let file = env.stored("a.txt", 30 * HOUR, Some(&finished_run(env)));
        let (done, out) = env.collect_at(NOW, false);
        assert_eq!((done.deleted, done.condemned), (0, 1), "{out}");
        assert!(stays(env, &file));
        assert_eq!(env.mark_of(&file), Some(NOW));
        let (done, out) = env.collect_at(NOW + HOUR, false);
        assert_eq!(done.deleted, 1, "{out}");
        assert!(goes(env, &file));
    });

    both!(a_file_condemned_less_than_an_hour_ago_is_not_deleted, |env| {
        let file = env.stored("a.txt", 30 * HOUR, Some(&finished_run(env)));
        env.collect_at(NOW, false);
        let (done, _) = env.collect_at(NOW + HOUR - MINUTE, false);
        assert_eq!((done.deleted, done.condemned), (0, 1));
        assert!(stays(env, &file));
        assert_eq!(env.mark_of(&file), Some(NOW), "the first finding stays the mark");
    });

    both!(a_file_mentioned_after_it_was_condemned_has_its_mark_cleared_and_is_not_deleted, |env| {
        let file = env.stored("a.txt", 30 * HOUR, Some(&finished_run(env)));
        env.collect_at(NOW, false);
        assert!(env.mark_of(&file).is_some());
        let table = env.add_table(false);
        env.mention(&table, &file.file_id);
        let (done, _) = env.collect_at(NOW + 2 * HOUR, false);
        assert_eq!(done.deleted, 0);
        assert!(stays(env, &file));
        assert_eq!(env.mark_of(&file), None);
        // It is condemned afresh, and an hour of its own has to pass.
        env.exec(&format!("delete from {table}"));
        env.collect_at(NOW + 3 * HOUR, false);
        assert_eq!(env.mark_of(&file), Some(NOW + 3 * HOUR));
        assert_eq!(env.collect_at(NOW + 3 * HOUR + HOUR / 2, false).0.deleted, 0);
    });

    both!(a_file_condemned_and_still_unmentioned_an_hour_later_is_deleted_though_its_mark_is_old, |env| {
        let file = env.stored("a.txt", 30 * HOUR, None);
        env.set_mark(&file, NOW - 40 * HOUR);
        assert_eq!(env.collect_at(NOW, false).0.deleted, 1);
        assert!(goes(env, &file));
    });

    both!(a_file_younger_than_a_day_is_kept_whatever_else_is_true, |env| {
        let file = env.stored("young.txt", 20 * HOUR, Some(&finished_run(env)));
        let no_run = env.stored("young2.txt", 2 * HOUR, None);
        env.collect_at(NOW, false);
        assert_eq!(env.collect_at(NOW + HOUR, false).0.deleted, 0);
        assert!(stays(env, &file) && stays(env, &no_run));
        assert_eq!((env.mark_of(&file), env.mark_of(&no_run)), (None, None));
    });

    both!(each_status_of_a_run_decides_whether_its_files_are_kept, |env| {
        let mut kept = Vec::new();
        let mut collected = Vec::new();
        for (status, is_over) in [("running", false), ("parked", false), ("completed", true), ("success", true), ("failed", true), ("a status nobody knows", false)] {
            let run = env.run_id();
            env.set_run(&run, status);
            let file = env.stored("a.txt", 50 * HOUR, Some(&run));
            if is_over { collected.push((status, file)) } else { kept.push((status, file)) }
        }
        env.collect_at(NOW, false);
        env.collect_at(NOW + HOUR + MINUTE, false);
        for (status, file) in &kept {
            assert!(stays(env, file) && env.mark_of(file).is_none(), "{status}");
        }
        for (status, file) in &collected {
            assert!(goes(env, file), "{status}");
        }
    });

    both!(a_run_id_that_is_not_well_formed_keeps_the_file_and_one_that_is_but_has_no_run_does_not, |env| {
        let malformed = env.stored("a.txt", 50 * HOUR, Some("run-1"));
        let empty = env.stored("b.txt", 50 * HOUR, Some(""));
        let missing = env.stored("c.txt", 50 * HOUR, Some(&env.run_id()));
        env.collect_at(NOW, false);
        env.collect_at(NOW + HOUR + MINUTE, false);
        assert!(stays(env, &malformed) && stays(env, &empty));
        assert!(goes(env, &missing));
    });

    both!(a_file_stored_during_a_read_walk_is_collected_like_one_of_a_run_whose_record_is_gone, |env| {
        let walked = env.stored("a.txt", 50 * HOUR, Some(&format!("read:{}", env.run_id())));
        let mentioned = env.stored("b.txt", 50 * HOUR, Some(&format!("read:{}", env.run_id())));
        let not_a_walk = env.stored("c.txt", 50 * HOUR, Some(&format!("read:{}-x", env.run_id())));
        let table = env.add_table(false);
        env.mention(&table, &mentioned.file_id);
        env.collect_at(NOW, false);
        env.collect_at(NOW + HOUR + MINUTE, false);
        assert!(goes(env, &walked));
        assert!(stays(env, &mentioned) && stays(env, &not_a_walk));
    });

    // ── What is a mention ──

    both!(a_mention_in_a_plain_column_in_a_table_added_by_the_test_and_in_json_keeps_the_file, |env| {
        let run = finished_run(env);
        let plain = env.stored("a.txt", 30 * HOUR, Some(&run));
        let json = env.stored("say \"hi\".txt", 30 * HOUR, Some(&run));
        let nothing = env.stored("c.txt", 30 * HOUR, Some(&run));
        let table = env.add_table(false);
        env.mention(&table, &format!("copied: {}", plain.file_id));
        let json_table = env.add_table(true);
        let value = |file: &StoredFile| Js::Obj(obj! { "run" => Js::Obj(obj! { "file" => Js::Obj(obj! { "source" => Js::Obj(obj! { "objectUri" => Js::str(format!("lf-files:{}", file.file_id)) }) }) }) }).to_json();
        env.mention(&json_table, &value(&json));
        assert!(value(&json).contains("\\\""), "the quote is written escaped in the json");
        assert_eq!(env.collect().deleted, 1);
        assert!(stays(env, &plain) && stays(env, &json) && goes(env, &nothing));
    });

    both!(a_mention_in_a_binary_column_keeps_the_file, |env| {
        let file = env.stored("a.txt", 30 * HOUR, Some(&finished_run(env)));
        let table = env.add_blob_table();
        env.mention_bytes(&table, &format!("{{\"u\":\"{}\"}}", file.file_id));
        assert_eq!(env.collect().deleted, 0);
        assert!(stays(env, &file));
    });

    both!(a_mention_followed_by_an_extension_keeps_the_file, |env| {
        let file = env.stored("a.txt", 30 * HOUR, Some(&finished_run(env)));
        let table = env.add_table(false);
        env.mention(&table, &format!("https://example.com/download/{}.pdf?x=1", folder_of(&file)));
        assert_eq!(env.collect().deleted, 0);
        assert!(stays(env, &file));
    });

    both!(a_mention_of_the_folders_uuid_alone_keeps_a_file_in_the_hosts_own_store, |env| {
        let file = env.stored("a.txt", 30 * HOUR, None);
        let table = env.add_table(false);
        env.mention(&table, &format!("x{}y", folder_of(&file)));
        assert_eq!(env.collect().deleted, 0);
        assert!(stays(env, &file));
    });

    #[cfg(feature = "postgres")]
    #[test]
    #[ignore = "needs a Postgres database: set LF_TEST_POSTGRES_URL"]
    fn a_mention_in_a_table_of_another_schema_keeps_the_file_in_postgres() {
        let env = Env::postgres();
        let file = env.stored("a.txt", 30 * HOUR, Some(&finished_run(&env)));
        let schema = format!("lf_collect_{}", uuid::Uuid::new_v4().simple());
        env.exec(&format!("create schema {schema}; create table {schema}.t (v text)"));
        env.mention(&format!("{schema}.t"), &file.file_id);
        assert_eq!(env.collect().deleted, 0);
        assert!(stays(&env, &file));
        env.exec(&format!("drop schema {schema} cascade"));
    }

    /// A login role of its own in the test's database, standing for the role a host connects as: it is no owner of
    /// the tables the test makes and can read the tables of the host's own schema.
    #[cfg(feature = "postgres")]
    struct HostRole<'a> {
        env: &'a Env,
        name: String,
        database: Database,
    }

    #[cfg(feature = "postgres")]
    impl<'a> HostRole<'a> {
        fn new(env: &'a Env) -> HostRole<'a> {
            let name = format!("lf_c15a_{}", uuid::Uuid::new_v4().simple());
            let Sql::Postgres(url) = &env.sql else { panic!("a Postgres test") };
            env.exec(&format!(
                "create role {name} login password 'role'; grant usage on schema lf to {name}; grant select, insert, update, delete on all tables in schema lf to {name}; grant usage on schema public to {name}"
            ));
            let (scheme, rest) = url.split_once("://").unwrap();
            let (_, address) = rest.split_once('@').unwrap();
            let role_url = format!("{scheme}://{name}:role@{address}");
            let spec = StoreSpec::Postgres { url: role_url, tenant: env.tenant.clone() };
            HostRole { env, database: Database::open(&spec).unwrap(), name }
        }

        fn collect_at(&self, now_ms: i64) -> Result<Collected, String> {
            let collecting = Collecting { database: &self.database, documents: &self.env.documents, tenant: &self.env.tenant, now_ms, dry_run: false, speak_only_of_work: false, segment_limit: DEFAULT_SEGMENT_LIMIT, call_limit: DEFAULT_CALL_LIMIT };
            collect(&collecting, &mut Vec::new())
        }

        /// A collection that condemns, then one an hour and a minute later that deletes.
        fn collect_twice(&self) -> Result<Collected, String> {
            self.collect_at(NOW)?;
            self.collect_at(NOW + HOUR + MINUTE)
        }
    }

    #[cfg(feature = "postgres")]
    impl Drop for HostRole<'_> {
        fn drop(&mut self) {
            self.env.exec(&format!("drop owned by {0}; drop role {0}", self.name));
        }
    }

    #[cfg(feature = "postgres")]
    #[test]
    #[ignore = "needs a Postgres database: set LF_TEST_POSTGRES_URL"]
    fn a_table_whose_row_security_hides_rows_from_the_hosts_role_fails_the_scan_by_name_and_keeps_the_file_in_postgres() {
        let env = Env::postgres();
        let role = HostRole::new(&env);
        let file = env.stored("a.txt", 30 * HOUR, Some(&finished_run(&env)));
        let table = env.add_table(false);
        env.mention(&table, &file.file_id);
        env.exec(&format!("grant select on {table} to {0}; alter table {table} enable row level security; create policy hides on {table} for select to {0} using (false)", role.name));
        let failed = role.collect_twice().unwrap_err();
        assert!(failed.contains(table.trim_start_matches("public.")) && failed.contains("row level security hides rows") && failed.contains("no collection will delete anything"), "{failed}");
        assert!(stays(&env, &file));
    }

    #[cfg(feature = "postgres")]
    #[test]
    #[ignore = "needs a Postgres database: set LF_TEST_POSTGRES_URL"]
    fn a_table_the_hosts_role_owns_with_row_security_on_but_not_forced_is_read_in_full_in_postgres() {
        let env = Env::postgres();
        let role = HostRole::new(&env);
        let file = env.stored("a.txt", 30 * HOUR, Some(&finished_run(&env)));
        let table = env.add_table(false);
        env.mention(&table, &file.file_id);
        env.exec(&format!("alter table {table} owner to {0}; alter table {table} enable row level security; create policy hides on {table} for select using (false)", role.name));
        assert_eq!(role.collect_twice().unwrap().deleted, 0, "a mention the owner reads keeps the file");
        assert!(stays(&env, &file));
    }

    #[cfg(feature = "postgres")]
    #[test]
    #[ignore = "needs a Postgres database: set LF_TEST_POSTGRES_URL"]
    fn a_table_a_column_or_a_schema_the_hosts_role_cannot_read_fails_the_scan_by_name_in_postgres() {
        let env = Env::postgres();
        let role = HostRole::new(&env);
        let file = env.stored("a.txt", 30 * HOUR, Some(&finished_run(&env)));
        let schema = format!("lf_collect_{}", uuid::Uuid::new_v4().simple());
        env.exec(&format!("create schema {schema}; grant usage on schema {schema} to {0}", role.name));
        let fails = |what: &str, setup: &str, named: &str| {
            env.exec(setup);
            let failed = role.collect_twice().unwrap_err();
            assert!(failed.contains(named) && failed.contains("no collection will delete anything"), "{what}: {failed}");
            assert!(stays(&env, &file), "{what}");
            env.exec(&format!("drop schema if exists {schema} cascade"));
            env.exec(&format!("create schema {schema}; grant usage on schema {schema} to {0}", role.name));
        };
        fails("no select on the table", &format!("create table {schema}.t (v text); insert into {schema}.t values ({})", lit(&file.file_id)), "\"t\"");
        fails("no select on one column", &format!("create table {schema}.c (a text, v text); grant select (a) on {schema}.c to {0}", role.name), "\"c\"");
        env.exec(&format!("revoke usage on schema {schema} from {0}", role.name));
        env.exec(&format!("create table {schema}.u (v text)"));
        let failed = role.collect_twice().unwrap_err();
        assert!(failed.contains("\"u\"") && failed.contains("no collection will delete anything"), "no usage on the schema: {failed}");
        assert!(stays(&env, &file));
        env.exec(&format!("drop schema {schema} cascade"));
    }

    /// A file a collection would delete, with the folder (a number of levels up from the file) swapped for a link
    /// to a folder beside the store that holds a file of its own: the collection deletes nothing and keeps the row.
    #[cfg(unix)]
    fn a_link_in_the_path_is_never_followed(levels_up: usize, what: &str) {
        let env = Env::sqlite();
        let file = env.stored("a.txt", 30 * HOUR, Some(&finished_run(&env)));
        let path = env.dir.join("files").join(&file.file_id);
        let swapped = path.ancestors().nth(levels_up).unwrap().to_path_buf();
        let outside = env.dir.join("outside");
        let elsewhere = if levels_up == 0 { outside.join("a.txt") } else { outside.clone() };
        std::fs::create_dir_all(&outside).unwrap();
        if levels_up == 0 {
            std::fs::rename(&path, &elsewhere).unwrap();
        } else {
            std::fs::rename(&swapped, &outside).unwrap();
        }
        std::os::unix::fs::symlink(&elsewhere, &swapped).unwrap();
        let survivor = if levels_up == 0 { elsewhere.clone() } else { outside.join(path.strip_prefix(&swapped).unwrap()) };
        env.collect_at(NOW, false);
        let (done, said) = env.collect_at(NOW + HOUR + MINUTE, false);
        assert!(survivor.exists(), "{what}: the file the link leads to was deleted");
        assert_eq!((done.deleted, done.failed), (0, 1), "{what}: {said}");
        assert!(env.has_row(&file), "{what}: the row is kept");
        assert!(said.contains("link"), "{what}: {said}");
    }

    #[cfg(unix)]
    #[test]
    fn a_delete_never_follows_a_link_in_the_files_folders() {
        a_link_in_the_path_is_never_followed(1, "the uuid folder is a link");
        a_link_in_the_path_is_never_followed(2, "the tenant folder is a link");
        a_link_in_the_path_is_never_followed(0, "the file is a link");
    }

    #[cfg(feature = "postgres")]
    #[test]
    #[ignore = "needs a Postgres database: set LF_TEST_POSTGRES_URL"]
    fn a_mention_in_a_materialized_view_or_a_partition_keeps_the_file_in_postgres() {
        let env = Env::postgres();
        let run = finished_run(&env);
        let schema = format!("lf_collect_{}", uuid::Uuid::new_v4().simple());
        env.exec(&format!("create schema {schema}"));
        let in_view = env.stored("a.txt", 30 * HOUR, Some(&run));
        env.exec(&format!("create materialized view {schema}.mv as select {}::text as t", lit(&in_view.file_id)));
        let in_partition = env.stored("b.txt", 30 * HOUR, Some(&run));
        env.exec(&format!("create table {schema}.p (v text) partition by list (v); create table {schema}.p1 partition of {schema}.p for values in ({0}, 'other'); insert into {schema}.p values ({0})", lit(&in_partition.file_id)));
        let unmentioned = env.stored("c.txt", 30 * HOUR, Some(&run));
        let done = env.collect();
        assert_eq!(done.deleted, 1, "only the file nothing mentions goes");
        assert!(stays(&env, &in_view) && stays(&env, &in_partition) && goes(&env, &unmentioned));
        env.exec(&format!("drop schema {schema} cascade"));
    }

    #[cfg(feature = "postgres")]
    #[test]
    #[ignore = "needs a Postgres database: set LF_TEST_POSTGRES_URL"]
    fn a_materialized_view_never_populated_stops_the_scan_by_name_and_deletes_nothing() {
        let env = Env::postgres();
        let run = finished_run(&env);
        let schema = format!("lf_collect_{}", uuid::Uuid::new_v4().simple());
        env.exec(&format!("create schema {schema}"));
        let unmarked = env.stored("a.txt", 30 * HOUR, Some(&run));
        let marked = env.stored("b.txt", 30 * HOUR, Some(&run));
        env.set_mark(&marked, NOW - 2 * HOUR);
        env.exec(&format!("create materialized view {schema}.never_filled as select 'x'::text as t with no data"));
        let collecting = Collecting { database: &env.database, documents: &env.documents, tenant: &env.tenant, now_ms: NOW, dry_run: false, speak_only_of_work: false, segment_limit: DEFAULT_SEGMENT_LIMIT, call_limit: DEFAULT_CALL_LIMIT };
        let failed = collect(&collecting, &mut Vec::new()).unwrap_err();
        assert!(failed.contains("never_filled"), "the scan names the view: {failed}");
        assert!(stays(&env, &unmarked) && stays(&env, &marked));
        assert_eq!((env.mark_of(&unmarked), env.mark_of(&marked)), (None, Some(NOW - 2 * HOUR)), "no mark set, none cleared");
        env.exec(&format!("drop schema {schema} cascade"));
    }

    #[test]
    fn a_table_named_like_the_sqlite_prefix_but_not_it_is_searched() {
        let env = Env::sqlite();
        let file = env.stored("a.txt", 30 * HOUR, Some(&finished_run(&env)));
        env.exec("create table sqliteXyz (v text)");
        env.mention("sqliteXyz", &file.file_id);
        assert_eq!(env.collect().deleted, 0);
        assert!(stays(&env, &file));
    }

    #[test]
    fn a_scan_that_fails_partway_sets_no_mark_clears_none_and_deletes_nothing() {
        let env = Env::sqlite();
        let run = finished_run(&env);
        let unmarked = env.stored("a.txt", 30 * HOUR, Some(&run));
        let marked = env.stored("b.txt", 30 * HOUR, Some(&run));
        env.set_mark(&marked, NOW - 2 * HOUR);
        let kept = env.stored("c.txt", 30 * HOUR, Some(&run));
        env.set_mark(&kept, NOW - 2 * HOUR);
        env.exec("create table aa_mentions_c (v text); create table zz_broken (a text); insert into zz_broken values ('x'); alter table zz_broken add column b generated always as (abs(-9223372036854775808)) virtual");
        env.mention("aa_mentions_c", &kept.file_id);
        let mut out = Vec::new();
        let collecting = Collecting { database: &env.database, documents: &env.documents, tenant: &env.tenant, now_ms: NOW, dry_run: false, speak_only_of_work: false, segment_limit: DEFAULT_SEGMENT_LIMIT, call_limit: DEFAULT_CALL_LIMIT };
        assert!(collect(&collecting, &mut out).is_err());
        assert!(stays(&env, &unmarked) && stays(&env, &marked) && stays(&env, &kept));
        assert_eq!((env.mark_of(&unmarked), env.mark_of(&marked), env.mark_of(&kept)), (None, Some(NOW - 2 * HOUR), Some(NOW - 2 * HOUR)));
    }

    fn collect_with_segment_limit(env: &Env, now_ms: i64, segment_limit: Duration) -> Collected {
        let collecting = Collecting { database: &env.database, documents: &env.documents, tenant: &env.tenant, now_ms, dry_run: false, speak_only_of_work: false, segment_limit, call_limit: DEFAULT_CALL_LIMIT };
        collect(&collecting, &mut Vec::new()).unwrap()
    }

    both!(the_wait_between_marking_and_deleting_is_the_larger_of_an_hour_and_twice_the_segment_limit_plus_the_call_time_limit, |env| {
        let two_hours = Duration::from_secs(2 * 60 * 60);
        let ninety_minutes = env.stored("a.txt", 30 * HOUR, None);
        let over_four_hours = env.stored("b.txt", 30 * HOUR, None);
        env.set_mark(&ninety_minutes, NOW - 90 * MINUTE);
        let under_the_call_limit_more = env.stored("e.txt", 30 * HOUR, None);
        env.set_mark(&over_four_hours, NOW - 4 * HOUR - 11 * MINUTE);
        env.set_mark(&under_the_call_limit_more, NOW - 4 * HOUR - 9 * MINUTE);
        let done = collect_with_segment_limit(env, NOW, two_hours);
        assert_eq!(done.deleted, 1);
        assert!(stays(env, &ninety_minutes), "a segment may run two hours, so a mark of ninety minutes is too young");
        assert!(stays(env, &under_the_call_limit_more), "a call in flight may run the call time limit (ten minutes) past the segment's, twice over the limit and that more");
        assert!(goes(env, &over_four_hours));

        let under_an_hour = env.stored("c.txt", 30 * HOUR, None);
        let over_an_hour = env.stored("d.txt", 30 * HOUR, None);
        env.set_mark(&under_an_hour, NOW - 59 * MINUTE);
        env.set_mark(&over_an_hour, NOW - 61 * MINUTE);
        collect_with_segment_limit(env, NOW, DEFAULT_SEGMENT_LIMIT);
        assert!(stays(env, &under_an_hour) && goes(env, &over_an_hour), "with the default limit of fifteen minutes the hour holds");
        assert!(goes(env, &ninety_minutes), "the same mark of ninety minutes is old enough under the default limit");
    });

    both!(a_mark_set_in_the_future_does_not_delete_the_file, |env| {
        let file = env.stored("a.txt", 30 * HOUR, Some(&finished_run(env)));
        env.set_mark(&file, NOW + 5 * HOUR);
        let (done, out) = env.collect_at(NOW, false);
        assert_eq!(done.deleted, 0, "{out}");
        assert!(stays(env, &file));
    });

    #[test]
    fn the_command_waits_by_the_projects_call_time_limit_not_the_default() {
        let root = std::env::temp_dir().join(format!("lf-collect-cmd-{}", uuid::Uuid::new_v4()));
        crate::init::run(&root, &mut Vec::new()).unwrap();
        let lf = root.join("lf.yaml");
        std::fs::write(&lf, format!("{}callTimeout: 7200\n", std::fs::read_to_string(&lf).unwrap())).unwrap();
        let project = crate::project::load_project(&root).unwrap();
        let spec = StoreSpec::of_command(None, &project, None, &[]).unwrap();
        let documents = Documents::new(&project.lf_dir).with_rows(Rows::Table(StoredFiles::open(&spec).unwrap()));
        let database = Database::open(&spec).unwrap();
        let stored = |name: &str| {
            let key = format!("movement-files/local/{}/{name}", uuid::Uuid::new_v4());
            documents.write(&key, b"bytes").unwrap();
            let row = StoredFile { file_id: key, stored_at: NOW - 30 * HOUR, run: None, size: 5, from: None, kind: FileKind::Stored };
            database.table.record("local", &row, u64::MAX).unwrap();
            row
        };
        let two_hours_old = stored("a.txt");
        let three_hours_old = stored("b.txt");
        database.table.condemn("local", &[two_hours_old.file_id.clone()], NOW - 2 * HOUR).unwrap();
        database.table.condemn("local", &[three_hours_old.file_id.clone()], NOW - 3 * HOUR).unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(command_at(&project, &spec, false, NOW, &mut Vec::new())).unwrap();
        let rows = database.snapshot().unwrap().rows_before("local", i64::MAX).unwrap();
        let has = |row: &StoredFile| rows.iter().any(|r| r.file.file_id == row.file_id);
        assert!(has(&two_hours_old), "a call may take two hours, so twice the segment limit and that is two and a half hours: a mark of two is too young");
        assert!(!has(&three_hours_old), "a mark of three hours is old enough");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_collection_beside_the_sweep_waits_by_the_call_time_limit_it_is_given() {
        let env = Env::sqlite();
        let young = env.stored("a.txt", 30 * HOUR, None);
        let old = env.stored("b.txt", 30 * HOUR, None);
        env.set_mark(&young, NOW - 2 * HOUR);
        env.set_mark(&old, NOW - 3 * HOUR);
        let spec = match &env.sql { Sql::Sqlite(path) => StoreSpec::Sqlite(path.clone()), #[cfg(feature = "postgres")] _ => unreachable!() };
        let documents = Arc::new(Documents::new(&env.dir).with_rows(Rows::Table(StoredFiles::open(&spec).unwrap())));
        beside_the_sweep(spec, documents, env.tenant.clone(), NOW, Duration::from_secs(2 * 60 * 60)).join().unwrap();
        assert!(stays(&env, &young), "the project's call time limit is two hours, so a mark of two is too young");
        assert!(goes(&env, &old));
    }

    #[test]
    fn a_collector_holding_the_lock_does_not_use_up_the_hours_claim_of_the_collection_beside_the_sweep() {
        let env = Env::sqlite();
        let file = env.stored("a.txt", 30 * HOUR, None);
        let spec = match &env.sql { Sql::Sqlite(path) => StoreSpec::Sqlite(path.clone()), #[cfg(feature = "postgres")] _ => unreachable!() };
        let documents = Arc::new(Documents::new(&env.dir).with_rows(Rows::Table(StoredFiles::open(&spec).unwrap())));
        let holding = env.database.hold().unwrap();
        beside_the_sweep(spec.clone(), documents.clone(), env.tenant.clone(), NOW, DEFAULT_CALL_LIMIT).join().unwrap();
        assert_eq!(env.mark_of(&file), None, "the lock was held, so nothing ran");
        drop(holding);
        beside_the_sweep(spec, documents, env.tenant.clone(), NOW + MINUTE, DEFAULT_CALL_LIMIT).join().unwrap();
        assert_eq!(env.mark_of(&file), Some(NOW + MINUTE), "the hour was not used up");
    }

    #[cfg(feature = "postgres")]
    #[test]
    #[ignore = "needs a Postgres database: set LF_TEST_POSTGRES_URL"]
    fn a_domain_over_bytea_is_read_raw_and_an_array_of_bytea_fails_the_scan_by_name_in_postgres() {
        struct Schema<'a>(&'a Env, String);
        impl Drop for Schema<'_> {
            fn drop(&mut self) {
                self.0.exec(&format!("drop schema if exists {} cascade", self.1));
            }
        }
        let env = Env::postgres();
        let file = env.stored("a.txt", 30 * HOUR, Some(&finished_run(&env)));
        let schema = Schema(&env, format!("lf_collect_{}", uuid::Uuid::new_v4().simple()));
        let name = &schema.1;
        env.exec(&format!("create schema {name}; create domain {name}.raw as bytea; create domain {name}.nested as {name}.raw; create table {name}.t (v {name}.nested)"));
        env.exec(&format!("insert into {name}.t values (convert_to({}, 'UTF8'))", lit(&file.file_id)));
        assert_eq!(env.collect().deleted, 0, "a mention in a domain over bytea keeps the file");
        assert!(stays(&env, &file));
        env.exec(&format!("create table {name}.u (w bytea[])"));
        let mut out = Vec::new();
        let collecting = Collecting { database: &env.database, documents: &env.documents, tenant: &env.tenant, now_ms: NOW + 3 * HOUR, dry_run: false, speak_only_of_work: false, segment_limit: DEFAULT_SEGMENT_LIMIT, call_limit: DEFAULT_CALL_LIMIT };
        let failed = collect(&collecting, &mut out).unwrap_err();
        assert!(failed.contains("\"w\"") && failed.contains(name.as_str()) && failed.contains("bytea[]"), "{failed}");
        assert!(stays(&env, &file));
    }

    #[cfg(feature = "postgres")]
    #[test]
    #[ignore = "needs a Postgres database: set LF_TEST_POSTGRES_URL"]
    fn a_composite_range_or_array_holding_bytea_fails_the_scan_by_name_and_a_composite_of_text_is_read_in_postgres() {
        struct Schema<'a>(&'a Env, String);
        impl Drop for Schema<'_> {
            fn drop(&mut self) {
                self.0.exec(&format!("drop schema if exists {} cascade", self.1));
            }
        }
        let env = Env::postgres();
        let file = env.stored("a.txt", 30 * HOUR, Some(&finished_run(&env)));
        let schema = Schema(&env, format!("lf_collect_{}", uuid::Uuid::new_v4().simple()));
        let name = &schema.1;
        env.exec(&format!("create schema {name}; create type {name}.words as (a text, b int); create table {name}.plain (v {name}.words)"));
        env.exec(&format!("insert into {name}.plain values (row({}, 1)::{name}.words)", lit(&file.file_id)));
        assert_eq!(env.collect().deleted, 0, "a mention inside a composite of text fields keeps the file");
        let fails = |table: &str, column_type: &str| {
            env.exec(&format!("create table {name}.{table} (c {column_type})"));
            let mut out = Vec::new();
            let collecting = Collecting { database: &env.database, documents: &env.documents, tenant: &env.tenant, now_ms: NOW + 3 * HOUR, dry_run: false, speak_only_of_work: false, segment_limit: DEFAULT_SEGMENT_LIMIT, call_limit: DEFAULT_CALL_LIMIT };
            let failed = collect(&collecting, &mut out).unwrap_err();
            assert!(failed.contains("\"c\"") && failed.contains(&format!("\"{table}\"")) && failed.contains("no collection will delete anything on this database until that column is changed or removed"), "{table}: {failed}");
            assert!(stays(&env, &file), "{table}");
            env.exec(&format!("drop table {name}.{table}"));
        };
        env.exec(&format!("create type {name}.blob as (raw bytea, note text); create type {name}.wrapped as (held {name}.blob); create type {name}.byte_range as range (subtype = bytea)"));
        fails("composite", &format!("{name}.blob"));
        fails("composite_in_composite", &format!("{name}.wrapped"));
        fails("array_of_composite", &format!("{name}.blob[]"));
        fails("range", &format!("{name}.byte_range"));
        fails("multirange", &format!("{name}.byte_multirange"));
    }

    // ── A module's ids ──

    fn module_row(env: &Env, id: &str) -> StoredFile {
        let row = StoredFile { file_id: id.into(), stored_at: NOW - 30 * HOUR, run: None, size: 3, from: None, kind: FileKind::Stored };
        env.database.table.record(&env.tenant, &row, u64::MAX).unwrap();
        row
    }

    fn twice_through(env: &Env, documents: &Documents) -> (Collected, String) {
        collect_in(env, documents, NOW, false);
        collect_in(env, documents, NOW + HOUR + MINUTE, false)
    }

    #[test]
    fn the_search_terms_of_a_file_by_where_it_is_kept() {
        let uuid = "6c66206c-6f63-4061-8c00-000000000001";
        assert_eq!(terms_of(&format!("movement-files/local/{uuid}/a b.pdf")), [uuid]);
        assert_eq!(terms_of("fake://object-0000000001"), ["fake://object-0000000001", "object-0000000001"]);
        assert_eq!(terms_of("fake://object-0000000001\"q"), ["fake://object-0000000001\"q", "object-0000000001", "fake://object-0000000001\\\"q"]);
        assert!(terms_of("fake://1").is_empty() && terms_of("").is_empty() && terms_of("short-id").is_empty());
        assert!(terms_of("a/b/c/d/e/f/g/h/i/j/k/l/m/n/o/p/q/r/s").is_empty(), "long but no run of 16");
        assert!(terms_of(&format!("movement-files/local/not-a-uuid/a")).is_empty());
    }

    both!(a_module_chosen_id_is_kept_while_any_spelling_of_it_is_mentioned, |env| {
        let id = "fake://bucket/object-0000000001";
        let quoted = "fake://bucket/\"object-0000000002\"";
        let slashes = "fake://bucket/object-0000000003";
        let unmentioned = "fake://bucket/object-0000000004";
        let rows: Vec<StoredFile> = [id, quoted, slashes, unmentioned].into_iter().map(|id| module_row(env, id)).collect();
        let table = env.add_table(false);
        env.mention(&table, &format!("{{\"objectUri\":\"{id}\"}}"));
        env.mention(&table, &format!("{{\"objectUri\":{}}}", Js::str(quoted).to_json()));
        env.mention(&table, "{\"objectUri\":\"fake:\\/\\/bucket\\/object-0000000003\"}");
        let (module, log) = fake_module(&["files.put", "files.delete"], "ok");
        let documents = Documents::with_module(&env.dir, Some(module));
        let (done, out) = twice_through(env, &documents);
        assert_eq!(done.deleted, 1, "{out}");
        assert!(env.has_row(&rows[0]) && env.has_row(&rows[1]) && env.has_row(&rows[2]) && !env.has_row(&rows[3]));
        assert!(log.lock().unwrap().iter().filter(|l| l.starts_with("files.delete")).eq([&format!("files.delete {unmentioned} {}", env.tenant)]));
    });

    both!(a_module_chosen_id_with_no_run_of_sixteen_plain_characters_is_never_collected, |env| {
        let rows: Vec<StoredFile> = ["fake://1", "a/b/c/d/e/f/g/h/i/j/k/l/m/n", "ünïcödé-ünïcödé-ünïcödé"].into_iter().map(|id| module_row(env, id)).collect();
        let (module, log) = fake_module(&["files.put", "files.delete"], "ok");
        let documents = Documents::with_module(&env.dir, Some(module));
        let (_, out) = collect_in(env, &documents, NOW + 500 * HOUR, true);
        assert_eq!(out.matches("would keep").count(), 3, "{out}");
        assert!(out.contains("holds no run of 16 characters"), "{out}");
        collect_in(env, &documents, NOW + 500 * HOUR, false);
        let (done, out) = collect_in(env, &documents, NOW + 600 * HOUR, false);
        assert_eq!((done.deleted, done.kept), (0, 3), "{out}");
        assert!(rows.iter().all(|row| env.has_row(row)) && env.rows().iter().all(|r| r.condemned_at.is_none()));
        assert!(log.lock().unwrap().iter().all(|l| !l.starts_with("files.delete")));
    });

    // ── The finder ──

    #[test]
    fn the_finder_finds_a_term_anywhere_in_a_value_and_stops_when_every_candidate_is_found() {
        let a = "0123456789abcdef0123".to_string();
        let b = "fedcba9876543210ffff".to_string();
        let mut finder = Finder::new(&[vec![a.clone()], vec![b.clone(), "other-term-of-b-xx".into()], vec![]]);
        for value in ["", "short", "xxxxxxxxxxxxxxxx0123456789abcdef012", &format!("..{a}"), &format!("{a}{a}")] {
            finder.look(value.as_bytes());
        }
        assert!(!finder.is_done());
        finder.look(format!("[other-term-of-b-xx]").as_bytes());
        assert!(finder.is_done());
        assert_eq!(finder.into_mentioned(), [true, true, false]);
    }

    // ── Rows with no run test, pending rows, copies ──

    both!(a_file_with_no_row_is_never_touched, |env| {
        let loose = env.dir.join("files/movement-files").join(&env.tenant).join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&loose).unwrap();
        std::fs::write(loose.join("old.txt"), b"nobody's row").unwrap();
        let elsewhere = env.dir.join("files/other.txt");
        std::fs::write(&elsewhere, b"x").unwrap();
        let (done, _) = env.collect_at(NOW + 500 * HOUR, false);
        assert_eq!(done, Collected::default());
        assert!(loose.join("old.txt").exists() && elsewhere.exists());
    });

    both!(a_vendor_copy_goes_a_day_after_it_was_made_though_mentioned_and_a_pending_row_too_with_no_mark, |env| {
        let table = env.add_table(false);
        let young_copy = env.copy_for_a_vendor(2 * HOUR);
        let copy = env.copy_for_a_vendor(25 * HOUR);
        env.mention(&table, &copy.file_id);
        let young_pending = env.pending(2 * HOUR);
        let pending = env.pending(25 * HOUR);
        let done = env.collect_at(NOW, false).0;
        assert_eq!((done.deleted, done.condemned), (2, 0));
        assert!(env.exists(&young_copy) && env.has_row(&young_copy) && env.has_row(&young_pending));
        assert!(!env.exists(&copy) && !env.has_row(&copy) && !env.has_row(&pending));
    });

    // ── The collector's own rules ──

    both!(two_collectors_at_once_are_one_after_the_other, |env| {
        let first = env.database.hold().unwrap();
        let second = env.database.hold().err().expect("a second collector is refused");
        assert!(second.contains("another collector"), "{second}");
        drop(first);
        let released = env.database.hold().is_ok();
        assert!(released, "the lock was not released when its holder dropped it");
    });

    /// A child process started while the lock is held (another test's module process, here) keeps the lock
    /// file's open description until it runs its program, and a lock lives as long as its description does.
    #[test]
    fn a_lock_is_let_go_when_its_holder_drops_it_though_another_process_still_has_the_file_open() {
        let env = Env::sqlite();
        let first = env.database.hold().unwrap();
        let Holding::File(file) = &first else { panic!("a SQLite collector holds a file") };
        let inherited = file.try_clone().unwrap();
        drop(first);
        assert!(env.database.hold().is_ok(), "the lock outlived its holder");
        drop(inherited);
    }

    both!(a_dry_run_takes_no_lock_and_writes_nothing_while_a_collection_holds_the_lock, |env| {
        let ready = env.stored("a.txt", 30 * HOUR, Some(&finished_run(env)));
        let marked = env.stored("b.txt", 30 * HOUR, None);
        let released = env.stored("c.txt", 30 * HOUR, None);
        env.set_mark(&marked, NOW - 2 * HOUR);
        env.set_mark(&released, NOW - 2 * HOUR);
        let table = env.add_table(false);
        env.mention(&table, &released.file_id);
        let before = env.rows();
        let _collecting = env.database.hold().unwrap();
        let (done, out) = env.collect_at(NOW, true);
        assert_eq!((done.deleted, done.condemned), (1, 1), "{out}");
        assert!(out.contains(&format!("would delete {}", marked.file_id)) && out.contains(&format!("would be condemned {}", ready.file_id)), "{out}");
        assert_eq!(env.rows(), before, "no mark set or cleared, no row removed");
        assert!(env.exists(&ready) && env.exists(&marked) && env.exists(&released));
    });

    both!(a_dry_run_lists_a_condemned_file_with_the_time_it_can_be_deleted_after, |env| {
        let file = env.stored("a.txt", 30 * HOUR, None);
        env.set_mark(&file, NOW - 20 * MINUTE);
        let (done, out) = env.collect_at(NOW, true);
        assert_eq!((done.deleted, done.condemned), (0, 1), "{out}");
        assert!(out.contains(&format!("condemned {}", file.file_id)) && out.contains(&format!("deletable after {}", NOW + 40 * MINUTE)) && out.contains("in 40 minute(s)"), "{out}");
    });

    both!(a_store_failure_keeps_the_row_and_its_mark_and_the_next_file_goes_on, |env| {
        let blocked = env.stored("a.txt", 30 * HOUR, None);
        // A directory where the file should be: removing it fails.
        let path = env.dir.join("files").join(&blocked.file_id);
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir_all(path.join("inside")).unwrap();
        let other = env.stored("b.txt", 29 * HOUR, None);
        env.collect_at(NOW, false);
        let (done, out) = env.collect_at(NOW + HOUR + MINUTE, false);
        assert_eq!((done.failed, done.deleted), (1, 1), "{out}");
        assert!(env.has_row(&blocked) && env.mark_of(&blocked) == Some(NOW), "the row and its mark stay while the file could not be deleted");
        assert!(!env.has_row(&other));
        assert!(out.contains("its row is kept") && out.contains("1 failed"), "{out}");
    });

    both!(the_tenants_total_frees_when_a_collection_deletes_and_it_can_store_again, |env| {
        let documents = Documents::new(&env.dir).with_tenant_limit(10).with_rows(Rows::Table(StoredFiles::open(&match &env.sql {
            Sql::Sqlite(path) => StoreSpec::Sqlite(path.clone()),
            #[cfg(feature = "postgres")]
            Sql::Postgres(url) => StoreSpec::Postgres { url: url.clone(), tenant: env.tenant.clone() },
        }).unwrap()));
        documents.put(&env.tenant, b"123456", "a.txt", "text/plain").unwrap();
        assert!(documents.put(&env.tenant, b"123456", "b.txt", "text/plain").is_err(), "the tenant is at its total");
        let now = crate::limiter::now_ms() + 30 * HOUR;
        collect_in(env, &documents, now, false);
        assert_eq!(collect_in(env, &documents, now + HOUR + MINUTE, false).0.deleted, 1);
        documents.put(&env.tenant, b"123456", "b.txt", "text/plain").unwrap();
    });

    both!(only_plain_files_a_day_old_in_the_writing_folder_are_partial_writes, |env| {
        let writing = env.dir.join("files/.writing");
        std::fs::create_dir_all(&writing).unwrap();
        let partial = writing.join(uuid::Uuid::new_v4().to_string());
        let folder_in_it = writing.join("a-folder");
        std::fs::create_dir_all(&folder_in_it).unwrap();
        let inside_the_folder = folder_in_it.join(uuid::Uuid::new_v4().to_string());
        #[cfg(unix)]
        let link = {
            let link = writing.join(uuid::Uuid::new_v4().to_string());
            std::fs::write(env.dir.join("link-target"), b"x").unwrap();
            std::os::unix::fs::symlink(env.dir.join("link-target"), &link).unwrap();
            link
        };
        // What an earlier build of this branch wrote beside the stored files is not looked at.
        let tenant_folder = env.dir.join("files/movement-files").join(&env.tenant).join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&tenant_folder).unwrap();
        let old_style = tenant_folder.join(format!(".partial-{}", uuid::Uuid::new_v4()));
        for path in [&partial, &inside_the_folder, &old_style] {
            std::fs::write(path, b"x").unwrap();
        }
        let real_now = crate::limiter::now_ms();
        let (done, _) = env.collect_at(real_now, false);
        assert_eq!(done.partial_writes, 0, "not yet a day old");
        let (done, out) = env.collect_at(real_now + 25 * HOUR, false);
        assert_eq!(done.partial_writes, 1, "{out}");
        assert!(!partial.exists() && inside_the_folder.exists() && old_style.exists());
        #[cfg(unix)]
        assert!(std::fs::symlink_metadata(&link).is_ok() && env.dir.join("link-target").exists());
    });

    both!(a_stored_file_a_user_named_like_a_partial_write_follows_the_ordinary_rules_and_is_never_swept_as_one, |env| {
        let run = finished_run(env);
        std::fs::create_dir_all(env.dir.join("files/.writing")).unwrap();
        let name = format!(".partial-{}", uuid::Uuid::new_v4());
        let mentioned = env.stored(&name, 25 * HOUR, Some(&run));
        let unmentioned = env.stored(&name, 25 * HOUR, Some(&run));
        let table = env.add_table(false);
        env.mention(&table, &mentioned.file_id);
        let (done, out) = env.collect_at(NOW, false);
        assert_eq!(done.partial_writes, 0, "{out}");
        assert!(stays(env, &mentioned) && stays(env, &unmentioned), "{out}");
        let (done, out) = env.collect_at(NOW + 25 * HOUR, false);
        assert_eq!(done.partial_writes, 0, "{out}");
        assert!(stays(env, &mentioned), "mentioned, so the ordinary rules keep it");
        assert!(goes(env, &unmentioned), "unmentioned, so the ordinary rules, and only they, remove it: {out}");
    });

    // ── A files module ──

    /// The manifest a files module that offers `methods` answers with.
    fn fake_manifest(methods: &[&str]) -> Js {
        Js::from(obj! {
            "protocolVersion" => Js::Num(2.into()),
            "protocolMinor" => Js::Num(0.into()),
            "name" => Js::str("acme_files"),
            "kind" => Js::str("core"),
            "slot" => Js::str("files"),
            "methods" => Js::Arr(methods.iter().map(|m| Js::str(*m)).collect()),
        })
    }

    /// A files module reached at its url that answers its manifest with the methods it is given, records every
    /// call it gets, and answers `files.delete` as told.
    fn fake_module(methods: &'static [&'static str], delete_answer: &'static str) -> (crate::slot_client::SlotClient, Arc<Mutex<Vec<String>>>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let log = Arc::new(Mutex::new(Vec::new()));
        let seen = log.clone();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let mut received = Vec::new();
                let mut chunk = vec![0u8; 1 << 16];
                let body = loop {
                    let n = stream.read(&mut chunk).unwrap();
                    received.extend_from_slice(&chunk[..n]);
                    let text = String::from_utf8_lossy(&received).to_string();
                    if let Some((head, rest)) = text.split_once("\r\n\r\n") {
                        let length = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap())).unwrap_or(0);
                        if rest.len() >= length {
                            break rest[..length].to_string();
                        }
                    }
                    if n == 0 {
                        return;
                    }
                };
                let request = Js::parse(body.as_bytes()).unwrap();
                let method = request.get("method").and_then(Js::as_str).unwrap().to_string();
                let params = request.get("params").unwrap();
                let field = |k: &str| params.get(k).and_then(Js::as_str).unwrap_or_default().to_string();
                seen.lock().unwrap().push(if method == "files.delete" { format!("files.delete {} {}", field("objectUri"), field("tenant")) } else { method.clone() });
                let answer = match method.as_str() {
                    "manifest" => Js::Obj(obj! { "ok" => Js::Bool(true), "result" => fake_manifest(methods) }),
                    _ if delete_answer == "ok" => Js::Obj(obj! { "ok" => Js::Bool(true), "result" => Js::Null }),
                    _ => Js::Obj(obj! { "ok" => Js::Bool(false), "error" => Js::Obj(obj! { "code" => Js::str(delete_answer), "message" => Js::str("no") }) }),
                }
                .to_json();
                write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}", answer.len()).unwrap();
            }
        });
        let process = crate::core::ProcessModule { dir: PathBuf::from("."), command: Vec::new(), env: Default::default(), url: Some(url), auth_field: None, node: None, declares_models: false };
        (crate::slot_client::SlotClient::start("files", "acme_files", &process, &Default::default()).unwrap(), log)
    }

    fn held_in_a_module(env: &Env, module: crate::slot_client::SlotClient, uris: &[&str]) -> (Documents, Vec<StoredFile>) {
        let rows = uris.iter().map(|uri| module_row(env, uri)).collect();
        (Documents::with_module(&env.dir, Some(module)), rows)
    }

    fn deletes(log: &Arc<Mutex<Vec<String>>>) -> Vec<String> {
        log.lock().unwrap().iter().filter(|l| l.starts_with("files.delete")).cloned().collect()
    }

    #[test]
    fn a_files_module_is_asked_to_delete_with_the_object_uri_and_the_rows_tenant_and_not_found_counts_as_done() {
        for answer in ["ok", "not_found"] {
            let env = Env::sqlite();
            let (module, log) = fake_module(&["files.put", "files.owns", "files.open", "files.delete"], answer);
            let (documents, rows) = held_in_a_module(&env, module, &["fake://object-0000000001", "fake://object-00000000010"]);
            let (done, out) = twice_through(&env, &documents);
            assert_eq!(done.deleted, 2, "{answer}: {out}");
            assert_eq!(deletes(&log), ["files.delete fake://object-0000000001 local", "files.delete fake://object-00000000010 local"]);
            assert!(rows.iter().all(|row| !env.has_row(row)));
        }
    }

    #[test]
    fn any_other_failure_of_the_modules_delete_keeps_the_row_and_its_mark() {
        let env = Env::sqlite();
        let (module, _) = fake_module(&["files.put", "files.delete"], "refused");
        let (documents, rows) = held_in_a_module(&env, module, &["fake://object-0000000001"]);
        let (done, out) = twice_through(&env, &documents);
        assert_eq!((done.deleted, done.failed), (0, 1), "{out}");
        assert!(env.has_row(&rows[0]) && env.mark_of(&rows[0]) == Some(NOW));
    }

    #[test]
    fn a_files_module_without_delete_has_nothing_deleted_no_row_deleted_and_the_run_says_so_once() {
        let env = Env::sqlite();
        let (module, log) = fake_module(&["files.put", "files.owns", "files.open"], "ok");
        let (documents, rows) = held_in_a_module(&env, module, &["fake://object-0000000001", "fake://object-0000000002"]);
        let pending = env.pending(30 * HOUR);
        let (done, out) = collect_in(&env, &documents, NOW, false);
        assert_eq!((done.deleted, done.held_without_delete), (1, 2), "{out}");
        assert_eq!(out.matches("so nothing is deleted from it").count(), 1, "{out}");
        assert!(deletes(&log).is_empty());
        assert!(rows.iter().all(|row| env.has_row(row) && env.mark_of(row).is_none()));
        assert!(!env.has_row(&pending), "a pending row names no object, so only its row goes");
    }

    #[test]
    fn a_vendor_copy_is_deleted_from_the_hosts_own_folder_and_the_connected_files_module_is_not_asked() {
        let env = Env::sqlite();
        let copy = env.copy_for_a_vendor(30 * HOUR);
        let (module, log) = fake_module(&["files.put", "files.owns", "files.open", "files.delete"], "ok");
        let documents = Documents::with_module(&env.dir, Some(module)).with_rows(Rows::Table(StoredFiles::open(&StoreSpec::Sqlite(match &env.sql { Sql::Sqlite(path) => path.clone(), #[cfg(feature = "postgres")] _ => unreachable!() })).unwrap()));
        let (done, out) = collect_in(&env, &documents, NOW, false);
        assert_eq!(done.deleted, 1, "{out}");
        assert!(goes(&env, &copy), "{out}");
        assert!(deletes(&log).is_empty(), "{:?}", log.lock().unwrap());
    }

    #[test]
    fn a_dry_run_asks_the_files_module_nothing() {
        let env = Env::sqlite();
        let (module, log) = fake_module(&["files.put", "files.delete"], "ok");
        let (documents, rows) = held_in_a_module(&env, module, &["fake://object-0000000001"]);
        env.set_mark(&rows[0], NOW - 2 * HOUR);
        let (done, out) = collect_in(&env, &documents, NOW, true);
        assert_eq!(done.deleted, 1, "{out}");
        assert!(log.lock().unwrap().is_empty(), "{:?}", log.lock().unwrap());
        assert!(env.has_row(&rows[0]));
    }

    #[test]
    fn a_row_that_names_a_place_the_store_never_writes_deletes_nothing() {
        let env = Env::sqlite();
        let outside = env.dir.join("precious.txt");
        std::fs::write(&outside, b"mine").unwrap();
        for id in ["../precious.txt", "movement-files/local/../../precious.txt", "movement-files/local/not-a-uuid/precious.txt", "movement-files/someone-else/6c66206c-6f63-4061-8c00-000000000001/a"] {
            let row = StoredFile { file_id: id.into(), stored_at: NOW - 30 * HOUR, run: None, size: 1, from: None, kind: FileKind::Stored };
            env.database.table.record("local", &row, u64::MAX).unwrap();
        }
        env.collect_at(NOW, false);
        let (done, out) = env.collect_at(NOW + HOUR + MINUTE, false);
        assert!(outside.exists(), "{out}");
        assert_eq!((done.deleted, done.failed), (0, 1), "only the one shaped like a stored file is tried, and refused: {out}");
    }

    #[test]
    fn the_operator_lines_escape_what_a_module_chose() {
        let env = Env::sqlite();
        let (module, _) = fake_module(&["files.put", "files.delete"], "ok");
        let (documents, _) = held_in_a_module(&env, module, &["fake://object-0000000001\nb"]);
        let (_, out) = twice_through(&env, &documents);
        assert!(out.contains("fake://object-0000000001\\nb") && !out.contains("0001\nb"), "{out}");
    }

    // ── The collection beside the sweep ──

    #[test]
    fn a_collection_skipped_for_the_lock_is_said_once_on_the_third_in_a_row() {
        let streak = std::sync::atomic::AtomicU32::new(0);
        let said: Vec<Option<String>> = (0..5).map(|_| lock_found_held(&streak)).collect();
        assert_eq!(said.iter().map(Option::is_some).collect::<Vec<_>>(), [false, false, true, false, false]);
        assert!(said[2].as_deref().unwrap().contains("another collector holds the lock"));
    }

    #[cfg(feature = "postgres")]
    #[test]
    fn a_postgres_older_than_fourteen_fails_the_scan_by_name() {
        let refused = pg::needs_newer_postgres(130_012).unwrap();
        assert!(refused.contains("Postgres 14 or newer") && refused.contains("13.12") && refused.contains("no collection will delete anything"), "{refused}");
        assert_eq!(pg::needs_newer_postgres(140_000), None);
        assert_eq!(pg::needs_newer_postgres(160_004), None);
    }

    #[test]
    fn two_processes_asking_within_the_hour_start_one_collection() {
        let env = Env::sqlite();
        let other = Database::open(&StoreSpec::Sqlite(match &env.sql { Sql::Sqlite(path) => path.clone(), #[cfg(feature = "postgres")] _ => unreachable!() })).unwrap();
        assert!(env.database.start_collection("local", NOW, BESIDE_THE_SWEEP_EVERY).unwrap());
        assert!(!other.start_collection("local", NOW + 5 * MINUTE, BESIDE_THE_SWEEP_EVERY).unwrap());
        assert!(!env.database.start_collection("local", NOW + HOUR - MINUTE, BESIDE_THE_SWEEP_EVERY).unwrap());
        assert!(other.start_collection("local", NOW + HOUR, BESIDE_THE_SWEEP_EVERY).unwrap());
    }

    #[test]
    fn a_collection_that_panics_is_said_once_and_ends_only_its_thread() {
        let said = Arc::new(Mutex::new(Vec::new()));
        let seen = said.clone();
        contained(|| panic!("the scan broke"), move |why| seen.lock().unwrap().push(why)).join().expect("the thread ends without a panic");
        assert_eq!(*said.lock().unwrap(), ["the scan broke"]);
        let seen = said.clone();
        contained(|| Err("could not read".into()), move |why| seen.lock().unwrap().push(why)).join().unwrap();
        assert_eq!(said.lock().unwrap().len(), 2);
    }

    #[test]
    fn the_collection_beside_the_sweep_records_its_start_and_a_second_asked_within_the_hour_does_nothing() {
        let env = Env::sqlite();
        let file = env.stored("a.txt", 30 * HOUR, None);
        let spec = match &env.sql { Sql::Sqlite(path) => StoreSpec::Sqlite(path.clone()), #[cfg(feature = "postgres")] _ => unreachable!() };
        let documents = Arc::new(Documents::new(&env.dir).with_rows(Rows::Table(StoredFiles::open(&spec).unwrap())));
        beside_the_sweep(spec.clone(), documents.clone(), env.tenant.clone(), NOW, DEFAULT_CALL_LIMIT).join().unwrap();
        assert_eq!(env.mark_of(&file), Some(NOW), "the first one ran and condemned");
        env.set_mark(&file, NOW - 2 * HOUR);
        env.exec(&format!("update stored_file set condemned_at = {} where file_id = '{}'", NOW - 2 * HOUR, file.file_id));
        beside_the_sweep(spec, documents, env.tenant.clone(), NOW + 10 * MINUTE, DEFAULT_CALL_LIMIT).join().unwrap();
        assert!(stays(&env, &file), "within the hour the record said no, so nothing ran");
    }
}
