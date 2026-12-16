//! The collector of stored files: it deletes files nothing can still use, and nothing else.
//!
//! It looks only at rows of the stored files table (crate::stored_files). A file with no row is never
//! touched; the one thing it removes that has no row is a name the store itself gives a file while it is
//! written (`.partial-<uuid>`) once that is more than a day old.
//!
//! A stored file is kept while any of these holds, each alone enough: it is younger than a day; the run
//! that stored it is not finished; the database mentions it. A row that records no run is kept until it is
//! a day old, and while something mentions it. A copy made for a vendor to fetch goes a day after it was
//! made, and a pending row (a put whose outcome was never known) goes a day after it was written.
//!
//! "The database mentions it" is a text search of every column of every table, the tables and columns
//! listed from the database's own catalog when the collection runs, in one read transaction. The table of
//! stored files is the one table left out: its rows are what is being decided about. Each file's decision
//! is made again, in a transaction of its own, immediately before it is deleted.

use std::io::Write;
use std::time::Duration;

use rusqlite::Connection;

use crate::backend::StoreSpec;
use crate::documents::{Documents, operator_line};
use crate::stored_files::{COLUMNS, FileKind, PENDING_PREFIX, StoredFile, StoredFiles, sqlite_row};

/// How long a file is kept whatever else is true of it, and how long a vendor copy or a pending row lives.
pub const GRACE_MS: i64 = 24 * 60 * 60 * 1000;

/// A long running host collects at most this often, beside its sweep of lost runs.
pub const BESIDE_THE_SWEEP_EVERY: Duration = Duration::from_secs(60 * 60);

/// How many values that hold the text of an id in some column are read to see whether any is a mention
/// of that whole id. More than this many and the file is kept.
const READ_PER_COLUMN: usize = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunState {
    /// The database has no record of the run.
    Missing,
    /// Running, parked, or a state this listen-fire does not know: a run that is not known to be over.
    Open,
    Finished,
}

/// A read transaction over the database.
pub trait Snapshot {
    /// The tenant's rows stored before `before`.
    fn rows_before(&self, tenant: &str, before: i64) -> Result<Vec<StoredFile>, String>;
    fn row(&self, tenant: &str, file_id: &str) -> Result<Option<StoredFile>, String>;
    fn run(&self, tenant: &str, run_id: &str) -> Result<RunState, String>;
    fn mentioned(&self, file_id: &str) -> Result<bool, String>;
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

impl Database {
    pub fn open(spec: &StoreSpec) -> Result<Database, String> {
        Ok(Database { spec: spec.clone(), table: StoredFiles::open(spec)? })
    }

    /// One collector at a time: SQLite takes an exclusive lock on a file beside the database file (the
    /// database's own write lock is not held for a whole collection, since runs write meanwhile);
    /// Postgres takes an advisory lock on a connection of its own, which ends with the connection.
    pub fn hold(&self) -> Result<Holding, String> {
        let another = || "another collector holds this database: only one runs at a time".to_string();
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

    fn forget(&self, tenant: &str, file_id: &str) -> Result<bool, String> {
        self.table.forget(tenant, file_id)
    }
}

// ── What is a mention ──────────────────────────────────────────────────

/// The texts a file's id is looked for as. A file value writes its handle into a run's saved values as
/// `lf-files:<key>` for a file this store keeps, and as the files module's own uri for a module's: the id of
/// the row is that text, or the text after `lf-files:`. Saved as JSON, a quote or a backslash in it is
/// written escaped, so the escaped spelling is looked for too. A file this store keeps also holds a uuid of
/// its own in its path, which is looked for alone, so a spelling of the rest that these two miss still keeps it.
fn spellings(file_id: &str) -> Vec<Spelling> {
    let mut found = vec![Spelling { text: file_id.to_string(), whole: Whole::Id }];
    if let Ok(escaped) = serde_json::to_string(file_id) {
        let inner = escaped[1..escaped.len() - 1].to_string();
        if inner != file_id {
            found.push(Spelling { text: inner, whole: Whole::Id });
        }
    }
    if let ["movement-files", _, folder, _] = file_id.split('/').collect::<Vec<_>>().as_slice()
        && uuid::Uuid::parse_str(folder).is_ok()
    {
        found.push(Spelling { text: (*folder).to_string(), whole: Whole::Uuid });
    }
    found
}

struct Spelling {
    text: String,
    whole: Whole,
}

#[derive(Clone, Copy)]
enum Whole {
    /// A longer id may begin or end with these characters, so a match that touches one is part of another id.
    Id,
    /// A longer run of hex digits and dashes is another id.
    Uuid,
}

impl Whole {
    fn joins(self, c: char, next: Option<char>) -> bool {
        match self {
            Whole::Id => c.is_alphanumeric() || "-_~%+=@/".contains(c) || (c == '.' && next.is_some_and(char::is_alphanumeric)),
            Whole::Uuid => c.is_ascii_hexdigit() || c == '-',
        }
    }
}

/// Whether `text` holds the spelling as a whole id: the characters on both sides of a match are not ones
/// a longer id would continue with. A match inside a longer id does not count, so an id that is the start
/// of another does not keep that other one's file and is not collected for it.
fn holds(text: &str, spelling: &Spelling) -> bool {
    text.match_indices(spelling.text.as_str()).any(|(at, found)| {
        let before = text[..at].chars().next_back();
        let mut after = text[at + found.len()..].chars();
        let (next, beyond) = (after.next(), after.next());
        before.is_none_or(|c| !spelling.whole.joins(c, None)) && next.is_none_or(|c| !spelling.whole.joins(c, beyond))
    })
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
        let failed = |e: rusqlite::Error| format!("the collector's read of the database failed: {e}");
        let db = Connection::open(path).map_err(failed)?;
        db.busy_timeout(Duration::from_secs(5)).map_err(failed)?;
        // The first read of a deferred transaction fixes what it sees.
        db.execute_batch("begin; select count(*) from sqlite_master;").map_err(failed)?;
        Ok(SqliteSnapshot { db })
    }
}

fn read_failed(e: rusqlite::Error) -> String {
    format!("the collector's read of the database failed: {e}")
}

impl Snapshot for SqliteSnapshot {
    fn rows_before(&self, tenant: &str, before: i64) -> Result<Vec<StoredFile>, String> {
        let mut statement = self.db.prepare(&format!("select {COLUMNS} from stored_file where team_id = ?1 and stored_at < ?2 order by stored_at, file_id")).map_err(read_failed)?;
        let rows = statement.query_map(rusqlite::params![tenant, before], sqlite_row).map_err(read_failed)?;
        rows.map(|row| row.map_err(read_failed)?).collect()
    }

    fn row(&self, tenant: &str, file_id: &str) -> Result<Option<StoredFile>, String> {
        use rusqlite::OptionalExtension;
        let found = self.db.query_row(&format!("select {COLUMNS} from stored_file where team_id = ?1 and file_id = ?2"), rusqlite::params![tenant, file_id], sqlite_row).optional().map_err(read_failed)?;
        found.transpose()
    }

    fn run(&self, _tenant: &str, run_id: &str) -> Result<RunState, String> {
        use rusqlite::OptionalExtension;
        let status: Option<String> = self.db.query_row("select status from run where id = ?1", [run_id], |row| row.get(0)).optional().map_err(read_failed)?;
        Ok(run_state_of(status.as_deref()))
    }

    fn mentioned(&self, file_id: &str) -> Result<bool, String> {
        let spellings = spellings(file_id);
        let mut tables = self.db.prepare("select name from sqlite_master where type = 'table' and name not like 'sqlite_%' and name <> 'stored_file' order by name").map_err(read_failed)?;
        let names: Vec<String> = tables.query_map([], |row| row.get(0)).map_err(read_failed)?.collect::<Result<_, _>>().map_err(read_failed)?;
        for table in names {
            let mut columns = self.db.prepare(&format!("select name from pragma_table_info({})", quoted_text(&table))).map_err(read_failed)?;
            let columns: Vec<String> = columns.query_map([], |row| row.get(0)).map_err(read_failed)?.collect::<Result<_, _>>().map_err(read_failed)?;
            for column in columns {
                let cell = format!("cast({} as text)", quoted(&column));
                for spelling in &spellings {
                    let mut look = self.db.prepare(&format!("select {cell} from {} where instr({cell}, ?1) > 0 limit {}", quoted(&table), READ_PER_COLUMN + 1)).map_err(read_failed)?;
                    let values: Vec<Option<String>> = look.query_map([&spelling.text], |row| row.get(0)).map_err(read_failed)?.collect::<Result<_, _>>().map_err(read_failed)?;
                    if values.len() > READ_PER_COLUMN || values.iter().flatten().any(|value| holds(value, spelling)) {
                        return Ok(true);
                    }
                }
            }
        }
        Ok(false)
    }
}

fn quoted_text(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// What a run's recorded status says. Anything that is not a status of a run that ended counts as not over.
fn run_state_of(status: Option<&str>) -> RunState {
    match status {
        None => RunState::Missing,
        Some("completed" | "success" | "failed") => RunState::Finished,
        Some(_) => RunState::Open,
    }
}

// ── Postgres ───────────────────────────────────────────────────────────

#[cfg(feature = "postgres")]
mod pg {
    use super::{READ_PER_COLUMN, RunState, Snapshot, StoredFile, holds, quoted, run_state_of, spellings};
    use crate::pg_store::{block_on, failed};
    use crate::stored_files::pg::{COLUMNS, file_of};
    use tokio_postgres::Client;

    pub(super) struct PgSnapshot {
        client: Client,
    }

    fn read_failed(e: tokio_postgres::Error) -> String {
        format!("the collector's read of the database failed: {}", failed(e))
    }

    impl PgSnapshot {
        pub(super) fn open(url: &str) -> Result<PgSnapshot, String> {
            let client = crate::pg_store::connect_client(url).map_err(|e| e.to_string())?;
            block_on(client.batch_execute("begin isolation level repeatable read read only")).map_err(read_failed)?;
            // The first query of a repeatable read transaction fixes what it sees.
            block_on(client.query_one("select 1", &[])).map_err(read_failed)?;
            Ok(PgSnapshot { client })
        }
    }

    impl Snapshot for PgSnapshot {
        fn rows_before(&self, tenant: &str, before: i64) -> Result<Vec<StoredFile>, String> {
            let rows = block_on(self.client.query(&format!("select {COLUMNS} from lf.stored_file where team_id = $1::text::uuid and stored_at < $2::int8 order by stored_at, file_id"), &[&tenant, &before])).map_err(read_failed)?;
            rows.iter().map(file_of).collect()
        }

        fn row(&self, tenant: &str, file_id: &str) -> Result<Option<StoredFile>, String> {
            let rows = block_on(self.client.query(&format!("select {COLUMNS} from lf.stored_file where team_id = $1::text::uuid and file_id = $2::text"), &[&tenant, &file_id])).map_err(read_failed)?;
            rows.first().map(file_of).transpose()
        }

        fn run(&self, tenant: &str, run_id: &str) -> Result<RunState, String> {
            let rows = block_on(self.client.query("select status from lf.trigger_run where id::text = $1::text and team_id = $2::text::uuid", &[&run_id, &tenant])).map_err(read_failed)?;
            Ok(run_state_of(rows.first().map(|row| row.get::<_, String>(0)).as_deref()))
        }

        /// Every base table of every schema but the catalogs, from the catalog itself, read as the role the
        /// host connects as: a column that role cannot read fails the search, which keeps everything.
        fn mentioned(&self, file_id: &str) -> Result<bool, String> {
            let spellings = spellings(file_id);
            let columns = block_on(self.client.query(
                "select n.nspname::text, c.relname::text, a.attname::text, a.atttypid::regtype::text
                 from pg_attribute a join pg_class c on c.oid = a.attrelid join pg_namespace n on n.oid = c.relnamespace
                 where c.relkind in ('r', 'p') and a.attnum > 0 and not a.attisdropped
                   and n.nspname <> 'information_schema' and n.nspname !~ '^pg_' and not (n.nspname = 'lf' and c.relname = 'stored_file')
                 order by 1, 2, a.attnum",
                &[],
            ))
            .map_err(read_failed)?;
            for column in &columns {
                let (schema, table, name, kind): (String, String, String, String) = (column.get(0), column.get(1), column.get(2), column.get(3));
                let cell = if kind == "bytea" { format!("encode({}, 'escape')", quoted(&name)) } else { format!("{}::text", quoted(&name)) };
                for spelling in &spellings {
                    let sql = format!("select {cell} from {}.{} where strpos({cell}, $1::text) > 0 limit {}", quoted(&schema), quoted(&table), READ_PER_COLUMN + 1);
                    let values = block_on(self.client.query(&sql, &[&spelling.text])).map_err(read_failed)?;
                    if values.len() > READ_PER_COLUMN || values.iter().filter_map(|row| row.get::<_, Option<String>>(0)).any(|value| holds(&value, spelling)) {
                        return Ok(true);
                    }
                }
            }
            Ok(false)
        }
    }
}

// ── The rule ───────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    Young,
    RunOpen,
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
            Why::Young => "younger than 24 hours",
            Why::RunOpen => "the run that stored it is not finished",
            Why::Mentioned => "the database mentions it",
            Why::VendorCopyExpired => "a copy for a vendor to fetch, made over 24 hours ago",
            Why::PendingExpired => "a put whose outcome was never known, over 24 hours ago",
            Why::RunFinishedUnmentioned => "its run finished and nothing mentions it",
            Why::RunRecordGoneUnmentioned => "its run's record is gone and nothing mentions it",
            Why::NoRunUnmentioned => "no run is recorded for it, it is over 24 hours old and nothing mentions it",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Keep(Why),
    Collect(Why),
}

/// The rule, in the order that asks the cheapest questions first. Anything that cannot be answered is an error,
/// and an error keeps the file.
pub fn decide(snapshot: &dyn Snapshot, tenant: &str, row: &StoredFile, now_ms: i64) -> Result<Verdict, String> {
    if now_ms.saturating_sub(row.stored_at) < GRACE_MS {
        return Ok(Verdict::Keep(Why::Young));
    }
    match row.kind {
        FileKind::VendorCopy => return Ok(Verdict::Collect(Why::VendorCopyExpired)),
        FileKind::Stored if row.file_id.starts_with(PENDING_PREFIX) => return Ok(Verdict::Collect(Why::PendingExpired)),
        FileKind::Stored => {}
    }
    let after_the_run = match &row.run {
        Some(run) => match snapshot.run(tenant, run)? {
            RunState::Open => return Ok(Verdict::Keep(Why::RunOpen)),
            RunState::Finished => Why::RunFinishedUnmentioned,
            RunState::Missing => Why::RunRecordGoneUnmentioned,
        },
        None => Why::NoRunUnmentioned,
    };
    if snapshot.mentioned(&row.file_id)? {
        return Ok(Verdict::Keep(Why::Mentioned));
    }
    Ok(Verdict::Collect(after_the_run))
}

// ── A collection ───────────────────────────────────────────────────────

pub struct Collecting<'a> {
    pub database: &'a Database,
    pub documents: &'a Documents,
    pub tenant: &'a str,
    pub now_ms: i64,
    pub dry_run: bool,
    /// A host that collects every hour says nothing when there was nothing to say.
    pub speak_only_of_work: bool,
    /// Runs for a file after the first decision and before the decision is made again, so a test can write what a
    /// run starting meanwhile would.
    pub between: Option<&'a dyn Fn(&StoredFile)>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Collected {
    pub deleted: usize,
    pub bytes: u64,
    pub kept_at_the_second_look: usize,
    pub failed: usize,
    /// Rows for files a files module holds, which offers no `files.delete`: left as they are.
    pub held_without_delete: usize,
    pub partial_writes: usize,
}

impl Collected {
    pub fn summary(&self, dry_run: bool) -> String {
        let verb = if dry_run { "would delete" } else { "deleted" };
        let mut line = format!("{verb} {} stored file(s), {} byte(s), and {} partial write(s)", self.deleted, self.bytes, self.partial_writes);
        if self.kept_at_the_second_look > 0 {
            line.push_str(&format!("; {} kept because something mentioned them when they were looked at again", self.kept_at_the_second_look));
        }
        if self.held_without_delete > 0 {
            line.push_str(&format!("; {} held in a files module that offers no files.delete were left", self.held_without_delete));
        }
        if self.failed > 0 {
            line.push_str(&format!("; {} failed and were left", self.failed));
        }
        line
    }
}

fn said(out: &mut dyn Write, line: &str) -> Result<(), String> {
    writeln!(out, "{}", operator_line(line)).map_err(|e| e.to_string())
}

/// One collection of the tenant's rows. A file's own failure is said and counted and the next file goes on; the
/// collection fails outright only when the database cannot be read, in which case nothing has been deleted
/// for the file being looked at.
pub fn collect(collecting: &Collecting<'_>, out: &mut dyn Write) -> Result<Collected, String> {
    let Collecting { database, documents, tenant, now_ms, dry_run, speak_only_of_work, between } = collecting;
    let _one_collector = database.hold()?;
    let candidates = {
        let snapshot = database.snapshot()?;
        let mut collectable = Vec::new();
        for row in snapshot.rows_before(tenant, now_ms - GRACE_MS + 1)? {
            if let Verdict::Collect(why) = decide(&*snapshot, tenant, &row, *now_ms)? {
                collectable.push((row, why));
            }
        }
        collectable
    };
    let mut done = Collected::default();
    // A dry run asks the module nothing: it lists as if the module offered the delete. A collection with nothing
    // to delete asks it nothing either.
    let delete_offered = if *dry_run || candidates.is_empty() {
        true
    } else {
        match documents.module_offers("files.delete") {
            None => true,
            Some(offered) => offered?,
        }
    };
    let mut said_no_delete = false;
    for (row, why) in candidates {
        let in_a_module_without_delete = !delete_offered && !row.file_id.starts_with(PENDING_PREFIX) && row.kind == FileKind::Stored;
        if in_a_module_without_delete {
            done.held_without_delete += 1;
            if !std::mem::replace(&mut said_no_delete, true) {
                let name = documents.module_label().unwrap_or_default();
                said(out, &format!("the files module \"{name}\" offers no files.delete, so nothing is deleted from it and no row for a file it holds is deleted"))?;
            }
            continue;
        }
        if *dry_run {
            said(out, &format!("would delete {} (tenant {tenant}, {} bytes): {}", row.file_id, row.size, why.says()))?;
            done.deleted += 1;
            done.bytes += row.size;
            continue;
        }
        if let Some(between) = between {
            between(&row);
        }
        // The decision again, for this file alone, as late as it can be made.
        let verdict = {
            let snapshot = database.snapshot()?;
            match snapshot.row(tenant, &row.file_id)? {
                Some(now) if now == row => Some(decide(&*snapshot, tenant, &row, *now_ms)),
                _ => None,
            }
        };
        let why = match verdict {
            Some(Ok(Verdict::Collect(why))) => why,
            None => continue,
            Some(Ok(Verdict::Keep(_))) => {
                done.kept_at_the_second_look += 1;
                continue;
            }
            Some(Err(why)) => {
                done.failed += 1;
                said(out, &format!("kept {} (tenant {tenant}): {why}", row.file_id))?;
                continue;
            }
        };
        // A pending row names no object this host can name: only the row goes.
        let in_the_store = if row.file_id.starts_with(PENDING_PREFIX) { Ok(()) } else { documents.delete_object(tenant, &row) };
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
        said(out, &format!("deleted {} (tenant {tenant}, {} bytes): {}", row.file_id, row.size, why.says()))?;
        done.deleted += 1;
        done.bytes += row.size;
    }
    for partial in documents.partial_writes(now_ms - GRACE_MS + 1) {
        if *dry_run {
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
    if !*speak_only_of_work || done != Collected::default() {
        said(out, &done.summary(*dry_run))?;
    }
    Ok(done)
}

/// `listen-fire files collect [--dry-run]`: one collection of the project's store. It ends non zero when a file
/// could not be deleted, and says how many.
pub async fn command(project: &crate::project::Project, spec: &StoreSpec, dry_run: bool, out: &mut dyn Write) -> Result<i32, String> {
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
    let documents = Documents::with_module(&project.lf_dir, module);
    if dry_run && module_named {
        said(out, &format!("a dry run asks the files module \"{}\" nothing: the files it holds are listed as if it offered files.delete", project.core.files.name))?;
    }
    let now_ms = crate::limiter::now_ms().saturating_add(crate::runs::due_clock_offset()?);
    let done = collect(&Collecting { database: &database, documents: &documents, tenant, now_ms, dry_run, speak_only_of_work: false, between: None }, out)?;
    Ok(if done.failed > 0 { 1 } else { 0 })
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

        fn has_row(&self, row: &StoredFile) -> bool {
            self.database.snapshot().unwrap().row(&self.tenant, &row.file_id).unwrap().is_some()
        }

        fn collect_at(&self, now_ms: i64, dry_run: bool) -> (Collected, String) {
            self.collect_with(now_ms, dry_run, None)
        }

        fn collect_with(&self, now_ms: i64, dry_run: bool, between: Option<&dyn Fn(&StoredFile)>) -> (Collected, String) {
            let mut out = Vec::new();
            let collecting = Collecting { database: &self.database, documents: &self.documents, tenant: &self.tenant, now_ms, dry_run, speak_only_of_work: false, between };
            let done = collect(&collecting, &mut out).unwrap();
            (done, String::from_utf8(out).unwrap())
        }

        fn collect(&self) -> Collected {
            self.collect_at(NOW, false).0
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

    both!(a_file_mentioned_only_in_a_dead_queued_work_row_is_kept, |env| {
        let run = env.run_id();
        env.set_run(&run, "completed");
        let file = env.stored("a.txt", 30 * HOUR, Some(&run));
        let payload = format!("{{\"file\":{{\"source\":{{\"objectUri\":\"lf-files:{}\"}}}}}}", file.file_id);
        match &env.sql {
            Sql::Sqlite(_) => env.exec(&format!("insert into work (kind, key, payload, due_at, dead_at, dead_reason) values ('fire_event', 'dead-{}', {}, '2000-01-01', '2000-01-02', 'gone')", uuid::Uuid::new_v4(), lit(&payload))),
            #[cfg(feature = "postgres")]
            Sql::Postgres(_) => env.exec(&format!("insert into lf.work (team_id, kind, key, payload) values ({}::uuid, 'fire_event', 'dead-{}', {}::jsonb)", lit(&env.tenant), uuid::Uuid::new_v4(), lit(&payload))),
        }
        assert_eq!(env.collect().deleted, 0);
        assert!(env.exists(&file) && env.has_row(&file));
        // The row of work gone, nothing mentions it, and the file goes.
        match &env.sql {
            Sql::Sqlite(_) => env.exec("delete from work where key like 'dead-%'"),
            #[cfg(feature = "postgres")]
            Sql::Postgres(_) => env.exec(&format!("delete from lf.work where team_id = {}::uuid", lit(&env.tenant))),
        }
        assert_eq!(env.collect().deleted, 1);
        assert!(!env.exists(&file) && !env.has_row(&file));
    });

    both!(a_file_whose_run_row_is_deleted_is_collected_after_a_day_and_not_before, |env| {
        let run = env.run_id();
        env.set_run(&run, "completed");
        let file = env.stored("a.txt", 23 * HOUR, Some(&run));
        env.drop_run(&run);
        assert_eq!(env.collect().deleted, 0, "23 hours old");
        assert_eq!(env.collect_at(NOW + 2 * HOUR, false).0.deleted, 1, "the clock moved on, nothing slept");
        assert!(!env.exists(&file) && !env.has_row(&file));
    });

    both!(a_run_whose_process_died_keeps_its_files_until_the_sweep_recovers_it, |env| {
        let run = env.run_id();
        env.set_run(&run, "running");
        let file = env.stored("a.txt", 50 * HOUR, Some(&run));
        assert_eq!(env.collect().deleted, 0);
        assert!(env.exists(&file));
        // The sweep of lost runs settles it failed.
        env.set_run(&run, "failed");
        assert_eq!(env.collect().deleted, 1);
        assert!(!env.exists(&file));
        // A parked run is not over either.
        env.set_run(&run, "parked");
        let other = env.stored("b.txt", 50 * HOUR, Some(&run));
        assert_eq!(env.collect().deleted, 0);
        assert!(env.exists(&other));
    });

    both!(a_table_added_by_the_test_that_mentions_a_file_keeps_it, |env| {
        let run = env.run_id();
        env.set_run(&run, "completed");
        let file = env.stored("a.txt", 30 * HOUR, Some(&run));
        let table = env.add_table(false);
        env.mention(&table, &format!("copied: {}", file.file_id));
        assert_eq!(env.collect().deleted, 0);
        assert!(env.exists(&file));
        env.exec(&format!("delete from {table}"));
        assert_eq!(env.collect().deleted, 1);
    });

    both!(a_mention_inside_a_json_value_keeps_the_file_in_any_spelling_of_it, |env| {
        let run = env.run_id();
        env.set_run(&run, "completed");
        let plain = env.stored("a.txt", 30 * HOUR, Some(&run));
        let quoted = env.stored("say \"hi\".txt", 30 * HOUR, Some(&run));
        let table = env.add_table(true);
        let value = |file: &StoredFile| Js::Obj(obj! { "run" => Js::Obj(obj! { "file" => Js::Obj(obj! { "source" => Js::Obj(obj! { "objectUri" => Js::str(format!("lf-files:{}", file.file_id)) }) }) }) }).to_json();
        env.mention(&table, &value(&plain));
        env.mention(&table, &value(&quoted));
        assert!(value(&quoted).contains("\\\""), "the quote is written escaped in the json");
        assert_eq!(env.collect().deleted, 0);
        assert!(env.exists(&plain) && env.exists(&quoted));
    });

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

    both!(each_rule_alone_keeps_a_file_and_a_file_nothing_keeps_goes, |env| {
        let finished = env.run_id();
        let open = env.run_id();
        env.set_run(&finished, "completed");
        env.set_run(&open, "running");
        let table = env.add_table(false);
        let young = env.stored("young.txt", 2 * HOUR, Some(&finished));
        let young_no_run = env.stored("young2.txt", 2 * HOUR, None);
        let run_open = env.stored("open.txt", 30 * HOUR, Some(&open));
        let mentioned = env.stored("mentioned.txt", 30 * HOUR, Some(&finished));
        env.mention(&table, &mentioned.file_id);
        let no_run_mentioned = env.stored("m2.txt", 30 * HOUR, None);
        env.mention(&table, &no_run_mentioned.file_id);
        let nothing = env.stored("nothing.txt", 30 * HOUR, Some(&finished));
        let no_run_old = env.stored("norun.txt", 30 * HOUR, None);
        let done = env.collect();
        assert_eq!(done.deleted, 2);
        for kept in [&young, &young_no_run, &run_open, &mentioned, &no_run_mentioned] {
            assert!(env.exists(kept) && env.has_row(kept), "{}", kept.file_id);
        }
        for gone in [&nothing, &no_run_old] {
            assert!(!env.exists(gone) && !env.has_row(gone), "{}", gone.file_id);
        }
    });

    both!(a_vendor_copy_goes_a_day_after_it_was_made_though_mentioned_and_a_pending_row_too, |env| {
        let table = env.add_table(false);
        let young_copy = env.copy_for_a_vendor(2 * HOUR);
        let copy = env.copy_for_a_vendor(25 * HOUR);
        env.mention(&table, &copy.file_id);
        let young_pending = env.pending(2 * HOUR);
        let pending = env.pending(25 * HOUR);
        let done = env.collect();
        assert_eq!(done.deleted, 2);
        assert!(env.exists(&young_copy) && env.has_row(&young_copy) && env.has_row(&young_pending));
        assert!(!env.exists(&copy) && !env.has_row(&copy) && !env.has_row(&pending));
    });

    both!(an_id_that_begins_another_id_neither_keeps_nor_collects_the_wrong_file, |env| {
        let short = StoredFile { file_id: "fake://1".into(), stored_at: NOW - 30 * HOUR, run: None, size: 1, from: None, kind: FileKind::Stored };
        let long = StoredFile { file_id: "fake://10".into(), ..short.clone() };
        let table = env.add_table(false);
        env.mention(&table, "{\"objectUri\":\"fake://10\"}");
        let snapshot = env.database.snapshot().unwrap();
        assert!(snapshot.mentioned(&long.file_id).unwrap());
        assert!(!snapshot.mentioned(&short.file_id).unwrap(), "fake://1 is not mentioned by fake://10");
        env.mention(&table, "{\"objectUri\":\"fake://1\"}");
        let snapshot = env.database.snapshot().unwrap();
        assert!(snapshot.mentioned(&short.file_id).unwrap());
    });

    both!(a_mention_added_after_the_search_and_before_the_delete_keeps_the_file, |env| {
        let run = env.run_id();
        env.set_run(&run, "completed");
        let file = env.stored("a.txt", 30 * HOUR, Some(&run));
        let table = env.add_table(false);
        let mention = |row: &StoredFile| env.mention(&table, &row.file_id);
        let (done, out) = env.collect_with(NOW, false, Some(&mention));
        assert_eq!((done.deleted, done.kept_at_the_second_look), (0, 1), "{out}");
        assert!(env.exists(&file) && env.has_row(&file));
    });

    both!(two_collectors_at_once_are_one_after_the_other, |env| {
        let first = env.database.hold().unwrap();
        let second = env.database.hold().err().expect("a second collector is refused");
        assert!(second.contains("another collector"), "{second}");
        drop(first);
        assert!(env.database.hold().is_ok());
    });

    both!(a_store_failure_keeps_the_row_and_the_next_file_goes_on, |env| {
        let blocked = env.stored("a.txt", 30 * HOUR, None);
        // A directory where the file should be: removing it fails.
        let path = env.dir.join("files").join(&blocked.file_id);
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir_all(path.join("inside")).unwrap();
        let other = env.stored("b.txt", 29 * HOUR, None);
        let (done, out) = env.collect_at(NOW, false);
        assert_eq!((done.failed, done.deleted), (1, 1), "{out}");
        assert!(env.has_row(&blocked), "the row stays while the file could not be deleted");
        assert!(!env.has_row(&other));
        assert!(out.contains("its row is kept") && out.contains("1 failed"), "{out}");
    });

    both!(a_dry_run_lists_what_it_would_delete_and_deletes_nothing, |env| {
        let run = env.run_id();
        env.set_run(&run, "completed");
        let file = env.stored("a.txt", 30 * HOUR, Some(&run));
        let (done, out) = env.collect_at(NOW, true);
        assert_eq!(done.deleted, 1);
        assert!(out.contains("would delete") && out.contains(&file.file_id) && out.contains("its run finished"), "{out}");
        assert!(env.exists(&file) && env.has_row(&file));
    });

    both!(the_tenants_total_frees_when_a_collection_deletes_and_it_can_store_again, |env| {
        let spec_documents = Documents::new(&env.dir).with_tenant_limit(10).with_rows(Rows::Table(StoredFiles::open(&match &env.sql {
            Sql::Sqlite(path) => StoreSpec::Sqlite(path.clone()),
            #[cfg(feature = "postgres")]
            Sql::Postgres(url) => StoreSpec::Postgres { url: url.clone(), tenant: env.tenant.clone() },
        }).unwrap()));
        spec_documents.put(&env.tenant, b"123456", "a.txt", "text/plain").unwrap();
        assert!(spec_documents.put(&env.tenant, b"123456", "b.txt", "text/plain").is_err(), "the tenant is at its total");
        let mut out = Vec::new();
        let collecting = Collecting { database: &env.database, documents: &spec_documents, tenant: &env.tenant, now_ms: crate::limiter::now_ms() + 30 * HOUR, dry_run: false, speak_only_of_work: false, between: None };
        assert_eq!(collect(&collecting, &mut out).unwrap().deleted, 1);
        spec_documents.put(&env.tenant, b"123456", "b.txt", "text/plain").unwrap();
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
            std::os::unix::fs::symlink(env.dir.join("state.db"), &link).unwrap();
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
        assert!(std::fs::symlink_metadata(&link).is_ok() && env.dir.join("state.db").exists());
    });

    both!(a_stored_file_a_user_named_like_a_partial_write_is_never_swept_as_one, |env| {
        let run = env.run_id();
        env.set_run(&run, "completed");
        let name = format!(".partial-{}", uuid::Uuid::new_v4());
        let mentioned = env.stored(&name, 25 * HOUR, Some(&run));
        let unmentioned = env.stored(&name, 25 * HOUR, Some(&run));
        let table = env.add_table(false);
        env.mention(&table, &mentioned.file_id);
        let (done, out) = env.collect_at(NOW, false);
        assert_eq!(done.partial_writes, 0, "{out}");
        assert!(env.exists(&mentioned) && env.has_row(&mentioned));
        // The unmentioned one follows the ordinary rule, and that rule alone removes it.
        assert!(!env.exists(&unmentioned) && !env.has_row(&unmentioned), "{out}");
    });

    #[test]
    fn the_rule_for_each_kind_of_row() {
        let env = Env::sqlite();
        let finished = env.run_id();
        let open = env.run_id();
        let gone = env.run_id();
        env.set_run(&finished, "completed");
        env.set_run(&open, "running");
        let table = env.add_table(false);
        let snapshot_of = |env: &Env| env.database.snapshot().unwrap();
        let row = |kind, run: Option<&str>, age: i64, id: &str| StoredFile { file_id: id.into(), stored_at: NOW - age, run: run.map(str::to_string), size: 1, from: None, kind };
        let stored = |run: Option<&str>, age, id: &str| row(FileKind::Stored, run, age, id);
        env.mention(&table, "mentioned-id");
        let cases = [
            ("young", stored(Some(&finished), 1 * HOUR, "x1"), Verdict::Keep(Why::Young)),
            ("open run", stored(Some(&open), 30 * HOUR, "x2"), Verdict::Keep(Why::RunOpen)),
            ("mentioned", stored(Some(&finished), 30 * HOUR, "mentioned-id"), Verdict::Keep(Why::Mentioned)),
            ("finished unmentioned", stored(Some(&finished), 30 * HOUR, "x3"), Verdict::Collect(Why::RunFinishedUnmentioned)),
            ("run record gone", stored(Some(&gone), 30 * HOUR, "x4"), Verdict::Collect(Why::RunRecordGoneUnmentioned)),
            ("no run, old, unmentioned", stored(None, 30 * HOUR, "x5"), Verdict::Collect(Why::NoRunUnmentioned)),
            ("no run, old, mentioned", stored(None, 30 * HOUR, "mentioned-id"), Verdict::Keep(Why::Mentioned)),
            ("no run, young", stored(None, 1 * HOUR, "x6"), Verdict::Keep(Why::Young)),
            ("vendor copy, old, mentioned", row(FileKind::VendorCopy, None, 30 * HOUR, "mentioned-id"), Verdict::Collect(Why::VendorCopyExpired)),
            ("vendor copy, young", row(FileKind::VendorCopy, None, 1 * HOUR, "x7"), Verdict::Keep(Why::Young)),
            ("pending, old", stored(Some(&open), 30 * HOUR, "lf-pending:x"), Verdict::Collect(Why::PendingExpired)),
            ("pending, young", stored(None, 1 * HOUR, "lf-pending:y"), Verdict::Keep(Why::Young)),
        ];
        for (name, row, expected) in cases {
            assert_eq!(decide(&*snapshot_of(&env), "local", &row, NOW).unwrap(), expected, "{name}");
        }
    }

    #[test]
    fn a_match_inside_a_longer_id_is_not_a_mention() {
        let id = |text: &str| Spelling { text: text.into(), whole: Whole::Id };
        assert!(holds("{\"objectUri\":\"s3://b/k\"}", &id("s3://b/k")));
        assert!(holds("lf-files:movement-files/local/u/a.txt", &id("movement-files/local/u/a.txt")));
        assert!(!holds("s3://b/k2", &id("s3://b/k")));
        assert!(!holds("s3://b/k.pdf", &id("s3://b/k")));
        assert!(holds("see s3://b/k. Next", &id("s3://b/k")), "a full stop ends a sentence, and keeping is the cautious answer");
        assert!(!holds("xs3://b/k", &id("s3://b/k")));
        let uuid = Spelling { text: "6c66206c-6f63-4061-8c00-000000000001".into(), whole: Whole::Uuid };
        assert!(holds("a/6c66206c-6f63-4061-8c00-000000000001/b", &uuid));
        assert!(!holds("6c66206c-6f63-4061-8c00-0000000000011", &uuid));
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
                    "manifest" => Js::Obj(obj! { "ok" => Js::Bool(true), "result" => crate::slot_server::manifest("acme_files", "files", methods) }),
                    _ if delete_answer == "ok" => Js::Obj(obj! { "ok" => Js::Bool(true), "result" => Js::Null }),
                    _ => Js::Obj(obj! { "ok" => Js::Bool(false), "error" => Js::Obj(obj! { "code" => Js::str(delete_answer), "message" => Js::str("no") }) }),
                }
                .to_json();
                write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}", answer.len()).unwrap();
            }
        });
        let process = crate::core::ProcessModule { dir: PathBuf::from("."), command: Vec::new(), env: Default::default(), url: Some(url), auth_field: None };
        (crate::slot_client::SlotClient::start("files", "acme_files", &process, &Default::default()).unwrap(), log)
    }

    fn held_in_a_module(env: &Env, module: crate::slot_client::SlotClient, uris: &[&str]) -> (Documents, Vec<StoredFile>) {
        let rows = uris
            .iter()
            .map(|uri| {
                let row = StoredFile { file_id: (*uri).into(), stored_at: NOW - 30 * HOUR, run: None, size: 3, from: None, kind: FileKind::Stored };
                env.database.table.record(&env.tenant, &row, u64::MAX).unwrap();
                row
            })
            .collect();
        (Documents::with_module(&env.dir, Some(module)), rows)
    }

    fn collect_through(env: &Env, documents: &Documents, dry_run: bool) -> (Collected, String) {
        let mut out = Vec::new();
        let collecting = Collecting { database: &env.database, documents, tenant: &env.tenant, now_ms: NOW, dry_run, speak_only_of_work: false, between: None };
        let done = collect(&collecting, &mut out).unwrap();
        (done, String::from_utf8(out).unwrap())
    }

    #[test]
    fn a_files_module_is_asked_to_delete_with_the_object_uri_and_the_rows_tenant_and_not_found_counts_as_done() {
        for answer in ["ok", "not_found"] {
            let env = Env::sqlite();
            let (module, log) = fake_module(&["files.put", "files.owns", "files.open", "files.delete"], answer);
            let (documents, rows) = held_in_a_module(&env, module, &["fake://1", "fake://10"]);
            let (done, out) = collect_through(&env, &documents, false);
            assert_eq!(done.deleted, 2, "{answer}: {out}");
            assert_eq!(*log.lock().unwrap(), ["manifest", "files.delete fake://1 local", "files.delete fake://10 local"]);
            assert!(rows.iter().all(|row| !env.has_row(row)));
        }
    }

    #[test]
    fn any_other_failure_of_the_modules_delete_keeps_the_row() {
        let env = Env::sqlite();
        let (module, _) = fake_module(&["files.put", "files.delete"], "refused");
        let (documents, rows) = held_in_a_module(&env, module, &["fake://1"]);
        let (done, out) = collect_through(&env, &documents, false);
        assert_eq!((done.deleted, done.failed), (0, 1), "{out}");
        assert!(env.has_row(&rows[0]));
    }

    #[test]
    fn a_files_module_without_delete_has_nothing_deleted_no_row_deleted_and_the_run_says_so_once() {
        let env = Env::sqlite();
        let (module, log) = fake_module(&["files.put", "files.owns", "files.open"], "ok");
        let (documents, rows) = held_in_a_module(&env, module, &["fake://1", "fake://2"]);
        let pending = env.pending(30 * HOUR);
        let (done, out) = collect_through(&env, &documents, false);
        assert_eq!((done.deleted, done.held_without_delete), (1, 2), "{out}");
        assert_eq!(out.matches("so nothing is deleted from it").count(), 1, "{out}");
        assert_eq!(*log.lock().unwrap(), ["manifest"]);
        assert!(rows.iter().all(|row| env.has_row(row)));
        assert!(!env.has_row(&pending), "a pending row names no object, so only its row goes");
    }

    #[test]
    fn a_dry_run_asks_the_files_module_nothing() {
        let env = Env::sqlite();
        let (module, log) = fake_module(&["files.put", "files.delete"], "ok");
        let (documents, rows) = held_in_a_module(&env, module, &["fake://1"]);
        let (done, out) = collect_through(&env, &documents, true);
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
        let (done, out) = env.collect_at(NOW, false);
        assert_eq!((done.deleted, done.failed), (0, 4), "{out}");
        assert!(outside.exists());
    }

    #[test]
    fn the_operator_lines_escape_what_a_module_chose() {
        let env = Env::sqlite();
        let (module, _) = fake_module(&["files.put", "files.delete"], "ok");
        let (documents, _) = held_in_a_module(&env, module, &["fake://a\nb"]);
        let (_, out) = collect_through(&env, &documents, false);
        assert!(out.contains("fake://a\\nb") && !out.contains("a\nb"), "{out}");
    }
}
