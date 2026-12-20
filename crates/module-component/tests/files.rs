// The files interface (`lf:module/call-files`): a component of either files world loads and says it
// imports files; `put` and `read` move a file's bytes through a `FileStore` this test provides, in
// chunks, within the limits of one file, one call and the budget of bytes in flight; a call lent
// nothing is refused both; and when a call ends, passes its time or its copy traps, its streams are
// closed, its half written files removed and its budget given back.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use futures::StreamExt;
use futures::future::BoxFuture;
use module_component::{
    CHUNK, ComponentError, ComponentModule, FILE_BYTES, FileBytes, FileStore, FilesLending, InFlight, LentFiles, Lending, Loading, Origin, Putting, Reaches, STREAM_HOLDS, StateAccess, StateAt, StateError, StatePage,
    StatePlace, StateStore, Storing, Swap,
};
use serde_json::{Value, json};

/// Builds the two fixtures once per test binary, with module-kit's tools.

/// Every port of 127.0.0.1 over http, lent as origins are: what these tests are about is what a reached
/// server answers, and each binds a port of its own after the module is loaded or beside another.
fn every_port_of_loopback() -> Vec<Origin> {
    (1..=u16::MAX).filter_map(|port| Origin::of(&format!("http://127.0.0.1:{port}"))).collect()
}
fn built() -> &'static (PathBuf, PathBuf) {
    static BUILT: OnceLock<(PathBuf, PathBuf)> = OnceLock::new();
    BUILT.get_or_init(|| {
        let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixture/filer/build.mjs");
        let output = Command::new("node")
            .arg(&script)
            .output()
            .unwrap_or_else(|e| panic!("running `node {}` (needs Node and `pnpm install`): {e}", script.display()));
        assert!(output.status.success(), "`node {}` failed:\n{}", script.display(), String::from_utf8_lossy(&output.stderr));
        let printed = String::from_utf8(output.stdout).unwrap();
        let mut paths = printed.lines().map(PathBuf::from);
        (paths.next().unwrap(), paths.next().unwrap())
    })
}

fn on_listen_fire_runtime<F: Future>(future: F) -> F::Output {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    tokio::task::LocalSet::new().block_on(&runtime, future)
}

fn loading() -> Loading {
    Loading::new(Reaches::default(), declares_state_and_files())
}

fn filer(loading: Loading) -> ComponentModule {
    ComponentModule::load(&built().0, loading).unwrap()
}

/// A store on disk, in a folder of its own: a file's part is `part-<n>` until it is whole, then `<n>`.
/// It says what it was asked, and the largest chunk it was given. `{"synthetic":n}` opens n bytes of
/// sevens that are nowhere on disk; `{"failing":n}` gives n bytes of sevens and then an error;
/// `{"empty":true}` gives empty chunks for ever.
struct Disk {
    root: PathBuf,
    next: AtomicU64,
    said: Arc<Mutex<Vec<String>>>,
    largest: Arc<AtomicU64>,
    /// When set, every `open` waits here before it answers.
    meeting: Mutex<Option<Arc<tokio::sync::Barrier>>>,
}

impl Disk {
    fn new() -> Arc<Disk> {
        let root = std::env::temp_dir().join(format!("lf-files-{}-{}", std::process::id(), NEXT_DISK.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&root).unwrap();
        Arc::new(Disk { root, next: AtomicU64::new(1), said: Arc::default(), largest: Arc::default(), meeting: Mutex::default() })
    }

    fn said(&self) -> Vec<String> {
        self.said.lock().unwrap().clone()
    }

    fn files(&self, tenant: &str) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.root.join(tenant)).map(|dir| dir.map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
        names.sort();
        names
    }

    fn bytes(&self, tenant: &str, value: &str) -> Vec<u8> {
        let value: Value = serde_json::from_str(value).unwrap();
        std::fs::read(self.root.join(tenant).join(value["id"].as_str().unwrap())).unwrap()
    }
}

impl Drop for Disk {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.root).ok();
    }
}

static NEXT_DISK: AtomicU64 = AtomicU64::new(0);

impl FileStore for Disk {
    fn put(&self, tenant: &str, putting: Putting) -> Result<Storing, String> {
        let Putting { name, size, body, .. } = putting;
        let id = self.next.fetch_add(1, Ordering::Relaxed).to_string();
        let folder = self.root.join(tenant);
        std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
        let part = format!("part-{id}");
        let mut file = std::fs::File::create(folder.join(&part)).map_err(|e| e.to_string())?;
        self.said.lock().unwrap().push(format!("put {name}"));
        let (said, largest, whole) = (self.said.clone(), self.largest.clone(), folder.join(&id));
        let part_path = folder.join(&part);
        let stored = Box::pin(async move {
            let mut body = body;
            let mut stored = 0u64;
            while let Some(chunk) = body.next().await {
                let chunk = chunk?;
                largest.fetch_max(chunk.len() as u64, Ordering::Relaxed);
                file.write_all(&chunk).map_err(|e| e.to_string())?;
                stored += chunk.len() as u64;
            }
            drop(file);
            std::fs::rename(&part_path, &whole).map_err(|e| e.to_string())?;
            said.lock().unwrap().push(format!("stored {name}"));
            Ok(json!({ "id": id, "name": name, "size": stored, "declared": size }).to_string())
        });
        Ok(Storing { part, stored })
    }

    fn open(&self, tenant: &str, file: &Value) -> BoxFuture<'static, Result<FileBytes, String>> {
        let opened = match (file["synthetic"].as_u64(), file["id"].as_str()) {
            (Some(size), _) => Ok(sevens(size)),
            (None, _) if file["failing"].is_u64() => Ok(failing_after(file["failing"].as_u64().unwrap())),
            (None, _) if file["empty"].is_boolean() => Ok(Box::pin(futures::stream::repeat_with(|| Ok(Vec::new()))) as FileBytes),
            (None, Some(id)) => std::fs::File::open(self.root.join(tenant).join(id)).map(chunks).map_err(|e| e.to_string()),
            (None, None) => Err(format!("no such file {file}")),
        };
        let meeting = self.meeting.lock().unwrap().clone();
        Box::pin(async move {
            if let Some(meeting) = meeting {
                meeting.wait().await;
            }
            opened
        })
    }

    fn remove(&self, tenant: &str, part: &str) -> Result<(), String> {
        self.said.lock().unwrap().push(format!("removed {part}"));
        std::fs::remove_file(self.root.join(tenant).join(part)).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e.to_string()) })
    }
}

fn chunks(file: std::fs::File) -> FileBytes {
    Box::pin(futures::stream::unfold(file, |mut file| async move {
        let mut chunk = vec![0; CHUNK];
        match file.read(&mut chunk) {
            Ok(0) => None,
            Ok(n) => {
                chunk.truncate(n);
                Some((Ok(chunk), file))
            }
            Err(e) => Some((Err(e.to_string()), file)),
        }
    }))
}

fn failing_after(size: u64) -> FileBytes {
    Box::pin(sevens(size).chain(futures::stream::once(async { Err("the disk failed".to_owned()) })))
}

fn sevens(size: u64) -> FileBytes {
    Box::pin(futures::stream::unfold(size, |left| async move {
        let n = left.min(CHUNK as u64);
        (n > 0).then(|| (Ok(vec![7; n as usize]), left - n))
    }))
}

/// Lends `store`'s files of tenant "t" to a call, which may read `readable` too.
fn lent(store: &Arc<Disk>, readable: Vec<Value>, in_flight: &InFlight) -> FilesLending {
    FilesLending::Lent(LentFiles { store: store.clone(), tenant: "t".to_owned(), readable, in_flight: in_flight.clone() })
}

async fn ask_with(module: &ComponentModule, envelope: &str, files: FilesLending) -> Result<String, ComponentError> {
    let calling = module_component::Calling { tenant: "t", envelope: envelope.as_bytes(), header: None, lending: Lending::refusing("no state"), files, limits: module_component::RequestLimits::NotCounted, lent: None };
    module.call_with(calling).await.map(|answer| String::from_utf8(answer).unwrap())
}

async fn ask(module: &ComponentModule, op: &str) -> String {
    ask_with(module, &format!(r#"{{"op":"{op}"}}"#), FilesLending::not_lent("records.list")).await.unwrap()
}

/// Byte `i` of a file the fixture stores is `i % 251`.
fn pattern(bytes: usize) -> Vec<u8> {
    (0..bytes).map(|i| (i % 251) as u8).collect()
}

/// The files this process holds open under `folder`, as `lsof` lists them. Other tests in the same
/// process open and close their own files meanwhile, so the count is of this test's folder only.
fn open_files(folder: &std::path::Path) -> usize {
    let output = Command::new("lsof").args(["-n", "-P", "-Fn", "-p", &std::process::id().to_string()]).output().unwrap();
    let folder = folder.canonicalize().unwrap();
    String::from_utf8_lossy(&output.stdout).lines().filter(|line| line.strip_prefix('n').is_some_and(|name| name.starts_with(&*folder.to_string_lossy()))).count()
}

/// The value inside an `ok:` answer.
fn ok(answer: &str) -> &str {
    answer.strip_prefix("ok:").unwrap_or_else(|| panic!("not ok: {answer}"))
}

#[test]
fn a_component_of_each_files_world_loads_and_says_it_imports_files() {
    let (filer, state_filer) = built();
    on_listen_fire_runtime(async {
        for wasm in [filer, state_filer] {
            let module = ComponentModule::load(wasm, loading()).unwrap_or_else(|e| panic!("{}: {e}", wasm.display()));
            assert!(module.capabilities().files);
            assert_eq!(ask(&module, "echo").await, "echo");
            let bytes = std::fs::read(wasm).unwrap();
            assert!(module_component::capabilities_of(&bytes, None).unwrap().files);
        }
    });
}

#[test]
fn a_component_that_does_not_import_files_does_not_say_so() {
    let hello = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixture/hello/hello.wasm");
    if !hello.exists() {
        let output = Command::new("node").arg(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixture/hello/build.mjs")).output().unwrap();
        assert!(output.status.success());
    }
    on_listen_fire_runtime(async {
        assert!(!ComponentModule::load(&hello, loading()).unwrap().capabilities().files);
    });
}

#[test]
fn a_call_lent_no_files_is_refused_both_functions() {
    let (filer, state_filer) = built();
    on_listen_fire_runtime(async {
        for wasm in [filer, state_filer] {
            let module = ComponentModule::load(wasm, loading()).unwrap();
            let not_lent = r#"err:files are not lent to a "records.list" call"#;
            assert_eq!(ask(&module, "put").await, not_lent);
            assert_eq!(ask(&module, "read").await, not_lent);
        }
    });
}

#[test]
fn a_module_whose_package_does_not_declare_files_is_lent_none_whatever_its_call_carries() {
    on_listen_fire_runtime(async {
        let store = Disk::new();
        let refused = "\"@acme/keeper\" does not declare files, so it is lent none";
        let declared = module_component::Declared { state: module_component::Declaration::Declared, files: module_component::Declaration::NotDeclared(refused.to_owned()) };
        let module = filer(Loading { declared, ..loading() });
        let in_flight = InFlight::of(2 * STREAM_HOLDS);
        let put = ask_with(&module, r#"{"op":"put"}"#, lent(&store, Vec::new(), &in_flight)).await.unwrap();
        assert_eq!(put, format!("err:{refused}"));
        assert_eq!(store.said(), Vec::<String>::new());
    });
}

#[test]
fn a_file_a_call_stores_is_readable_by_it_whole_in_chunks_of_64_kib() {
    on_listen_fire_runtime(async {
        let store = Disk::new();
        let in_flight = InFlight::of(2 * STREAM_HOLDS);
        let bytes = 200_000;
        let stored = ask_with(&filer(loading()), &json!({ "op": "put", "name": "a.bin", "bytes": bytes }).to_string(), lent(&store, Vec::new(), &in_flight)).await.unwrap();
        let value = ok(&stored).to_owned();
        assert_eq!(store.bytes("t", &value), pattern(bytes), "byte for byte");
        assert_eq!(store.largest.load(Ordering::Relaxed), CHUNK as u64);
        assert_eq!(store.files("t"), vec!["1".to_owned()]);
        // Another call may read it only when it is given it, by its value, whatever the order of its fields.
        let parsed: Value = serde_json::from_str(&value).unwrap();
        let reordered = json!({ "size": parsed["size"], "name": parsed["name"], "declared": parsed["declared"], "id": parsed["id"] }).to_string();
        let read = json!({ "op": "read", "file": reordered }).to_string();
        let module = filer(loading());
        assert_eq!(
            ask_with(&module, &read, lent(&store, Vec::new(), &in_flight)).await.unwrap(),
            format!("err:the file {parsed} is not in this call's arguments and was not stored by this call")
        );
        let answered = ask_with(&module, &read, lent(&store, vec![parsed], &in_flight)).await.unwrap();
        let counted: Value = serde_json::from_str(ok(&answered)).unwrap();
        assert_eq!(counted, json!({ "bytes": bytes, "chunks": 4, "largest": CHUNK }));
        assert_eq!(in_flight.held(), 0);
    });
}

#[test]
fn a_file_value_that_is_not_json_or_too_deep_is_refused_before_it_is_looked_for() {
    on_listen_fire_runtime(async {
        let store = Disk::new();
        let in_flight = InFlight::of(2 * STREAM_HOLDS);
        let module = filer(loading());
        let read = |file: &str| json!({ "op": "read", "file": file }).to_string();
        let not_json = ask_with(&module, &read("{id"), lent(&store, Vec::new(), &in_flight)).await.unwrap();
        assert!(not_json.starts_with("err:a file value is JSON, and this one is not:"), "{not_json}");
        let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
        let too_long = ask_with(&module, &read(&deep), lent(&store, Vec::new(), &in_flight)).await.unwrap();
        assert_eq!(too_long, "err:a file value is at most 65536 bytes; this one is 200000");
        let deep = format!("{}{}", "[".repeat(1_000), "]".repeat(1_000));
        let too_deep = ask_with(&module, &read(&deep), lent(&store, Vec::new(), &in_flight)).await.unwrap();
        assert_eq!(too_deep, "err:a file value nests at most 32 deep");
    });
}

#[test]
fn two_calls_at_once_each_read_only_their_own_files() {
    on_listen_fire_runtime(async {
        let store = Disk::new();
        let in_flight = InFlight::of(8 * STREAM_HOLDS);
        // Each call's read of its own file waits here for the other's, so the test ends only if both
        // calls are inside `read` on the one instance at the same moment.
        *store.meeting.lock().unwrap() = Some(Arc::new(tokio::sync::Barrier::new(2)));
        let module = filer(Loading { call_deadline: Duration::from_secs(20), ..loading() });
        let a = ask_with(&module, r#"{"op":"cross","me":"a","other":"b","bytes":300000}"#, lent(&store, Vec::new(), &in_flight));
        let b = ask_with(&module, r#"{"op":"cross","me":"b","other":"a","bytes":300000}"#, lent(&store, Vec::new(), &in_flight));
        let (a, b) = futures::join!(a, b);
        for (answer, other) in [(a.unwrap(), "b"), (b.unwrap(), "a")] {
            let answer: Value = serde_json::from_str(&answer).unwrap();
            assert_eq!(answer["own"], r#"ok:{"bytes":300000,"chunks":5,"largest":65536}"#);
            let others = answer["others"].as_str().unwrap();
            assert!(others.starts_with("err:the file {") && others.contains(&format!(r#""name":"{other}.bin""#)), "{others}");
            assert!(others.ends_with("is not in this call's arguments and was not stored by this call"), "{others}");
        }
        assert_eq!(in_flight.held(), 0);
        assert_eq!(module.instances(), module_component::InstanceCount { made: 1, alive: 1 }, "both calls ran on one kept instance");
    });
}

#[test]
fn a_declared_size_over_the_limit_is_refused_before_anything_is_read() {
    on_listen_fire_runtime(async {
        let store = Disk::new();
        let in_flight = InFlight::of(2 * STREAM_HOLDS);
        let asked = json!({ "op": "put", "name": "big.bin", "bytes": 5, "size": FILE_BYTES + 1 }).to_string();
        let answer = ask_with(&filer(loading()), &asked, lent(&store, Vec::new(), &in_flight)).await.unwrap();
        assert_eq!(answer, "err:the file \"big.bin\" is over the limit of 104857600 bytes");
        assert_eq!(store.said(), Vec::<String>::new());
    });
}

#[test]
fn a_stream_that_does_not_match_its_declared_size_is_refused_and_its_part_removed() {
    on_listen_fire_runtime(async {
        let store = Disk::new();
        let in_flight = InFlight::of(2 * STREAM_HOLDS);
        let module = filer(loading());
        let short = ask_with(&module, r#"{"op":"put","name":"s.bin","bytes":5,"size":10}"#, lent(&store, Vec::new(), &in_flight)).await.unwrap();
        assert_eq!(short, "err:the file \"s.bin\" was declared to be 10 bytes, but 5 arrived");
        let long = ask_with(&module, r#"{"op":"put","name":"l.bin","bytes":10,"size":5}"#, lent(&store, Vec::new(), &in_flight)).await.unwrap();
        assert_eq!(long, "err:the file \"l.bin\" was declared to be 5 bytes, but more arrived");
        assert_eq!(store.said(), vec!["put s.bin", "removed part-1", "put l.bin", "removed part-2"]);
        assert_eq!(store.files("t"), Vec::<String>::new());
        assert_eq!(in_flight.held(), 0);
    });
}

#[test]
fn the_201st_file_of_a_call_is_refused() {
    on_listen_fire_runtime(async {
        let store = Disk::new();
        let in_flight = InFlight::of(2 * STREAM_HOLDS);
        let answer = ask_with(&filer(loading()), r#"{"op":"many","count":201}"#, lent(&store, Vec::new(), &in_flight)).await.unwrap();
        assert_eq!(answer, "stored 200, then err:this call stored 200 files, the most one call may");
        assert_eq!(store.files("t").len(), 200);
    });
}

#[test]
fn a_handle_kept_after_its_call_is_refused_both_functions() {
    on_listen_fire_runtime(async {
        let store = Disk::new();
        let in_flight = InFlight::of(2 * STREAM_HOLDS);
        let module = filer(loading());
        assert_eq!(ask_with(&module, r#"{"op":"keep"}"#, lent(&store, Vec::new(), &in_flight)).await.unwrap(), "kept");
        let later = ask_with(&module, r#"{"op":"use-kept"}"#, lent(&store, vec![json!({ "id": "f-1" })], &in_flight)).await.unwrap();
        assert_eq!(later, "err:this call has ended|err:this call has ended");
        assert_eq!(store.said(), Vec::<String>::new());
    });
}

#[test]
fn a_put_stalled_past_the_call_s_time_limit_is_removed_its_files_closed_and_it_is_told_the_time_was_met() {
    on_listen_fire_runtime(async {
        let store = Disk::new();
        let in_flight = InFlight::of(2 * STREAM_HOLDS);
        let module = filer(Loading { call_deadline: Duration::from_secs(2), ..loading() });
        assert_eq!(ask(&module, "echo").await, "echo");
        assert_eq!(open_files(&store.root), 0);
        let stalled = ask_with(&module, r#"{"op":"put","name":"stalled.bin","bytes":4000000,"stallAt":2000000}"#, lent(&store, Vec::new(), &in_flight));
        // A neighbour keeps the copy running past the limit, so the stalled call's code hears its answer.
        let neighbour = async {
            tokio::time::sleep(Duration::from_millis(500)).await;
            ask_with(&module, r#"{"op":"wait","ms":1800}"#, FilesLending::not_lent("records.list")).await
        };
        let during = async {
            tokio::time::sleep(Duration::from_millis(1_000)).await;
            open_files(&store.root)
        };
        let (stalled, neighbour, during) = futures::join!(stalled, neighbour, during);
        assert_eq!(during, 1, "the half written file is open while the put stalls");
        assert_eq!(stalled, Err(ComponentError::TimedOut(Duration::from_secs(2))));
        assert_eq!(neighbour.unwrap(), "waited");
        assert_eq!(store.said(), vec!["put stalled.bin", "removed part-1"]);
        assert_eq!(store.files("t"), Vec::<String>::new());
        assert_eq!(in_flight.held(), 0);
        assert_eq!(open_files(&store.root), 0, "every file the put opened is closed");
        let logs: Vec<String> = module.take_logs().into_iter().map(|line| line.message).collect();
        assert!(logs.contains(&"put stalled.bin: err:the file \"stalled.bin\" was still being stored when this call's time limit of 2s passed".to_owned()), "{logs:?}");
    });
}

#[test]
fn a_stream_that_would_pass_the_budget_waits_for_another_to_end_then_proceeds() {
    on_listen_fire_runtime(async {
        let store = Disk::new();
        let in_flight = InFlight::of(2 * STREAM_HOLDS);
        let module = filer(loading());
        let first = ask_with(&module, r#"{"op":"put","name":"first.bin","bytes":200000,"pauseAt":65536,"pauseMs":600}"#, lent(&store, Vec::new(), &in_flight));
        let second = async {
            tokio::time::sleep(Duration::from_millis(200)).await;
            assert_eq!(in_flight.held(), STREAM_HOLDS, "the first put holds the whole budget");
            ask_with(&module, r#"{"op":"put","name":"second.bin","bytes":200000}"#, lent(&store, Vec::new(), &in_flight)).await
        };
        let (first, second) = futures::join!(first, second);
        ok(&first.unwrap());
        ok(&second.unwrap());
        assert_eq!(store.said(), vec!["put first.bin", "stored first.bin", "put second.bin", "stored second.bin"]);
        assert_eq!(in_flight.held(), 0);
    });
}

#[test]
fn the_budget_is_given_back_and_the_part_removed_after_a_call_whose_copy_traps() {
    on_listen_fire_runtime(async {
        let store = Disk::new();
        let in_flight = InFlight::of(2 * STREAM_HOLDS);
        let module = filer(Loading { call_deadline: Duration::from_secs(1), ..loading() });
        let spun = ask_with(&module, r#"{"op":"put","name":"spun.bin","bytes":400000,"spinAt":131072}"#, lent(&store, Vec::new(), &in_flight)).await;
        assert_eq!(spun, Err(ComponentError::TimedOut(Duration::from_secs(1))), "a guest that spins is stopped at the call's time limit");
        assert_eq!(in_flight.held(), 0);
        assert_eq!(store.said(), vec!["put spun.bin", "removed part-1"]);
        assert_eq!(store.files("t"), Vec::<String>::new());
        assert_eq!(ask(&module, "echo").await, "echo", "the next call has a fresh copy");
    });
}

/// The process's resident size now, in bytes, as `ps` reads it.
fn resident() -> u64 {
    let output = Command::new("ps").args(["-o", "rss=", "-p", &std::process::id().to_string()]).output().unwrap();
    String::from_utf8(output.stdout).unwrap().trim().parse::<u64>().unwrap() * 1024
}

/// Samples the resident size every 20 ms until told to stop; the largest it saw.
fn sampling() -> (Arc<std::sync::atomic::AtomicBool>, std::thread::JoinHandle<u64>) {
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stopping = stop.clone();
    let sampler = std::thread::spawn(move || {
        let mut largest = 0;
        while !stopping.load(Ordering::Relaxed) {
            largest = largest.max(resident());
            std::thread::sleep(Duration::from_millis(20));
        }
        largest
    });
    (stop, sampler)
}

const MB64: usize = 64 * 1024 * 1024;

#[test]
#[ignore = "moves 64 MB in, out and piped through a temporary folder; run alone: cargo test -p listen-fire-module-component --test files -- --ignored --test-threads=1"]
fn sixty_four_mb_go_in_out_and_piped_byte_for_byte_and_the_process_grows_by_less_than_a_quarter_of_it() {
    on_listen_fire_runtime(async {
        let store = Disk::new();
        // The pipe holds a read and a put at once.
        let in_flight = InFlight::of(4 * STREAM_HOLDS);
        let module = filer(Loading { call_deadline: Duration::from_secs(600), ..loading() });
        assert_eq!(ask(&module, "echo").await, "echo");
        let baseline = resident();
        let (stop, sampler) = sampling();
        let stored = ask_with(&module, &json!({ "op": "put", "name": "big.bin", "bytes": MB64 }).to_string(), lent(&store, Vec::new(), &in_flight)).await.unwrap();
        let value: Value = serde_json::from_str(ok(&stored)).unwrap();
        let read = ask_with(&module, &json!({ "op": "read", "file": value.to_string() }).to_string(), lent(&store, vec![value.clone()], &in_flight)).await.unwrap();
        let piped = ask_with(&module, &json!({ "op": "pipe", "file": value.to_string() }).to_string(), lent(&store, vec![value.clone()], &in_flight)).await.unwrap();
        stop.store(true, Ordering::Relaxed);
        let largest = sampler.join().unwrap();
        let counted: Value = serde_json::from_str(ok(&read)).unwrap();
        assert_eq!(counted, json!({ "bytes": MB64, "chunks": MB64 / CHUNK, "largest": CHUNK }));
        let expected = pattern(MB64);
        assert!(store.bytes("t", ok(&stored)) == expected, "the stored file is the module's bytes");
        assert!(store.bytes("t", ok(&piped)) == expected, "the piped copy is the stored file's bytes");
        assert_eq!(store.largest.load(Ordering::Relaxed), CHUNK as u64);
        eprintln!("resident: {baseline} before, at most {largest} while 64 MB went in, out and through");
        assert!(largest.saturating_sub(baseline) < (MB64 / 4) as u64, "grew {} bytes", largest.saturating_sub(baseline));
        assert_eq!(in_flight.held(), 0);
    });
}

#[test]
#[ignore = "streams 100 MB and one byte to a temporary folder; run alone: cargo test -p listen-fire-module-component --test files -- --ignored --test-threads=1"]
fn a_file_of_100_mb_is_stored_and_one_byte_more_is_refused_partway() {
    on_listen_fire_runtime(async {
        let store = Disk::new();
        let in_flight = InFlight::of(2 * STREAM_HOLDS);
        let module = filer(Loading { call_deadline: Duration::from_secs(600), ..loading() });
        let whole = ask_with(&module, &json!({ "op": "put", "name": "whole.bin", "bytes": FILE_BYTES, "size": "none" }).to_string(), lent(&store, Vec::new(), &in_flight)).await.unwrap();
        ok(&whole);
        let over = ask_with(&module, &json!({ "op": "put", "name": "over.bin", "bytes": FILE_BYTES + 1, "size": "none" }).to_string(), lent(&store, Vec::new(), &in_flight)).await.unwrap();
        assert_eq!(over, "err:the file \"over.bin\" is over the limit of 104857600 bytes");
        assert_eq!(store.files("t"), vec!["1".to_owned()]);
        assert_eq!(in_flight.held(), 0);
    });
}

#[test]
#[ignore = "reads 1 GB from a store that makes its bytes; run alone: cargo test -p listen-fire-module-component --test files -- --ignored --test-threads=1"]
fn the_byte_past_1_gb_a_call_is_refused() {
    on_listen_fire_runtime(async {
        let store = Disk::new();
        let in_flight = InFlight::of(2 * STREAM_HOLDS);
        let module = filer(Loading { call_deadline: Duration::from_secs(600), ..loading() });
        let synthetic = json!({ "synthetic": FILE_BYTES });
        // Ten reads of 100 MB, an eleventh that ends at 1 GB, then one byte stored.
        let reads: Vec<String> = (0..11).map(|_| synthetic.to_string()).collect();
        let asked = json!({ "op": "reads-then-put", "files": reads }).to_string();
        let answer = ask_with(&module, &asked, lent(&store, vec![synthetic], &in_flight)).await;
        // The eleventh read ended at the call's bytes, which the module saw as the end of its file.
        let bytes_a_call = "this call moved 1073741824 bytes of files, the most one call may";
        assert_eq!(answer.as_ref().map_err(ToString::to_string), Err(format!("the file \"{{\"synthetic\":104857600}}\" was cut short while the module read it: {bytes_a_call}")));
        assert_eq!(in_flight.held(), 0);
    });
}

/// Holds what is written to it, so a test can say nothing was.
#[derive(Default)]
struct Held(Mutex<Vec<(String, String)>>);

impl StateStore for Held {
    fn get(&self, _: &StateAt, key: &str) -> Result<Option<String>, StateError> {
        Ok(self.0.lock().unwrap().iter().find(|(held, _)| held == key).map(|(_, value)| value.clone()))
    }
    fn set(&self, _: &StateAt, key: &str, value: &str) -> Result<(), StateError> {
        self.0.lock().unwrap().push((key.to_owned(), value.to_owned()));
        Ok(())
    }
    fn delete(&self, _: &StateAt, _: &str) -> Result<(), StateError> {
        Ok(())
    }
    fn entries(&self, _: &StateAt, _: &str, _: Option<&str>) -> Result<StatePage, StateError> {
        Ok(StatePage { entries: Vec::new(), next: None })
    }
    fn compare_and_set(&self, _: &StateAt, _: Swap<'_>) -> Result<bool, StateError> {
        Ok(false)
    }
}

const NOT_DECLARED: &str = "\"@acme/filer\" does not declare state, so it is lent none";

async fn ask_lent_state(module: &ComponentModule, store: &Arc<Held>, envelope: &str) -> String {
    let place = StatePlace { store: store.clone(), at: StateAt { state_id: "s".to_owned(), module: "@acme/filer".to_owned() } };
    let calling = module_component::Calling {
        tenant: "t",
        envelope: envelope.as_bytes(),
        header: None,
        lending: Lending { state: StateAccess::ReadWrite(place), run: None },
        files: FilesLending::not_lent("records.list"),
        limits: module_component::RequestLimits::NotCounted,
        lent: None,
    };
    String::from_utf8(module.call_with(calling).await.unwrap()).unwrap()
}

#[test]
fn a_module_that_does_not_declare_state_is_lent_none_though_its_component_has_the_handle() {
    let (filer, _) = built();
    on_listen_fire_runtime(async {
        let declared = module_component::capabilities_of(&std::fs::read(filer).unwrap(), None).unwrap();
        assert!(declared.call_handle);
        let store = Arc::new(Held::default());
        let loading = Loading { declared: module_component::Declared { state: module_component::Declaration::NotDeclared(NOT_DECLARED.to_owned()), files: module_component::Declaration::Declared }, ..loading() };
        let module = ComponentModule::load(filer, loading).unwrap();
        assert_eq!(ask_lent_state(&module, &store, r#"{"op":"get","key":"k"}"#).await, format!("err:{NOT_DECLARED}"));
        assert_eq!(ask_lent_state(&module, &store, r#"{"op":"set","key":"k","value":"1"}"#).await, format!("err:{NOT_DECLARED}"));
        assert!(store.0.lock().unwrap().is_empty());
        assert!(!module.keeps_state());
    });
}

#[test]
fn a_module_that_declares_state_and_files_is_lent_state() {
    let (_, state_filer) = built();
    on_listen_fire_runtime(async {
        let store = Arc::new(Held::default());
        let module = ComponentModule::load(state_filer, loading()).unwrap();
        assert!(module.keeps_state());
        assert_eq!(ask_lent_state(&module, &store, r#"{"op":"set","key":"k","value":"1"}"#).await, "ok:undefined");
        assert_eq!(*store.0.lock().unwrap(), vec![("k".to_owned(), "1".to_owned())]);
    });
}

/// The package declares state and files: each call is lent what its lending carries.
fn declares_state_and_files() -> module_component::Declared {
    module_component::Declared { state: module_component::Declaration::Declared, files: module_component::Declaration::Declared }
}

#[test]
fn a_read_the_host_cuts_short_fails_the_call_that_answers_success_after_it() {
    on_listen_fire_runtime(async {
        let store = Disk::new();
        let in_flight = InFlight::of(2 * STREAM_HOLDS);
        let module = filer(loading());
        let failing = json!({ "failing": 100_000 });
        let asked = json!({ "op": "read", "file": failing.to_string() }).to_string();
        let answered = ask_with(&module, &asked, lent(&store, vec![failing.clone()], &in_flight)).await;
        let cut = match answered {
            Err(ComponentError::ReadCutShort(cut)) => cut,
            other => panic!("the module's short file must not be answered as a whole one: {other:?}"),
        };
        assert_eq!((cut.kind, cut.reason.as_str(), cut.file.as_str()), (module_component::CutKind::StoreFailed, "the disk failed", r#"{"failing":100000}"#));
        assert_eq!(in_flight.held(), 0);
        // Another call on the same copy is answered as it always is.
        assert_eq!(ask(&module, "echo").await, "echo");
    });
}

#[test]
fn a_read_the_module_abandons_is_not_cut_short() {
    on_listen_fire_runtime(async {
        let store = Disk::new();
        let in_flight = InFlight::of(2 * STREAM_HOLDS);
        let module = filer(loading());
        let file = json!({ "synthetic": 300_000 });
        let asked = json!({ "op": "peek", "file": file.to_string() }).to_string();
        assert_eq!(ask_with(&module, &asked, lent(&store, vec![file], &in_flight)).await, Ok("ok:65536".to_owned()));
        assert_eq!(in_flight.held(), 0);
    });
}

#[test]
fn a_ninth_read_open_at_once_is_refused_by_name_and_the_eight_give_their_places_back_when_the_call_ends() {
    on_listen_fire_runtime(async {
        let store = Disk::new();
        let in_flight = InFlight::of(64 * STREAM_HOLDS);
        let module = filer(loading());
        let file = json!({ "synthetic": 1_000_000 });
        let asked = json!({ "op": "streams", "count": 9, "file": file.to_string() }).to_string();
        let answer = ask_with(&module, &asked, lent(&store, vec![file.clone()], &in_flight)).await.unwrap();
        let refused = "err:this call has 8 files open at once, the most one call may";
        assert_eq!(answer, format!("ok:open|ok:open|ok:open|ok:open|ok:open|ok:open|ok:open|ok:open|{refused}"));
        assert_eq!(in_flight.held(), 0);
        assert_eq!(in_flight.held_by("t"), 0);
    });
}

#[test]
fn a_store_that_gives_empty_chunks_for_ever_ends_at_the_call_s_time_limit_and_leaves_nothing_reserved() {
    on_listen_fire_runtime(async {
        let store = Disk::new();
        let in_flight = InFlight::of(2 * STREAM_HOLDS);
        let module = filer(Loading { call_deadline: Duration::from_secs(1), ..loading() });
        let file = json!({ "empty": true });
        let asked = json!({ "op": "read", "file": file.to_string() }).to_string();
        let answered = ask_with(&module, &asked, lent(&store, vec![file], &in_flight)).await;
        assert_eq!(answered, Err(ComponentError::TimedOut(Duration::from_secs(1))));
        assert_eq!(in_flight.held(), 0);
        assert_eq!(ask(&module, "echo").await, "echo");
    });
}

const PLAIN_FAILURE: &str = r#"{"ok":false,"error":{"code":"module_error","message":"the vendor said no"}}"#;

#[test]
fn a_call_that_fails_on_its_own_after_a_read_was_cut_short_keeps_its_answer_with_the_cut() {
    on_listen_fire_runtime(async {
        let store = Disk::new();
        let in_flight = InFlight::of(2 * STREAM_HOLDS);
        let module = filer(loading());
        let failing = json!({ "failing": 100_000 });
        let asked = json!({ "op": "read-then-answer", "file": failing.to_string(), "answer": PLAIN_FAILURE }).to_string();
        match ask_with(&module, &asked, lent(&store, vec![failing.clone()], &in_flight)).await {
            Err(ComponentError::FailedAfterReadCutShort { answer, cut }) => {
                assert_eq!(answer, PLAIN_FAILURE);
                assert_eq!((cut.kind, cut.reason.as_str()), (module_component::CutKind::StoreFailed, "the disk failed"));
            }
            other => panic!("the module's failure and the cut must both be kept: {other:?}"),
        }
        // A failure with no cut before it is the module's answer as it was.
        let plain = json!({ "op": "answer", "answer": PLAIN_FAILURE }).to_string();
        assert_eq!(ask_with(&module, &plain, lent(&store, Vec::new(), &in_flight)).await, Ok(PLAIN_FAILURE.to_owned()));
        assert_eq!(in_flight.held(), 0);
    });
}

#[test]
fn a_put_of_empty_chunks_for_ever_ends_at_the_call_s_time_limit_and_leaves_nothing_reserved() {
    // Apart from the runtime, so an answer that never comes ends the test run instead of hanging it.
    let (_finished, watching) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        if watching.recv_timeout(Duration::from_secs(90)) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
            eprintln!("a put of empty chunks for ever did not end at the call's time limit");
            std::process::exit(1);
        }
    });
    on_listen_fire_runtime(async {
        let store = Disk::new();
        let in_flight = InFlight::of(2 * STREAM_HOLDS);
        let module = filer(Loading { call_deadline: Duration::from_secs(1), ..loading() });
        let asked = json!({ "op": "put", "emptyForever": true, "size": "none", "bytes": 1 }).to_string();
        let answered = ask_with(&module, &asked, lent(&store, Vec::new(), &in_flight)).await;
        assert_eq!(answered, Err(ComponentError::TimedOut(Duration::from_secs(1))));
        assert_eq!(in_flight.held(), 0);
        assert_eq!(ask(&module, "echo").await, "echo");
    });
}

// What a call sends to a vendor counts in the same total as the bytes it moves as files.

/// A vendor on 127.0.0.1 that answers 200 once a request's body is whole, and says how many requests
/// started and how many bytes of each arrived after its headers (a chunked body counts its framing).
/// What a vendor waits for before it answers a request.
type Hold = Arc<dyn Fn() -> BoxFuture<'static, ()> + Send + Sync>;

struct Vendor {
    url: String,
    started: Arc<AtomicU64>,
    received: Arc<Mutex<Vec<u64>>>,
    /// How many connections the other side ended while the vendor was still reading.
    closed: Arc<AtomicU64>,
    /// The head (request line and headers, lower case) of each request, in the order the heads arrived.
    heads: Arc<Mutex<Vec<String>>>,
}

impl Vendor {
    async fn start() -> Vendor {
        Vendor::start_with(false, None).await
    }

    /// A vendor that answers a request only once `hold` is done, so the call that made it stays live until then.
    async fn start_holding(hold: Hold) -> Vendor {
        Vendor::start_with(false, Some(hold)).await
    }

    /// A vendor that reads a request and never answers it.
    async fn start_silent() -> Vendor {
        Vendor::start_with(true, None).await
    }

    async fn start_with(silent: bool, hold: Option<Hold>) -> Vendor {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/up", listener.local_addr().unwrap());
        let (started, received, closed) = (Arc::new(AtomicU64::new(0)), Arc::new(Mutex::new(Vec::new())), Arc::new(AtomicU64::new(0)));
        let heads: Arc<Mutex<Vec<String>>> = Arc::default();
        let (counting, kept, ending, said) = (started.clone(), received.clone(), closed.clone(), heads.clone());
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else { return };
                counting.fetch_add(1, Ordering::Relaxed);
                let (kept, ending, said, hold) = (kept.clone(), ending.clone(), said.clone(), hold.clone());
                tokio::spawn(async move {
                    let (mut seen, mut buffer) = (Vec::new(), [0u8; 4096]);
                    let (mut at, mut recorded, mut head_said) = (None, false, false);
                    loop {
                        let n = socket.read(&mut buffer).await.unwrap_or(0);
                        if n == 0 {
                            ending.fetch_add(1, Ordering::Relaxed);
                        }
                        seen.extend_from_slice(&buffer[..n]);
                        at = at.or_else(|| seen.windows(4).position(|w| w == b"\r\n\r\n").map(|at| at + 4));
                        let Some(head_end) = at else {
                            if n == 0 {
                                return;
                            }
                            continue;
                        };
                        let head = String::from_utf8_lossy(&seen[..head_end]).to_lowercase();
                        if !head_said {
                            head_said = true;
                            said.lock().unwrap().push(head.clone());
                        }
                        let declared = head.lines().find_map(|line| line.strip_prefix("content-length:").and_then(|v| v.trim().parse::<usize>().ok()));
                        let whole = match declared {
                            Some(declared) => seen.len() >= head_end + declared,
                            None if head.contains("chunked") => seen.ends_with(b"0\r\n\r\n"),
                            None => true,
                        };
                        if silent && whole && n > 0 {
                            if !recorded {
                                kept.lock().unwrap().push((seen.len() - head_end) as u64);
                                recorded = true;
                            }
                            continue;
                        }
                        if whole || n == 0 {
                            if !recorded {
                                kept.lock().unwrap().push((seen.len() - head_end) as u64);
                            }
                            if let Some(hold) = &hold {
                                // A bound, so a hold that never ends fails the test rather than hanging it.
                                let _ = tokio::time::timeout(Duration::from_secs(20), hold()).await;
                            }
                            if whole && !silent {
                                let _ = socket.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok").await;
                            }
                            return;
                        }
                    }
                });
            }
        });
        Vendor { url, started, received, closed, heads }
    }

    fn started(&self) -> u64 {
        self.started.load(Ordering::Relaxed)
    }

    fn received(&self) -> Vec<u64> {
        self.received.lock().unwrap().clone()
    }

    fn heads(&self) -> Vec<String> {
        self.heads.lock().unwrap().clone()
    }

    fn closed(&self) -> u64 {
        self.closed.load(Ordering::Relaxed)
    }

    /// Waits until `closed` connections have ended, at most `within`.
    async fn closing(&self, closed: u64, within: Duration) -> bool {
        tokio::time::timeout(within, async {
            while self.closed() < closed {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .is_ok()
    }
}

/// A module that reaches 127.0.0.1 and may send `most` bytes a call.
fn sending_to_loopback(most: u64) -> ComponentModule {
    let reaches = Reaches { declared: Vec::new(), origins: every_port_of_loopback(), address_field: None, any_host: false };
    filer(Loading { reaches, sent_limit: most, module: "@acme/filer".to_owned(), ..loading() })
}

const SIZE_TEXT: &str = "this call moved 1073741824 bytes of files, the most one call may";

#[test]
fn a_request_made_by_work_left_running_after_its_call_returned_is_refused_by_name() {
    on_listen_fire_runtime(async {
        let vendor = Vendor::start().await;
        let module = sending_to_loopback(10_000);
        let asked = json!({ "op": "late-send", "url": vendor.url, "lateMs": 50 }).to_string();
        assert_eq!(ask_with(&module, &asked, FilesLending::not_lent("records.list")).await.unwrap(), "started");
        tokio::time::sleep(Duration::from_millis(1_500)).await;
        let result = ask(&module, "late-result").await;
        assert!(result.starts_with("err:") && result.contains(r#"a request to 127.0.0.1 was made by work that belongs to no call of "@acme/filer""#), "{result}");
        assert_eq!(vendor.started(), 0, "nothing reached the vendor");
    });
}

#[test]
fn an_upload_declaring_more_than_the_call_has_left_is_refused_before_anything_is_sent() {
    on_listen_fire_runtime(async {
        let vendor = Vendor::start().await;
        let module = sending_to_loopback(10_000);
        let asked = json!({ "op": "send", "url": vendor.url, "bytes": 10_001 }).to_string();
        let answer = ask_with(&module, &asked, FilesLending::not_lent("records.list")).await.unwrap();
        assert!(answer.starts_with("err:") && answer.contains(SIZE_TEXT), "{answer}");
        assert_eq!(vendor.started(), 0, "the vendor was not asked");
    });
}

#[test]
fn a_streamed_upload_is_cut_when_the_count_passes_and_the_call_cannot_answer_success() {
    on_listen_fire_runtime(async {
        let vendor = Vendor::start().await;
        let module = sending_to_loopback(10_000);
        let asked = json!({ "op": "send", "url": vendor.url, "mode": "streamed", "bytes": 100_000, "chunk": 1_000 }).to_string();
        match ask_with(&module, &asked, FilesLending::not_lent("records.list")).await {
            Err(ComponentError::ReadCutShort(cut)) => {
                assert_eq!((cut.kind, cut.file.as_str(), cut.reason.as_str()), (module_component::CutKind::UploadLimit, "127.0.0.1", SIZE_TEXT));
                assert!(cut.said_for("the module").starts_with("the body of a request to 127.0.0.1 was cut short while the module sent it"), "{cut}");
            }
            other => panic!("a cut upload must not answer success: {other:?}"),
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        let received = vendor.received();
        assert!(received.iter().all(|&bytes| bytes < 10_000 + 1_000 + 500), "the vendor was sent less than the limit and one chunk: {received:?}");
    });
}

#[test]
fn what_a_call_reads_and_what_it_sends_share_one_budget() {
    on_listen_fire_runtime(async {
        let store = Disk::new();
        let vendor = Vendor::start().await;
        let module = sending_to_loopback(10_000);
        let in_flight = InFlight::of(2 * STREAM_HOLDS);
        let file = json!({ "synthetic": 6_000 });
        let send = |bytes: u64| json!({ "op": "send", "file": file.to_string(), "url": vendor.url, "bytes": bytes }).to_string();
        let over = ask_with(&module, &send(4_001), lent(&store, vec![file.clone()], &in_flight)).await.unwrap();
        assert!(over.starts_with("err:") && over.contains(SIZE_TEXT), "{over}");
        assert_eq!(vendor.started(), 0);
        let within = ask_with(&module, &send(4_000), lent(&store, vec![file.clone()], &in_flight)).await.unwrap();
        assert_eq!(within, "ok:status 200");
        assert_eq!(vendor.received(), vec![4_000]);
    });
}

#[test]
fn a_small_body_is_counted_and_passes_and_a_call_lent_no_files_is_counted_too() {
    on_listen_fire_runtime(async {
        let vendor = Vendor::start().await;
        let module = sending_to_loopback(10_000);
        let not_lent = || FilesLending::not_lent("records.list");
        let one = json!({ "op": "send", "url": vendor.url, "bytes": 100 }).to_string();
        assert_eq!(ask_with(&module, &one, not_lent()).await.unwrap(), "ok:status 200");
        assert_eq!(vendor.received(), vec![100]);
        // Each call has its own total: three of 4,000 pass in three calls and the third of one call does not.
        let three = json!({ "op": "send", "url": vendor.url, "bytes": 4_000, "times": 3 }).to_string();
        let answer = ask_with(&module, &three, not_lent()).await.unwrap();
        let parts: Vec<&str> = answer.split('|').collect();
        assert_eq!(&parts[..2], ["ok:status 200", "ok:status 200"], "{answer}");
        assert!(parts[2].starts_with("err:") && parts[2].contains(SIZE_TEXT), "{answer}");
    });
}

#[test]
fn two_calls_at_once_on_one_instance_cannot_be_told_apart_so_a_body_counts_against_both_and_the_cut_is_both_s() {
    on_listen_fire_runtime(async {
        let module = sending_to_loopback(10_000);
        let not_lent = || FilesLending::not_lent("records.list");
        // Small bodies pass whichever call made them. Neither is answered until both have arrived, so both calls are live while either sends.
        let both_arrived = Arc::new(tokio::sync::Barrier::new(2));
        let vendor = Vendor::start_holding(Arc::new(move || {
            let both_arrived = both_arrived.clone();
            Box::pin(async move {
                both_arrived.wait().await;
            })
        }))
        .await;
        let small = json!({ "op": "send", "url": vendor.url, "bytes": 100 }).to_string();
        let (a, b) = futures::join!(ask_with(&module, &small, not_lent()), ask_with(&module, &small, not_lent()));
        assert_eq!((a.unwrap(), b.unwrap()), ("ok:status 200".to_owned(), "ok:status 200".to_owned()));
        // Each 6,000 byte body is charged to both calls, so the second of the pair is cut. The host cannot
        // tell which call made it, so both calls are told a body of theirs was cut short. The one body that
        // is sent is answered only once a call has been cut, so the other call is live when it is.
        let cut_told = Arc::new(tokio::sync::Semaphore::new(0));
        let waiting = cut_told.clone();
        let vendor = Vendor::start_holding(Arc::new(move || {
            let waiting = waiting.clone();
            Box::pin(async move {
                waiting.acquire().await.expect("open").forget();
            })
        }))
        .await;
        let big = json!({ "op": "send", "url": vendor.url, "bytes": 6_000 }).to_string();
        let asking = || async {
            let answered = ask_with(&module, &big, not_lent()).await;
            if answered.is_err() {
                cut_told.add_permits(2);
            }
            answered
        };
        let (a, b) = futures::join!(asking(), asking());
        for answered in [a, b] {
            assert!(matches!(answered, Err(ComponentError::ReadCutShort(ref cut)) if cut.kind == module_component::CutKind::UploadLimit), "{answered:?}");
        }
    });
}

// Whose a request is: the call its `lf-call` header names when that call is live on the instance.

/// Like `ask_with`, but the call is lent a header, so its envelope carries the id its requests name.
async fn ask_lent_an_id(module: &ComponentModule, envelope: &str) -> Result<String, ComponentError> {
    let header = (module_component::HeaderName::from_static("x-test-call"), module_component::HeaderValue::from_static("kit"));
    let calling = module_component::Calling { tenant: "t", envelope: envelope.as_bytes(), header: Some(header), lending: Lending::refusing("no state"), files: FilesLending::not_lent("records.list"), limits: module_component::RequestLimits::NotCounted, lent: None };
    module.call_with(calling).await.map(|answer| String::from_utf8(answer).unwrap())
}

#[test]
fn two_calls_at_once_each_naming_itself_are_each_charged_only_their_own_bytes() {
    on_listen_fire_runtime(async {
        let vendor = Vendor::start().await;
        let module = sending_to_loopback(10_000);
        // The first call streams past its limit and is cut; it stays live a while after. The second sends
        // 6,000 meanwhile: charged to the first call too it would not fit, charged to its own it does.
        let cut = json!({ "op": "send", "url": vendor.url, "names": "self", "mode": "streamed", "bytes": 100_000, "chunk": 1_000, "holdMs": 800 }).to_string();
        let other = json!({ "op": "send", "url": vendor.url, "names": "self", "bytes": 6_000, "waitMs": 300 }).to_string();
        let (first, second) = futures::join!(ask_lent_an_id(&module, &cut), ask_lent_an_id(&module, &other));
        assert!(matches!(first, Err(ComponentError::ReadCutShort(ref cut)) if cut.kind == module_component::CutKind::UploadLimit), "{first:?}");
        assert_eq!(second.unwrap(), "ok:status 200");
    });
}

#[test]
fn a_request_naming_another_live_call_is_charged_to_the_named_call() {
    on_listen_fire_runtime(async {
        let vendor = Vendor::start().await;
        let module = sending_to_loopback(10_000);
        // Ids are given in the order the calls reach the instance: 0 for the first, 1 for the second.
        let sender = json!({ "op": "send", "url": vendor.url, "names": "1", "mode": "streamed", "bytes": 100_000, "chunk": 1_000, "waitMs": 100 }).to_string();
        let named = json!({ "op": "wait", "ms": 800 }).to_string();
        let (sent, charged) = futures::join!(ask_lent_an_id(&module, &sender), ask_lent_an_id(&module, &named));
        let sent = sent.unwrap();
        assert!(sent.starts_with("err:"), "the sender's own request failed: {sent}");
        assert!(matches!(charged, Err(ComponentError::ReadCutShort(ref cut)) if cut.kind == module_component::CutKind::UploadLimit), "the call named was charged and cut: {charged:?}");
    });
}

#[test]
fn every_call_is_told_its_id_and_the_header_naming_it_never_leaves() {
    on_listen_fire_runtime(async {
        let vendor = Vendor::start().await;
        let module = sending_to_loopback(10_000);
        // Never lent a header, a call still reads its id from its envelope: the name it writes is its own.
        let asked = json!({ "op": "send", "url": vendor.url, "names": "self", "bytes": 100 }).to_string();
        assert_eq!(ask_with(&module, &asked, FilesLending::not_lent("records.list")).await.unwrap(), "ok:status 200");
        assert_eq!(ask_lent_an_id(&module, &asked).await.unwrap(), "ok:status 200");
        let heads = vendor.heads();
        assert_eq!(heads.len(), 2);
        assert!(heads.iter().all(|head| !head.contains("lf-call")), "a name left with a request: {heads:?}");
        assert_eq!(heads.iter().filter(|head| head.contains("x-test-call: kit")).count(), 1, "only the call lent a header sent it: {heads:?}");
    });
}

#[test]
fn a_module_that_writes_a_name_of_its_own_on_an_instance_that_lent_nothing_does_not_send_it() {
    on_listen_fire_runtime(async {
        let vendor = Vendor::start().await;
        let module = sending_to_loopback(10_000);
        let asked = json!({ "op": "send", "url": vendor.url, "names": "someone-else", "bytes": 100 }).to_string();
        assert_eq!(ask_with(&module, &asked, FilesLending::not_lent("records.list")).await.unwrap(), "ok:status 200");
        assert!(vendor.heads().iter().all(|head| !head.contains("lf-call")), "{:?}", vendor.heads());
    });
}

#[test]
fn two_calls_not_lent_a_header_each_naming_itself_are_each_charged_only_their_own_bytes() {
    on_listen_fire_runtime(async {
        let vendor = Vendor::start().await;
        let module = sending_to_loopback(10_000);
        // As the pair of calls in a real run: no header lent, every call told its id. The first streams past its
        // limit and is cut; the second sends 6,000 meanwhile, which fits its own total and not the first's.
        let cut = json!({ "op": "send", "url": vendor.url, "names": "self", "mode": "streamed", "bytes": 100_000, "chunk": 1_000, "holdMs": 800 }).to_string();
        let other = json!({ "op": "send", "url": vendor.url, "names": "self", "bytes": 6_000, "waitMs": 300 }).to_string();
        let not_lent = || FilesLending::not_lent("records.list");
        let (first, second) = futures::join!(ask_with(&module, &cut, not_lent()), ask_with(&module, &other, not_lent()));
        assert!(matches!(first, Err(ComponentError::ReadCutShort(ref cut)) if cut.kind == module_component::CutKind::UploadLimit), "{first:?}");
        assert_eq!(second.unwrap(), "ok:status 200");
        assert!(vendor.heads().iter().all(|head| !head.contains("lf-call")), "{:?}", vendor.heads());
    });
}

#[test]
fn a_request_naming_a_live_call_that_was_lent_no_header_is_an_ordinary_request_on_an_instance_that_lends_headers() {
    on_listen_fire_runtime(async {
        let vendor = Vendor::start().await;
        let module = sending_to_loopback(10_000);
        // The first call is lent a header and the second is not; the second names itself and is sent.
        let lent = json!({ "op": "send", "url": vendor.url, "names": "self", "bytes": 100, "holdMs": 600 }).to_string();
        let unlent = json!({ "op": "send", "url": vendor.url, "names": "self", "bytes": 100, "waitMs": 200 }).to_string();
        let (a, b) = futures::join!(ask_lent_an_id(&module, &lent), ask_with(&module, &unlent, FilesLending::not_lent("records.list")));
        assert_eq!((a.unwrap(), b.unwrap()), ("ok:status 200".to_owned(), "ok:status 200".to_owned()));
        assert!(vendor.heads().iter().all(|head| !head.contains("lf-call")), "{:?}", vendor.heads());
    });
}

#[test]
fn a_streamed_request_with_two_length_headers_that_disagree_is_refused_and_nothing_is_sent() {
    on_listen_fire_runtime(async {
        let vendor = Vendor::start().await;
        let module = sending_to_loopback(10_000);
        let asked = json!({ "op": "send", "url": vendor.url, "mode": "streamed", "bytes": 100, "chunk": 50, "contentLength": "100", "contentLengths": ["900"] }).to_string();
        let answer = ask_with(&module, &asked, FilesLending::not_lent("records.list")).await.unwrap();
        assert!(answer.starts_with("err:"), "{answer}");
        assert_eq!(vendor.started(), 0, "nothing reached the vendor");
        assert!(vendor.heads().is_empty(), "{:?}", vendor.heads());
    });
}

#[test]
fn a_module_that_writes_transfer_encoding_itself_has_it_refused_before_the_host_sees_it() {
    on_listen_fire_runtime(async {
        let vendor = Vendor::start().await;
        let module = sending_to_loopback(10_000);
        let asked = json!({ "op": "send", "url": vendor.url, "mode": "streamed", "bytes": 100, "chunk": 50, "transferEncoding": "chunked" }).to_string();
        let answer = ask_with(&module, &asked, FilesLending::not_lent("records.list")).await.unwrap();
        assert!(answer.starts_with("err:"), "{answer}");
        assert_eq!(vendor.started(), 0, "nothing reached the vendor");
        assert!(vendor.heads().is_empty(), "{:?}", vendor.heads());
    });
}

#[test]
fn a_name_written_any_way_but_plain_digits_names_no_call_and_never_leaves() {
    on_listen_fire_runtime(async {
        let vendor = Vendor::start().await;
        let module = sending_to_loopback(10_000);
        for odd in [" 1", "+1", "01", "1 "] {
            // Call 0 writes the odd name of call 1 and sends 6,000 bytes; call 1 only waits. A name read as call 1's
            // would charge call 1 alone; unnamed, it is charged to both live calls, and call 1 is cut either way.
            let sender = json!({ "op": "send", "url": vendor.url, "names": odd, "bytes": 6_000, "waitMs": 100 }).to_string();
            let waiting = json!({ "op": "wait", "ms": 600 }).to_string();
            let not_lent = || FilesLending::not_lent("records.list");
            let (sent, waited) = futures::join!(ask_with(&module, &sender, not_lent()), ask_with(&module, &waiting, not_lent()));
            assert_eq!(sent.unwrap(), "ok:status 200", "{odd:?}");
            assert!(matches!(waited, Ok(_) | Err(ComponentError::ReadCutShort(_))), "{odd:?}: {waited:?}");
        }
        assert_eq!(vendor.heads().len(), 4);
        assert!(vendor.heads().iter().all(|head| !head.contains("lf-call")), "{:?}", vendor.heads());
        let twice = json!({ "op": "send", "url": vendor.url, "mode": "streamed", "bytes": 100, "chunk": 50, "names": "0", "namesTwice": "1" }).to_string();
        let answer = ask_with(&module, &twice, FilesLending::not_lent("records.list")).await.unwrap();
        println!("two lf-call values: {answer}; heads {:?}", vendor.heads());
        assert!(vendor.heads().iter().all(|head| !head.contains("lf-call")), "{:?}", vendor.heads());
    });
}

#[test]
fn an_unnamed_request_with_two_calls_live_ends_when_the_last_of_the_two_ends() {
    on_listen_fire_runtime(async {
        let vendor = Vendor::start_silent().await;
        let module = sending_to_loopback(10_000);
        // The starter holds 500 ms after sending, so the request is in flight and both calls are live while it is watched.
        let starts = json!({ "op": "bg-send", "url": vendor.url, "bytes": 100, "waitMs": 100, "holdMs": 500 }).to_string();
        let stays = json!({ "op": "wait", "ms": 1_500 }).to_string();
        let (starter, stayer) = (ask_with(&module, &starts, FilesLending::not_lent("records.list")), ask_with(&module, &stays, FilesLending::not_lent("records.list")));
        let watching = async {
            tokio::time::sleep(Duration::from_millis(400)).await;
            assert_eq!((vendor.started(), vendor.closed()), (1, 0), "the request is in flight with both calls live");
            tokio::time::sleep(Duration::from_millis(500)).await;
            assert_eq!((vendor.started(), vendor.closed()), (1, 0), "the starter has returned and the other call is live: the request goes on");
            assert!(vendor.closing(1, Duration::from_secs(4)).await, "the request ended with the last of the two calls");
        };
        let (starter, stayer, ()) = futures::join!(starter, stayer, watching);
        assert_eq!((starter.unwrap(), stayer.unwrap()), ("started".to_owned(), "waited".to_owned()));
    });
}

#[test]
fn an_unnamed_request_with_two_calls_live_is_charged_to_both() {
    on_listen_fire_runtime(async {
        let vendor = Vendor::start().await;
        let module = sending_to_loopback(10_000);
        // The first body (6,000 bytes, in flight) is charged to both calls. Had it been charged to only one, the
        // second body (streamed, so not refused for its declared length) would fit the other call's total; it fits neither, so both calls are told a body was cut.
        let first = json!({ "op": "bg-send", "url": vendor.url, "bytes": 6_000, "waitMs": 50, "holdMs": 700 }).to_string();
        let second = json!({ "op": "send", "url": vendor.url, "mode": "streamed", "bytes": 6_000, "chunk": 1_000, "waitMs": 400 }).to_string();
        let not_lent = || FilesLending::not_lent("records.list");
        let (a, b) = futures::join!(ask_with(&module, &first, not_lent()), ask_with(&module, &second, not_lent()));
        for answered in [a, b] {
            assert!(matches!(answered, Err(ComponentError::ReadCutShort(ref cut)) if cut.kind == module_component::CutKind::UploadLimit), "{answered:?}");
        }
    });
}

#[test]
fn a_request_in_flight_when_its_single_call_returns_is_ended() {
    on_listen_fire_runtime(async {
        let vendor = Vendor::start_silent().await;
        let module = sending_to_loopback(10_000);
        let asked = json!({ "op": "bg-send", "url": vendor.url, "bytes": 100, "holdMs": 100 }).to_string();
        assert_eq!(ask_with(&module, &asked, FilesLending::not_lent("records.list")).await.unwrap(), "started");
        assert!(vendor.closing(1, Duration::from_secs(4)).await, "the vendor saw the connection close (started {})", vendor.started());
    });
}

#[test]
fn a_streamed_body_longer_than_its_declared_length_sends_no_more_than_it_declared_and_is_not_charged_for_the_rest() {
    on_listen_fire_runtime(async {
        let vendor = Vendor::start().await;
        let module = sending_to_loopback(10_000);
        let not_lent = || FilesLending::not_lent("records.list");
        // Declared 0: the client sends the request with no body, so the vendor is sent nothing.
        let zero = json!({ "op": "send", "url": vendor.url, "mode": "streamed", "bytes": 5_000, "chunk": 1_000, "contentLength": "0" }).to_string();
        assert_eq!(ask_with(&module, &zero, not_lent()).await.unwrap(), "ok:status 200");
        assert_eq!(vendor.received(), vec![0]);
        // Declared 1,500 and 5,000 streamed: the client fails the request by name at the byte past 1,500.
        let some = json!({ "op": "send", "url": vendor.url, "mode": "streamed", "bytes": 5_000, "chunk": 1_000, "contentLength": "1500" }).to_string();
        let answer = ask_with(&module, &some, not_lent()).await.unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        println!("declared 1500, streamed 5000: {answer}, vendor received {:?}", vendor.received());
        assert!(answer.starts_with("err:"), "{answer}");
        assert!(vendor.received().iter().all(|&bytes| bytes <= 1_500), "{:?}", vendor.received());
        let after = json!({ "op": "send", "url": vendor.url, "bytes": 9_000 }).to_string();
        assert_eq!(ask_with(&module, &after, not_lent()).await.unwrap(), "ok:status 200", "the calls above were charged no more than they sent");
    });
}
