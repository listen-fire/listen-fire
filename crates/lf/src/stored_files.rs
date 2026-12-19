//! The table of files this installation stored: one row per file, in the project's database, the
//! same in SQLite (`.lf/state.db`) and Postgres (`lf`, migration 21). A row says whose file it is
//! (tenant and run), how big it is, when it was stored, and the vendor handle it came from when it
//! came from one, so the same vendor file seen twice in one run is stored once, a tenant's total
//! can be held to a limit, and a collector can find the files old enough to delete.
//!
//! Every function names the tenant and every statement filters by it: a file id that belongs to
//! another tenant is not found, counted, listed or forgotten. Every statement takes its values as
//! bound parameters.

use std::sync::Mutex;

use rusqlite::{Connection, OptionalExtension};

use crate::backend::StoreSpec;

/// What a stored file is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    /// A file a module or a run put in the store.
    Stored,
    /// A copy made so a vendor that fetches by URL can fetch it.
    VendorCopy,
}

impl FileKind {
    /// Every kind; `all_kinds_are_listed` fails when a variant is missing here.
    const ALL: [FileKind; 2] = [FileKind::Stored, FileKind::VendorCopy];

    fn name(self) -> &'static str {
        match self {
            FileKind::Stored => "stored",
            FileKind::VendorCopy => "vendor_copy",
        }
    }

    fn named(name: &str) -> Result<FileKind, String> {
        FileKind::ALL
            .into_iter()
            .find(|kind| kind.name() == name)
            .ok_or_else(|| format!("the stored files table holds a kind \"{name}\", which this listen-fire does not know"))
    }
}

/// The vendor's handle a file was fetched or received by, and whose it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VendorHandle {
    pub owner: String,
    pub credential: Option<String>,
    pub handle: String,
}

/// One row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredFile {
    pub file_id: String,
    /// Milliseconds since the Unix epoch.
    pub stored_at: i64,
    pub run: Option<String>,
    pub size: u64,
    pub from: Option<VendorHandle>,
    pub kind: FileKind,
}

/// The id a row is under between the table accepting a file's size and a files module naming the
/// file: the row has this id, the size, the run and the time, and no file behind it yet.
pub const PENDING_PREFIX: &str = "lf-pending:";

/// What recording a row came to.
#[derive(Debug, PartialEq, Eq)]
pub enum Recorded {
    Stored,
    /// The tenant's stored files, with this one, would have passed the limit; nothing was written.
    /// `held` is what the tenant holds without it.
    OverTheTotal { held: u64 },
}

/// The file a run already stored for a vendor handle.
pub struct FindFrom<'a> {
    pub run: &'a str,
    pub owner: &'a str,
    pub credential: Option<&'a str>,
    pub handle: &'a str,
}

impl VendorHandle {
    /// What to ask the table for the copy `run` made of this vendor file.
    pub fn finding<'a>(&'a self, run: &'a str) -> FindFrom<'a> {
        FindFrom { run, owner: &self.owner, credential: self.credential.as_deref(), handle: &self.handle }
    }
}

/// The stored files table in one database.
pub struct StoredFiles {
    backend: Backend,
}

enum Backend {
    Sqlite(Mutex<Connection>),
    #[cfg(feature = "postgres")]
    Postgres(Mutex<tokio_postgres::Client>),
}

impl StoredFiles {
    pub fn open(spec: &StoreSpec) -> Result<StoredFiles, String> {
        let backend = match spec {
            StoreSpec::Sqlite(path) => {
                let db = Connection::open(path).map_err(sqlite_failed)?;
                db.execute_batch("pragma journal_mode = wal; pragma busy_timeout = 5000;").map_err(sqlite_failed)?;
                db.execute_batch(SQLITE_SCHEMA).map_err(sqlite_failed)?;
                let has_mark = db.query_row("select count(*) from pragma_table_info('stored_file') where name = 'condemned_at'", [], |row| row.get::<_, i64>(0)).map_err(sqlite_failed)? > 0;
                if !has_mark {
                    db.execute_batch("alter table stored_file add column condemned_at integer").map_err(sqlite_failed)?;
                }
                Backend::Sqlite(Mutex::new(db))
            }
            #[cfg(feature = "postgres")]
            StoreSpec::Postgres { url, .. } => Backend::Postgres(Mutex::new(pg::connect(url)?)),
            #[cfg(not(feature = "postgres"))]
            StoreSpec::Postgres { .. } => return Err("this listen-fire was built without the `postgres` feature, so it cannot keep stored files in Postgres".into()),
            StoreSpec::Module { name, .. } => return Err(format!("the store module \"{name}\" keeps no table of stored files")),
        };
        Ok(StoredFiles { backend })
    }

    /// Writes the row unless the tenant's stored files, with this one, would add up to more than
    /// `limit`: the table decides that inside the write, so two processes storing for one tenant at
    /// once cannot both pass it. A file id already stored for the tenant is an error.
    pub fn record(&self, tenant: &str, file: &StoredFile, limit: u64) -> Result<Recorded, String> {
        match &self.backend {
            Backend::Sqlite(db) => sqlite_record(&lock(db), tenant, file, limit),
            #[cfg(feature = "postgres")]
            Backend::Postgres(client) => pg::record(&lock(client), tenant, file, limit),
        }
    }

    /// Gives a row the id it is known by from now on, once a files module has named the file. False when
    /// the tenant has no row under `from`.
    pub fn complete(&self, tenant: &str, from: &str, to: &str) -> Result<bool, String> {
        match &self.backend {
            Backend::Sqlite(db) => sqlite_complete(&lock(db), tenant, from, to),
            #[cfg(feature = "postgres")]
            Backend::Postgres(client) => pg::complete(&lock(client), tenant, from, to),
        }
    }

    /// Writes where a stored file came from, once: a row that already says is left as it is. False when
    /// the tenant has no row under `file_id`, or the row already has a source.
    pub fn set_from(&self, tenant: &str, file_id: &str, from: &VendorHandle) -> Result<bool, String> {
        match &self.backend {
            Backend::Sqlite(db) => sqlite_set_from(&lock(db), tenant, file_id, from),
            #[cfg(feature = "postgres")]
            Backend::Postgres(client) => pg::set_from(&lock(client), tenant, file_id, from),
        }
    }

    /// The file `find.run` stored for that vendor handle, if it did: a file a put made, never a copy made for a vendor to fetch. A file of another run, or of
    /// another tenant, is not found.
    pub fn find_from(&self, tenant: &str, find: &FindFrom<'_>) -> Result<Option<StoredFile>, String> {
        match &self.backend {
            Backend::Sqlite(db) => sqlite_find_from(&lock(db), tenant, find),
            #[cfg(feature = "postgres")]
            Backend::Postgres(client) => pg::find_from(&lock(client), tenant, find),
        }
    }

    /// The bytes of every file the tenant has stored.
    pub fn tenant_bytes(&self, tenant: &str) -> Result<u64, String> {
        match &self.backend {
            Backend::Sqlite(db) => sqlite_tenant_bytes(&lock(db), tenant),
            #[cfg(feature = "postgres")]
            Backend::Postgres(client) => pg::tenant_bytes(&lock(client), tenant),
        }
    }

    /// The size of the tenant's row for `file_id`, when the tenant has one: a row of another tenant is none.
    pub fn size_of(&self, tenant: &str, file_id: &str) -> Result<Option<u64>, String> {
        match &self.backend {
            Backend::Sqlite(db) => sqlite_size_of(&lock(db), tenant, file_id),
            #[cfg(feature = "postgres")]
            Backend::Postgres(client) => pg::size_of(&lock(client), tenant, file_id),
        }
    }

    /// The tenant's files stored before `older_than` (milliseconds since the Unix epoch), oldest first.
    pub fn candidates(&self, tenant: &str, older_than: i64) -> Result<Vec<StoredFile>, String> {
        match &self.backend {
            Backend::Sqlite(db) => sqlite_candidates(&lock(db), tenant, older_than),
            #[cfg(feature = "postgres")]
            Backend::Postgres(client) => pg::candidates(&lock(client), tenant, older_than),
        }
    }

    /// Writes `at` as the time each of these rows was first found collectable, where a row has no time yet.
    pub fn condemn(&self, tenant: &str, file_ids: &[String], at: i64) -> Result<(), String> {
        match &self.backend {
            Backend::Sqlite(db) => sqlite_set_mark(&lock(db), tenant, file_ids, Some(at)),
            #[cfg(feature = "postgres")]
            Backend::Postgres(client) => pg::set_mark(&lock(client), tenant, file_ids, Some(at)),
        }
    }

    /// Takes the time of a first finding off each of these rows.
    pub fn acquit(&self, tenant: &str, file_ids: &[String]) -> Result<(), String> {
        match &self.backend {
            Backend::Sqlite(db) => sqlite_set_mark(&lock(db), tenant, file_ids, None),
            #[cfg(feature = "postgres")]
            Backend::Postgres(client) => pg::set_mark(&lock(client), tenant, file_ids, None),
        }
    }

    /// Whether this call is the one that starts a collection for the tenant: the database's record of when one
    /// last started is written only when it is older than `every_ms`, in one statement, so of any number of
    /// processes asking at once exactly one is told yes.
    pub fn start_collection(&self, tenant: &str, now_ms: i64, every_ms: i64) -> Result<bool, String> {
        match &self.backend {
            Backend::Sqlite(db) => sqlite_start_collection(&lock(db), tenant, now_ms, every_ms),
            #[cfg(feature = "postgres")]
            Backend::Postgres(client) => pg::start_collection(&lock(client), tenant, now_ms, every_ms),
        }
    }

    /// Removes the tenant's row for `file_id`; whether there was one. Forgetting a file twice is not an error.
    pub fn forget(&self, tenant: &str, file_id: &str) -> Result<bool, String> {
        match &self.backend {
            Backend::Sqlite(db) => sqlite_forget(&lock(db), tenant, file_id),
            #[cfg(feature = "postgres")]
            Backend::Postgres(client) => pg::forget(&lock(client), tenant, file_id),
        }
    }
}

fn lock<T>(held: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    held.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn too_big(size: u64) -> String {
    format!("a stored file of {size} bytes is more than the table can hold")
}

// ── SQLite ─────────────────────────────────────────────────────────────

/// A SQLite state file has one tenant, but every statement still names it.
const SQLITE_SCHEMA: &str = "
create table if not exists stored_file (
  team_id text not null, file_id text not null, stored_at integer not null, run text,
  size integer not null,
  from_owner text, from_handle text, from_credential text,
  kind text not null check (kind in ('stored', 'vendor_copy')),
  condemned_at integer,
  check ((from_owner is null) = (from_handle is null)),
  primary key (team_id, file_id)
);
create table if not exists stored_file_collection (team_id text primary key, started_at integer not null);
create index if not exists stored_file_from on stored_file (team_id, run, from_owner, from_handle);
create index if not exists stored_file_at on stored_file (team_id, stored_at);";

pub(crate) const COLUMNS: &str = "file_id, stored_at, run, size, from_owner, from_handle, from_credential, kind";

fn sqlite_failed(error: rusqlite::Error) -> String {
    format!("the stored files table failed: {error}")
}

pub(crate) fn sqlite_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Result<StoredFile, String>> {
    let (owner, handle, credential): (Option<String>, Option<String>, Option<String>) = (row.get(4)?, row.get(5)?, row.get(6)?);
    let size: i64 = row.get(3)?;
    let kind: String = row.get(7)?;
    Ok(built(Built { file_id: row.get(0)?, stored_at: row.get(1)?, run: row.get(2)?, size, owner, handle, credential, kind }))
}

/// The columns of a row as read, before they are checked against what a row may hold.
struct Built {
    file_id: String,
    stored_at: i64,
    run: Option<String>,
    size: i64,
    owner: Option<String>,
    handle: Option<String>,
    credential: Option<String>,
    kind: String,
}

fn built(read: Built) -> Result<StoredFile, String> {
    let Built { file_id, stored_at, run, size, owner, handle, credential, kind } = read;
    let from = match (owner, handle) {
        (Some(owner), Some(handle)) => Some(VendorHandle { owner, credential, handle }),
        _ => None,
    };
    let size = u64::try_from(size).map_err(|_| format!("the stored files table holds a size of {size} bytes for \"{file_id}\""))?;
    Ok(StoredFile { file_id, stored_at, run, size, from, kind: FileKind::named(&kind)? })
}

/// One statement: SQLite takes the database's write lock when a statement that writes begins, before
/// the sum is read, so the sum and the insert cannot be interleaved with another process's.
fn sqlite_record(db: &Connection, tenant: &str, file: &StoredFile, limit: u64) -> Result<Recorded, String> {
    let size = i64::try_from(file.size).map_err(|_| too_big(file.size))?;
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    let (owner, handle, credential) = match &file.from {
        Some(from) => (Some(from.owner.as_str()), Some(from.handle.as_str()), from.credential.as_deref()),
        None => (None, None, None),
    };
    let written = db
        .execute(
            "insert into stored_file (team_id, file_id, stored_at, run, size, from_owner, from_handle, from_credential, kind)
             select ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9
             where (select coalesce(sum(size), 0) from stored_file where team_id = ?1) + ?5 <= ?10",
            rusqlite::params![tenant, file.file_id, file.stored_at, file.run, size, owner, handle, credential, file.kind.name(), limit],
        )
        .map_err(sqlite_failed)?;
    if written == 1 {
        return Ok(Recorded::Stored);
    }
    Ok(Recorded::OverTheTotal { held: sqlite_tenant_bytes(db, tenant)? })
}

fn sqlite_find_from(db: &Connection, tenant: &str, find: &FindFrom<'_>) -> Result<Option<StoredFile>, String> {
    let found = db
        .query_row(
            &format!(
                "select {COLUMNS} from stored_file where team_id = ?1 and run = ?2 and from_owner = ?3 and from_credential is ?4 and from_handle = ?5 and kind = 'stored' order by stored_at desc, file_id limit 1"
            ),
            rusqlite::params![tenant, find.run, find.owner, find.credential, find.handle],
            sqlite_row,
        )
        .optional()
        .map_err(sqlite_failed)?;
    found.transpose()
}

fn sqlite_tenant_bytes(db: &Connection, tenant: &str) -> Result<u64, String> {
    let total: i64 = db.query_row("select coalesce(sum(size), 0) from stored_file where team_id = ?1", rusqlite::params![tenant], |row| row.get(0)).map_err(sqlite_failed)?;
    u64::try_from(total).map_err(|_| format!("the stored files table adds up to {total} bytes"))
}

fn sqlite_size_of(db: &Connection, tenant: &str, file_id: &str) -> Result<Option<u64>, String> {
    let size: Option<i64> = db.query_row("select size from stored_file where team_id = ?1 and file_id = ?2", rusqlite::params![tenant, file_id], |row| row.get(0)).optional().map_err(sqlite_failed)?;
    size.map(|size| u64::try_from(size).map_err(|_| format!("the stored files table holds a size of {size} bytes"))).transpose()
}

fn sqlite_candidates(db: &Connection, tenant: &str, older_than: i64) -> Result<Vec<StoredFile>, String> {
    let mut statement = db.prepare(&format!("select {COLUMNS} from stored_file where team_id = ?1 and stored_at < ?2 order by stored_at, file_id")).map_err(sqlite_failed)?;
    let rows = statement.query_map(rusqlite::params![tenant, older_than], sqlite_row).map_err(sqlite_failed)?;
    rows.map(|row| row.map_err(sqlite_failed)?).collect()
}

fn sqlite_set_mark(db: &Connection, tenant: &str, file_ids: &[String], at: Option<i64>) -> Result<(), String> {
    db.execute_batch("begin immediate").map_err(sqlite_failed)?;
    let written = (|| {
        let mut statement = db
            .prepare(if at.is_some() { "update stored_file set condemned_at = ?3 where team_id = ?1 and file_id = ?2 and condemned_at is null" } else { "update stored_file set condemned_at = null where team_id = ?1 and file_id = ?2" })
            .map_err(sqlite_failed)?;
        for id in file_ids {
            match at {
                Some(at) => statement.execute(rusqlite::params![tenant, id, at]),
                None => statement.execute(rusqlite::params![tenant, id]),
            }
            .map_err(sqlite_failed)?;
        }
        Ok(())
    })();
    db.execute_batch(if written.is_ok() { "commit" } else { "rollback" }).map_err(sqlite_failed)?;
    written
}

fn sqlite_start_collection(db: &Connection, tenant: &str, now_ms: i64, every_ms: i64) -> Result<bool, String> {
    let written = db
        .execute(
            "insert into stored_file_collection (team_id, started_at) values (?1, ?2)
             on conflict (team_id) do update set started_at = excluded.started_at where started_at <= ?2 - ?3",
            rusqlite::params![tenant, now_ms, every_ms],
        )
        .map_err(sqlite_failed)?;
    Ok(written == 1)
}

fn sqlite_forget(db: &Connection, tenant: &str, file_id: &str) -> Result<bool, String> {
    db.execute("delete from stored_file where team_id = ?1 and file_id = ?2", rusqlite::params![tenant, file_id]).map(|removed| removed > 0).map_err(sqlite_failed)
}

fn sqlite_complete(db: &Connection, tenant: &str, from: &str, to: &str) -> Result<bool, String> {
    db.execute("update stored_file set file_id = ?3 where team_id = ?1 and file_id = ?2", rusqlite::params![tenant, from, to]).map(|changed| changed > 0).map_err(sqlite_failed)
}

fn sqlite_set_from(db: &Connection, tenant: &str, file_id: &str, from: &VendorHandle) -> Result<bool, String> {
    db.execute(
        "update stored_file set from_owner = ?3, from_handle = ?4, from_credential = ?5 where team_id = ?1 and file_id = ?2 and from_owner is null",
        rusqlite::params![tenant, file_id, from.owner, from.handle, from.credential],
    )
    .map(|changed| changed > 0)
    .map_err(sqlite_failed)
}

// ── Postgres ───────────────────────────────────────────────────────────

#[cfg(feature = "postgres")]
pub(crate) mod pg {
    use tokio_postgres::types::ToSql;
    use tokio_postgres::{Client, Row};

    use super::{Built, FindFrom, Recorded, StoredFile, built, too_big};
    use crate::pg_store::{block_on, failed};

    type Params<'a> = [&'a (dyn ToSql + Sync)];

    pub(crate) const COLUMNS: &str = "file_id, stored_at, run, size, from_owner, from_handle, from_credential, kind";

    pub(super) fn connect(url: &str) -> Result<Client, String> {
        let client = crate::pg_store::connect_client(url).map_err(|e| e.to_string())?;
        let present = block_on(client.query_one("select to_regclass('lf.stored_file')::text", &[])).map_err(|e| failed(e).to_string())?;
        match present.get::<_, Option<String>>(0) {
            Some(_) => Ok(client),
            None => Err("this database's lf schema has no stored files table: set the store up with `listen-fire connect store=@builtin/postgres` (it creates and migrates the schema)".into()),
        }
    }

    fn query(client: &Client, sql: &str, params: &Params<'_>) -> Result<Vec<Row>, String> {
        block_on(client.query(sql, params)).map_err(|e| failed(e).to_string())
    }

    pub(crate) fn file_of(row: &Row) -> Result<StoredFile, String> {
        built(Built {
            file_id: row.get(0),
            stored_at: row.get(1),
            run: row.get(2),
            size: row.get(3),
            owner: row.get(4),
            handle: row.get(5),
            credential: row.get(6),
            kind: row.get(7),
        })
    }

    /// One transaction that takes a lock for the tenant first: the sum is read by the insert's own
    /// statement, which begins after the lock is held, so it sees every row an earlier holder
    /// committed; the lock is released at commit, so two processes storing for one tenant at once
    /// are one after the other. (The sum alone, in one statement, would be read from a snapshot taken
    /// before the other process committed.)
    pub(super) fn record(client: &Client, tenant: &str, file: &StoredFile, limit: u64) -> Result<Recorded, String> {
        let size = i64::try_from(file.size).map_err(|_| too_big(file.size))?;
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let (owner, handle, credential) = match &file.from {
            Some(from) => (Some(from.owner.as_str()), Some(from.handle.as_str()), from.credential.as_deref()),
            None => (None, None, None),
        };
        let step = |sql: &str| block_on(client.batch_execute(sql)).map_err(|e| failed(e).to_string());
        // Stated, not the server's default: under a snapshot isolation the sum would be read from before the lock was granted.
        step("begin isolation level read committed")?;
        let recorded = (|| {
            block_on(client.execute("select pg_advisory_xact_lock(hashtextextended('lf.stored_file:' || $1::text, 0))", &[&tenant])).map_err(|e| failed(e).to_string())?;
            let written = block_on(client.execute(
                "insert into lf.stored_file (team_id, file_id, stored_at, run, size, from_owner, from_handle, from_credential, kind)
                 select $1::text::uuid, $2::text, $3::int8, $4::text, $5::int8, $6::text, $7::text, $8::text, $9::text
                 where (select coalesce(sum(size), 0) from lf.stored_file where team_id = $1::text::uuid) + $5::int8 <= $10::int8",
                &[&tenant, &file.file_id, &file.stored_at, &file.run, &size, &owner, &handle, &credential, &file.kind.name(), &limit],
            ))
            .map_err(|e| failed(e).to_string())?;
            if written == 1 {
                return Ok(Recorded::Stored);
            }
            Ok(Recorded::OverTheTotal { held: tenant_bytes(client, tenant)? })
        })();
        match recorded {
            Ok(recorded) => step("commit").map(|()| recorded),
            Err(why) => {
                let _ = step("rollback");
                Err(why)
            }
        }
    }

    pub(super) fn find_from(client: &Client, tenant: &str, find: &FindFrom<'_>) -> Result<Option<StoredFile>, String> {
        let rows = query(
            client,
            &format!(
                "select {COLUMNS} from lf.stored_file where team_id = $1::text::uuid and run = $2::text and from_owner = $3::text and from_credential is not distinct from $4::text and from_handle = $5::text and kind = 'stored'
                 order by stored_at desc, file_id limit 1"
            ),
            &[&tenant, &find.run, &find.owner, &find.credential, &find.handle],
        )?;
        rows.first().map(file_of).transpose()
    }

    pub(crate) fn tenant_bytes(client: &Client, tenant: &str) -> Result<u64, String> {
        let rows = query(client, "select coalesce(sum(size), 0)::int8 from lf.stored_file where team_id = $1::text::uuid", &[&tenant])?;
        let total: i64 = rows.first().map_or(0, |row| row.get(0));
        u64::try_from(total).map_err(|_| format!("the stored files table adds up to {total} bytes"))
    }

    pub(super) fn size_of(client: &Client, tenant: &str, file_id: &str) -> Result<Option<u64>, String> {
        let rows = query(client, "select size::int8 from lf.stored_file where team_id = $1::text::uuid and file_id = $2::text", &[&tenant, &file_id])?;
        rows.first()
            .map(|row| {
                let size: i64 = row.get(0);
                u64::try_from(size).map_err(|_| format!("the stored files table holds a size of {size} bytes"))
            })
            .transpose()
    }

    pub(super) fn candidates(client: &Client, tenant: &str, older_than: i64) -> Result<Vec<StoredFile>, String> {
        let rows = query(
            client,
            &format!("select {COLUMNS} from lf.stored_file where team_id = $1::text::uuid and stored_at < $2::int8 order by stored_at, file_id"),
            &[&tenant, &older_than],
        )?;
        rows.iter().map(file_of).collect()
    }

    pub(super) fn complete(client: &Client, tenant: &str, from: &str, to: &str) -> Result<bool, String> {
        block_on(client.execute("update lf.stored_file set file_id = $3::text where team_id = $1::text::uuid and file_id = $2::text", &[&tenant, &from, &to]))
            .map(|changed| changed > 0)
            .map_err(|e| failed(e).to_string())
    }

    pub(super) fn set_from(client: &Client, tenant: &str, file_id: &str, from: &super::VendorHandle) -> Result<bool, String> {
        block_on(client.execute(
            "update lf.stored_file set from_owner = $3::text, from_handle = $4::text, from_credential = $5::text where team_id = $1::text::uuid and file_id = $2::text and from_owner is null",
            &[&tenant, &file_id, &from.owner, &from.handle, &from.credential],
        ))
        .map(|changed| changed > 0)
        .map_err(|e| failed(e).to_string())
    }

    pub(super) fn set_mark(client: &Client, tenant: &str, file_ids: &[String], at: Option<i64>) -> Result<(), String> {
        if file_ids.is_empty() {
            return Ok(());
        }
        let done = match at {
            Some(at) => block_on(client.execute(
                "update lf.stored_file set condemned_at = $3::int8 where team_id = $1::text::uuid and file_id = any($2::text[]) and condemned_at is null",
                &[&tenant, &file_ids, &at],
            )),
            None => block_on(client.execute("update lf.stored_file set condemned_at = null where team_id = $1::text::uuid and file_id = any($2::text[])", &[&tenant, &file_ids])),
        };
        done.map(|_| ()).map_err(|e| failed(e).to_string())
    }

    pub(super) fn start_collection(client: &Client, tenant: &str, now_ms: i64, every_ms: i64) -> Result<bool, String> {
        block_on(client.execute(
            "insert into lf.stored_file_collection (team_id, started_at) values ($1::text::uuid, $2::int8)
             on conflict (team_id) do update set started_at = excluded.started_at where lf.stored_file_collection.started_at <= $2::int8 - $3::int8",
            &[&tenant, &now_ms, &every_ms],
        ))
        .map(|written| written == 1)
        .map_err(|e| failed(e).to_string())
    }

    pub(super) fn forget(client: &Client, tenant: &str, file_id: &str) -> Result<bool, String> {
        block_on(client.execute("delete from lf.stored_file where team_id = $1::text::uuid and file_id = $2::text", &[&tenant, &file_id]))
            .map(|removed| removed > 0)
            .map_err(|e| failed(e).to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_spec() -> StoreSpec {
        let dir = std::env::temp_dir().join(format!("lf-stored-files-{}", crate::store::uuid()));
        std::fs::create_dir_all(&dir).unwrap();
        StoreSpec::Sqlite(dir.join("state.db"))
    }

    fn vendor(owner: &str, credential: Option<&str>, handle: &str) -> Option<VendorHandle> {
        Some(VendorHandle { owner: owner.into(), credential: credential.map(str::to_owned), handle: handle.into() })
    }

    fn file(file_id: &str, stored_at: i64, size: u64) -> StoredFile {
        StoredFile { file_id: file_id.into(), stored_at, run: Some("run-1".into()), size, from: None, kind: FileKind::Stored }
    }

    /// A row with no limit to pass.
    fn record(files: &StoredFiles, tenant: &str, file: &StoredFile) -> Result<Recorded, String> {
        files.record(tenant, file, u64::MAX)
    }

    fn find<'a>(run: &'a str, handle: &'a str) -> FindFrom<'a> {
        FindFrom { run, owner: "@acme/vendor", credential: Some("work"), handle }
    }

    /// The cases both databases must answer alike; `one` and `two` are different tenants.
    fn cases(files: &StoredFiles, one: &str, two: &str) {
        let from_vendor = StoredFile { from: vendor("@acme/vendor", Some("work"), "v-9"), ..file("f-1", 1_000, 40) };
        record(files, one, &from_vendor).unwrap();

        // A row is found by its vendor handle within its run, and by that alone.
        assert_eq!(files.find_from(one, &find("run-1", "v-9")).unwrap(), Some(from_vendor.clone()));
        assert_eq!(files.find_from(one, &find("run-2", "v-9")).unwrap(), None);
        assert_eq!(files.find_from(two, &find("run-1", "v-9")).unwrap(), None);
        assert_eq!(files.find_from(one, &find("run-1", "v-10")).unwrap(), None);
        assert_eq!(files.find_from(one, &FindFrom { owner: "@acme/other", ..find("run-1", "v-9") }).unwrap(), None);
        assert_eq!(files.find_from(one, &FindFrom { credential: Some("home"), ..find("run-1", "v-9") }).unwrap(), None);
        assert_eq!(files.find_from(one, &FindFrom { credential: None, ..find("run-1", "v-9") }).unwrap(), None);

        // A handle with no credential is found by no credential.
        let bare = StoredFile { from: vendor("@acme/vendor", None, "v-bare"), ..file("f-2", 2_000, 10) };
        record(files, one, &bare).unwrap();
        assert_eq!(files.find_from(one, &FindFrom { credential: None, ..find("run-1", "v-bare") }).unwrap(), Some(bare));
        assert_eq!(files.find_from(one, &find("run-1", "v-bare")).unwrap(), None);

        // A file that came from no vendor, and one with no run.
        record(files, one, &StoredFile { run: None, ..file("f-3", 3_000, 5) }).unwrap();
        record(files, two, &file("f-4", 500, 1_000)).unwrap();
        // The same file id in another tenant is another file.
        record(files, two, &file("f-1", 4_000, 7)).unwrap();

        // The sum is one tenant's.
        assert_eq!(files.tenant_bytes(one).unwrap(), 55);
        assert_eq!(files.tenant_bytes(two).unwrap(), 1_007);

        // Candidates are older than the time asked, oldest first, and the tenant's own.
        let ids = |older_than, tenant| files.candidates(tenant, older_than).unwrap().into_iter().map(|file| file.file_id).collect::<Vec<_>>();
        assert_eq!(ids(1_000, one), Vec::<String>::new());
        assert_eq!(ids(1_001, one), ["f-1"]);
        assert_eq!(ids(3_000, one), ["f-1", "f-2"]);
        assert_eq!(ids(10_000, one), ["f-1", "f-2", "f-3"]);
        assert_eq!(ids(10_000, two), ["f-4", "f-1"]);

        // Forgetting removes one row; the second forget is not an error, and another tenant's cannot.
        assert!(!files.forget(two, "f-3").unwrap());
        assert_eq!(files.tenant_bytes(one).unwrap(), 55);
        assert!(files.forget(one, "f-1").unwrap());
        assert!(!files.forget(one, "f-1").unwrap());
        assert_eq!(ids(10_000, one), ["f-2", "f-3"]);
        assert_eq!(files.find_from(one, &find("run-1", "v-9")).unwrap(), None);
        assert_eq!(ids(10_000, two), ["f-4", "f-1"]);
        assert_eq!(files.tenant_bytes(one).unwrap(), 15);

        // A row is given the id a files module names later, and only that tenant's row is touched.
        record(files, one, &file("lf-pending:p-1", 7_000, 3)).unwrap();
        assert!(files.complete(one, "lf-pending:p-1", "m-1").unwrap());
        assert!(!files.complete(one, "lf-pending:p-1", "m-2").unwrap());
        assert!(!files.complete(two, "m-1", "m-3").unwrap());
        assert_eq!(files.tenant_bytes(one).unwrap(), 18);
        assert!(files.forget(one, "m-1").unwrap());
        assert_eq!(files.tenant_bytes(one).unwrap(), 15);

        // A stored file is told where it came from once, by its own tenant only.
        let came_from = VendorHandle { owner: "@acme/vendor".into(), credential: Some("work".into()), handle: "v-set".into() };
        record(files, one, &file("f-5", 8_000, 2)).unwrap();
        assert!(!files.set_from(two, "f-5", &came_from).unwrap());
        assert_eq!(files.find_from(one, &find("run-1", "v-set")).unwrap(), None);
        assert!(files.set_from(one, "f-5", &came_from).unwrap());
        assert_eq!(files.find_from(one, &find("run-1", "v-set")).unwrap().map(|row| row.file_id), Some("f-5".to_owned()));
        let another = VendorHandle { handle: "v-other".into(), ..came_from.clone() };
        assert!(!files.set_from(one, "f-5", &another).unwrap(), "a row that says where it came from keeps saying it");
        assert_eq!(files.find_from(one, &find("run-1", "v-other")).unwrap(), None);
        assert!(files.forget(one, "f-5").unwrap());

        // A copy made for a vendor to fetch is not a copy of a vendor file a run reads again.
        let exposed = StoredFile { from: vendor("@acme/vendor", Some("work"), "v-exposed"), kind: FileKind::VendorCopy, ..file("exposed/e-1", 9_500, 1) };
        record(files, one, &exposed).unwrap();
        assert_eq!(files.find_from(one, &find("run-1", "v-exposed")).unwrap(), None);
        assert!(files.forget(one, "exposed/e-1").unwrap());

        // A file id already stored for the tenant is not written over.
        assert!(record(files, one, &file("f-2", 9_000, 1)).is_err());
        assert_eq!(files.tenant_bytes(one).unwrap(), 15);
    }

    /// `threads` processes (a table each, as separate processes have) each store 30 bytes for tenant `one`
    /// under a limit of 100: three land, the rest are told they are over, and `two` is not held to
    /// `one`'s total.
    fn concurrent_records(open: &(dyn Fn() -> StoredFiles + Sync), one: &str, two: &str) {
        const THREADS: usize = 8;
        // Opened first: opening a SQLite file for the first time races with another opener, which is not what is tried here.
        let tables: Vec<StoredFiles> = (0..THREADS).map(|_| open()).collect();
        let outcomes: Vec<Recorded> = std::thread::scope(|scope| {
            let handles: Vec<_> = tables
                .iter()
                .enumerate()
                .map(|(n, files)| scope.spawn(move || files.record(one, &file(&format!("c-{n}"), n as i64, 30), 100).unwrap()))
                .collect();
            handles.into_iter().map(|handle| handle.join().unwrap()).collect()
        });
        let landed = outcomes.iter().filter(|outcome| **outcome == Recorded::Stored).count();
        assert_eq!(landed, 3, "{outcomes:?}");
        assert!(outcomes.iter().all(|outcome| matches!(outcome, Recorded::Stored | Recorded::OverTheTotal { held: 90 })), "{outcomes:?}");
        let files = open();
        assert_eq!(files.tenant_bytes(one).unwrap(), 90);
        assert_eq!(files.record(two, &file("c-other", 1, 100), 100).unwrap(), Recorded::Stored);
        assert_eq!(files.record(two, &file("c-over", 2, 1), 100).unwrap(), Recorded::OverTheTotal { held: 100 });
    }

    #[test]
    fn two_processes_storing_at_once_cannot_pass_a_tenants_total_in_sqlite() {
        let spec = temp_spec();
        concurrent_records(&|| StoredFiles::open(&spec).unwrap(), "local", "other");
    }

    #[test]
    fn exactly_the_limit_is_recorded_and_one_byte_more_is_not() {
        let files = StoredFiles::open(&temp_spec()).unwrap();
        assert_eq!(files.record("local", &file("a", 1, 60), 100).unwrap(), Recorded::Stored);
        assert_eq!(files.record("local", &file("b", 2, 41), 100).unwrap(), Recorded::OverTheTotal { held: 60 });
        assert_eq!(files.record("local", &file("b", 2, 40), 100).unwrap(), Recorded::Stored);
        assert_eq!(files.tenant_bytes("local").unwrap(), 100);
    }

    #[test]
    fn all_kinds_are_listed() {
        let covered = |kind: FileKind| match kind {
            FileKind::Stored | FileKind::VendorCopy => FileKind::ALL.contains(&kind),
        };
        assert!(covered(FileKind::Stored) && covered(FileKind::VendorCopy));
    }

    #[test]
    fn the_table_keeps_stored_files_in_sqlite() {
        let files = StoredFiles::open(&temp_spec()).unwrap();
        cases(&files, "local", "other");
    }

    /// What the table's own checks refuse, whatever the store: `refused` says whether it refused a row with this kind, owner and handle.
    fn kind_and_handle_checks(refused: &dyn Fn(&str, Option<&str>, Option<&str>) -> bool) {
        assert!(refused("neither", None, None));
        assert!(refused("stored", Some("@acme/vendor"), None));
        assert!(refused("stored", None, Some("v-1")));
        assert!(!refused("vendor_copy", Some("@acme/vendor"), Some("v-1")));
    }

    #[test]
    fn a_kind_is_one_of_two_and_a_handle_has_both_halves_or_neither() {
        let StoreSpec::Sqlite(path) = temp_spec() else { unreachable!() };
        let _opened = StoredFiles::open(&StoreSpec::Sqlite(path.clone())).unwrap();
        let db = Connection::open(&path).unwrap();
        kind_and_handle_checks(&|kind, owner, handle| {
            db.execute("insert into stored_file (team_id, file_id, stored_at, size, from_owner, from_handle, kind) values ('t', 'x', 1, 1, ?1, ?2, ?3)", rusqlite::params![owner, handle, kind]).is_err()
        });
    }

    #[test]
    fn a_size_past_what_the_table_holds_is_refused_by_name() {
        let files = StoredFiles::open(&temp_spec()).unwrap();
        assert_eq!(record(&files, "local", &file("big", 1, u64::MAX)).unwrap_err(), "a stored file of 18446744073709551615 bytes is more than the table can hold");
    }

    #[cfg(feature = "postgres")]
    #[test]
    #[ignore = "needs a Postgres database: set LF_TEST_POSTGRES_URL"]
    fn the_table_keeps_stored_files_in_postgres() {
        let url = std::env::var("LF_TEST_POSTGRES_URL").unwrap_or_else(|_| panic!("set LF_TEST_POSTGRES_URL"));
        crate::pg_store::PgStore::migrate(&url).map_err(|e| e.to_string()).unwrap();
        let tenants = [uuid::Uuid::new_v4().to_string(), uuid::Uuid::new_v4().to_string()];
        let files = StoredFiles::open(&StoreSpec::Postgres { url: url.clone(), tenant: tenants[0].clone() }).unwrap();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| cases(&files, &tenants[0], &tenants[1])));
        let client = crate::pg_store::connect_client(&url).map_err(|e| e.to_string()).unwrap();
        for tenant in &tenants {
            crate::pg_store::block_on(client.execute("delete from lf.stored_file where team_id = $1::text::uuid", &[tenant])).unwrap();
        }
        if let Err(failure) = result {
            std::panic::resume_unwind(failure);
        }
    }

    #[cfg(feature = "postgres")]
    #[test]
    #[ignore = "needs a Postgres database: set LF_TEST_POSTGRES_URL"]
    fn two_processes_storing_at_once_cannot_pass_a_tenants_total_in_postgres() {
        let url = std::env::var("LF_TEST_POSTGRES_URL").unwrap_or_else(|_| panic!("set LF_TEST_POSTGRES_URL"));
        crate::pg_store::PgStore::migrate(&url).map_err(|e| e.to_string()).unwrap();
        let tenants = [uuid::Uuid::new_v4().to_string(), uuid::Uuid::new_v4().to_string()];
        let open = || StoredFiles::open(&StoreSpec::Postgres { url: url.clone(), tenant: tenants[0].clone() }).unwrap();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| concurrent_records(&open, &tenants[0], &tenants[1])));
        let client = crate::pg_store::connect_client(&url).map_err(|e| e.to_string()).unwrap();
        for tenant in &tenants {
            crate::pg_store::block_on(client.execute("delete from lf.stored_file where team_id = $1::text::uuid", &[tenant])).unwrap();
        }
        if let Err(failure) = result {
            std::panic::resume_unwind(failure);
        }
    }

    /// A server whose sessions default to serializable would read the sum from before the tenant's lock was
    /// granted (or fail the second writer) unless the record states its own level.
    #[cfg(feature = "postgres")]
    #[test]
    #[ignore = "needs a Postgres database: set LF_TEST_POSTGRES_URL"]
    fn the_record_states_its_isolation_whatever_the_servers_default_is() {
        let url = std::env::var("LF_TEST_POSTGRES_URL").unwrap_or_else(|_| panic!("set LF_TEST_POSTGRES_URL"));
        crate::pg_store::PgStore::migrate(&url).map_err(|e| e.to_string()).unwrap();
        let tenants = [uuid::Uuid::new_v4().to_string(), uuid::Uuid::new_v4().to_string()];
        let open = || {
            let client = crate::pg_store::connect_client(&url).map_err(|e| e.to_string()).unwrap();
            crate::pg_store::block_on(client.batch_execute("set default_transaction_isolation = 'serializable'")).unwrap();
            StoredFiles { backend: Backend::Postgres(Mutex::new(client)) }
        };
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| concurrent_records(&open, &tenants[0], &tenants[1])));
        let client = crate::pg_store::connect_client(&url).map_err(|e| e.to_string()).unwrap();
        for tenant in &tenants {
            crate::pg_store::block_on(client.execute("delete from lf.stored_file where team_id = $1::text::uuid", &[tenant])).unwrap();
        }
        if let Err(failure) = result {
            std::panic::resume_unwind(failure);
        }
    }

    #[cfg(feature = "postgres")]
    #[test]
    #[ignore = "needs a Postgres database: set LF_TEST_POSTGRES_URL"]
    fn a_kind_is_one_of_two_and_a_handle_has_both_halves_or_neither_in_postgres() {
        let url = std::env::var("LF_TEST_POSTGRES_URL").unwrap_or_else(|_| panic!("set LF_TEST_POSTGRES_URL"));
        crate::pg_store::PgStore::migrate(&url).map_err(|e| e.to_string()).unwrap();
        let tenant = uuid::Uuid::new_v4().to_string();
        let client = crate::pg_store::connect_client(&url).map_err(|e| e.to_string()).unwrap();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            kind_and_handle_checks(&|kind, owner, handle| {
                crate::pg_store::block_on(client.execute(
                    "insert into lf.stored_file (team_id, file_id, stored_at, size, from_owner, from_handle, kind) values ($1::text::uuid, 'x', 1, 1, $2::text, $3::text, $4::text)",
                    &[&tenant, &owner, &handle, &kind],
                ))
                .is_err()
            })
        }));
        crate::pg_store::block_on(client.execute("delete from lf.stored_file where team_id = $1::text::uuid", &[&tenant])).unwrap();
        if let Err(failure) = result {
            std::panic::resume_unwind(failure);
        }
    }
}
