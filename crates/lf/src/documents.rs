//! The document store's local backend: the project's `.lf/files/` folder
//! (files=@builtin/local, the files slot's module). A stored
//! document's handle is `lf-files:<key>`, its key the path under
//! `.lf/files/`. Exposing a file (for an external that fetches it across the
//! JSON wire) copies it under `exposed/` and serves it at `/files/<id>`:
//! from `listen-fire serve`'s own listener while it serves, else from a loopback
//! listener of its own that lives as long as the process. The local
//! stand-in for the hosted API's short-lived blob route.

use std::sync::OnceLock;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

#[cfg(feature = "serve")]
use tokio::net::TcpListener;

#[cfg(feature = "serve")]
use crate::http::Response;

use crate::json::{Js, Obj};
use crate::obj;
use crate::stored_files::{FileKind, FindFrom, PENDING_PREFIX, Recorded, StoredFile, StoredFiles, VendorHandle};

/// One line for the operator's stderr. A store failure's text can carry what a module chose (a file
/// name, an object URI), so it is printed escaped: a newline in it stays inside the line.
pub(crate) fn operator_line(text: &str) -> String {
    format!("listen-fire: {}", text.escape_debug())
}

const HANDLE_PREFIX: &str = "lf-files:";
const EXPOSED: &str = "exposed";

const TEAM_FOLDER: &str = "movement-files";

/// `teamDocumentKeyPrefix`.
fn team_prefix(tenant: &str) -> String {
    format!("{TEAM_FOLDER}/{tenant}")
}

/// The handle names a file this store made when a program put bytes in it: `movement-files/<tenant>/<id>/<name>`, the id one this store drew for that put. Two runs that put the same bytes give two such handles, so a handle of this kind says nothing of what a program did. A comparison that goes by name, type and size instead cannot tell two such files of the same name, type and size but different bytes apart.
pub fn made_by_a_put(object_uri: &str) -> bool {
    key_of(object_uri).is_some_and(|key| matches!(key.split('/').collect::<Vec<_>>().as_slice(), [TEAM_FOLDER, _, id, _] if uuid::Uuid::parse_str(id).is_ok()))
}

pub struct Documents {
    root: PathBuf,
    /// The port exposed files are fetched from: `listen-fire serve`'s, or this
    /// store's own listener's once something was exposed.
    serving: OnceLock<u16>,
    /// The files slot's module when it is not listen-fire's folder: documents are
    /// put, owned and opened through it (docs/contracts/files-slot.md);
    /// exposing a file for an external still copies it here.
    module: Option<FilesModule>,
    rows: Rows,
    tenant_limit: u64,
    /// Each put of an installed module writes what the module itself answered (`OwnPutAnswer`): the files bridge's alone.
    tells_put_answers: bool,
}

/// The files role's module, when it is not listen-fire's own folder.
pub enum FilesModule {
    /// A module run as a process or reached at its URL: it names each file it keeps by a handle of its own.
    Process(crate::slot_client::SlotClient),
    /// An installed module: it keeps each file under the key the host builds (crate::files_role).
    Installed(crate::slot_client::SlotClient),
}

impl FilesModule {
    pub fn client(&self) -> &crate::slot_client::SlotClient {
        match self {
            FilesModule::Process(client) | FilesModule::Installed(client) => client,
        }
    }

    fn installed(&self) -> Option<&crate::slot_client::SlotClient> {
        match self {
            FilesModule::Installed(client) => Some(client),
            FilesModule::Process(_) => None,
        }
    }

    /// The most bytes of one file it is sent: a process's fixed 16 MiB, an installed module's the role cap.
    fn file_cap(&self) -> u64 {
        match self {
            FilesModule::Process(_) => MODULE_FILE_BYTES,
            FilesModule::Installed(_) => crate::role_contract::file_max_bytes(),
        }
    }

    fn too_large(&self, name: &str, bytes: u64) -> StoreError {
        match self {
            FilesModule::Process(client) => over_the_module_limit(client.module_name(), bytes),
            FilesModule::Installed(_) => StoreError::TooLarge(crate::role_contract::FileTooLarge { file: Some(name), bytes, max: self.file_cap() }.text()),
        }
    }
}

/// Where every stored file is recorded.
pub enum Rows {
    Table(StoredFiles),
    /// A store that keeps no such table (a store module): files are stored, and no tenant total is
    /// held. So is the local files module's own store, whose host records the file.
    NoTable,
}

/// One file's most bytes.
pub const MAX_FILE_BYTES: u64 = 104_857_600;
/// One file's most bytes through a files module, which is called with base64.
pub const MODULE_FILE_BYTES: u64 = 16_777_216;
/// A tenant's stored files, summed, unless the store is given another limit. A
/// constant: lf.yaml has no files section, and a key would need its page.
pub const TENANT_BYTES: u64 = 10 * 1024 * 1024 * 1024;
/// How much of a file is read at once.
pub const CHUNK_BYTES: usize = 65_536;

/// The folder, directly in the store's root, a file is written in until it is whole. Every stored file's key
/// begins `movement-files/` or `exposed/`, so no tenant's folder and no stored file can be this folder or lie in it,
/// whatever a user names a file; it is on the root's own file system, so the rename into place stays atomic.
const WRITING: &str = ".writing";
const NOT_STORED: &str = "is not a stored document of this project";

/// A refusal is the store holding its limits or its tenant lines: a caller
/// shows it as said. A failure is something that went wrong under the call.
#[derive(Debug, PartialEq, Eq)]
pub enum StoreError {
    /// A refusal whose text names no host path (the caller's own request, or what a files module answered), so it is handed on as it is.
    Refused(String),
    /// A files module's own refusal or odd answer: the run and its record are told it as it is, the module that asked for the put is told only that the store failed.
    FilesModule(String),
    /// A file past a size limit (its own, a module's, or what a caller collects).
    TooLarge(String),
    /// A file the store has no copy of. The text names the host's folder, for the operator only.
    Missing(String),
    Failed(String),
}

impl StoreError {
    /// The same refusal, its text followed by `more`.
    fn followed_by(self, more: &str) -> StoreError {
        match self {
            StoreError::Refused(message) => StoreError::Refused(format!("{message}; {more}")),
            StoreError::FilesModule(message) => StoreError::FilesModule(format!("{message}; {more}")),
            StoreError::TooLarge(message) => StoreError::TooLarge(format!("{message}; {more}")),
            StoreError::Missing(message) => StoreError::Missing(format!("{message}; {more}")),
            StoreError::Failed(message) => StoreError::Failed(format!("{message}; {more}")),
        }
    }

    pub fn message(&self) -> &str {
        match self {
            StoreError::Refused(message) | StoreError::FilesModule(message) | StoreError::TooLarge(message) | StoreError::Missing(message) | StoreError::Failed(message) => message,
        }
    }

    /// The text for whoever the failure is handed to (a run, a module): a refusal of its own request or a limit
    /// says what it was, any other failure names the host's folders, so it says only that the store failed and the
    /// full text goes to the operator's log, once.
    pub(crate) fn for_the_run(&self, doing: &str) -> String {
        match self {
            StoreError::Refused(message) | StoreError::FilesModule(message) | StoreError::TooLarge(message) => message.clone(),
            StoreError::Missing(full) | StoreError::Failed(full) => without_the_path(doing, full),
        }
    }
}

fn store_failure_line(doing: &str, full: &str) -> String {
    operator_line(&format!("the file store failed {doing}: {full}"))
}

/// The plain text of a store failure, and the full text to the operator's log.
pub(crate) fn without_the_path(doing: &str, full: &str) -> String {
    eprintln!("{}", store_failure_line(doing, full));
    format!("the file store failed {doing}; the operator's log has the detail")
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message())
    }
}

impl From<StoreError> for String {
    fn from(error: StoreError) -> String {
        match error {
            StoreError::Refused(message) | StoreError::FilesModule(message) | StoreError::TooLarge(message) | StoreError::Missing(message) | StoreError::Failed(message) => message,
        }
    }
}

impl From<String> for StoreError {
    fn from(message: String) -> StoreError {
        StoreError::Failed(message)
    }
}

pub(crate) fn over_the_limit(name: &str) -> StoreError {
    StoreError::TooLarge(format!("the file \"{name}\" is over the limit of {MAX_FILE_BYTES} bytes"))
}

fn over_the_module_limit(module: &str, bytes: u64) -> StoreError {
    StoreError::TooLarge(format!("the files module \"{module}\" takes a file of at most {MODULE_FILE_BYTES} bytes; this one is {bytes}"))
}

fn over_the_total(would_hold: u64, limit: u64) -> StoreError {
    StoreError::Refused(format!("this tenant's stored files would hold {would_hold} bytes; it may hold {limit}"))
}

fn not_the_declared_size(name: &str, declared: u64, arrived: &str) -> StoreError {
    StoreError::Refused(format!("the file \"{name}\" was declared to be {declared} bytes, but {arrived} arrived"))
}

/// A file's bytes as they arrive or leave, one chunk at a time.
#[allow(async_fn_in_trait)]
pub trait Chunks {
    /// The next chunk; none at the end. An error ends the stream.
    async fn next(&mut self) -> Option<Result<Vec<u8>, String>>;
}

/// A stored file read back in chunks of `CHUNK_BYTES`.
pub enum FileChunks {
    Folder(std::fs::File),
    /// A files module answers whole (at most `MODULE_FILE_BYTES`); its answer is handed on in chunks.
    Held { bytes: Vec<u8>, at: usize },
}

impl Chunks for FileChunks {
    async fn next(&mut self) -> Option<Result<Vec<u8>, String>> {
        match self {
            FileChunks::Folder(file) => {
                let mut chunk = vec![0u8; CHUNK_BYTES];
                let mut filled = 0;
                while filled < CHUNK_BYTES {
                    match file.read(&mut chunk[filled..]) {
                        Ok(0) => break,
                        Ok(n) => filled += n,
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                        Err(e) => return Some(Err(e.to_string())),
                    }
                }
                chunk.truncate(filled);
                (filled > 0).then_some(Ok(chunk))
            }
            FileChunks::Held { bytes, at } => {
                let end = (*at + CHUNK_BYTES).min(bytes.len());
                let chunk = bytes[*at..end].to_vec();
                *at = end;
                (!chunk.is_empty()).then_some(Ok(chunk))
            }
        }
    }
}

/// A whole file's bytes from its chunks, the one place a caller that needs them
/// whole reads a file: past `limit` it refuses, by the file's name.
pub async fn collect<C: Chunks>(mut chunks: C, name: &str, limit: u64) -> Result<Vec<u8>, StoreError> {
    let mut whole = Vec::new();
    while let Some(chunk) = chunks.next().await {
        let chunk = chunk.map_err(StoreError::Failed)?;
        if (whole.len() + chunk.len()) as u64 > limit {
            return Err(StoreError::TooLarge(format!("the file \"{name}\" is over the {limit} bytes this module collects")));
        }
        whole.extend_from_slice(&chunk);
    }
    Ok(whole)
}

/// What `put_stream` is given.
pub struct PutStream<'a, C: Chunks> {
    pub tenant: &'a str,
    pub name: &'a str,
    pub content_type: &'a str,
    /// The size the sender declared: a stream of another length is refused.
    pub size: Option<u64>,
    pub run: Option<&'a str>,
    pub chunks: C,
}

/// What `put_bytes` is given.
pub struct PutBytes<'a> {
    pub tenant: &'a str,
    pub name: &'a str,
    pub content_type: &'a str,
    pub run: Option<&'a str>,
    pub bytes: &'a [u8],
}

/// What `expose` is given.
pub struct Expose<'a> {
    pub tenant: &'a str,
    pub name: &'a str,
    pub content_type: Option<&'a str>,
    pub bytes: &'a [u8],
}

/// An exposed copy, with the type it was stored under.
pub struct ExposedFile {
    pub bytes: Vec<u8>,
    pub content_type: String,
}

#[derive(Clone, Copy)]
enum Place {
    Stored,
    VendorCopy,
}

struct Making<'a> {
    tenant: &'a str,
    name: &'a str,
    content_type: &'a str,
    run: Option<&'a str>,
    declared: Option<u64>,
    place: Place,
}

/// A file put through a files module: the key the host built for it, and its bytes, whole.
struct ModulePut<'a> {
    making: &'a Making<'a>,
    key: &'a str,
    size: u64,
    bytes: &'a [u8],
}

/// Said of a put that failed before the module was asked: it stored nothing.
const NOTHING_STORED: &str = "nothing was stored";

/// Said of a put to an installed files module that failed after the module was asked, unless the module
/// answered the failure itself.
pub(crate) const MAY_HAVE_STORED: &str = "the file may have been stored, so its row is kept and `listen-fire files collect` deletes it";

/// What an installed files module itself answered one put, as the files bridge (`--contract-files-slot`) writes it to its
/// error output: the kit judges a module by its own answer, which the host's sentence for a failed put does not tell apart
/// from one the host decided (a wrong key, junk, a trap, its own deadline). A run never writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OwnPutAnswer {
    /// `{ key }` for the key asked.
    Stored,
    /// An error answer of the module's own, by one of the contract's codes (`files_role::CONTRACT_CODES`).
    RefusedAs(&'static str),
    /// An error answer of the module's own by a code the contract does not name: only how long the code was.
    RefusedAsOther { length: usize },
    /// `{ key }` for another key than the one asked.
    AnotherKey,
    /// An answer that is not `{ key }`.
    NotAKey,
    /// None: the host stopped waiting for it.
    HostGaveUp,
    /// None: the module was not reached, trapped, answered outside the protocol, or was never sent the put.
    None,
}

const OWN_PUT_ANSWER: &str = "listen-fire: the files module's own answer to files.put of ";

impl OwnPutAnswer {
    pub(crate) fn of(key: &str, answer: &Result<Js, crate::slot_client::SlotError>) -> OwnPutAnswer {
        match answer {
            Err(e) if e.decided() == crate::slot_client::Decided::ByTheModule => match crate::files_role::CONTRACT_CODES.iter().find(|named| **named == e.code) {
                Some(named) => OwnPutAnswer::RefusedAs(named),
                None => OwnPutAnswer::RefusedAsOther { length: e.code.chars().count() },
            },
            Err(e) if e.host_gave_up() => OwnPutAnswer::HostGaveUp,
            Err(_) => OwnPutAnswer::None,
            Ok(answer) => match answer.get("key").and_then(Js::as_str) {
                Some(answered) if answered == crate::files_role::module_key(key) => OwnPutAnswer::Stored,
                Some(_) => OwnPutAnswer::AnotherKey,
                None => OwnPutAnswer::NotAKey,
            },
        }
    }

    /// The words of the line, which a module's text never enters: the host's own names, or a number.
    fn said(&self) -> String {
        match self {
            OwnPutAnswer::Stored => "{ key }, for the key asked".into(),
            OwnPutAnswer::RefusedAs(code) => format!("refused as {code}"),
            OwnPutAnswer::RefusedAsOther { length } => format!("refused as a code the contract does not name, {length} characters long"),
            OwnPutAnswer::AnotherKey => "{ key }, for another key than the one asked".into(),
            OwnPutAnswer::NotAKey => "an answer that is not { key }".into(),
            OwnPutAnswer::HostGaveUp => "none: the host stopped waiting for it".into(),
            OwnPutAnswer::None => "none: it trapped, was not reached, answered outside the protocol, or was never sent the put".into(),
        }
    }

    pub(crate) fn line(&self, handle: &str) -> String {
        format!("{OWN_PUT_ANSWER}{handle}: {}", self.said())
    }

    /// The handle and the answer of the last put a files bridge wrote in `logged`.
    pub(crate) fn last_in(logged: &str) -> Option<(String, OwnPutAnswer)> {
        logged.lines().rev().find_map(|line| {
            let (handle, said) = line.strip_prefix(OWN_PUT_ANSWER)?.split_once(": ")?;
            // Only a line that is exactly what the bridge writes counts, so a text that merely looks like one is read as none.
            let named = crate::files_role::CONTRACT_CODES.iter().map(|code| OwnPutAnswer::RefusedAs(*code));
            let other = said.strip_prefix("refused as a code the contract does not name, ").and_then(|rest| rest.strip_suffix(" characters long")).and_then(|length| length.parse().ok()).map(|length| OwnPutAnswer::RefusedAsOther { length });
            let answer = [OwnPutAnswer::Stored, OwnPutAnswer::AnotherKey, OwnPutAnswer::NotAKey, OwnPutAnswer::HostGaveUp, OwnPutAnswer::None].into_iter().chain(named).chain(other).find(|answer| answer.said() == said)?;
            Some((handle.to_string(), answer))
        })
    }
}

/// The file being written. It removes itself when dropped, so a call that ends
/// by failing or by its future being dropped leaves no half written file.
struct Part {
    path: PathBuf,
    file: Option<std::fs::File>,
    /// The file's own folder, made for it alone: taken away again when nothing was stored in it.
    own_folder: Option<PathBuf>,
}

/// Makes `folder` (below `root`) one component at a time, never following a link: each component that is
/// there must be a real folder, or nothing more is made and the error names what was found. With `make` false
/// nothing is created and a missing component ends the check (a read of what is not there).
fn plain_folders(root: &Path, folder: &Path, make: bool) -> Result<(), StoreError> {
    let below = folder.strip_prefix(root).map_err(|_| StoreError::Failed(format!("{} is not below the store's folder", folder.display())))?;
    let mut at = root.to_path_buf();
    for component in below.components() {
        at.push(component);
        match std::fs::symlink_metadata(&at) {
            Ok(m) if m.is_dir() => {}
            Ok(m) => {
                let kind = if m.file_type().is_symlink() { "a link" } else { "not a folder" };
                return Err(StoreError::Failed(format!("{} is {kind} where a folder belongs, so nothing is written or read through it", at.display())));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && !make => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => match std::fs::create_dir(&at) {
                Ok(()) => {}
                // Made by another put meanwhile: it must still be a real folder.
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && std::fs::symlink_metadata(&at).is_ok_and(|m| m.is_dir()) => {}
                Err(e) => return Err(StoreError::Failed(format!("{}: {e}", at.display()))),
            },
            Err(e) => return Err(StoreError::Failed(format!("{}: {e}", at.display()))),
        }
    }
    Ok(())
}

impl Part {
    /// `root` is the store's root and `destination` the path the file will be renamed to.
    fn create(root: &Path, destination: &Path, own_folder: bool) -> Result<Part, StoreError> {
        Part::create_with(root, destination, own_folder, |path| std::fs::File::create(path))
    }

    /// `make` creates the file at the path given; split out so a failing create can be tried.
    fn create_with(root: &Path, destination: &Path, own_folder: bool, make: impl FnOnce(&Path) -> std::io::Result<std::fs::File>) -> Result<Part, StoreError> {
        let folder = root.join(WRITING);
        std::fs::create_dir_all(root).map_err(|e| StoreError::Failed(format!("{}: {e}", root.display())))?;
        plain_folders(root, &folder, true)?;
        let own = destination.parent().ok_or_else(|| StoreError::Failed(format!("{}: no folder", destination.display())))?;
        plain_folders(root, own, true)?;
        // Armed before the file is made, so a create that fails takes the folder away again.
        let mut part = Part { path: folder.join(uuid::Uuid::new_v4().to_string()), file: None, own_folder: own_folder.then(|| own.to_path_buf()) };
        part.file = Some(make(&part.path).map_err(|e| StoreError::Failed(format!("{}: {e}", part.path.display())))?);
        Ok(part)
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        self.file.take();
        let _ = std::fs::remove_file(&self.path);
        if let Some(folder) = &self.own_folder {
            let _ = std::fs::remove_dir(folder);
        }
    }
}

enum Destination {
    Folder(Part),
    Module(Vec<u8>),
}

/// The most bytes of a stored file's content type, as for a file an adapter puts.
const CONTENT_TYPE_BYTES: usize = 255;

/// Why a put's content type is refused, if it is.
fn content_type_refused(name: &str, content_type: &str) -> Option<String> {
    if content_type.len() > CONTENT_TYPE_BYTES {
        return Some(format!("the content type of the file \"{name}\" is at most {CONTENT_TYPE_BYTES} bytes; this one is {}", content_type.len()));
    }
    content_type.chars().any(char::is_control).then(|| format!("the content type of the file \"{name}\" holds a control character, such as a line break"))
}

/// One file being stored: its bytes counted as they arrive, its limits held
/// before and while they do.
struct Writing<'a> {
    store: &'a Documents,
    making: Making<'a>,
    key: String,
    destination: Destination,
    written: u64,
}

impl<'a> Writing<'a> {
    fn begin(store: &'a Documents, making: Making<'a>) -> Result<Writing<'a>, StoreError> {
        // A plugin's file and an adapter's answer name the content type too, and a files module sends it on as a header.
        if let Some(refused) = content_type_refused(making.name, making.content_type) {
            return Err(StoreError::Refused(refused));
        }
        let id = uuid::Uuid::new_v4().to_string();
        let key = match making.place {
            Place::Stored => stored_key(making.tenant, &id, &path_segment(making.name)).map_err(StoreError::Refused)?,
            Place::VendorCopy => format!("{EXPOSED}/{id}"),
        };
        let module = match making.place {
            Place::Stored => store.module.as_ref(),
            Place::VendorCopy => None,
        };
        if let Some(declared) = making.declared {
            if declared > MAX_FILE_BYTES {
                return Err(over_the_limit(making.name));
            }
            if let Some(module) = module
                && declared > module.file_cap()
            {
                return Err(module.too_large(making.name, declared));
            }
            store.within_the_tenants_total(making.tenant, declared)?;
        }
        let destination = match module {
            Some(_) => Destination::Module(Vec::new()),
            None => Destination::Folder(Part::create(&store.root, &store.root.join(&key), matches!(making.place, Place::Stored))?),
        };
        Ok(Writing { store, making, key, destination, written: 0 })
    }

    fn append(&mut self, chunk: &[u8]) -> Result<(), StoreError> {
        self.written += chunk.len() as u64;
        if self.written > MAX_FILE_BYTES {
            return Err(over_the_limit(self.making.name));
        }
        if let Some(declared) = self.making.declared
            && self.written > declared
        {
            return Err(not_the_declared_size(self.making.name, declared, "more"));
        }
        let store = self.store;
        match &mut self.destination {
            Destination::Module(held) => {
                let module = store.module.as_ref().ok_or_else(|| StoreError::Failed("the files module is gone".into()))?;
                if self.written > module.file_cap() {
                    return Err(module.too_large(self.making.name, self.written));
                }
                held.extend_from_slice(chunk);
                Ok(())
            }
            Destination::Folder(part) => {
                let file = part.file.as_mut().ok_or_else(|| StoreError::Failed("the file was already finished".into()))?;
                file.write_all(chunk).map_err(|e| StoreError::Failed(format!("{}: {e}", part.path.display())))
            }
        }
    }

    fn of_the_declared_size(&self) -> Result<(), StoreError> {
        match self.making.declared {
            Some(declared) if self.written != declared => Err(not_the_declared_size(self.making.name, declared, &self.written.to_string())),
            _ => Ok(()),
        }
    }

    /// `finish`, where a files module is put to while the caller's runtime runs its other tasks (the lease's
    /// renewal among them), instead of blocking the thread for the whole call.
    async fn finish_awaited(self) -> Result<(Obj, String), StoreError> {
        if let Destination::Module(_) = self.destination {
            self.of_the_declared_size()?;
            let Writing { store, making, key, destination, written } = self;
            if let Destination::Module(bytes) = destination {
                return store.put_through_module_awaited(&ModulePut { making: &making, key: &key, size: written, bytes: &bytes }).await;
            }
            unreachable!("matched as a module put above");
        }
        self.finish()
    }

    /// The file whole: its descriptor, and the id its row is under.
    fn finish(self) -> Result<(Obj, String), StoreError> {
        self.of_the_declared_size()?;
        let Writing { store, making, key, destination, written } = self;
        let mut part = match destination {
            Destination::Module(bytes) => return store.put_through_module(&ModulePut { making: &making, key: &key, size: written, bytes: &bytes }),
            Destination::Folder(part) => part,
        };
        drop(part.file.take());
        let path = store.root.join(&key);
        // Checked again at the rename: a folder changed into a link since the write began is refused too.
        if let Some(folder) = part.path.parent() {
            plain_folders(&store.root, folder, true)?;
        }
        if let Some(parent) = path.parent() {
            plain_folders(&store.root, parent, true)?;
        }
        std::fs::rename(&part.path, &path).map_err(|e| StoreError::Failed(format!("{}: {e}", path.display())))?;
        let kind = match making.place {
            Place::Stored => FileKind::Stored,
            Place::VendorCopy => FileKind::VendorCopy,
        };
        let sidecar = type_file(&path);
        if let Place::VendorCopy = making.place
            && let Err(refused) = write_type_file(&sidecar, making.content_type)
        {
            let _ = std::fs::remove_file(&path);
            return Err(refused);
        }
        let descriptor = obj! {
            "__brand" => Js::str("FileRef"),
            "name" => Js::str(making.name),
            "contentType" => Js::str(making.content_type),
            "size" => Js::Num(written.into()),
            "source" => Js::Obj(obj! { "store" => Js::str("document"), "objectUri" => Js::str(format!("{HANDLE_PREFIX}{key}")) }),
        };
        let row = StoredFile { file_id: key.clone(), stored_at: now_ms(), run: making.run.map(str::to_string), size: written, from: None, kind };
        if let Err(refused) = store.record(making.tenant, &row) {
            let _ = std::fs::remove_file(&path);
            let _ = std::fs::remove_file(&sidecar);
            return Err(refused);
        }
        Ok((descriptor, key))
    }
}

/// Written beside a stored file; a link or a non file already at that path is refused, because a write follows a link.
fn write_type_file(sidecar: &Path, content_type: &str) -> Result<(), StoreError> {
    match std::fs::symlink_metadata(sidecar) {
        Ok(m) if !m.is_file() => {
            let kind = if m.file_type().is_symlink() { "a link" } else { "not a file" };
            return Err(StoreError::Failed(format!("{} is {kind} where a file belongs, so nothing is written through it", sidecar.display())));
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(StoreError::Failed(format!("{}: {e}", sidecar.display()))),
    }
    std::fs::write(sidecar, content_type).map_err(|e| StoreError::Failed(format!("{}: {e}", sidecar.display())))
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn type_file(path: &Path) -> PathBuf {
    let mut name = path.file_name().map(|n| n.to_os_string()).unwrap_or_default();
    name.push(".type");
    path.with_file_name(name)
}

impl Documents {
    pub fn new(lf_dir: &Path) -> Documents {
        Documents { root: lf_dir.join("files"), serving: OnceLock::new(), module: None, rows: Rows::NoTable, tenant_limit: TENANT_BYTES, tells_put_answers: false }
    }

    /// A store whose files a module run as a process keeps.
    pub fn with_module(lf_dir: &Path, module: Option<crate::slot_client::SlotClient>) -> Documents {
        Documents::with_files_module(lf_dir, module.map(FilesModule::Process))
    }

    pub fn with_files_module(lf_dir: &Path, module: Option<FilesModule>) -> Documents {
        Documents { module, ..Documents::new(lf_dir) }
    }

    /// Each put of an installed module writes what the module itself answered to the error output (`OwnPutAnswer`).
    pub fn telling_put_answers(self) -> Documents {
        Documents { tells_put_answers: true, ..self }
    }

    /// Every file stored from now on is recorded in `rows`, and a tenant's total is held to the limit.
    pub fn with_rows(self, rows: Rows) -> Documents {
        Documents { rows, ..self }
    }

    #[cfg(test)]
    pub(crate) fn with_tenant_limit(self, tenant_limit: u64) -> Documents {
        Documents { tenant_limit, ..self }
    }

    #[cfg(test)]
    pub(crate) fn write(&self, key: &str, bytes: &[u8]) -> Result<(), String> {
        let path = self.root.join(key);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// A put to the files module that ends with `answer` instead of the module's own, for the failures only the host
    /// can make (a call never sent to it); `answer` runs once the put's pending row is written.
    #[cfg(test)]
    pub(crate) fn put_ended_with(&self, put: PutBytes<'_>, answer: impl FnOnce() -> Result<Js, crate::slot_client::SlotError>) -> Result<Obj, StoreError> {
        let PutBytes { tenant, name, content_type, run, bytes } = put;
        let making = Making { tenant, name, content_type, run, declared: Some(bytes.len() as u64), place: Place::Stored };
        let key = stored_key(tenant, &uuid::Uuid::new_v4().to_string(), &path_segment(name)).map_err(StoreError::Refused)?;
        let put = ModulePut { making: &making, key: &key, size: bytes.len() as u64, bytes };
        let (_, pending, _) = self.begin_module_put(&put)?;
        self.end_module_put(&put, &pending, answer()).map(|(descriptor, _)| descriptor)
    }

    /// A file a module holds cannot be taken back, so the table accepts the size first, under a pending
    /// id, and the module is asked only then. A put the module answered with a failure forgets the row; one that ends without its answer,
    /// or that an installed module answered `may_have_stored` for, keeps it pending, since the module may hold the file; one that
    /// succeeds gives the row the module's own id. A process that dies between the two leaves a row whose
    /// id starts `lf-pending:`, with the size, the run and the time, and no file the host knows of.
    fn put_through_module(&self, put: &ModulePut<'_>) -> Result<(Obj, String), StoreError> {
        let (module, pending, params) = self.begin_module_put(put)?;
        let answer = module.client().call("files.put", params);
        self.end_module_put(put, &pending, answer)
    }

    /// `put_through_module`, the call awaited: the job takes its turn on the module's calling thread.
    async fn put_through_module_awaited(&self, put: &ModulePut<'_>) -> Result<(Obj, String), StoreError> {
        let (module, pending, params) = self.begin_module_put(put)?;
        let answer = module.client().call_awaited("files.put", params).await;
        self.end_module_put(put, &pending, answer)
    }

    /// The row under its pending id, and what the call is asked. An installed module is asked to store the
    /// file under the host's key, and the pending id carries that key, so the collector can delete a file
    /// whose put ended without its answer.
    fn begin_module_put(&self, put: &ModulePut<'_>) -> Result<(&FilesModule, String, Obj), StoreError> {
        let ModulePut { making, key, size, bytes } = put;
        let module = self.module.as_ref().ok_or_else(|| StoreError::Failed("the files module is gone".into()))?;
        let (pending, params) = match module {
            FilesModule::Installed(_) => (format!("{PENDING_PREFIX}{key}"), crate::files_role::put_params(key, making.content_type, bytes)),
            FilesModule::Process(_) => {
                let params = obj! {
                    "tenant" => Js::str(making.tenant),
                    "name" => Js::str(making.name),
                    "contentType" => Js::str(making.content_type),
                    "bytes" => Js::str(crate::http_out::base64(bytes)),
                };
                (format!("{PENDING_PREFIX}{}", uuid::Uuid::new_v4()), params)
            }
        };
        self.record(making.tenant, &StoredFile { file_id: pending.clone(), stored_at: now_ms(), run: making.run.map(str::to_string), size: *size, from: None, kind: FileKind::Stored })?;
        Ok((module, pending, params))
    }

    fn end_module_put(&self, put: &ModulePut<'_>, pending: &str, answer: Result<Js, crate::slot_client::SlotError>) -> Result<(Obj, String), StoreError> {
        let ModulePut { making, key, size, .. } = put;
        let module = self.module.as_ref().ok_or_else(|| StoreError::Failed("the files module is gone".into()))?;
        let client = module.client();
        let name = client.module_name();
        if self.tells_put_answers && module.installed().is_some() {
            eprintln!("{}", OwnPutAnswer::of(key, &answer).line(&format!("{HANDLE_PREFIX}{key}")));
        }
        let never_sent = answer.as_ref().err().is_some_and(|e| e.decided() == crate::slot_client::Decided::NotSent);
        let answered_a_failure = never_sent
            || answer.as_ref().err().is_some_and(|e| {
                e.decided() == crate::slot_client::Decided::ByTheModule && !(module.installed().is_some() && e.code == crate::files_role::MAY_HAVE_STORED_CODE)
            });
        let put = match module {
            FilesModule::Installed(_) => (|| {
                let answer = answer.map_err(|e| StoreError::FilesModule(client.text("files.put", e)))?;
                crate::files_role::checked_put(client, key, &answer).map_err(StoreError::FilesModule)?;
                let descriptor = obj! {
                    "__brand" => Js::str("FileRef"),
                    "name" => Js::str(making.name),
                    "contentType" => Js::str(making.content_type),
                    "size" => Js::Num((*size).into()),
                    "source" => Js::Obj(obj! { "store" => Js::str("document"), "objectUri" => Js::str(format!("{HANDLE_PREFIX}{key}")) }),
                };
                Ok((descriptor, key.to_string()))
            })(),
            FilesModule::Process(_) => (|| {
                let answer = answer.map_err(|e| StoreError::FilesModule(client.text("files.put", e)))?;
                let descriptor = match answer {
                    Js::Obj(descriptor) => descriptor,
                    other => return Err(StoreError::FilesModule(format!("the files module \"{name}\": files.put answered {}, not a file's descriptor", other.to_json()))),
                };
                let uri = descriptor
                    .get("source")
                    .and_then(|source| source.get("objectUri"))
                    .and_then(Js::as_str)
                    .ok_or_else(|| StoreError::FilesModule(format!("the files module \"{name}\": files.put answered a descriptor with no source.objectUri")))?
                    .to_string();
                // The prefix is the host's alone: it is what tells a row whose put never ended from a file the module holds.
                if uri.starts_with(PENDING_PREFIX) {
                    return Err(StoreError::FilesModule(format!("the files module \"{name}\": files.put answered an id that begins \"{PENDING_PREFIX}\", which listen-fire keeps for its own rows")));
                }
                Ok((descriptor, uri))
            })(),
        };
        let completed = put.and_then(|(descriptor, id)| self.complete(making.tenant, pending, &id).map(|()| (descriptor, id)));
        // A put that ended without the module's answer (a time limit, a lost answer, a fault on the way), or
        // one an installed module answered `may_have_stored` for, may have left the file in the module, so
        // its row stays pending, counted, for the collector to remove.
        match completed {
            Err(StoreError::FilesModule(text)) if never_sent => Err(told_unforgotten(StoreError::FilesModule(format!("{text}; {NOTHING_STORED}")), self.forget(making.tenant, pending))),
            Err(error) if answered_a_failure => Err(told_unforgotten(error, self.forget(making.tenant, pending))),
            Err(StoreError::FilesModule(text)) if module.installed().is_some() => Err(StoreError::FilesModule(format!("{text}; {MAY_HAVE_STORED}"))),
            // The module stored the file and its row could not be given the id: the row stays pending.
            Err(StoreError::Failed(text)) if module.installed().is_some() => Err(StoreError::Failed(format!("{text}; {MAY_HAVE_STORED}"))),
            completed => completed,
        }
    }

    fn complete(&self, tenant: &str, pending: &str, file_id: &str) -> Result<(), StoreError> {
        let Rows::Table(rows) = &self.rows else { return Ok(()) };
        match rows.complete(tenant, pending, file_id).map_err(StoreError::Failed)? {
            true => Ok(()),
            false => Err(StoreError::Failed(format!("the row of the file \"{file_id}\" was gone before its id was written"))),
        }
    }

    fn forget(&self, tenant: &str, file_id: &str) -> Result<(), StoreError> {
        let Rows::Table(rows) = &self.rows else { return Ok(()) };
        rows.forget(tenant, file_id).map(|_| ()).map_err(StoreError::Failed)
    }

    fn within_the_tenants_total(&self, tenant: &str, size: u64) -> Result<(), StoreError> {
        let Rows::Table(rows) = &self.rows else { return Ok(()) };
        let would_hold = rows.tenant_bytes(tenant).map_err(StoreError::Failed)?.saturating_add(size);
        if would_hold > self.tenant_limit {
            return Err(over_the_total(would_hold, self.tenant_limit));
        }
        Ok(())
    }

    /// Writes the row, which the table refuses when it would take the tenant past its total.
    fn record(&self, tenant: &str, row: &StoredFile) -> Result<(), StoreError> {
        let Rows::Table(rows) = &self.rows else { return Ok(()) };
        match rows.record(tenant, row, self.tenant_limit).map_err(StoreError::Failed)? {
            Recorded::Stored => Ok(()),
            Recorded::OverTheTotal { held } => Err(over_the_total(held.saturating_add(row.size), self.tenant_limit)),
        }
    }

    /// `put` of a file that arrives as a stream: written to a temporary file and
    /// renamed when whole, its bytes counted as they arrive. The descriptor
    /// (`documentStoreFileRef`).
    pub async fn put_stream<C: Chunks>(&self, put: PutStream<'_, C>) -> Result<Obj, StoreError> {
        let PutStream { tenant, name, content_type, size, run, mut chunks } = put;
        let mut writing = Writing::begin(self, Making { tenant, name, content_type, run, declared: size, place: Place::Stored })?;
        while let Some(chunk) = chunks.next().await {
            writing.append(&chunk.map_err(StoreError::Failed)?)?;
        }
        writing.finish_awaited().await.map(|(descriptor, _)| descriptor)
    }

    /// `put`: store the bytes, for no run; the stored file's descriptor.
    pub fn put(&self, tenant: &str, bytes: &[u8], name: &str, content_type: &str) -> Result<Obj, String> {
        self.put_bytes(PutBytes { tenant, name, content_type, run: None, bytes })
    }

    /// `put` for a run: the row records the run it was stored for.
    pub fn put_bytes(&self, put: PutBytes<'_>) -> Result<Obj, String> {
        let name = put.name;
        self.put_checked(put).map_err(|e| e.for_the_run(&format!("while storing the file \"{name}\"")))
    }

    /// `put_bytes`, its failure as the kind it is: a caller that hands the text on tells a limit apart from a fault.
    pub fn put_checked(&self, put: PutBytes<'_>) -> Result<Obj, StoreError> {
        let PutBytes { tenant, name, content_type, run, bytes } = put;
        let mut writing = Writing::begin(self, Making { tenant, name, content_type, run, declared: Some(bytes.len() as u64), place: Place::Stored })?;
        writing.append(bytes)?;
        writing.finish().map(|(descriptor, _)| descriptor)
    }

    /// Takes back a document this store stored for the tenant: the file, its type file and its row, so
    /// the tenant's total falls back. A files module has no delete yet, so a file in one is left and said.
    pub fn remove(&self, tenant: &str, object_uri: &str) -> Result<(), StoreError> {
        if self.module.is_some() {
            return Err(StoreError::Failed(format!("the files module has no delete yet, so the file {object_uri} is left in it")));
        }
        let key = key_of(object_uri).filter(|key| key.starts_with(&format!("{}/", team_prefix(tenant)))).ok_or_else(|| StoreError::Refused(format!("the file {object_uri} {NOT_STORED}")))?;
        let path = self.root.join(key);
        self.remove_plain_files(key)?;
        if let Some(folder) = path.parent() {
            let _ = std::fs::remove_dir(folder);
        }
        self.forget(tenant, key)
    }

    /// `files.delete` as the files bridge (`--contract-files-slot`) serves it: an installed module is asked to delete the file
    /// under the host's key, the tenant checked by the host first, as the collector deletes one; any other store, `remove`.
    pub fn delete_stored(&self, tenant: &str, object_uri: &str) -> Result<(), StoreError> {
        let Some(FilesModule::Installed(client)) = &self.module else { return self.remove(tenant, object_uri) };
        let (key, _) = self.tenants_key(tenant, object_uri)?;
        self.delete_in_installed(client, key)?;
        self.forget(tenant, key)
    }

    /// Whether the files module offers `method`, read from its manifest; none when the store is the folder.
    pub fn module_offers(&self, method: &str) -> Option<Result<bool, String>> {
        let module = self.module.as_ref()?.client();
        Some(match module.call("manifest", obj! {}) {
            Ok(manifest) => Ok(matches!(manifest.get("methods"), Some(Js::Arr(listed)) if listed.iter().any(|m| m.as_str() == Some(method)))),
            Err(e) => Err(module.text("manifest", e)),
        })
    }

    /// The name of the files module, when there is one.
    pub fn module_label(&self) -> Option<&str> {
        self.module.as_ref().map(|module| module.client().module_name())
    }

    /// Takes a stored file out of the store, and nothing else: not its row. A file already gone is taken
    /// as done. A row whose id is not a place this store makes is refused, so a row cannot name a path to delete.
    /// The tenant is the row's.
    pub fn delete_object(&self, tenant: &str, row: &StoredFile) -> Result<(), StoreError> {
        let installed = self.module.as_ref().and_then(FilesModule::installed);
        if let Some(pending) = row.file_id.strip_prefix(PENDING_PREFIX) {
            // Only an installed module's pending row names a key: the host built it before the module was asked.
            return match installed {
                Some(client) if row.kind == FileKind::Stored && stored_shape(tenant, pending) => self.delete_in_installed(client, pending),
                _ => Ok(()),
            };
        }
        // A vendor copy is always in this host's own folder, whatever the store is (Writing::begin).
        match (&self.module, row.kind) {
            (Some(FilesModule::Process(module)), FileKind::Stored) => {
                return match module.call("files.delete", obj! { "objectUri" => Js::str(&row.file_id), "tenant" => Js::str(tenant) }) {
                    Ok(_) => Ok(()),
                    Err(e) if e.code == "not_found" => Ok(()),
                    Err(e) => Err(StoreError::Failed(module.text("files.delete", e))),
                };
            }
            (Some(FilesModule::Installed(client)), FileKind::Stored) => {
                let key = self.folder_key_of(tenant, row)?;
                return self.delete_in_installed(client, key);
            }
            _ => {}
        }
        let key = self.folder_key_of(tenant, row)?;
        let path = self.root.join(key);
        self.remove_plain_files(key)?;
        if let Some(folder) = path.parent() {
            // Only an empty folder goes: a folder that holds anything else stays.
            let _ = std::fs::remove_dir(folder);
        }
        Ok(())
    }

    /// `files.delete` of the host's key; a file already gone is taken as done.
    fn delete_in_installed(&self, client: &crate::slot_client::SlotClient, key: &str) -> Result<(), StoreError> {
        delete_answered(client, client.call("files.delete", crate::files_role::key_params(key)))
    }

    /// Removes the file at `key` in this store's folder and its type file, never following a link: every folder
    /// from the store's root down to the file must be a real folder and each file a plain file, or nothing is
    /// removed and the error names what was found where. A path that is not there is taken as done. A link
    /// swapped in between the check and the remove is not caught: closing that needs directory handles.
    fn remove_plain_files(&self, key: &str) -> Result<(), StoreError> {
        let kind_of = |m: &std::fs::Metadata| match m.file_type() {
            t if t.is_symlink() => "a link",
            t if t.is_dir() => "a folder",
            t if t.is_file() => "a plain file",
            _ => "a special file",
        };
        let mut at = self.root.clone();
        let parts: Vec<&str> = key.split('/').collect();
        let Some((_, folders)) = parts.split_last() else { return Ok(()) };
        for folder in folders {
            at.push(folder);
            match std::fs::symlink_metadata(&at) {
                Ok(m) if m.is_dir() => {}
                Ok(m) => return Err(StoreError::Failed(format!("{} is {} where a folder belongs, so nothing is deleted for it", at.display(), kind_of(&m)))),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                Err(e) => return Err(StoreError::Failed(format!("{}: {e}", at.display()))),
            }
        }
        let path = self.root.join(key);
        let mut found = Vec::new();
        for file in [type_file(&path), path.clone()] {
            match std::fs::symlink_metadata(&file) {
                Ok(m) if m.is_file() => found.push(file),
                Ok(m) => return Err(StoreError::Failed(format!("{} is {} where a plain file belongs, so nothing is deleted for it", file.display(), kind_of(&m)))),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(StoreError::Failed(format!("{}: {e}", file.display()))),
            }
        }
        for gone in found {
            match std::fs::remove_file(&gone) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(StoreError::Failed(format!("{}: {e}", gone.display()))),
            }
        }
        Ok(())
    }

    /// The key a row names in this store's folder, when it is exactly the shape this store writes: the
    /// tenant's `movement-files/<tenant>/<uuid>/<name>` for a stored file, `exposed/<uuid>` for a copy.
    fn folder_key_of<'a>(&self, tenant: &str, row: &'a StoredFile) -> Result<&'a str, StoreError> {
        let key = row.file_id.as_str();
        let shaped = match row.kind {
            FileKind::Stored => stored_shape(tenant, key),
            FileKind::VendorCopy => matches!(key.split('/').collect::<Vec<_>>().as_slice(), [EXPOSED, id] if uuid::Uuid::parse_str(id).is_ok()),
        };
        shaped.then_some(key).ok_or_else(|| StoreError::Failed(format!("the row \"{key}\" names a place this store never writes, so nothing is deleted for it")))
    }

    /// The plain files in the folder partial writes are made in, last changed before `before` (milliseconds since
    /// the Unix epoch). Only that folder is looked in; a link, a folder or anything elsewhere is never listed.
    pub fn partial_writes(&self, before: i64) -> Vec<PathBuf> {
        let folder = self.root.join(WRITING);
        if !std::fs::symlink_metadata(&folder).is_ok_and(|m| m.is_dir()) {
            return Vec::new();
        }
        let Ok(entries) = std::fs::read_dir(&folder) else { return Vec::new() };
        entries
            .flatten()
            .filter(|entry| {
                entry.file_type().is_ok_and(|t| t.is_file())
                    && entry.metadata().ok().and_then(|m| m.modified().ok()).and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok()).is_some_and(|at| (at.as_millis() as i64) < before)
            })
            .map(|entry| entry.path())
            .collect()
    }

    /// Removes one file `partial_writes` listed, checking again that it is a plain file directly in that folder.
    pub fn remove_partial(&self, path: &Path) -> std::io::Result<()> {
        let folder = self.root.join(WRITING);
        let there = path.parent() == Some(folder.as_path()) && std::fs::symlink_metadata(&folder).is_ok_and(|m| m.is_dir());
        let plain = std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file());
        if !(there && plain) {
            return Err(std::io::Error::other(format!("{} is not a partial write of this store", path.display())));
        }
        std::fs::remove_file(path)
    }

    /// The id a file's row is under: the key in this store's folder, or the handle a files module named.
    fn row_id<'a>(&self, object_uri: &'a str) -> Option<&'a str> {
        match &self.module {
            Some(FilesModule::Process(_)) => Some(object_uri),
            Some(FilesModule::Installed(_)) | None => key_of(object_uri),
        }
    }

    /// Writes down which vendor file a stored file is a copy of. Nothing is written by a store that
    /// keeps no table.
    pub fn note_from(&self, tenant: &str, object_uri: &str, from: &VendorHandle) -> Result<(), StoreError> {
        let Rows::Table(rows) = &self.rows else { return Ok(()) };
        let id = self.row_id(object_uri).ok_or_else(|| StoreError::Refused(format!("the file {object_uri} {NOT_STORED}")))?;
        match rows.set_from(tenant, id, from).map_err(StoreError::Failed)? {
            true => Ok(()),
            false => Err(StoreError::Failed(format!("the row of the file \"{id}\" was gone, or already named its source"))),
        }
    }

    /// The handle of the file `find.run` stored as a copy of that vendor file, if it did.
    pub fn find_from(&self, tenant: &str, find: &FindFrom<'_>) -> Result<Option<String>, StoreError> {
        let Rows::Table(rows) = &self.rows else { return Ok(None) };
        let found = rows.find_from(tenant, find).map_err(StoreError::Failed)?;
        Ok(found.map(|row| match &self.module {
            Some(FilesModule::Process(_)) => row.file_id,
            Some(FilesModule::Installed(_)) | None => format!("{HANDLE_PREFIX}{}", row.file_id),
        }))
    }

    /// The length of the stored copy `find_from` found, with no body read. A copy whose file is confirmed gone (the stat answers not found) leaves a
    /// stale row: the row is forgotten and the answer is None, so the caller asks as if no copy were recorded. Any other fault keeps the row.
    pub fn found_copy_size(&self, tenant: &str, object_uri: &str) -> Result<Option<u64>, StoreError> {
        match self.size_of(tenant, object_uri) {
            Err(StoreError::Missing(_)) => {
                if let Some(id) = self.row_id(object_uri) {
                    self.forget(tenant, id)?;
                }
                Ok(None)
            }
            sized => sized.map(Some),
        }
    }

    /// `owns`: the handle names one of the tenant's stored documents.
    pub fn owns(&self, object_uri: &str, tenant: &str) -> bool {
        match &self.module {
            // A failed answer owns nothing: the read is then refused.
            Some(FilesModule::Process(module)) => {
                return matches!(module.call("files.owns", obj! { "objectUri" => Js::str(object_uri), "tenant" => Js::str(tenant) }), Ok(Js::Bool(true)));
            }
            // The module is asked only of a key the host's checks give the tenant.
            Some(FilesModule::Installed(client)) => {
                return self.tenants_key(tenant, object_uri).is_ok_and(|(key, _)| client.call("files.owns", crate::files_role::key_params(key)).is_ok_and(|answer| crate::files_role::owned(&answer)));
            }
            None => {}
        }
        key_of(object_uri).is_some_and(|key| key.starts_with(&format!("{}/", team_prefix(tenant))) && self.root.join(key).exists())
    }

    /// `open`: a stored document, in chunks. The tenant's own only: a handle that is another
    /// tenant's is refused. A file stored before the table of stored files has no row, and is
    /// read as before: the tenant is the second part of its path.
    pub fn open_stream(&self, tenant: &str, object_uri: &str) -> Result<FileChunks, StoreError> {
        let not_stored = || StoreError::Refused(format!("the file {object_uri} {NOT_STORED}"));
        if let Some(FilesModule::Installed(client)) = &self.module {
            return self.open_installed(client, tenant, object_uri).map(|bytes| FileChunks::Held { bytes, at: 0 });
        }
        if let Some(FilesModule::Process(module)) = &self.module {
            use base64::Engine;
            if !self.owns(object_uri, tenant) {
                return Err(not_stored());
            }
            let answer = module.call_text("files.open", obj! { "objectUri" => Js::str(object_uri) }).map_err(StoreError::Failed)?;
            let bytes = answer.get("bytes").and_then(Js::as_str).ok_or_else(|| StoreError::Failed(format!("{}: files.open answered {}, not {{ bytes }}", module.label, answer.to_json())))?;
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(bytes)
                .map_err(|e| StoreError::Failed(format!("{}: files.open: its bytes are not base64: {e}", module.label)))?;
            if bytes.len() as u64 > MODULE_FILE_BYTES {
                return Err(over_the_module_limit(module.module_name(), bytes.len() as u64));
            }
            return Ok(FileChunks::Held { bytes, at: 0 });
        }
        let path = self.folder_path(tenant, object_uri)?;
        plain_file(&path, object_uri, &self.root)?;
        let file = match std::fs::File::open(&path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(StoreError::Missing(format!("no stored document {object_uri} in {}", self.root.display())));
            }
            Err(e) => return Err(StoreError::Failed(format!("{}: {e} ({:?})", path.display(), e.kind()))),
        };
        Ok(FileChunks::Folder(file))
    }

    /// The key of a stored file of `tenant` that a handle names, by the host's own checks alone: the handle is
    /// one this host builds (`lf-files:movement-files/<tenant>/<uuid>/<name>`, the tenant the caller's), and
    /// where the store keeps rows the tenant has a row for it, whose size is returned with it.
    fn tenants_key<'u>(&self, tenant: &str, object_uri: &'u str) -> Result<(&'u str, Option<u64>), StoreError> {
        let not_stored = || StoreError::Refused(format!("the file {object_uri} {NOT_STORED}"));
        let key = key_of(object_uri).filter(|key| stored_shape(tenant, key)).ok_or_else(not_stored)?;
        let recorded = match &self.rows {
            Rows::Table(rows) => Some(rows.size_of(tenant, key).map_err(StoreError::Failed)?.ok_or_else(not_stored)?),
            Rows::NoTable => None,
        };
        Ok((key, recorded))
    }

    /// `open` through an installed module: the tenant checked by the host before the module is asked, the
    /// answer checked after (crate::files_role::checked_open).
    fn open_installed(&self, client: &crate::slot_client::SlotClient, tenant: &str, object_uri: &str) -> Result<Vec<u8>, StoreError> {
        let (key, recorded) = self.tenants_key(tenant, object_uri)?;
        let Some(answer) = open_answered(client, client.call("files.open", crate::files_role::key_params(key)))? else {
            return Err(StoreError::Missing(format!("no stored document {object_uri} in {}", client.label)));
        };
        let opening = crate::files_role::Opening { client, key, max: crate::role_contract::file_max_bytes(), recorded };
        crate::files_role::checked_open(&opening, &answer).map_err(|refused| match refused {
            crate::files_role::OpenRefused::TooLarge(text) => StoreError::TooLarge(text),
            crate::files_role::OpenRefused::Shape(text) | crate::files_role::OpenRefused::NotTheStoredSize(text) => StoreError::FilesModule(text),
        })
    }

    /// Where a stored document of `tenant` is in this store's folder, by the checks a read makes: the tenant's own
    /// only, and no link on the way.
    fn folder_path(&self, tenant: &str, object_uri: &str) -> Result<PathBuf, StoreError> {
        let not_stored = || StoreError::Refused(format!("the file {object_uri} {NOT_STORED}"));
        let key = key_of(object_uri).filter(|key| key.starts_with(&format!("{}/", team_prefix(tenant)))).ok_or_else(not_stored)?;
        let path = self.root.join(key);
        if let Some(folder) = path.parent() {
            plain_folders(&self.root, folder, false)?;
        }
        Ok(path)
    }

    /// A stored document's length in bytes, with no body read, after the checks `open_stream` makes. A folder is asked by
    /// stat. A files module has no size or stat call (files-slot.md), so it is asked as `open_stream` asks it, which
    /// answers whole and within `MODULE_FILE_BYTES`.
    pub fn size_of(&self, tenant: &str, object_uri: &str) -> Result<u64, StoreError> {
        if let Some(FilesModule::Installed(_)) = &self.module
            && let (_, Some(recorded)) = self.tenants_key(tenant, object_uri)?
        {
            return Ok(recorded);
        }
        if self.module.is_some() {
            return match self.open_stream(tenant, object_uri)? {
                FileChunks::Held { bytes, .. } => Ok(bytes.len() as u64),
                FileChunks::Folder(_) => Err(StoreError::Failed(format!("the files module answered the file {object_uri} as a folder's file"))),
            };
        }
        let path = self.folder_path(tenant, object_uri)?;
        plain_file(&path, object_uri, &self.root).map(|meta| meta.len())
    }

    /// Expose files from the listener on `port` (`listen-fire serve`'s), which answers
    /// `/files/<id>` from `exposed`.
    pub fn serve_at(&self, port: u16) {
        let _ = self.serving.set(port);
    }

    /// An exposed file, by the id its URL names.
    pub fn exposed(&self, id: &str) -> Option<ExposedFile> {
        exposed_file(&self.root, id)
    }

    /// `expose`: the bytes at a URL an external can fetch, a copy recorded as one.
    pub async fn expose(&self, expose: Expose<'_>) -> Result<String, String> {
        let Expose { tenant, name, content_type, bytes } = expose;
        let making = Making { tenant, name, content_type: content_type.unwrap_or(UNTYPED), run: None, declared: Some(bytes.len() as u64), place: Place::VendorCopy };
        let doing = format!("while exposing the file \"{name}\"");
        let mut writing = Writing::begin(self, making).map_err(|e| e.for_the_run(&doing))?;
        writing.append(bytes).map_err(|e| e.for_the_run(&doing))?;
        let (_, key) = writing.finish().map_err(|e| e.for_the_run(&doing))?;
        let id = key.strip_prefix(&format!("{EXPOSED}/")).unwrap_or(&key);
        let port = match self.serving.get() {
            Some(port) => *port,
            None => {
                let port = self.listen().await?;
                let _ = self.serving.set(port);
                port
            }
        };
        Ok(format!("http://127.0.0.1:{port}/files/{id}"))
    }

    #[cfg(not(feature = "serve"))]
    async fn listen(&self) -> Result<u16, String> {
        Err("this listen-fire was built without the `serve` feature, so it cannot expose a file at a URL".into())
    }

    #[cfg(feature = "serve")]
    async fn listen(&self) -> Result<u16, String> {
        let listener = TcpListener::bind("127.0.0.1:0").await.map_err(|e| format!("the file listener: {e}"))?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let root = self.root.clone();
        tokio::task::spawn_local(crate::http::serve(listener, |_| 0, move |request| {
            let found = match request.path.strip_prefix("/files/") {
                Some(id) if request.method == "GET" => exposed_file(&root, id),
                _ => None,
            };
            async move { served(found) }
        }));
        Ok(port)
    }
}

/// The metadata of the file at `path`, read before anything opens it (opening a pipe waits for a writer for ever). Only an
/// answer of "not found" says the file is gone: a folder where the file should be, or a fault in reaching it, leaves the row
/// for the operator and fails the read by what it was.
fn plain_file(path: &Path, object_uri: &str, root: &Path) -> Result<std::fs::Metadata, StoreError> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => Ok(meta),
        Ok(_) => Err(StoreError::Failed(format!("{} is not a file", path.display()))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(StoreError::Missing(format!("no stored document {object_uri} in {}", root.display()))),
        Err(e) => Err(StoreError::Failed(format!("{}: {e} ({:?})", path.display(), e.kind()))),
    }
}

const UNTYPED: &str = "application/octet-stream";

/// An exposed file as it is answered: under its stored type, which a browser is
/// told to keep (`nosniff`) rather than guess at, and under a content security policy
/// that runs no script and loads nothing.
#[cfg(feature = "serve")]
pub fn served(found: Option<ExposedFile>) -> Response {
    match found {
        Some(file) => {
            let mut response = Response::file(file.bytes, file.content_type);
            // A copy stored as text/html would otherwise run as a page of the listener's own origin.
            response.headers.push(("content-security-policy", "sandbox; default-src 'none'"));
            response
        }
        None => Response::bytes(404, Vec::new()),
    }
}

/// The key a new file is stored at: `movement-files/<tenant>/<id>/<segment>`.
/// A second guard behind `path_segment`: the key must be exactly those four
/// plain names, so a caller that skipped the cleaning (or a tenant that is
/// a path) still cannot write outside the file's own folder.
/// A handle of the shape this host gives a stored file of `tenant` named `name`, under a fresh id: one no file was ever stored under.
pub(crate) fn never_stored_handle(tenant: &str, name: &str) -> Result<String, String> {
    stored_key(tenant, &uuid::Uuid::new_v4().to_string(), &path_segment(name)).map(|key| format!("{HANDLE_PREFIX}{key}"))
}

fn stored_key(tenant: &str, id: &str, segment: &str) -> Result<String, String> {
    let key = format!("{}/{id}/{segment}", team_prefix(tenant));
    let parts: Vec<&str> = key.split('/').collect();
    let inside = parts.len() == 4 && parts.iter().all(|s| plain_part(s)) && Path::new(&key).components().all(|c| matches!(c, std::path::Component::Normal(_)));
    if inside {
        Ok(key)
    } else {
        Err(format!("refusing to store a file at {key:?}: the tenant, the file's folder and its name must each be one plain name, so the file stays inside {}/{id}/", team_prefix(tenant)))
    }
}

const SEGMENT_BYTES: usize = 200;
const EXTENSION_BYTES: usize = 16;

/// The last path segment a file's name becomes on disk. The name a program sees
/// is not changed; only where the bytes are written. Separators become `_`,
/// control characters go, `.`, `..` and nothing become `file`, and a long name
/// is cut on a character boundary keeping a short extension.
fn path_segment(name: &str) -> String {
    let cleaned: String = name.chars().filter(|c| !c.is_control()).map(|c| if c == '/' || c == '\\' { '_' } else { c }).collect();
    if matches!(cleaned.as_str(), "" | "." | "..") {
        return "file".into();
    }
    if cleaned.len() <= SEGMENT_BYTES {
        return cleaned;
    }
    let extension = cleaned.rfind('.').map(|at| &cleaned[at..]).filter(|ext| ext.len() > 1 && ext.len() - 1 <= EXTENSION_BYTES).unwrap_or("");
    let stem = &cleaned[..cleaned.len() - extension.len()];
    let mut end = SEGMENT_BYTES - extension.len();
    while !stem.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{extension}", &stem[..end])
}

/// The exposed file an id names: a uuid's characters only, never a path. Read as a stored file is: a link
/// at any folder below the root, at the file or at its type is refused, and the answer is the one an unknown id
/// gets, with the full text to the operator's log.
fn exposed_file(root: &Path, id: &str) -> Option<ExposedFile> {
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
        return None;
    }
    match read_exposed(root, id) {
        Ok(found) => found,
        Err(refused) => {
            eprintln!("{}", operator_line(&format!("an exposed file was not served: {}", refused.message())));
            None
        }
    }
}

fn read_exposed(root: &Path, id: &str) -> Result<Option<ExposedFile>, StoreError> {
    let exposed = root.join(EXPOSED);
    plain_folders(root, &exposed, false)?;
    let path = exposed.join(id);
    let Some(bytes) = read_plain_file(&path)? else { return Ok(None) };
    // A type that is no header value (a line break in it) is served as untyped.
    let content_type = read_plain_file(&type_file(&path))?.and_then(|t| String::from_utf8(t).ok()).filter(|t| t.bytes().all(|b| (b' '..0x7f).contains(&b))).unwrap_or_else(|| UNTYPED.to_string());
    Ok(Some(ExposedFile { bytes, content_type }))
}

/// The bytes of a plain file, or none where there is nothing; a link or a non file is an error.
fn read_plain_file(path: &Path) -> Result<Option<Vec<u8>>, StoreError> {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.is_file() => Ok(std::fs::read(path).ok()),
        Ok(m) => {
            let kind = if m.file_type().is_symlink() { "a link" } else { "not a file" };
            Err(StoreError::Failed(format!("{} is {kind} where a file belongs, so nothing is read through it", path.display())))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(StoreError::Failed(format!("{}: {e}", path.display()))),
    }
}

/// The tenant a handle's path names.
pub fn tenant_of(object_uri: &str) -> Option<&str> {
    match key_of(object_uri)?.split('/').collect::<Vec<_>>().as_slice() {
        [TEAM_FOLDER, tenant, ..] => Some(tenant),
        _ => None,
    }
}

/// Whether `key` is exactly the shape `stored_key` makes for `tenant`: `movement-files/<tenant>/<uuid>/<name>`,
/// each part one plain name.
fn stored_shape(tenant: &str, key: &str) -> bool {
    matches!(key.split('/').collect::<Vec<_>>().as_slice(), [TEAM_FOLDER, owner, id, name] if *owner == tenant && uuid::Uuid::parse_str(id).is_ok() && plain_part(name))
}

/// One part of a stored file's key: a plain name, with no separator and no control character.
fn plain_part(s: &str) -> bool {
    !s.is_empty() && s != "." && s != ".." && !s.contains('\\') && !s.chars().any(char::is_control)
}

/// The key a handle names: `/`-separated names, never a way out of the folder.
fn key_of(object_uri: &str) -> Option<&str> {
    let key = object_uri.strip_prefix(HANDLE_PREFIX)?;
    key.split('/').all(|s| !s.is_empty() && s != "." && s != "..").then_some(key)
}

/// `error`, and when the pending row of a put that stored nothing could not be removed, that too: the caller is told
/// both, and the row stays, counted, for the collector.
fn told_unforgotten(error: StoreError, forgot: Result<(), StoreError>) -> StoreError {
    match forgot {
        Ok(()) => error,
        Err(why) => error.followed_by(&format!("its row could not be removed: {}", why.message())),
    }
}

/// `files.open`'s answer: the module's own `not_found` is no document (None); any other failure, a call never sent
/// to the module included, fails the read and says what the module or the host said.
pub(crate) fn open_answered(client: &crate::slot_client::SlotClient, answer: Result<Js, crate::slot_client::SlotError>) -> Result<Option<Js>, StoreError> {
    match answer {
        Ok(answer) => Ok(Some(answer)),
        Err(e) if e.code == "not_found" && e.decided() == crate::slot_client::Decided::ByTheModule => Ok(None),
        Err(e) => Err(StoreError::Failed(client.text("files.open", e))),
    }
}

/// `files.delete`'s answer: a file already gone is taken as done; any other failure, a call never sent to the module
/// included, fails the delete, so its row stays for the next collect.
pub(crate) fn delete_answered(client: &crate::slot_client::SlotClient, answer: Result<Js, crate::slot_client::SlotError>) -> Result<(), StoreError> {
    crate::files_role::deleted(answer).map_err(|e| StoreError::Failed(client.text("files.delete", e)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_files_bridge_tells_what_the_module_itself_answered_a_put() {
        let key = "movement-files/kit/0123/kit-troubled.txt";
        let asked = crate::files_role::module_key(key);
        let answered = |answer: Result<Js, crate::slot_client::SlotError>| OwnPutAnswer::of(key, &answer);
        assert_eq!(answered(Ok(Js::Obj(crate::obj! { "key" => Js::str(asked) }))), OwnPutAnswer::Stored);
        assert_eq!(answered(Ok(Js::Obj(crate::obj! { "key" => Js::str("elsewhere") }))), OwnPutAnswer::AnotherKey);
        assert_eq!(answered(Ok(Js::str("junk"))), OwnPutAnswer::NotAKey);
        assert_eq!(answered(Err(crate::slot_client::SlotError::of_the_module("may_have_stored", "lost".into(), None))), OwnPutAnswer::RefusedAs("may_have_stored"));
        assert_eq!(answered(Err(crate::slot_client::unanswered(std::time::Duration::from_secs(120)))), OwnPutAnswer::HostGaveUp);
        assert_eq!(answered(Err(crate::slot_client::SlotError::refused_by_the_host("transport", "trapped".into()))), OwnPutAnswer::None);
        let handle = format!("{HANDLE_PREFIX}{key}");
        for answer in [OwnPutAnswer::Stored, OwnPutAnswer::RefusedAs("may_have_stored"), OwnPutAnswer::RefusedAsOther { length: 13 }, OwnPutAnswer::AnotherKey, OwnPutAnswer::NotAKey, OwnPutAnswer::HostGaveUp, OwnPutAnswer::None] {
            let logged = format!("listen-fire: an earlier line\n{}\nlisten-fire: the file store failed while storing a file: x; {MAY_HAVE_STORED}\n", answer.line(&handle));
            assert_eq!(OwnPutAnswer::last_in(&logged), Some((handle.clone(), answer)));
        }
        assert_eq!(OwnPutAnswer::last_in("listen-fire: the file store failed while storing a file: x"), None);
    }

    #[test]
    fn a_refusal_code_a_module_writes_cannot_make_the_bridge_say_another_answer_or_fill_its_line() {
        let key = "movement-files/kit/0123/kit-troubled.txt";
        let handle = format!("{HANDLE_PREFIX}{key}");
        let refused = |code: &str| OwnPutAnswer::of(key, &Err(crate::slot_client::SlotError::of_the_module(code, "no".into(), None))).line(&handle);
        // The reread's own input: a code with a line break and a copy of the bridge's line for another answer.
        let code = format!("vendor_failed\n{}", OwnPutAnswer::RefusedAs("may_have_stored").line(&handle));
        let forged = refused(&code);
        assert_eq!(forged.lines().count(), 1, "one put, one line: {forged}");
        assert_eq!(OwnPutAnswer::last_in(&forged).map(|(_, answer)| answer), Some(OwnPutAnswer::RefusedAsOther { length: code.chars().count() }));
        // A code of 10,000 characters is counted, never written.
        let long = refused(&"x".repeat(10_000));
        assert!(long.len() < 300 && !long.contains("xxxx"), "{long}");
        assert_eq!(OwnPutAnswer::last_in(&long).map(|(_, answer)| answer), Some(OwnPutAnswer::RefusedAsOther { length: 10_000 }));
        // The contract's own names are written as they are.
        assert_eq!(OwnPutAnswer::last_in(&refused("may_have_stored")).map(|(_, answer)| answer), Some(OwnPutAnswer::RefusedAs("may_have_stored")));
        // A line that names a code the contract does not, or one that is not the bridge's own words, is no line of the bridge.
        assert_eq!(OwnPutAnswer::last_in(&format!("{OWN_PUT_ANSWER}{handle}: refused as vendor_failed")), None);
        assert_eq!(OwnPutAnswer::last_in(&format!("{OWN_PUT_ANSWER}{handle}: refused as may_have_stored and more")), None);
    }
    #[cfg(feature = "serve")]
    use std::sync::{Arc, Mutex};

    fn run<F: std::future::Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(future)
    }

    /// A stored document's bytes, read the way a caller that needs them whole reads them.
    fn read(documents: &Documents, tenant: &str, object_uri: &str) -> Vec<u8> {
        run(collect(documents.open_stream(tenant, object_uri).unwrap(), "test", MAX_FILE_BYTES)).unwrap()
    }

    #[test]
    fn a_content_type_past_255_bytes_or_holding_a_control_character_is_refused_by_name_before_anything_is_written() {
        let dir = std::env::temp_dir().join(format!("lf-docs-{}", uuid::Uuid::new_v4()));
        let documents = Documents::new(&dir);
        let put = |content_type: &str| documents.put_checked(PutBytes { tenant: "local", name: "a.txt", content_type, run: None, bytes: b"hi" });
        assert_eq!(put(&"t".repeat(256)).unwrap_err(), StoreError::Refused("the content type of the file \"a.txt\" is at most 255 bytes; this one is 256".into()));
        assert_eq!(put("text/plain\r\nx-amz-acl: public-read").unwrap_err(), StoreError::Refused("the content type of the file \"a.txt\" holds a control character, such as a line break".into()));
        assert_eq!(put("text/plain\u{7f}").unwrap_err(), StoreError::Refused("the content type of the file \"a.txt\" holds a control character, such as a line break".into()));
        assert!(!dir.join("files/movement-files").exists(), "nothing was written");
        assert!(put(&"t".repeat(255)).is_ok(), "the cap itself is allowed");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_key_is_built_only_of_parts_its_shape_check_takes() {
        let id = uuid::Uuid::new_v4().to_string();
        assert!(stored_key("lo\u{1}cal", &id, "a.txt").is_err(), "a control character in any part is refused where the key is built");
        assert!(stored_key("local", &id, "a\u{7f}.txt").is_err());
        let key = stored_key("local", &id, "a.txt").unwrap();
        assert!(stored_shape("local", &key));
    }

    #[test]
    fn a_handle_made_by_a_put_is_told_from_any_other() {
        let key = stored_key("local", &uuid::Uuid::new_v4().to_string(), "a.txt").unwrap();
        assert!(made_by_a_put(&format!("lf-files:{key}")));
        assert!(!made_by_a_put("lf-files:movement-files/local/not-an-id/a.txt"));
        assert!(!made_by_a_put("lf-files:movement-files/local/a.txt"));
        assert!(!made_by_a_put("lf-files:elsewhere/local/00000000-0000-4000-8000-000000000000/a.txt"));
        assert!(!made_by_a_put("/Deals/a.txt"));
    }

    #[test]
    fn a_handle_never_names_a_way_out_of_the_folder() {
        assert_eq!(key_of("lf-files:movement-files/local/a/b.txt"), Some("movement-files/local/a/b.txt"));
        assert_eq!(key_of("lf-files:../x"), None);
        assert_eq!(key_of("lf-files:a//b"), None);
        assert_eq!(key_of("s3://x"), None);
    }

    #[test]
    fn a_stored_document_is_the_tenants_and_reads_back() {
        let dir = std::env::temp_dir().join(format!("lf-docs-{}", uuid::Uuid::new_v4()));
        let documents = Documents::new(&dir);
        let file = documents.put("local", b"hello", "a.txt", "text/plain").unwrap();
        let uri = file["source"].get("objectUri").and_then(Js::as_str).unwrap().to_string();
        assert!(documents.owns(&uri, "local"));
        assert!(!documents.owns(&uri, "other"));
        assert_eq!(read(&documents, "local", &uri), b"hello");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Stores a file of this name and checks where its bytes landed: one file,
    /// in the one folder named by the handle, with the display name unchanged.
    fn stored_inside_its_folder(name: &str) -> String {
        let dir = std::env::temp_dir().join(format!("lf-docs-{}", uuid::Uuid::new_v4()));
        let store = dir.join("files");
        let documents = Documents::new(&dir);
        let file = documents.put("local", b"bytes", name, "text/plain").unwrap();
        assert_eq!(file["name"].as_str(), Some(name), "the display name is what was given");
        let uri = file["source"].get("objectUri").and_then(Js::as_str).unwrap().to_string();
        let key = key_of(&uri).expect("the handle is one the store reads").to_string();
        let parts: Vec<&str> = key.split('/').collect();
        assert_eq!(parts.len(), 4, "{key}");
        let folder = store.join(parts[0]).join(parts[1]).join(parts[2]);
        let mut found = Vec::new();
        let mut pending = vec![dir.clone()];
        while let Some(at) = pending.pop() {
            for entry in std::fs::read_dir(&at).unwrap().flatten() {
                if entry.path().is_dir() { pending.push(entry.path()) } else { found.push(entry.path()) }
            }
        }
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].parent().unwrap(), folder, "the bytes landed outside the file's folder: {found:?}");
        assert!(documents.owns(&uri, "local"));
        assert_eq!(read(&documents, "local", &uri), b"bytes");
        std::fs::remove_dir_all(dir).unwrap();
        parts[3].to_string()
    }

    #[test]
    fn a_name_with_separators_or_dot_dots_is_stored_inside_the_files_folder() {
        assert_eq!(stored_inside_its_folder("../../escaped.txt"), ".._.._escaped.txt");
        assert_eq!(stored_inside_its_folder(".."), "file");
        assert_eq!(stored_inside_its_folder("."), "file");
        assert_eq!(stored_inside_its_folder(""), "file");
        assert_eq!(stored_inside_its_folder("/etc/passwd"), "_etc_passwd");
        assert_eq!(stored_inside_its_folder("C:\\x\\y.txt"), "C:_x_y.txt");
        assert_eq!(stored_inside_its_folder("a/b/c.txt"), "a_b_c.txt");
        assert_eq!(stored_inside_its_folder("....//....//x"), "....__....__x");
        assert_eq!(stored_inside_its_folder("...."), "....");
    }

    #[test]
    fn control_characters_are_removed_from_the_stored_name() {
        assert_eq!(stored_inside_its_folder("a\0b.txt"), "ab.txt");
        assert_eq!(stored_inside_its_folder("a\nb\r.txt"), "ab.txt");
        assert_eq!(stored_inside_its_folder("\0\n"), "file");
    }

    #[test]
    fn letters_outside_ascii_are_kept() {
        assert_eq!(stored_inside_its_folder("Übersicht-日本語-é.pdf"), "Übersicht-日本語-é.pdf");
    }

    #[test]
    fn a_long_name_is_cut_to_200_bytes_keeping_its_extension() {
        let name = format!("{}.pdf", "x".repeat(296));
        let stored = stored_inside_its_folder(&name);
        assert_eq!(stored.len(), 200);
        assert!(stored.ends_with(".pdf") && stored.starts_with("xxx"));
        // Cut on a character boundary: 3-byte letters never split.
        let wide = format!("{}.txt", "日".repeat(100));
        let stored = stored_inside_its_folder(&wide);
        assert!(stored.len() <= 200 && stored.ends_with(".txt"));
        assert!(stored.starts_with('日'));
        // A long extension is not kept whole: the whole name is cut.
        let odd = format!("a.{}", "e".repeat(298));
        assert_eq!(stored_inside_its_folder(&odd).len(), 200);
        assert_eq!(stored_inside_its_folder(&".".repeat(300)).len(), 200);
    }

    #[test]
    fn the_second_guard_refuses_a_path_that_cleaning_would_have_stopped() {
        let id = uuid::Uuid::new_v4().to_string();
        assert!(stored_key("local", &id, "ok.txt").is_ok());
        for segment in ["../../escaped.txt", "..", ".", "", "a/b", "a\\b", "a\0b"] {
            let refused = stored_key("local", &id, segment).unwrap_err();
            assert!(refused.contains("refusing to store a file"), "{segment:?}: {refused}");
        }
        for tenant in ["", "..", ".", "a/b", "../other", "/abs", "a\\b"] {
            assert!(stored_key(tenant, &id, "ok.txt").is_err(), "tenant {tenant:?}");
        }
    }

    #[test]
    fn a_tenant_that_is_a_path_stores_nothing() {
        let dir = std::env::temp_dir().join(format!("lf-docs-{}", uuid::Uuid::new_v4()));
        let documents = Documents::new(&dir);
        let refused = documents.put("../../x", b"b", "a.txt", "text/plain").unwrap_err();
        assert!(refused.contains("refusing to store a file"), "{refused}");
        assert!(!dir.exists());
    }

    #[test]
    fn a_file_stored_before_the_cleaning_still_reads_back() {
        let dir = std::env::temp_dir().join(format!("lf-docs-{}", uuid::Uuid::new_v4()));
        let documents = Documents::new(&dir);
        let key = "movement-files/local/0a0a/Quarterly report (final).pdf";
        documents.write(key, b"old").unwrap();
        let uri = format!("{HANDLE_PREFIX}{key}");
        assert!(documents.owns(&uri, "local"));
        assert_eq!(read(&documents, "local", &uri), b"old");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(feature = "serve")]
    /// A files module reached at its url, keeping documents in memory, whose
    /// request log the test reads back.
    fn fake_files_module() -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        fake_files_module_that(Box::new(|_| {}))
    }

    /// `fake_files_module`, which also runs `inside_put` (given the file's name) while it handles each `files.put`.
    /// A file named `slow.txt` is answered after three seconds, and `lost.txt` is never answered.
    #[cfg(feature = "serve")]
    fn fake_files_module_that(inside_put: Box<dyn Fn(&str) + Send>) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let methods = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = methods.clone();
        std::thread::spawn(move || {
            let mut stored: Vec<(String, String, String)> = Vec::new();
            for mut stream in listener.incoming().flatten() {
                let mut received = Vec::new();
                let mut chunk = vec![0u8; 1 << 20];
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
                log.lock().unwrap().push(method.clone());
                let params = request.get("params").unwrap();
                let field = |k: &str| params.get(k).and_then(Js::as_str).unwrap_or_default().to_string();
                if method == "files.put" {
                    inside_put(&field("name"));
                    if field("name") == "lost.txt" {
                        continue;
                    }
                    if field("name") == "slow.txt" {
                        std::thread::sleep(std::time::Duration::from_secs(3));
                    }
                }
                let result = match method.as_str() {
                    "manifest" => crate::slot_server::manifest("acme_files", "files", &["files.put", "files.owns", "files.open"]),
                    "files.put" => {
                        let uri = if field("name") == "claims-pending.txt" { "lf-pending:chosen-by-the-module-0001".to_string() } else { format!("fake://{}", stored.len()) };
                        stored.push((uri.clone(), field("tenant"), field("bytes")));
                        obj! {
                            "__brand" => Js::str("FileRef"),
                            "name" => Js::str(field("name")),
                            "contentType" => Js::str(field("contentType")),
                            "size" => Js::Num(5.into()),
                            "source" => Js::Obj(obj! { "store" => Js::str("document"), "objectUri" => Js::str(uri) }),
                        }
                        .into()
                    }
                    "files.owns" => Js::Bool(stored.iter().any(|(uri, tenant, _)| *uri == field("objectUri") && *tenant == field("tenant"))),
                    _ => Js::Obj(obj! { "bytes" => Js::str(stored.iter().find(|(uri, _, _)| *uri == field("objectUri")).map(|(_, _, b)| b.clone()).unwrap()) }),
                };
                let answer = if method == "files.put" && field("name") == "refuse.txt" {
                    Js::Obj(obj! { "ok" => Js::Bool(false), "error" => Js::Obj(obj! { "code" => Js::str("refused"), "message" => Js::str("the vendor said no") }) }).to_json()
                } else {
                    Js::Obj(obj! { "ok" => Js::Bool(true), "result" => result }).to_json()
                };
                write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}", answer.len()).unwrap();
            }
        });
        (url, methods)
    }

    #[cfg(feature = "serve")]
    #[test]
    fn a_files_module_keeps_the_documents_instead_of_the_folder() {
        let (url, methods) = fake_files_module();
        let process = crate::core::ProcessModule { dir: PathBuf::from("."), command: Vec::new(), env: Default::default(), url: Some(url), auth_field: None, node: None, declares_models: false };
        let client = crate::slot_client::SlotClient::start("files", "acme_files", &process, &Default::default()).unwrap();
        let dir = std::env::temp_dir().join(format!("lf-docs-{}", uuid::Uuid::new_v4()));
        let documents = Documents::with_module(&dir, Some(client));
        let file = documents.put("local", b"hello", "a.txt", "text/plain").unwrap();
        let uri = file["source"].get("objectUri").and_then(Js::as_str).unwrap().to_string();
        assert!(documents.owns(&uri, "local"));
        assert!(!documents.owns(&uri, "other"));
        assert_eq!(read(&documents, "local", &uri), b"hello");
        // The manifest is read once, first, and checked against the protocol.
        assert_eq!(*methods.lock().unwrap(), ["manifest", "files.put", "files.owns", "files.owns", "files.owns", "files.open"]);
        assert!(!dir.join("files").exists(), "nothing was written to the project's folder");
    }

    use crate::backend::StoreSpec;
    use rusqlite::Connection;
    use std::cell::Cell;
    use std::rc::Rc;

    enum End {
        Normal,
        Error,
        Hang(Box<dyn Fn()>),
        /// Runs the closure at the end of the stream, which then ends as it would normally.
        Then(Box<dyn Fn()>),
    }

    /// `left` bytes of zeros, a chunk at a time: only one chunk is ever in memory, so a test at
    /// 100 MB holds 64 KiB, not 100 MB.
    struct Generated {
        left: u64,
        polls: Rc<Cell<u32>>,
        end: End,
    }

    impl Generated {
        fn of(left: u64) -> (Generated, Rc<Cell<u32>>) {
            let polls = Rc::new(Cell::new(0));
            (Generated { left, polls: polls.clone(), end: End::Normal }, polls)
        }
    }

    impl Chunks for Generated {
        async fn next(&mut self) -> Option<Result<Vec<u8>, String>> {
            self.polls.set(self.polls.get() + 1);
            if self.left == 0 {
                return match &self.end {
                    End::Normal => None,
                    End::Error => Some(Err("the sender stopped".into())),
                    End::Hang(seen) => {
                        seen();
                        std::future::pending().await
                    }
                    End::Then(done) => {
                        done();
                        None
                    }
                };
            }
            let n = self.left.min(CHUNK_BYTES as u64);
            self.left -= n;
            Some(Ok(vec![0u8; n as usize]))
        }
    }

    /// A store with one stored file for `tenant`, and a folder beside it that holds a file a link can lead to.
    #[cfg(unix)]
    fn stored_beside_a_target() -> (PathBuf, Documents, String, PathBuf) {
        let dir = temp_dir();
        let documents = Documents::new(&dir);
        let object_uri = documents.put("local", b"bytes", "a.txt", "text/plain").unwrap().get("source").and_then(|source| source.get("objectUri")).and_then(Js::as_str).unwrap().to_string();
        let target = dir.join("target");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join("a.txt"), b"theirs").unwrap();
        (dir, documents, object_uri, target)
    }

    #[cfg(unix)]
    #[test]
    fn a_link_at_the_type_file_is_refused_and_leaves_the_file_and_the_target() {
        let (dir, documents, object_uri, target) = stored_beside_a_target();
        let path = dir.join("files").join(key_of(&object_uri).unwrap());
        std::os::unix::fs::symlink(target.join("a.txt"), type_file(&path)).unwrap();
        let error = documents.remove("local", &object_uri).unwrap_err();
        assert!(error.message().contains("link"), "{}", error.message());
        assert!(path.exists() && target.join("a.txt").exists(), "nothing was deleted");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(unix)]
    #[test]
    fn remove_follows_no_link_at_any_folder_of_the_key() {
        for levels_up in 1..=3 {
            let (dir, documents, object_uri, target) = stored_beside_a_target();
            let path = dir.join("files").join(key_of(&object_uri).unwrap());
            let swapped = path.ancestors().nth(levels_up).unwrap().to_path_buf();
            let moved = dir.join("moved");
            std::fs::rename(&swapped, &moved).unwrap();
            std::os::unix::fs::symlink(&target, &swapped).unwrap();
            let error = documents.remove("local", &object_uri).unwrap_err();
            assert!(error.message().contains("link"), "{levels_up} up: {}", error.message());
            assert!(target.join("a.txt").exists(), "{levels_up} up: the file the link leads to was deleted");
            assert!(moved.exists(), "{levels_up} up: the moved folder is untouched");
            std::fs::remove_dir_all(&dir).ok();
        }
    }

    #[cfg(unix)]
    #[test]
    fn remove_partial_refuses_a_writing_folder_that_is_a_link() {
        let dir = temp_dir();
        let documents = Documents::new(&dir);
        let target = dir.join("target");
        std::fs::create_dir_all(&target).unwrap();
        let theirs = target.join("part");
        std::fs::write(&theirs, b"theirs").unwrap();
        std::fs::create_dir_all(dir.join("files")).unwrap();
        std::os::unix::fs::symlink(&target, dir.join("files").join(WRITING)).unwrap();
        let error = documents.remove_partial(&dir.join("files").join(WRITING).join("part")).unwrap_err();
        assert!(error.to_string().contains("not a partial write"), "{error}");
        assert!(theirs.exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("lf-docs-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn files_under(dir: &Path) -> Vec<PathBuf> {
        let mut found = Vec::new();
        let mut pending = vec![dir.to_path_buf()];
        while let Some(at) = pending.pop() {
            for entry in std::fs::read_dir(&at).into_iter().flatten().flatten() {
                if entry.path().is_dir() { pending.push(entry.path()) } else { found.push(entry.path()) }
            }
        }
        found
    }

    fn with_table(dir: &Path) -> Documents {
        Documents::new(dir).with_rows(Rows::Table(StoredFiles::open(&StoreSpec::Sqlite(dir.join("state.db"))).unwrap()))
    }

    fn put_of<C: Chunks>(documents: &Documents, tenant: &str, size: Option<u64>, chunks: C) -> Result<Obj, StoreError> {
        run(documents.put_stream(PutStream { tenant, name: "big.bin", content_type: "application/octet-stream", size, run: None, chunks }))
    }

    fn uri_of(file: &Obj) -> String {
        file["source"].get("objectUri").and_then(Js::as_str).unwrap().to_string()
    }

    #[test]
    fn a_file_of_exactly_the_limit_is_stored_and_one_byte_more_is_refused() {
        let dir = temp_dir();
        let documents = with_table(&dir);
        let (stream, _) = Generated::of(MAX_FILE_BYTES);
        let file = put_of(&documents, "local", None, stream).unwrap();
        assert_eq!(file["size"].to_json(), MAX_FILE_BYTES.to_string());
        assert_eq!(std::fs::metadata(dir.join("files").join(key_of(&uri_of(&file)).unwrap())).unwrap().len(), MAX_FILE_BYTES);
        assert_eq!(StoredFiles::open(&StoreSpec::Sqlite(dir.join("state.db"))).unwrap().tenant_bytes("local").unwrap(), MAX_FILE_BYTES);

        let (stream, polls) = Generated::of(MAX_FILE_BYTES + 1);
        let refused = put_of(&documents, "local", None, stream).unwrap_err();
        assert_eq!(refused, StoreError::TooLarge("the file \"big.bin\" is over the limit of 104857600 bytes".into()));
        assert!(polls.get() as u64 <= MAX_FILE_BYTES / CHUNK_BYTES as u64 + 2, "it stopped reading at the count, not at the end");
        assert_eq!(files_under(&dir.join("files")).len(), 1, "only the first file is left, no half written one");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_declared_size_past_the_limit_writes_nothing_and_reads_nothing() {
        let dir = temp_dir();
        let documents = with_table(&dir);
        let (stream, polls) = Generated::of(10);
        let refused = put_of(&documents, "local", Some(MAX_FILE_BYTES + 1), stream).unwrap_err();
        assert!(matches!(refused, StoreError::TooLarge(ref m) if m.contains("is over the limit of 104857600 bytes")), "{refused}");
        assert_eq!(polls.get(), 0);
        assert!(!dir.join("files").exists(), "not even the folder was made");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_stream_that_is_not_the_declared_size_is_refused_either_way() {
        let dir = temp_dir();
        let documents = with_table(&dir);
        let (shorter, _) = Generated::of(90);
        let refused = put_of(&documents, "local", Some(100), shorter).unwrap_err();
        assert_eq!(refused, StoreError::Refused("the file \"big.bin\" was declared to be 100 bytes, but 90 arrived".into()));
        let (longer, _) = Generated::of(110);
        let refused = put_of(&documents, "local", Some(100), longer).unwrap_err();
        assert_eq!(refused, StoreError::Refused("the file \"big.bin\" was declared to be 100 bytes, but more arrived".into()));
        assert!(files_under(&dir.join("files")).is_empty());
        assert_eq!(StoredFiles::open(&StoreSpec::Sqlite(dir.join("state.db"))).unwrap().tenant_bytes("local").unwrap(), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_stream_that_fails_midway_leaves_no_file_and_no_row() {
        let dir = temp_dir();
        let documents = with_table(&dir);
        let (mut stream, _) = Generated::of(2 * CHUNK_BYTES as u64);
        stream.end = End::Error;
        let failed = put_of(&documents, "local", None, stream).unwrap_err();
        assert_eq!(failed, StoreError::Failed("the sender stopped".into()));
        assert!(files_under(&dir.join("files")).is_empty());
        assert_eq!(std::fs::read_dir(dir.join("files/movement-files/local")).unwrap().count(), 0, "not even the file's own folder is left");
        assert_eq!(StoredFiles::open(&StoreSpec::Sqlite(dir.join("state.db"))).unwrap().tenant_bytes("local").unwrap(), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_dropped_put_leaves_no_temporary_file() {
        let dir = temp_dir();
        let documents = with_table(&dir);
        let files = dir.join("files");
        let seen = {
            let files = files.clone();
            move || assert_eq!(files_under(&files).len(), 1, "the half written file exists while the stream is open")
        };
        let (mut stream, _) = Generated::of(CHUNK_BYTES as u64);
        stream.end = End::Hang(Box::new(seen));
        let dropped = run(async {
            tokio::time::timeout(
                std::time::Duration::from_millis(100),
                documents.put_stream(PutStream { tenant: "local", name: "a.bin", content_type: "x/y", size: None, run: None, chunks: stream }),
            )
            .await
        });
        assert!(dropped.is_err(), "the put was still waiting when it was dropped");
        assert!(files_under(&files).is_empty());
        assert_eq!(std::fs::read_dir(files.join("movement-files/local")).unwrap().count(), 0, "not even the file's own folder is left");
        assert_eq!(StoredFiles::open(&StoreSpec::Sqlite(dir.join("state.db"))).unwrap().tenant_bytes("local").unwrap(), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_tenants_total_is_held_before_and_after_the_bytes_arrive() {
        let dir = temp_dir();
        let documents = with_table(&dir).with_tenant_limit(100);
        put_of(&documents, "local", Some(60), Generated::of(60).0).unwrap();
        // A declared size that would pass it is refused before anything is read or written.
        let (stream, polls) = Generated::of(41);
        let refused = put_of(&documents, "local", Some(41), stream).unwrap_err();
        assert_eq!(refused, StoreError::Refused("this tenant's stored files would hold 101 bytes; it may hold 100".into()));
        assert_eq!(polls.get(), 0);
        // One that declares nothing is held to it against the real count.
        let refused = put_of(&documents, "local", None, Generated::of(41).0).unwrap_err();
        assert!(matches!(refused, StoreError::Refused(ref m) if m.contains("would hold 101 bytes")), "{refused}");
        assert_eq!(files_under(&dir.join("files")).len(), 1);
        // Exactly the limit is stored; another tenant has a total of its own.
        put_of(&documents, "local", Some(40), Generated::of(40).0).unwrap();
        put_of(&documents, "other", Some(100), Generated::of(100).0).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_file_is_read_in_chunks_and_only_by_its_tenant() {
        let dir = temp_dir();
        let documents = with_table(&dir);
        let bytes: Vec<u8> = (0..200_000u32).map(|n| (n % 251) as u8).collect();
        let file = documents.put("local", &bytes, "a.bin", "x/y").unwrap();
        let uri = uri_of(&file);
        let mut chunks = documents.open_stream("local", &uri).unwrap();
        let mut sizes = Vec::new();
        let mut whole = Vec::new();
        while let Some(chunk) = run(chunks.next()) {
            let chunk = chunk.unwrap();
            sizes.push(chunk.len());
            whole.extend(chunk);
        }
        assert_eq!(sizes, [65_536, 65_536, 65_536, 3_392]);
        assert_eq!(whole, bytes);
        let refused = documents.open_stream("other", &uri).err().unwrap();
        assert_eq!(refused, StoreError::Refused(format!("the file {uri} {NOT_STORED}")));
        let rows = StoredFiles::open(&StoreSpec::Sqlite(dir.join("state.db"))).unwrap();
        let row = &rows.candidates("local", i64::MAX).unwrap()[0];
        assert_eq!((row.size, row.kind), (200_000, FileKind::Stored));
        assert!(rows.candidates("other", i64::MAX).unwrap().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_file_stored_before_the_table_is_read_by_its_tenant_without_a_row() {
        let dir = temp_dir();
        let documents = with_table(&dir);
        documents.write("movement-files/local/0a0a/old.pdf", b"old").unwrap();
        let uri = format!("{HANDLE_PREFIX}movement-files/local/0a0a/old.pdf");
        assert_eq!(read(&documents, "local", &uri), b"old");
        assert!(documents.open_stream("other", &uri).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn collecting_refuses_past_its_limit_by_the_files_name() {
        let (stream, _) = Generated::of(100);
        assert_eq!(run(collect(stream, "a.pdf", 100)).unwrap().len(), 100);
        let (stream, _) = Generated::of(101);
        let refused = run(collect(stream, "a.pdf", 100)).unwrap_err();
        assert_eq!(refused, StoreError::TooLarge("the file \"a.pdf\" is over the 100 bytes this module collects".into()));
    }

    #[test]
    fn a_stored_copy_is_found_by_its_tenant_run_module_credential_and_handle_together() {
        let dir = temp_dir();
        let documents = with_table(&dir);
        let vendor = |handle: &str| VendorHandle { owner: "@acme/chat".into(), credential: Some("work".into()), handle: handle.into() };
        let stored = run(documents.put_stream(PutStream { tenant: "local", name: "a.txt", content_type: "text/plain", size: Some(3), run: Some("run-1"), chunks: Generated::of(3).0 })).unwrap();
        let uri = uri_of(&stored);
        documents.note_from("local", &uri, &vendor("h-1")).unwrap();
        let find = |tenant: &str, run: &str, from: &VendorHandle| documents.find_from(tenant, &from.finding(run)).unwrap();
        assert_eq!(find("local", "run-1", &vendor("h-1")), Some(uri.clone()));
        assert_eq!(find("local", "run-2", &vendor("h-1")), None, "another run asks again");
        assert_eq!(find("other", "run-1", &vendor("h-1")), None, "another tenant's copy is not found");
        assert_eq!(find("local", "run-1", &vendor("h-2")), None);
        assert_eq!(find("local", "run-1", &VendorHandle { owner: "@acme/other".into(), ..vendor("h-1") }), None);
        assert_eq!(find("local", "run-1", &VendorHandle { credential: Some("home".into()), ..vendor("h-1") }), None);
        assert_eq!(find("local", "run-1", &VendorHandle { credential: None, ..vendor("h-1") }), None);
        assert!(documents.note_from("other", &uri, &vendor("h-3")).is_err(), "a tenant names the source of its own files only");
    }

    #[test]
    fn a_put_for_a_run_records_the_run_and_a_put_for_none_records_none() {
        let dir = temp_dir();
        let documents = with_table(&dir);
        documents.put_bytes(PutBytes { tenant: "local", name: "a.txt", content_type: "text/plain", run: Some("run-1"), bytes: b"abc" }).unwrap();
        documents.put("local", b"def", "b.txt", "text/plain").unwrap();
        let Rows::Table(rows) = &documents.rows else { panic!("no table") };
        let mut runs: Vec<Option<String>> = rows.candidates("local", i64::MAX).unwrap().into_iter().map(|row| row.run).collect();
        runs.sort();
        assert_eq!(runs, [None, Some("run-1".to_string())]);
    }

    #[test]
    fn a_found_copy_whose_file_is_gone_forgets_its_row_and_is_not_found_again() {
        let dir = temp_dir();
        let documents = with_table(&dir);
        let vendor = VendorHandle { owner: "@acme/chat".into(), credential: None, handle: "h-1".into() };
        let stored = run(documents.put_stream(PutStream { tenant: "local", name: "a.txt", content_type: "text/plain", size: Some(3), run: Some("run-1"), chunks: Generated::of(3).0 })).unwrap();
        let uri = uri_of(&stored);
        documents.note_from("local", &uri, &vendor).unwrap();
        assert_eq!(documents.found_copy_size("local", &uri).unwrap(), Some(3));
        std::fs::remove_file(dir.join("files").join(key_of(&uri).unwrap())).unwrap();
        assert_eq!(documents.found_copy_size("local", &uri).unwrap(), None);
        assert_eq!(documents.find_from("local", &vendor.finding("run-1")).unwrap(), None, "the stale row is forgotten");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_found_copy_that_cannot_be_opened_for_another_reason_keeps_its_row_and_fails_the_read() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir();
        let documents = with_table(&dir);
        let vendor = VendorHandle { owner: "@acme/chat".into(), credential: None, handle: "h-1".into() };
        let stored = run(documents.put_stream(PutStream { tenant: "local", name: "a.txt", content_type: "text/plain", size: Some(3), run: Some("run-1"), chunks: Generated::of(3).0 })).unwrap();
        let uri = uri_of(&stored);
        documents.note_from("local", &uri, &vendor).unwrap();
        let path = dir.join("files").join(key_of(&uri).unwrap());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
        assert_eq!(documents.found_copy_size("local", &uri).unwrap(), Some(3), "the size is a stat: no read, so no permission to read is needed");
        let refused = documents.open_stream("local", &uri);
        assert!(matches!(&refused, Err(StoreError::Failed(why)) if why.contains("PermissionDenied")), "{:?}", refused.err());
        assert_eq!(documents.find_from("local", &vendor.finding("run-1")).unwrap(), Some(uri.clone()), "the row stays");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        let in_its_place = documents.found_copy_size("local", &uri);
        assert!(matches!(&in_its_place, Err(StoreError::Failed(why)) if why.ends_with("is not a file")), "{:?}", in_its_place.err());
        assert_eq!(documents.find_from("local", &vendor.finding("run-1")).unwrap(), Some(uri), "the row stays");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_size_of_a_stored_file_is_a_stat_that_makes_the_checks_of_an_open() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir();
        let documents = with_table(&dir);
        let stored = put_of(&documents, "local", None, Generated::of(3 << 20).0).unwrap();
        let uri = uri_of(&stored);
        let path = dir.join("files").join(key_of(&uri).unwrap());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
        assert_eq!(documents.size_of("local", &uri).unwrap(), 3 << 20, "a stat reads no body, so a body that cannot be read does not stop it");
        assert!(matches!(documents.open_stream("local", &uri), Err(StoreError::Failed(_))), "the body cannot be read");
        assert!(matches!(documents.size_of("other", &uri), Err(StoreError::Refused(_))), "another tenant's file is refused as an open refuses it");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert!(matches!(documents.size_of("local", &uri), Err(StoreError::Missing(_))));
        std::os::unix::fs::symlink(dir.join("elsewhere"), &path).unwrap();
        assert!(matches!(documents.size_of("local", &uri), Err(StoreError::Failed(why)) if why.ends_with("is not a file")), "a link is not a file");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_pipe_at_a_stored_files_path_is_never_opened() {
        let dir = temp_dir();
        let documents = with_table(&dir);
        let stored = run(documents.put_stream(PutStream { tenant: "local", name: "a.txt", content_type: "text/plain", size: Some(3), run: Some("run-1"), chunks: Generated::of(3).0 })).unwrap();
        let uri = uri_of(&stored);
        let path = dir.join("files").join(key_of(&uri).unwrap());
        std::fs::remove_file(&path).unwrap();
        assert!(std::process::Command::new("mkfifo").arg(&path).status().unwrap().success());
        // An open of a pipe with no writer never returns, so the read runs on a thread the test gives up on.
        let (answer, answered) = std::sync::mpsc::channel();
        let (asked, key) = (documents, uri.clone());
        std::thread::spawn(move || {
            let _ = answer.send(asked.open_stream("local", &key).map(|_| ()));
        });
        let refused = answered.recv_timeout(std::time::Duration::from_secs(10)).expect("the read of a pipe did not return");
        assert!(matches!(&refused, Err(StoreError::Failed(why)) if why.ends_with("is not a file")), "{refused:?}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_exposed_copy_is_a_vendor_copy_row_kept_with_its_type() {
        let dir = temp_dir();
        let documents = with_table(&dir);
        documents.serve_at(9);
        let url = run(documents.expose(Expose { tenant: "local", name: "a.csv", content_type: Some("text/csv"), bytes: b"a,b" })).unwrap();
        let id = url.strip_prefix("http://127.0.0.1:9/files/").unwrap();
        let exposed = documents.exposed(id).unwrap();
        assert_eq!((exposed.bytes.as_slice(), exposed.content_type.as_str()), (b"a,b".as_slice(), "text/csv"));
        let rows = StoredFiles::open(&StoreSpec::Sqlite(dir.join("state.db"))).unwrap();
        let row = &rows.candidates("local", i64::MAX).unwrap()[0];
        assert_eq!((row.file_id.as_str(), row.size, row.kind), (format!("exposed/{id}").as_str(), 3, FileKind::VendorCopy));
        assert!(documents.exposed("../state.db").is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(feature = "serve")]
    #[test]
    fn a_served_file_carries_its_stored_type_and_nosniff() {
        let served = served(Some(ExposedFile { bytes: b"<b>".to_vec(), content_type: "text/csv".into() }));
        assert_eq!((served.status, served.content_type.as_deref()), (200, Some("text/csv")));
        assert_eq!(served.headers, [("x-content-type-options", "nosniff"), ("content-security-policy", "sandbox; default-src 'none'")]);
        assert_eq!(super::served(None).status, 404);
    }

    /// The path of the one file in the writing folder under `dir`, found while a put holds it open.
    fn the_part_under(dir: &Path) -> PathBuf {
        let parts: Vec<_> = files_under(dir).into_iter().filter(|path| path.parent().is_some_and(|p| p.ends_with(WRITING))).collect();
        assert_eq!(parts.len(), 1, "{parts:?}");
        parts[0].clone()
    }

    #[test]
    fn a_row_that_cannot_be_written_leaves_no_file_no_own_folder_and_no_type_file() {
        let dir = temp_dir();
        let documents = with_table(&dir);
        Connection::open(dir.join("state.db")).unwrap().execute_batch("drop table stored_file").unwrap();
        let failed = put_of(&documents, "local", None, Generated::of(10).0).unwrap_err();
        assert!(matches!(failed, StoreError::Failed(_)), "{failed}");
        assert!(files_under(&dir.join("files")).is_empty());
        assert_eq!(std::fs::read_dir(dir.join("files/movement-files/local")).unwrap().count(), 0, "not even the file's own folder is left");

        documents.serve_at(9);
        let failed = run(documents.expose(Expose { tenant: "local", name: "a.csv", content_type: Some("text/csv"), bytes: b"a,b" })).unwrap_err();
        assert!(!failed.is_empty());
        assert!(files_under(&dir.join("files")).is_empty(), "neither the copy nor its type file is left");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_put_writes_in_the_writing_folder_of_the_root_and_leaves_it_empty() {
        let dir = temp_dir();
        let documents = with_table(&dir);
        let files = dir.join("files");
        let seen: Rc<std::cell::RefCell<Option<PathBuf>>> = Default::default();
        let (mut stream, _) = Generated::of(10);
        stream.end = End::Then(Box::new({
            let (files, seen) = (files.clone(), seen.clone());
            move || *seen.borrow_mut() = Some(the_part_under(&files))
        }));
        put_of(&documents, "local", None, stream).unwrap();
        let part = seen.borrow().clone().expect("the end of the stream ran");
        assert_eq!(part.parent().unwrap(), files.join(WRITING));
        assert!(files_under(&files.join(WRITING)).is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_rename_that_fails_leaves_no_temporary_file_and_no_row() {
        let dir = temp_dir();
        let documents = with_table(&dir);
        let files = dir.join("files");
        let (mut stream, _) = Generated::of(10);
        stream.end = End::Then(Box::new({
            let files = files.clone();
            // A folder that is not empty where the file is to go: the rename onto it fails.
            move || {
                let own = std::fs::read_dir(files.join("movement-files/local")).unwrap().next().unwrap().unwrap().path();
                std::fs::create_dir_all(own.join("big.bin/in_the_way")).unwrap()
            }
        }));
        let failed = put_of(&documents, "local", None, stream).unwrap_err();
        assert!(matches!(failed, StoreError::Failed(_)), "{failed}");
        assert!(files_under(&files).iter().all(|path| path.file_name().unwrap() == "in_the_way"), "{:?}", files_under(&files));
        assert_eq!(StoredFiles::open(&StoreSpec::Sqlite(dir.join("state.db"))).unwrap().tenant_bytes("local").unwrap(), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_stored_type_that_is_no_header_value_is_served_as_untyped() {
        let dir = temp_dir();
        let documents = Documents::new(&dir);
        let exposed = dir.join("files").join(EXPOSED);
        std::fs::create_dir_all(&exposed).unwrap();
        for (n, stored) in ["text/plain\r\nSet-Cookie: a=b", "text/plain\tx", "text/\u{e9}", "text/plain\u{7f}"].into_iter().enumerate() {
            let id = format!("0a0a-{n}");
            std::fs::write(exposed.join(&id), b"x").unwrap();
            std::fs::write(exposed.join(format!("{id}.type")), stored).unwrap();
            assert_eq!(documents.exposed(&id).unwrap().content_type, UNTYPED, "{stored:?}");
        }
        std::fs::write(exposed.join("0a0a-0f"), b"x").unwrap();
        std::fs::write(exposed.join("0a0a-0f.type"), "text/plain; charset=utf-8").unwrap();
        assert_eq!(documents.exposed("0a0a-0f").unwrap().content_type, "text/plain; charset=utf-8");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    mod exposed_links {
        use super::*;

        fn outside_of(dir: &Path) -> PathBuf {
            let outside = dir.join("outside");
            std::fs::create_dir_all(&outside).unwrap();
            outside
        }

        #[test]
        fn a_link_at_the_exposed_folder_serves_nothing_from_outside() {
            let dir = temp_dir();
            let outside = outside_of(&dir);
            std::fs::write(outside.join("0a0a-1"), b"theirs").unwrap();
            std::fs::create_dir_all(dir.join("files")).unwrap();
            std::os::unix::fs::symlink(&outside, dir.join("files").join(EXPOSED)).unwrap();
            assert!(Documents::new(&dir).exposed("0a0a-1").is_none());
            std::fs::remove_dir_all(dir).unwrap();
        }

        #[test]
        fn a_link_at_the_file_serves_nothing_from_outside() {
            let dir = temp_dir();
            let outside = outside_of(&dir);
            std::fs::write(outside.join("secret"), b"theirs").unwrap();
            let exposed = dir.join("files").join(EXPOSED);
            std::fs::create_dir_all(&exposed).unwrap();
            std::os::unix::fs::symlink(outside.join("secret"), exposed.join("0a0a-2")).unwrap();
            assert!(Documents::new(&dir).exposed("0a0a-2").is_none());
            std::fs::remove_dir_all(dir).unwrap();
        }

        #[test]
        fn a_link_at_the_type_file_serves_nothing_from_outside() {
            let dir = temp_dir();
            let outside = outside_of(&dir);
            std::fs::write(outside.join("type"), b"text/x-theirs").unwrap();
            let exposed = dir.join("files").join(EXPOSED);
            std::fs::create_dir_all(&exposed).unwrap();
            std::fs::write(exposed.join("0a0a-3"), b"mine").unwrap();
            std::os::unix::fs::symlink(outside.join("type"), exposed.join("0a0a-3.type")).unwrap();
            assert!(Documents::new(&dir).exposed("0a0a-3").is_none());
            std::fs::remove_dir_all(dir).unwrap();
        }

        #[cfg(feature = "serve")]
        #[test]
        fn a_refused_exposed_read_is_answered_exactly_as_an_unknown_id() {
            let dir = temp_dir();
            let outside = outside_of(&dir);
            std::fs::write(outside.join("secret"), b"theirs").unwrap();
            let exposed = dir.join("files").join(EXPOSED);
            std::fs::create_dir_all(&exposed).unwrap();
            std::os::unix::fs::symlink(outside.join("secret"), exposed.join("0a0a-2")).unwrap();
            let documents = Documents::new(&dir);
            let (refused, unknown) = (served(documents.exposed("0a0a-2")), served(documents.exposed("0a0a-9")));
            assert_eq!((refused.status, refused.content_type, refused.headers, refused.body), (unknown.status, unknown.content_type, unknown.headers, unknown.body));
            std::fs::remove_dir_all(dir).unwrap();
        }

        #[test]
        fn a_root_that_is_itself_a_link_still_stores_and_serves() {
            let dir = temp_dir();
            let real = dir.join("real");
            std::fs::create_dir_all(&real).unwrap();
            std::os::unix::fs::symlink(&real, dir.join("files")).unwrap();
            let documents = with_table(&dir);
            documents.serve_at(9);
            let url = run(documents.expose(Expose { tenant: "local", name: "a.csv", content_type: Some("text/csv"), bytes: b"a,b" })).unwrap();
            let id = url.strip_prefix("http://127.0.0.1:9/files/").unwrap();
            let exposed = documents.exposed(id).unwrap();
            assert_eq!((exposed.bytes.as_slice(), exposed.content_type.as_str()), (b"a,b".as_slice(), "text/csv"));
            assert!(real.join(EXPOSED).join(id).is_file());
            std::fs::remove_dir_all(dir).unwrap();
        }

        #[test]
        fn a_link_at_the_type_file_beside_a_stored_file_is_refused_and_writes_nothing_at_the_target() {
            let dir = temp_dir();
            let outside = outside_of(&dir);
            std::fs::write(outside.join("type"), b"theirs").unwrap();
            let sidecar = dir.join("a.type");
            std::os::unix::fs::symlink(outside.join("type"), &sidecar).unwrap();
            let refused = write_type_file(&sidecar, "text/csv").unwrap_err();
            assert!(refused.message().contains("link"), "{}", refused.message());
            assert_eq!(std::fs::read(outside.join("type")).unwrap(), b"theirs");
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn a_handle_of_a_tenant_whose_name_starts_with_anothers_is_not_the_others() {
        let dir = temp_dir();
        let documents = with_table(&dir);
        documents.write("movement-files/local2/0a0a/x.pdf", b"x").unwrap();
        let uri = format!("{HANDLE_PREFIX}movement-files/local2/0a0a/x.pdf");
        assert_eq!(documents.open_stream("local", &uri).err().unwrap(), StoreError::Refused(format!("the file {uri} {NOT_STORED}")));
        assert!(!documents.owns(&uri, "local"));
        assert!(documents.open_stream("local2", &uri).is_ok());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_handle_with_dot_dots_in_its_key_is_refused_even_where_the_path_exists() {
        let dir = temp_dir();
        let documents = with_table(&dir);
        documents.write("movement-files/local/0a0a/mine.pdf", b"x").unwrap();
        documents.write("movement-files/other/0a0a/secret.pdf", b"secret").unwrap();
        let uri = format!("{HANDLE_PREFIX}movement-files/local/0a0a/../../other/0a0a/secret.pdf");
        assert_eq!(documents.open_stream("local", &uri).err().unwrap(), StoreError::Refused(format!("the file {uri} {NOT_STORED}")));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_run_text_of_a_store_failure_has_no_path_and_the_operator_line_has_it() {
        let failure = StoreError::Failed("/host/files/x is a link where a folder belongs".into());
        let for_the_run = failure.for_the_run("while reading the file \"a.txt\"");
        assert!(!for_the_run.contains("/host"), "{for_the_run}");
        assert!(store_failure_line("while reading", failure.message()).contains("/host/files/x"));
        assert_eq!(StoreError::Refused("its own words".into()).for_the_run("while storing"), "its own words");
    }

    /// A store whose folder `at` (below `files`) is a link to a folder of the test's own, empty, outside the store.
    fn store_with_a_link_at(at: &str) -> (PathBuf, Documents, PathBuf) {
        let dir = temp_dir();
        let documents = with_table(&dir);
        let outside = dir.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        let link = dir.join("files").join(at);
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        (dir, documents, outside)
    }

    #[test]
    fn a_put_follows_no_link_at_a_folder_below_the_store_and_writes_and_records_nothing() {
        for at in ["movement-files", "movement-files/local", WRITING] {
            let (dir, documents, outside) = store_with_a_link_at(at);
            let (stream, _) = Generated::of(10);
            let refused = put_of(&documents, "local", None, stream).unwrap_err();
            assert!(matches!(&refused, StoreError::Failed(m) if m.contains("a link where a folder belongs")), "{at}: {refused}");
            assert!(files_under(&outside).is_empty() && std::fs::read_dir(&outside).unwrap().next().is_none(), "{at}: something was written at the link's target");
            assert_eq!(StoredFiles::open(&StoreSpec::Sqlite(dir.join("state.db"))).unwrap().tenant_bytes("local").unwrap(), 0, "{at}");
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn a_put_whose_own_folder_became_a_link_before_the_rename_writes_nothing_at_the_target() {
        let dir = temp_dir();
        let documents = with_table(&dir);
        let files = dir.join("files");
        let outside = dir.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        let (mut stream, _) = Generated::of(10);
        stream.end = End::Then(Box::new({
            let (files, outside) = (files.clone(), outside.clone());
            move || {
                let own = std::fs::read_dir(files.join("movement-files/local")).unwrap().next().unwrap().unwrap().path();
                std::fs::remove_dir(&own).unwrap();
                std::os::unix::fs::symlink(&outside, &own).unwrap();
            }
        }));
        let refused = put_of(&documents, "local", None, stream).unwrap_err();
        assert!(matches!(&refused, StoreError::Failed(m) if m.contains("a link where a folder belongs")), "{refused}");
        assert!(std::fs::read_dir(&outside).unwrap().next().is_none(), "something was written at the link's target");
        assert_eq!(StoredFiles::open(&StoreSpec::Sqlite(dir.join("state.db"))).unwrap().tenant_bytes("local").unwrap(), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_read_through_a_link_at_a_folder_or_at_the_file_is_refused() {
        let dir = temp_dir();
        let documents = with_table(&dir);
        let (stream, _) = Generated::of(4);
        let uri = uri_of(&put_of(&documents, "local", None, stream).unwrap());
        assert!(documents.open_stream("local", &uri).is_ok());
        let files = dir.join("files");
        let tenant = files.join("movement-files/local");
        let moved = dir.join("moved");
        std::fs::rename(&tenant, &moved).unwrap();
        std::os::unix::fs::symlink(&moved, &tenant).unwrap();
        let through_folder = documents.open_stream("local", &uri).err().unwrap();
        assert!(matches!(&through_folder, StoreError::Failed(m) if m.contains("a link where a folder belongs")), "{through_folder}");
        std::fs::remove_file(&tenant).unwrap();
        std::fs::rename(&moved, &tenant).unwrap();
        let file = files.join(key_of(&uri).unwrap());
        let elsewhere = dir.join("elsewhere");
        std::fs::rename(&file, &elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &file).unwrap();
        let through_file = documents.open_stream("local", &uri).err().unwrap();
        assert!(matches!(&through_file, StoreError::Failed(m) if m.contains("is not a file")), "{through_file}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_file_that_cannot_be_created_leaves_no_folder_of_its_own() {
        let dir = temp_dir();
        let beside = dir.join("movement-files/local/0a0a/x.pdf");
        std::fs::create_dir_all(dir.join("movement-files/local")).unwrap();
        let failed = Part::create_with(&dir, &beside, true, |_| Err(std::io::Error::other("no space"))).err().unwrap();
        assert!(matches!(failed, StoreError::Failed(ref m) if m.contains("no space")), "{failed}");
        assert!(!dir.join("movement-files/local/0a0a").exists());
        assert!(dir.join("movement-files/local").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(feature = "serve")]
    fn module_documents(dir: &Path) -> (Documents, Arc<Mutex<Vec<String>>>) {
        let (url, methods) = fake_files_module();
        let process = crate::core::ProcessModule { dir: PathBuf::from("."), command: Vec::new(), env: Default::default(), url: Some(url), auth_field: None, node: None, declares_models: false };
        let client = crate::slot_client::SlotClient::start("files", "acme_files", &process, &Default::default()).unwrap();
        (Documents::with_module(dir, Some(client)), methods)
    }

    #[cfg(feature = "serve")]
    #[test]
    fn a_file_through_a_files_module_is_refused_by_name_past_16_mib_before_the_module_is_called() {
        let dir = temp_dir();
        let (documents, methods) = module_documents(&dir);
        let (stream, polls) = Generated::of(10);
        let refused = put_of(&documents, "local", Some(MODULE_FILE_BYTES + 1), stream).unwrap_err();
        assert_eq!(refused, StoreError::TooLarge("the files module \"acme_files\" takes a file of at most 16777216 bytes; this one is 16777217".into()));
        assert_eq!(polls.get(), 0);
        let refused = put_of(&documents, "local", None, Generated::of(MODULE_FILE_BYTES + 1).0).unwrap_err();
        assert!(matches!(refused, StoreError::TooLarge(ref m) if m.contains("takes a file of at most 16777216 bytes")), "{refused}");
        assert!(methods.lock().unwrap().is_empty(), "the module was not called at all");
        // Exactly 16 MiB goes through, base64.
        let file = put_of(&documents, "local", None, Generated::of(MODULE_FILE_BYTES).0).unwrap();
        assert!(file["source"].get("objectUri").is_some());
        assert_eq!(*methods.lock().unwrap(), ["manifest", "files.put"]);
        std::fs::remove_dir_all(dir).ok();
    }

    #[cfg(feature = "serve")]
    fn module_documents_with_table(dir: &Path, limit: u64) -> (Documents, Arc<Mutex<Vec<String>>>) {
        let (documents, methods) = module_documents(dir);
        (documents.with_rows(Rows::Table(StoredFiles::open(&StoreSpec::Sqlite(dir.join("state.db"))).unwrap())).with_tenant_limit(limit), methods)
    }

    #[cfg(feature = "serve")]
    fn held(documents: &Documents, tenant: &str) -> u64 {
        let Rows::Table(rows) = &documents.rows else { panic!("no table") };
        rows.tenant_bytes(tenant).unwrap()
    }

    #[cfg(feature = "serve")]
    #[test]
    fn a_table_that_refuses_a_file_is_asked_before_the_files_module_and_the_module_is_not_asked() {
        let dir = temp_dir();
        let (documents, methods) = module_documents_with_table(&dir, 100);
        let file = put_of(&documents, "local", None, Generated::of(60).0).unwrap();
        // The row is under the id the module named.
        let Rows::Table(rows) = &documents.rows else { panic!("no table") };
        let ids: Vec<String> = rows.candidates("local", i64::MAX).unwrap().into_iter().map(|row| row.file_id).collect();
        assert_eq!(ids, [uri_of(&file)]);
        assert_eq!(*methods.lock().unwrap(), ["manifest", "files.put"]);

        // Over the total, nothing declared: the table refuses and the module is not asked.
        let refused = put_of(&documents, "local", None, Generated::of(41).0).unwrap_err();
        assert_eq!(refused, StoreError::Refused("this tenant's stored files would hold 101 bytes; it may hold 100".into()));
        assert_eq!(*methods.lock().unwrap(), ["manifest", "files.put"], "no second files.put");

        // Two stores at once: the other one's row lands while this file's bytes arrive.
        let spec = StoreSpec::Sqlite(dir.join("state.db"));
        let other = move || {
            let rows = StoredFiles::open(&spec).unwrap();
            let row = StoredFile { file_id: "someone-else".into(), stored_at: 1, run: None, size: 35, from: None, kind: FileKind::Stored };
            assert_eq!(rows.record("local", &row, u64::MAX).unwrap(), Recorded::Stored);
        };
        let racing = Generated { left: 30, polls: Rc::new(Cell::new(0)), end: End::Then(Box::new(other)) };
        let refused = put_of(&documents, "local", Some(30), racing).unwrap_err();
        assert!(matches!(refused, StoreError::Refused(ref m) if m.contains("would hold 125 bytes")), "{refused}");
        assert_eq!(*methods.lock().unwrap(), ["manifest", "files.put"], "the module was not asked");
        assert_eq!(held(&documents, "local"), 95);
        std::fs::remove_dir_all(dir).ok();
    }

    #[cfg(feature = "serve")]
    #[test]
    fn a_files_module_that_fails_the_put_leaves_no_row_and_the_total_unchanged() {
        let dir = temp_dir();
        let (documents, methods) = module_documents_with_table(&dir, 100);
        documents.put("local", b"hello", "a.txt", "text/plain").unwrap();
        let before = held(&documents, "local");
        let failed = documents.put("local", b"world", "refuse.txt", "text/plain").unwrap_err();
        assert!(failed.contains("the vendor said no"), "{failed}");
        assert_eq!(*methods.lock().unwrap(), ["manifest", "files.put", "files.put"]);
        assert_eq!(held(&documents, "local"), before);
        let Rows::Table(rows) = &documents.rows else { panic!("no table") };
        assert_eq!(rows.candidates("local", i64::MAX).unwrap().len(), 1, "only the first file has a row");
        let refused = documents.put_checked(PutBytes { tenant: "local", name: "refuse.txt", content_type: "text/plain", run: None, bytes: b"again" }).unwrap_err();
        assert!(matches!(&refused, StoreError::FilesModule(text) if text.contains("the vendor said no")), "{refused:?}");
        std::fs::remove_dir_all(dir).ok();
    }

    #[cfg(feature = "serve")]
    #[test]
    fn a_row_accepted_before_the_module_is_asked_holds_its_place_against_a_rival_recorded_inside_the_put() {
        let dir = temp_dir();
        let spec = StoreSpec::Sqlite(dir.join("state.db"));
        let rival: Arc<Mutex<Option<Recorded>>> = Arc::new(Mutex::new(None));
        let seen = rival.clone();
        let (url, methods) = fake_files_module_that(Box::new(move |_| {
            let rows = StoredFiles::open(&spec).unwrap();
            let row = StoredFile { file_id: "rival".into(), stored_at: 1, run: None, size: 41, from: None, kind: FileKind::Stored };
            *seen.lock().unwrap() = Some(rows.record("local", &row, 100).unwrap());
        }));
        let process = crate::core::ProcessModule { dir: PathBuf::from("."), command: Vec::new(), env: Default::default(), url: Some(url), auth_field: None, node: None, declares_models: false };
        let client = crate::slot_client::SlotClient::start("files", "acme_files", &process, &Default::default()).unwrap();
        let documents = Documents::with_module(&dir, Some(client)).with_rows(Rows::Table(StoredFiles::open(&StoreSpec::Sqlite(dir.join("state.db"))).unwrap())).with_tenant_limit(100);
        let file = put_of(&documents, "local", Some(60), Generated::of(60).0).unwrap();
        assert_eq!(*rival.lock().unwrap(), Some(Recorded::OverTheTotal { held: 60 }), "the pending row counted, so the rival was the one refused");
        let Rows::Table(rows) = &documents.rows else { panic!("no table") };
        let ids: Vec<String> = rows.candidates("local", i64::MAX).unwrap().into_iter().map(|row| row.file_id).collect();
        assert_eq!(ids, [uri_of(&file)], "exactly one of the two landed");
        assert_eq!(held(&documents, "local"), 60);
        assert_eq!(*methods.lock().unwrap(), ["manifest", "files.put"]);
        std::fs::remove_dir_all(dir).ok();
    }

    #[cfg(feature = "serve")]
    #[test]
    fn an_id_a_module_chose_that_begins_like_a_pending_row_is_refused_and_the_row_stays_pending() {
        let dir = temp_dir();
        let (url, _) = fake_files_module();
        let process = crate::core::ProcessModule { dir: PathBuf::from("."), command: Vec::new(), env: Default::default(), url: Some(url), auth_field: None, node: None, declares_models: false };
        let client = crate::slot_client::SlotClient::start("files", "acme_files", &process, &Default::default()).unwrap();
        let documents = Documents::with_module(&dir, Some(client)).with_rows(Rows::Table(StoredFiles::open(&StoreSpec::Sqlite(dir.join("state.db"))).unwrap()));
        let Rows::Table(rows) = &documents.rows else { panic!("no table") };
        let failed = documents.put("local", b"hello", "claims-pending.txt", "text/plain").unwrap_err();
        assert!(failed.to_string().contains("keeps for its own rows"), "{failed}");
        let ids: Vec<String> = rows.candidates("local", i64::MAX).unwrap().into_iter().map(|row| row.file_id).collect();
        assert_eq!(ids.len(), 1);
        assert!(ids[0].starts_with(PENDING_PREFIX) && !ids[0].contains("chosen-by-the-module"), "{ids:?}");
        std::fs::remove_dir_all(dir).ok();
    }

    /// The put a fire makes into a files module is awaited, so the runtime runs its other tasks (the lease's
    /// renewal among them) for as long as the module takes to answer.
    #[cfg(feature = "serve")]
    #[test]
    fn a_stream_put_into_a_files_module_lets_the_runtime_run_while_the_module_answers() {
        let dir = temp_dir();
        let (url, _) = fake_files_module();
        let process = crate::core::ProcessModule { dir: PathBuf::from("."), command: Vec::new(), env: Default::default(), url: Some(url), auth_field: None, node: None, declares_models: false };
        let client = crate::slot_client::SlotClient::start("files", "acme_files", &process, &Default::default()).unwrap();
        let documents = Documents::with_module(&dir, Some(client));
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let ticks = runtime.block_on(tokio::task::LocalSet::new().run_until(async {
            let ticks = Rc::new(Cell::new(0u32));
            let counting = ticks.clone();
            let ticker = tokio::task::spawn_local(async move {
                loop {
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                    counting.set(counting.get() + 1);
                }
            });
            let (chunks, _) = Generated::of(5);
            documents.put_stream(PutStream { tenant: "local", name: "slow.txt", content_type: "text/plain", size: Some(5), run: None, chunks }).await.unwrap();
            ticker.abort();
            ticks.get()
        }));
        // The module takes three seconds: a blocked thread would have let the ticker run once, at most.
        assert!(ticks >= 10, "the runtime ran its other tasks {ticks} times in the three seconds the module took to answer");
        std::fs::remove_dir_all(dir).ok();
    }

    #[cfg(feature = "serve")]
    #[test]
    fn a_put_with_no_answer_keeps_its_pending_row_and_one_the_module_answered_a_failure_forgets_it() {
        let dir = temp_dir();
        let (url, _) = fake_files_module();
        let process = crate::core::ProcessModule { dir: PathBuf::from("."), command: Vec::new(), env: Default::default(), url: Some(url), auth_field: None, node: None, declares_models: false };
        let client = crate::slot_client::SlotClient::start("files", "acme_files", &process, &Default::default()).unwrap().answering_within(std::time::Duration::from_millis(500));
        let documents = Documents::with_module(&dir, Some(client)).with_rows(Rows::Table(StoredFiles::open(&StoreSpec::Sqlite(dir.join("state.db"))).unwrap())).with_tenant_limit(100);
        let Rows::Table(rows) = &documents.rows else { panic!("no table") };
        let pending = || -> Vec<String> { rows.candidates("local", i64::MAX).unwrap().into_iter().map(|row| row.file_id).collect() };

        documents.put("local", b"hello", "refuse.txt", "text/plain").unwrap_err();
        assert!(pending().is_empty(), "an answered failure forgets the row");

        documents.put("local", b"hello", "slow.txt", "text/plain").unwrap_err();
        assert_eq!(pending().len(), 1, "a time limit keeps the row");
        assert!(pending()[0].starts_with(PENDING_PREFIX));
        assert_eq!(held(&documents, "local"), 5);
        std::thread::sleep(std::time::Duration::from_secs(3));

        documents.put("local", b"world", "lost.txt", "text/plain").unwrap_err();
        assert_eq!(pending().len(), 2, "a lost answer keeps the row");
        assert_eq!(held(&documents, "local"), 10);
        std::fs::remove_dir_all(dir).ok();
    }
}
