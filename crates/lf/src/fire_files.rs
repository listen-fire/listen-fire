//! The files a `fire` passes, stored before the fired run can start. A fired run may start much later, in
//! another process, when a vendor's link has expired or its module is no longer connected, so the run is
//! handed files this host holds, never a file that still lives at a vendor. The walk is the one a park
//! uses (`park_files`); the files are fetched and stored in the firing run, one `fire` statement at a time.

use std::collections::{HashMap, HashSet};

use crate::documents::{Chunks, Documents, PutStream};
use crate::file_ref::{Owner, owner_of};
use crate::json::{Js, Obj};
use crate::park_files::{MakesFiles, fire_arg_files};
use crate::remote::{FireFetched, FireUnfetched, SegmentAdapters};
use crate::credential_calls::CallOrigin;
use crate::wire::Hv;

pub const FILES: usize = 200;
pub const BYTES: u64 = 1_073_741_824;

/// What one `fire` may store.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    pub files: usize,
    pub bytes: u64,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { files: FILES, bytes: BYTES }
    }
}

/// The first pass: every file value the arguments hold, in the order the walk meets them.
struct Found(Vec<Obj>);

impl MakesFiles for Found {
    fn file(&mut self, descriptor: Obj) -> Hv {
        self.0.push(descriptor.clone());
        Hv::of_js(&Js::Obj(descriptor))
    }
}

/// The second pass: each file value, in the same order, becomes what was stored for it.
struct Swap {
    stored: std::vec::IntoIter<Obj>,
    ran_out: bool,
}

impl MakesFiles for Swap {
    fn file(&mut self, descriptor: Obj) -> Hv {
        match self.stored.next() {
            Some(stored) => Hv::of_js(&Js::Obj(stored)),
            None => {
                self.ran_out = true;
                Hv::of_js(&Js::Obj(descriptor))
            }
        }
    }
}

/// What the files are stored for, which words a refusal.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Passing {
    Fire,
    /// A write to a module that reads stored files.
    Write,
}

fn refused(passing: Passing, name: &str, why: impl std::fmt::Display) -> String {
    match passing {
        Passing::Fire => format!("fire cannot pass the file \"{name}\": {why}"),
        Passing::Write => format!("this write cannot send the file \"{name}\": {why}"),
    }
}

/// What a fire's storing has done so far.
struct Tally {
    files: usize,
    bytes: u64,
    /// Each stored file counted once, whichever spelling of the vendor file named it.
    counted: HashSet<String>,
}

impl Tally {
    fn new() -> Tally {
        Tally { files: 0, bytes: 0, counted: HashSet::new() }
    }
}

/// Why a fire's storing stopped.
#[derive(Debug, PartialEq)]
pub enum Stop {
    /// The fire fails with this message, for the author.
    Failed(String),
    /// The firing stretch's lease is another worker's now: nothing more is fetched, stored or fired.
    LeaseLost,
    /// The firing segment was stopped at its wall clock: nothing more is fetched, stored or fired.
    SegmentStopped,
}

impl From<String> for Stop {
    fn from(message: String) -> Stop {
        Stop::Failed(message)
    }
}

/// What a fire's storing is run under.
pub struct Storing<'a> {
    pub limits: Limits,
    /// Whether the firing stretch still holds its lease; asked before each file's fetch.
    pub still_held: &'a dyn Fn() -> bool,
    /// Whether the firing segment has been stopped at its wall clock; asked beside `still_held` and after each fetch.
    pub stopped: &'a dyn Fn() -> bool,
}

/// How one file that still lives at a vendor is fetched, which `SegmentAdapters` does through its module.
pub(crate) trait FetchesForFire {
    /// The file, or why it came to nothing, taking at most `room` bytes of it.
    async fn fetch_for_fire(&self, file: &Obj, room: u64) -> Result<FireFetched, FireUnfetched>;
}

impl FetchesForFire for SegmentAdapters<'_> {
    async fn fetch_for_fire(&self, file: &Obj, room: u64) -> Result<FireFetched, FireUnfetched> {
        SegmentAdapters::fetch_for_fire(self, file, room).await
    }
}

/// `args` (a fired run's arguments, as a run keeps them) with each file that lives at a vendor stored and
/// replaced by the descriptor of its stored copy; a file the host holds is passed as it is. Any failure fails
/// the whole fire: the files stored before it are left to the collector.
pub async fn stored_for_fire(adapters: &SegmentAdapters<'_>, args: &[Js], storing: Storing<'_>) -> Result<Vec<Js>, Stop> {
    let CallOrigin::Run(in_run) = adapters.origin() else {
        return match files_in(args).0.is_empty() {
            true => Ok(args.to_vec()),
            false => Err("fire stores its file arguments inside the run that fires".to_string().into()),
        };
    };
    store_files(adapters, StoreIn { documents: in_run.documents, run: in_run.id, tenant: adapters.externals().tenant }, args, storing).await
}

/// Where a fire's files are stored: the firing run's own store.
pub struct StoreIn<'a> {
    pub documents: &'a Documents,
    pub run: &'a str,
    pub tenant: &'a str,
}

fn files_in(args: &[Js]) -> (Vec<Obj>, Vec<Hv>) {
    let mut walked: Vec<Hv> = args.iter().map(Hv::of_js).collect();
    let mut found = Found(Vec::new());
    fire_arg_files(&mut found, &mut walked);
    (found.0, walked)
}

pub(crate) async fn store_files(fetcher: &impl FetchesForFire, into: StoreIn<'_>, args: &[Js], storing: Storing<'_>) -> Result<Vec<Js>, Stop> {
    let (files, mut walked) = files_in(args);
    if files.is_empty() {
        return Ok(args.to_vec());
    }
    let stored = store_each(fetcher, into, &files, storing, Passing::Fire).await?;
    let mut swap = Swap { stored: stored.into_iter(), ran_out: false };
    fire_arg_files(&mut swap, &mut walked);
    if swap.ran_out || swap.stored.next().is_some() {
        return Err("fire found a different set of files the second time it walked its arguments".to_string().into());
    }
    Ok(walked.iter().map(Hv::js).collect())
}

/// Each of `files`, in order, replaced by the descriptor of a file the host holds: a file it held is as it was, one
/// that lives at a vendor is fetched through its module and stored in `into`'s run. One source named twice is stored once.
pub(crate) async fn store_each(fetcher: &impl FetchesForFire, into: StoreIn<'_>, files: &[Obj], storing: Storing<'_>, passing: Passing) -> Result<Vec<Obj>, Stop> {
    let Storing { limits, still_held, stopped } = storing;
    refuse_too_many_before_any_fetch(files, limits, passing)?;
    let mut tally = Tally::new();
    // One source named twice in the arguments, under whatever names, is fetched and stored once.
    let mut stored_already: HashMap<String, Obj> = HashMap::new();
    let mut stored = Vec::with_capacity(files.len());
    for descriptor in files {
        if !still_held() {
            return Err(Stop::LeaseLost);
        }
        if stopped() {
            return Err(Stop::SegmentStopped);
        }
        let key = source_key(descriptor);
        if let Some(stored_before) = key.as_ref().and_then(|key| stored_already.get(key)) {
            stored.push(under_own_name(stored_before, descriptor));
            continue;
        }
        let name = descriptor.get("name").and_then(Js::as_str).unwrap_or("file");
        let room = limits.bytes.saturating_sub(tally.bytes);
        let fetched = fetcher.fetch_for_fire(descriptor, room).await;
        // A fetch that ended inside the grace is dropped unread: nothing is stored for a stopped segment.
        if stopped() {
            return Err(Stop::SegmentStopped);
        }
        let made = match fetched {
            Ok(FireFetched::Held(held)) => held,
            Ok(FireFetched::Copy(copy)) => {
                let size = match copy.get("size") {
                    Some(Js::Num(n)) => n.as_u64().unwrap_or_default(),
                    _ => 0,
                };
                counted(&mut tally, Counted { name, uri: uri_of(&copy), size }, Counting { limits, passing })?;
                copy
            }
            Ok(FireFetched::Bytes { name, bytes, content_type, came_from }) => {
                let content_type = content_type.unwrap_or_else(|| "application/octet-stream".into());
                let put = put_in_pieces(&into, &name, &content_type, &bytes).await.map_err(|e| refused(passing, &name, format!("it could not be stored ({e})")))?;
                let uri = uri_of(&put);
                // Recorded where it came from, so the next fire of this vendor file in this run finds this copy.
                if let Some(uri) = &uri {
                    into.documents.note_from(into.tenant, uri, &came_from).map_err(|e| refused(passing, &name, format!("its copy could not be recorded ({})", e.for_the_run("while recording its copy"))))?;
                }
                counted(&mut tally, Counted { name: &name, uri, size: bytes.len() as u64 }, Counting { limits, passing })?;
                put
            }
            Err(FireUnfetched::Why(why)) => return Err(refused(passing, name, why).into()),
            Err(FireUnfetched::PastTheRoom { declared }) => {
                let would = match declared {
                    Some(declared) => tally.bytes.saturating_add(declared).to_string(),
                    None => format!("more than {}", limits.bytes),
                };
                return Err(refused(passing, name, bytes_text(passing, limits, &would)).into());
            }
        };
        if let Some(key) = key {
            stored_already.insert(key, made.clone());
        }
        stored.push(made);
    }
    Ok(stored)
}

/// What makes two files one to fetch and to count: their source, whatever their names. None for a file the host holds, which is
/// neither fetched nor counted. The early count and the storing loop both use it, so they cannot disagree.
fn source_key(descriptor: &Obj) -> Option<String> {
    match owner_of(descriptor.get("source")) {
        Some(Owner::Document { .. }) => None,
        _ => Some(descriptor.get("source").unwrap_or(&Js::Null).to_json()),
    }
}

/// The stored copy of an earlier file of the same source, handed to this one under this one's own name and content type.
fn under_own_name(stored: &Obj, descriptor: &Obj) -> Obj {
    let mut copy = stored.clone();
    for field in ["name", "contentType"] {
        if let Some(own) = descriptor.get(field) {
            copy.insert(field.into(), own.clone());
        }
    }
    copy
}

/// More files to fetch than `limits.files` are refused by the first one past the limit, before any is fetched. A file the host
/// holds already is not fetched, and a source named twice is fetched once, so neither counts.
fn refuse_too_many_before_any_fetch(files: &[Obj], limits: Limits, passing: Passing) -> Result<(), String> {
    let mut to_fetch: HashSet<String> = HashSet::new();
    for descriptor in files {
        let Some(source) = source_key(descriptor) else { continue };
        if to_fetch.insert(source) && to_fetch.len() > limits.files {
            let name = descriptor.get("name").and_then(Js::as_str).unwrap_or("file");
            return Err(refused(passing, name, files_text(passing, limits)));
        }
    }
    Ok(())
}

fn uri_of(descriptor: &Obj) -> Option<String> {
    match owner_of(descriptor.get("source")) {
        Some(Owner::Document { object_uri }) => Some(object_uri),
        _ => None,
    }
}

/// The bytes written to the store a piece at a time, the runtime let in between, so the lease's renewal
/// runs while a large file is written.
const PIECE_BYTES: usize = 1 << 20;

struct Pieces<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Chunks for Pieces<'_> {
    async fn next(&mut self) -> Option<Result<Vec<u8>, String>> {
        if self.at >= self.bytes.len() {
            return None;
        }
        tokio::task::yield_now().await;
        let end = (self.at + PIECE_BYTES).min(self.bytes.len());
        let piece = self.bytes[self.at..end].to_vec();
        self.at = end;
        Some(Ok(piece))
    }
}

async fn put_in_pieces(into: &StoreIn<'_>, name: &str, content_type: &str, bytes: &[u8]) -> Result<Obj, String> {
    let put = PutStream { tenant: into.tenant, name, content_type, size: Some(bytes.len() as u64), run: Some(into.run), chunks: Pieces { bytes, at: 0 } };
    into.documents.put_stream(put).await.map_err(|e| e.for_the_run(&format!("while storing the file \"{name}\"")))
}

fn files_text(passing: Passing, limits: Limits) -> String {
    match passing {
        Passing::Fire => format!("a fire passes at most {} files that are stored for it", limits.files),
        Passing::Write => format!("a write sends at most {} files that are stored for it", limits.files),
    }
}

fn bytes_text(passing: Passing, limits: Limits, would_hold: &str) -> String {
    match passing {
        Passing::Fire => format!("a fire passes at most {} bytes of files that are stored for it, and with this one it would pass {would_hold}", limits.bytes),
        Passing::Write => format!("a write sends at most {} bytes of files that are stored for it, and with this one it would send {would_hold}", limits.bytes),
    }
}

/// The limits a file is counted against, and the words of the refusal.
#[derive(Clone, Copy)]
struct Counting {
    limits: Limits,
    passing: Passing,
}

/// One stored file, to be counted against a fire's limits.
struct Counted<'a> {
    name: &'a str,
    uri: Option<String>,
    size: u64,
}

fn counted(tally: &mut Tally, file: Counted<'_>, counting: Counting) -> Result<(), String> {
    let Counted { name, uri, size } = file;
    let Counting { limits, passing } = counting;
    if uri.as_ref().is_some_and(|uri| tally.counted.contains(uri)) {
        return Ok(());
    }
    if tally.files + 1 > limits.files {
        return Err(refused(passing, name, files_text(passing, limits)));
    }
    let would_hold = tally.bytes.saturating_add(size);
    if would_hold > limits.bytes {
        return Err(refused(passing, name, bytes_text(passing, limits, &would_hold.to_string())));
    }
    tally.files += 1;
    tally.bytes = would_hold;
    tally.counted.extend(uri);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::obj;

    fn vendor_file(handle: &str) -> Js {
        Js::Obj(obj! { "__brand" => Js::str("FileRef"), "name" => Js::str(format!("{handle}.txt")), "source" => Js::Obj(obj! { "adapterType" => Js::str("vendor"), "handle" => Js::str(handle) }) })
    }

    fn descriptor_of(handle: &str) -> Obj {
        match vendor_file(handle) {
            Js::Obj(descriptor) => descriptor,
            _ => unreachable!(),
        }
    }

    fn arg_holding(files: &[Js]) -> Js {
        let items: Vec<Js> = files.iter().map(|file| Js::Obj(obj! { "kind" => Js::str("recordValue"), "value" => Js::Obj(obj! { "kind" => Js::str("file"), "file" => file.clone() }) })).collect();
        Js::Obj(obj! { "kind" => Js::str("tuple"), "slots" => Js::Arr(items) })
    }

    #[test]
    fn the_walk_finds_each_file_value_in_order_and_the_swap_puts_back_what_was_stored_for_it() {
        let args = [arg_holding(&[vendor_file("a"), vendor_file("b")]), Js::Obj(obj! { "kind" => Js::str("value"), "value" => vendor_file("data-not-a-file") })];
        let mut walked: Vec<Hv> = args.iter().map(Hv::of_js).collect();
        let mut found = Found(Vec::new());
        fire_arg_files(&mut found, &mut walked);
        let names: Vec<_> = found.0.iter().map(|d| d.get("name").and_then(Js::as_str).unwrap().to_string()).collect();
        assert_eq!(names, ["a.txt", "b.txt"], "a file shaped value among data is data, and is not walked");

        let stored: Vec<Obj> = ["one", "two"].iter().map(|id| obj! { "__brand" => Js::str("FileRef"), "name" => Js::str(*id), "source" => Js::Obj(obj! { "store" => Js::str("document"), "objectUri" => Js::str(*id) }) }).collect();
        let mut swap = Swap { stored: stored.into_iter(), ran_out: false };
        fire_arg_files(&mut swap, &mut walked);
        assert!(!swap.ran_out && swap.stored.next().is_none());
        let after = walked.iter().map(Hv::js).collect::<Vec<_>>();
        let text = after[0].to_json();
        assert!(text.contains(r#""objectUri":"one""#) && text.contains(r#""objectUri":"two""#) && !text.contains("vendor"), "{text}");
        assert_eq!(after[1], args[1], "the data beside them is as it was");
    }

    use crate::backend::StoreSpec;
    use crate::documents::Rows;
    use crate::stored_files::{StoredFiles, VendorHandle};
    use std::cell::{Cell, RefCell};

    const TENANT: &str = "local";
    const RUN: &str = "run-1";

    fn store() -> (Documents, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("lf-fire-files-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        (Documents::new(&dir).with_rows(Rows::Table(StoredFiles::open(&StoreSpec::Sqlite(dir.join("state.db"))).unwrap())), dir)
    }

    fn handle_of(file: &Obj) -> String {
        match owner_of(file.get("source")) {
            Some(Owner::Adapter { handle, .. }) => handle,
            _ => String::new(),
        }
    }

    fn came_from(handle: &str) -> VendorHandle {
        VendorHandle { owner: "vendor".into(), credential: None, handle: handle.into() }
    }

    /// A module that serves each handle as `size` letters, asked in order, and says what it was asked. Like the
    /// host's own fetch it gives no more than the room it is given.
    struct Vendor {
        size: usize,
        asked: RefCell<Vec<String>>,
        /// Called with the number of files asked so far, after the asking.
        after_ask: Box<dyn Fn(usize)>,
        /// Answers whole whatever room it is given, as a fetch that was not told the room does: the count's own byte check is what refuses.
        ignores_room: bool,
    }

    impl Vendor {
        fn of(size: usize) -> Vendor {
            Vendor { size, asked: RefCell::new(Vec::new()), after_ask: Box::new(|_| {}), ignores_room: false }
        }
    }

    impl FetchesForFire for Vendor {
        async fn fetch_for_fire(&self, file: &Obj, room: u64) -> Result<FireFetched, FireUnfetched> {
            let handle = handle_of(file);
            self.asked.borrow_mut().push(handle.clone());
            (self.after_ask)(self.asked.borrow().len());
            if !self.ignores_room && self.size as u64 > room {
                return Err(FireUnfetched::PastTheRoom { declared: Some(self.size as u64) });
            }
            Ok(FireFetched::Bytes { name: format!("{handle}.txt"), bytes: vec![b'A'; self.size], content_type: None, came_from: came_from(&handle) })
        }
    }

    fn vendor_files(handles: &[&str]) -> Vec<Js> {
        let files: Vec<Js> = handles.iter().map(|handle| vendor_file(handle)).collect();
        vec![arg_holding(&files)]
    }

    fn on_one_thread<F: std::future::Future>(future: F) -> F::Output {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, future)
    }

    fn stored_with(vendor: &Vendor, documents: &Documents, handles: &[&str], storing: Storing<'_>) -> Result<Vec<Js>, Stop> {
        let into = StoreIn { documents, run: RUN, tenant: TENANT };
        on_one_thread(store_files(vendor, into, &vendor_files(handles), storing))
    }

    #[test]
    fn a_fire_storing_through_a_link_at_the_tenant_folder_tells_the_run_no_host_path() {
        let (documents, dir) = store();
        let outside = dir.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        let tenant_folder = dir.join("files/movement-files").join(TENANT);
        std::fs::create_dir_all(tenant_folder.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&outside, &tenant_folder).unwrap();
        let refused = stored_with(&Vendor::of(3), &documents, &["a"], Storing { limits: Limits::default(), still_held: &|| true, stopped: &|| false });
        let Some(Stop::Failed(text)) = refused.err() else { panic!("a link where the tenant's folder belongs is refused") };
        assert!(!text.contains(dir.file_name().unwrap().to_str().unwrap()), "{text}");
        assert!(text.contains("a.txt") && text.contains("the operator's log has the detail"), "{text}");
        let full = documents.put(TENANT, b"abc", "a.txt", "text/plain").unwrap_err();
        assert!(full.contains("the operator's log has the detail"), "{full}");
        assert!(std::fs::read_dir(&outside).unwrap().next().is_none(), "something was written at the link's target");
        let _ = std::fs::remove_dir_all(dir);
    }

    fn written_with(vendor: &Vendor, documents: &Documents, handles: &[&str], storing: Storing<'_>) -> Result<Vec<Obj>, Stop> {
        let into = StoreIn { documents, run: RUN, tenant: TENANT };
        let files: Vec<Obj> = handles.iter().map(|handle| match vendor_file(handle) {
            Js::Obj(descriptor) => descriptor,
            _ => unreachable!(),
        }).collect();
        on_one_thread(store_each(vendor, into, &files, storing, Passing::Write))
    }

    #[test]
    fn a_write_with_a_201st_file_is_refused_in_its_own_words_before_it_is_sent() {
        let (documents, dir) = store();
        let vendor = Vendor::of(3);
        let handles: Vec<String> = (0..201).map(|n| format!("f{n}")).collect();
        let handles: Vec<&str> = handles.iter().map(String::as_str).collect();
        let refused = written_with(&vendor, &documents, &handles, Storing { limits: Limits::default(), still_held: &|| true, stopped: &|| false });
        assert_eq!(refused.err(), Some(Stop::Failed("this write cannot send the file \"f200.txt\": a write sends at most 200 files that are stored for it".into())));
        assert!(vendor.asked.borrow().is_empty(), "the vendor was asked for {} files before the refusal", vendor.asked.borrow().len());
        assert!(documents.find_from(TENANT, &came_from("f0").finding(RUN)).unwrap().is_none(), "nothing was stored");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_file_named_twice_counts_once_toward_the_limit_on_files() {
        let (documents, dir) = store();
        let vendor = Vendor::of(3);
        let mut handles: Vec<String> = (0..200).map(|n| format!("f{n}")).collect();
        handles.push("f0".into());
        let handles: Vec<&str> = handles.iter().map(String::as_str).collect();
        let stored = written_with(&vendor, &documents, &handles, Storing { limits: Limits::default(), still_held: &|| true, stopped: &|| false }).unwrap();
        assert_eq!((stored.len(), vendor.asked.borrow().len()), (201, 200));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_write_whose_files_pass_the_byte_limit_is_refused_by_the_file_that_passes_it() {
        let (documents, dir) = store();
        let refused = written_with(&Vendor::of(6), &documents, &["a", "b"], Storing { limits: Limits { files: 200, bytes: 10 }, still_held: &|| true, stopped: &|| false });
        assert_eq!(refused.err(), Some(Stop::Failed("this write cannot send the file \"b.txt\": a write sends at most 10 bytes of files that are stored for it, and with this one it would send 12".into())));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_write_whose_file_cannot_be_stored_names_the_file_and_no_host_path() {
        let (documents, dir) = store();
        let outside = dir.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        let tenant_folder = dir.join("files/movement-files").join(TENANT);
        std::fs::create_dir_all(tenant_folder.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&outside, &tenant_folder).unwrap();
        let refused = written_with(&Vendor::of(3), &documents, &["a"], Storing { limits: Limits::default(), still_held: &|| true, stopped: &|| false });
        let Some(Stop::Failed(text)) = refused.err() else { panic!("a link where the tenant's folder belongs is refused") };
        assert!(text.starts_with("this write cannot send the file \"a.txt\": "), "{text}");
        assert!(!text.contains(dir.file_name().unwrap().to_str().unwrap()) && !text.contains("http"), "{text}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_write_whose_segment_stopped_fetches_nothing_and_stores_nothing() {
        let (documents, dir) = store();
        let vendor = Vendor::of(3);
        let refused = written_with(&vendor, &documents, &["a", "b"], Storing { limits: Limits::default(), still_held: &|| true, stopped: &|| true });
        assert_eq!(refused.err(), Some(Stop::SegmentStopped));
        assert!(vendor.asked.borrow().is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_write_stores_a_file_once_for_the_run_and_a_second_write_finds_the_copy() {
        let (documents, dir) = store();
        let vendor = Vendor::of(3);
        let storing = || Storing { limits: Limits::default(), still_held: &|| true, stopped: &|| false };
        let first = written_with(&vendor, &documents, &["a", "a"], storing()).unwrap();
        assert_eq!(first[0], first[1], "one file named twice is stored once");
        assert_eq!(vendor.asked.borrow().len(), 1);
        let uri = uri_of(&first[0]).expect("a stored copy");
        assert!(documents.find_from(TENANT, &came_from("a").finding(RUN)).unwrap().is_some_and(|found| found == uri), "recorded with its run and where it came from");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_201st_file_is_refused_by_name_before_any_file_is_fetched_or_stored() {
        let (documents, dir) = store();
        let vendor = Vendor::of(3);
        let handles: Vec<String> = (0..201).map(|n| format!("f{n}")).collect();
        let handles: Vec<&str> = handles.iter().map(String::as_str).collect();
        let refused = stored_with(&vendor, &documents, &handles, Storing { limits: Limits { files: 200, bytes: BYTES }, still_held: &|| true, stopped: &|| false });
        assert_eq!(refused.err(), Some(Stop::Failed("fire cannot pass the file \"f200.txt\": a fire passes at most 200 files that are stored for it".into())));
        assert!(vendor.asked.borrow().is_empty(), "no file was fetched before the refusal");
        assert!(documents.find_from(TENANT, &came_from("f0").finding(RUN)).unwrap().is_none(), "nothing was stored");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_limits_worth_of_sources_plus_a_repeat_under_another_name_passes_with_one_fetch_per_source() {
        let (documents, dir) = store();
        let vendor = Vendor::of(3);
        let mut files: Vec<Obj> = (0..200).map(|n| descriptor_of(&format!("f{n}"))).collect();
        let mut renamed = descriptor_of("f0");
        renamed.insert("name".into(), Js::str("another.txt"));
        renamed.insert("contentType".into(), Js::str("text/csv"));
        files.push(renamed);
        let into = StoreIn { documents: &documents, run: RUN, tenant: TENANT };
        let stored = on_one_thread(store_each(&vendor, into, &files, Storing { limits: Limits { files: 200, bytes: 600 }, still_held: &|| true, stopped: &|| false }, Passing::Write)).unwrap();
        assert_eq!(stored.len(), 201);
        assert_eq!(vendor.asked.borrow().len(), 200, "one fetch per source");
        assert_eq!(stored[200].get("source"), stored[0].get("source"), "answered from the first copy");
        assert_eq!(stored[200].get("name"), Some(&Js::str("another.txt")));
        assert_eq!(stored[200].get("contentType"), Some(&Js::str("text/csv")));
        assert_eq!(stored[0].get("name"), Some(&Js::str("f0.txt")), "the first keeps its own name");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn one_source_past_the_limit_of_distinct_sources_is_refused_before_any_fetch() {
        let (documents, dir) = store();
        let vendor = Vendor::of(3);
        let mut files: Vec<Obj> = (0..201).map(|n| descriptor_of(&format!("f{n}"))).collect();
        let mut renamed = descriptor_of("f0");
        renamed.insert("name".into(), Js::str("another.txt"));
        files.push(renamed);
        let into = StoreIn { documents: &documents, run: RUN, tenant: TENANT };
        let refused = on_one_thread(store_each(&vendor, into, &files, Storing { limits: Limits { files: 200, bytes: BYTES }, still_held: &|| true, stopped: &|| false }, Passing::Write));
        assert_eq!(refused.err(), Some(Stop::Failed("this write cannot send the file \"f200.txt\": a write sends at most 200 files that are stored for it".into())));
        assert!(vendor.asked.borrow().is_empty(), "no file was fetched before the refusal");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_source_shared_by_two_names_counts_its_bytes_once() {
        let (documents, dir) = store();
        let vendor = Vendor::of(5);
        let first = descriptor_of("a");
        let mut second = descriptor_of("a");
        second.insert("name".into(), Js::str("b.txt"));
        let into = StoreIn { documents: &documents, run: RUN, tenant: TENANT };
        let stored = on_one_thread(store_each(&vendor, into, &[first, second], Storing { limits: Limits { files: 2, bytes: 5 }, still_held: &|| true, stopped: &|| false }, Passing::Write)).unwrap();
        assert_eq!(stored.len(), 2);
        assert_eq!(vendor.asked.borrow().len(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_byte_total_passed_by_the_second_file_refuses_it_by_name_and_leaves_the_first_stored() {
        let (documents, dir) = store();
        let vendor = Vendor::of(6);
        let refused = stored_with(&vendor, &documents, &["a", "b"], Storing { limits: Limits { files: 200, bytes: 10 }, still_held: &|| true, stopped: &|| false });
        assert_eq!(refused.err(), Some(Stop::Failed("fire cannot pass the file \"b.txt\": a fire passes at most 10 bytes of files that are stored for it, and with this one it would pass 12".into())));
        assert!(documents.find_from(TENANT, &came_from("a").finding(RUN)).unwrap().is_some(), "the first file is left stored");
        assert!(documents.find_from(TENANT, &came_from("b").finding(RUN)).unwrap().is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_byte_total_passed_by_a_file_that_came_whole_is_refused_by_the_count_itself() {
        let (documents, dir) = store();
        let mut vendor = Vendor::of(6);
        vendor.ignores_room = true;
        let refused = stored_with(&vendor, &documents, &["a", "b"], Storing { limits: Limits { files: 200, bytes: 10 }, still_held: &|| true, stopped: &|| false });
        assert_eq!(refused.err(), Some(Stop::Failed("fire cannot pass the file \"b.txt\": a fire passes at most 10 bytes of files that are stored for it, and with this one it would pass 12".into())));
        assert_eq!(*vendor.asked.borrow(), ["a", "b"], "the second was fetched whole before the count refused it");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_lease_lost_between_two_files_asks_for_no_more_and_stops_by_name() {
        let (documents, dir) = store();
        let held = std::rc::Rc::new(Cell::new(true));
        let mut vendor = Vendor::of(3);
        // The first ask ends the lease: the worker lost it while it was fetching.
        vendor.after_ask = Box::new({
            let held = held.clone();
            move |_| held.set(false)
        });
        let stopped = stored_with(&vendor, &documents, &["a", "b"], Storing { limits: Limits::default(), still_held: &|| held.get(), stopped: &|| false });
        assert_eq!(stopped.err(), Some(Stop::LeaseLost));
        assert_eq!(*vendor.asked.borrow(), ["a"], "the second file was not asked for");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_fire_whose_segment_is_stopped_fetches_and_stores_nothing_more() {
        let (documents, dir) = store();
        let stopped = std::rc::Rc::new(Cell::new(false));
        let mut vendor = Vendor::of(3);
        // The stop comes while the first file is being fetched; the fetch itself ends inside the grace.
        vendor.after_ask = Box::new({
            let stopped = stopped.clone();
            move |_| stopped.set(true)
        });
        let ended = stored_with(&vendor, &documents, &["a", "b", "c"], Storing { limits: Limits::default(), still_held: &|| true, stopped: &|| stopped.get() });
        assert_eq!(ended.err(), Some(Stop::SegmentStopped));
        assert_eq!(*vendor.asked.borrow(), ["a"], "no further file was fetched");
        assert!(documents.find_from(TENANT, &came_from("a").finding(RUN)).unwrap().is_none(), "the file fetched as the segment stopped was not stored");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_fire_whose_segment_is_stopped_before_its_first_file_asks_the_vendor_for_nothing() {
        let (documents, dir) = store();
        let vendor = Vendor::of(3);
        let ended = stored_with(&vendor, &documents, &["a", "b"], Storing { limits: Limits::default(), still_held: &|| true, stopped: &|| true });
        assert_eq!(ended.err(), Some(Stop::SegmentStopped));
        assert!(vendor.asked.borrow().is_empty(), "no request was made: {:?}", vendor.asked.borrow());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_copy_stored_for_a_fire_is_recorded_as_the_copy_of_its_vendor_file_in_that_run() {
        let (documents, dir) = store();
        let vendor = Vendor::of(5);
        let args = stored_with(&vendor, &documents, &["a"], Storing { limits: Limits::default(), still_held: &|| true, stopped: &|| false }).unwrap();
        let stored = args[0].to_json();
        let found = documents.find_from(TENANT, &came_from("a").finding(RUN)).unwrap().expect("the copy is found again in the same run");
        assert!(stored.contains(&found), "{stored} names {found}");
        assert!(documents.find_from(TENANT, &came_from("a").finding("run-2")).unwrap().is_none(), "another run finds none");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn one_vendor_file_under_two_spellings_is_counted_once_when_the_second_is_found_as_the_first_copy() {
        let (documents, dir) = store();
        // A vendor that, like the host's fetch, answers the copy it already stored for this run.
        struct Reusing<'a>(Vendor, &'a Documents);
        impl FetchesForFire for Reusing<'_> {
            async fn fetch_for_fire(&self, file: &Obj, room: u64) -> Result<FireFetched, FireUnfetched> {
                let handle = handle_of(file);
                if let Some(object_uri) = self.1.find_from(TENANT, &came_from(&handle).finding(RUN)).unwrap() {
                    let copy = obj! { "__brand" => Js::str("FileRef"), "name" => Js::str("a.txt"), "size" => Js::Num(5u64.into()), "source" => Js::Obj(obj! { "store" => Js::str("document"), "objectUri" => Js::Str(object_uri) }) };
                    self.0.asked.borrow_mut().push(format!("reused {handle}"));
                    return Ok(FireFetched::Copy(copy));
                }
                self.0.fetch_for_fire(file, room).await
            }
        }
        let twice = Js::Obj(obj! { "kind" => Js::str("tuple"), "slots" => Js::Arr(vec![
            Js::Obj(obj! { "kind" => Js::str("recordValue"), "value" => Js::Obj(obj! { "kind" => Js::str("file"), "file" => vendor_file("a") }) }),
            Js::Obj(obj! { "kind" => Js::str("recordValue"), "value" => Js::Obj(obj! { "kind" => Js::str("file"), "file" => {
                let Js::Obj(mut other) = vendor_file("a") else { unreachable!() };
                other.insert("contentType".into(), Js::str("text/plain"));
                Js::Obj(other)
            } }) }),
        ]) });
        let vendor = Reusing(Vendor::of(5), &documents);
        let into = StoreIn { documents: &documents, run: RUN, tenant: TENANT };
        let one_file_only = Storing { limits: Limits { files: 1, bytes: 5 }, still_held: &|| true, stopped: &|| false };
        let args = on_one_thread(store_files(&vendor, into, &[twice], one_file_only)).unwrap();
        assert_eq!(*vendor.0.asked.borrow(), ["a"], "the module is asked once");
        let text = args[0].to_json();
        assert_eq!(text.matches("objectUri").count(), 2);
        let uris: HashSet<&str> = text.split("\"objectUri\":\"").skip(1).filter_map(|rest| rest.split('"').next()).collect();
        assert_eq!(uris.len(), 1, "both spellings are handed the one stored file: {text}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn one_vendor_file_under_two_source_spellings_goes_down_the_found_copy_road_and_is_counted_and_stored_once() {
        let (documents, dir) = store();
        // A vendor that, like the host's fetch, answers the copy it already stored for this run.
        struct Reusing<'a>(Vendor, &'a Documents);
        impl FetchesForFire for Reusing<'_> {
            async fn fetch_for_fire(&self, file: &Obj, room: u64) -> Result<FireFetched, FireUnfetched> {
                let handle = handle_of(file);
                if let Some(object_uri) = self.1.find_from(TENANT, &came_from(&handle).finding(RUN)).unwrap() {
                    let copy = obj! { "__brand" => Js::str("FileRef"), "name" => Js::str("a.txt"), "size" => Js::Num(5u64.into()), "source" => Js::Obj(obj! { "store" => Js::str("document"), "objectUri" => Js::Str(object_uri) }) };
                    self.0.asked.borrow_mut().push(format!("reused {handle}"));
                    return Ok(FireFetched::Copy(copy));
                }
                self.0.fetch_for_fire(file, room).await
            }
        }
        // The same vendor file as `adapterType`, and as the wire's `ownerAdapterType`: two sources to the count, one handle to the store.
        let other_spelling = Js::Obj(obj! { "__brand" => Js::str("FileRef"), "name" => Js::str("a.txt"), "source" => Js::Obj(obj! { "ownerAdapterType" => Js::str("vendor"), "handle" => Js::str("a") }) });
        let twice = arg_holding(&[vendor_file("a"), other_spelling]);
        let vendor = Reusing(Vendor::of(5), &documents);
        let into = StoreIn { documents: &documents, run: RUN, tenant: TENANT };
        // The early count sees two sources, so the files limit is two; the five bytes can only be spent once, by the copy found for the second.
        let one_copy_of_five_bytes = Storing { limits: Limits { files: 2, bytes: 5 }, still_held: &|| true, stopped: &|| false };
        let args = on_one_thread(store_files(&vendor, into, &[twice], one_copy_of_five_bytes)).unwrap();
        assert_eq!(*vendor.0.asked.borrow(), ["a", "reused a"], "the module is asked once and the second is found as the first copy");
        let text = args[0].to_json();
        assert_eq!(text.matches("objectUri").count(), 2);
        let uris: HashSet<&str> = text.split("\"objectUri\":\"").skip(1).filter_map(|rest| rest.split('"').next()).collect();
        assert_eq!(uris.len(), 1, "both spellings are handed the one stored file: {text}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_large_file_is_written_while_the_runtime_still_runs_its_other_tasks() {
        let (documents, dir) = store();
        let bytes = vec![b'Z'; 24 << 20];
        let into = StoreIn { documents: &documents, run: RUN, tenant: TENANT };
        let ticks = on_one_thread(async {
            let running = std::rc::Rc::new(Cell::new(true));
            let ticking = {
                let running = running.clone();
                tokio::task::spawn_local(async move {
                    let mut ticks = 0;
                    while running.get() {
                        tokio::time::sleep(std::time::Duration::from_millis(1)).await;
                        ticks += 1;
                    }
                    ticks
                })
            };
            put_in_pieces(&into, "big.txt", "text/plain", &bytes).await.unwrap();
            running.set(false);
            ticking.await.unwrap()
        });
        assert!(ticks > 0, "no other task ran while the file was written");
        let _ = std::fs::remove_dir_all(dir);
    }
}
