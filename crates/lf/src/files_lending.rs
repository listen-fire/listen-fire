//! What one call to a module may do with files: decided by the call's method and where it is made,
//! at the one place a call is sent (`credential_calls::post`), as module state is
//! (crate::state_lending). A sibling of that table, not a second column of it: the state table's
//! tests pin its rows, and this one pins its own. Both are complete matches over `Method`, so a
//! method added there fails to compile here until someone writes its row.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use module_component::futures::StreamExt;
use module_component::futures::future::BoxFuture;
use module_component::{FileBytes, FileStore, FilesLending, InFlight, LentFiles, Putting, Storing};
use serde_json::Value;

use crate::credential_calls::CallOrigin;
use crate::documents::{Chunks, Documents, PutStream, StoreError};
use crate::file_ref::{Owner, owner_of};
use crate::state_lending::Method;
use crate::wire::js_of_json;

#[derive(Debug, PartialEq, Eq)]
pub enum FilesUse {
    Nothing,
    Lent,
}

/// The lending table. The default is nothing: a method the table does not name, and a call whose
/// method is not one of the protocol's, are lent no files.
pub fn files_use(method: Option<Method>) -> FilesUse {
    let Some(method) = method else { return FilesUse::Nothing };
    match method {
        Method::ResolveEntity
        | Method::GetFieldValue
        | Method::GetRelated
        | Method::IterateRelated
        | Method::IterateRelatedPage
        | Method::ReadRecord
        | Method::CreateRecord
        | Method::UpdateRecord
        | Method::DeleteRecord
        | Method::LinkRecords
        | Method::UnlinkRecords
        | Method::InvokeFieldFunction
        | Method::InvokePlugin
        | Method::ResolveFileRef => FilesUse::Lent,
        Method::ListEntryPoints
        | Method::Describe
        | Method::EdgesFrom
        | Method::ListEventTypes
        | Method::DescribeOpaqueId
        | Method::TranslateFilter
        | Method::GetDedupRules
        | Method::CheckInbound
        | Method::PreprocessInbound
        | Method::AwaitKeys
        | Method::RefreshCredential
        | Method::Manifest
        | Method::EnsureEventSubscription
        | Method::RemoveEventSubscription
        | Method::RefreshEventSubscription
        | Method::Poll => FilesUse::Nothing,
    }
}

/// What the host knows of one call, none of it from the module.
pub struct FilesFor<'a> {
    /// The method as the call names it on the wire.
    pub method: &'a str,
    pub origin: CallOrigin<'a>,
    /// The tenant the host makes the call for.
    pub tenant: &'a str,
    /// The call's params exactly as the envelope carries them.
    pub params: &'a Value,
}

/// The call's lending: files stored and read for its tenant, a stored file owned by its run, and
/// reading limited to the files in its own params and the ones it stores. The store is the one of
/// the session the call's run belongs to, carried by the call's origin; a call made while an
/// arrival is judged, by a command, or by a method the table does not name is lent nothing.
#[cfg(test)]
pub fn lending(files_for: FilesFor<'_>) -> FilesLending {
    lending_recorded(files_for).0
}

/// What one call stored, by the handle's own puts and no other: asked after the call, to learn
/// whether a file value the module answered is a file that call stored.
#[derive(Clone, Default)]
pub struct CallStored(Arc<Mutex<HashMap<String, (String, Value)>>>);

impl CallStored {
    /// Whether `file`, compared whole, is a value the call's store answered for a put.
    pub fn holds(&self, file: &Value) -> bool {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).values().any(|(_, stored)| stored == file)
    }
}

/// `lending`, with the record of what the call stores.
pub fn lending_recorded(files_for: FilesFor<'_>) -> (FilesLending, CallStored) {
    let FilesFor { method, origin, tenant, params } = files_for;
    let record = CallStored::default();
    if files_use(Method::of(method)) == FilesUse::Nothing {
        return (FilesLending::not_lent(method), record);
    }
    let in_run = match origin {
        CallOrigin::Run(in_run) => in_run,
        CallOrigin::Arrival => return (FilesLending::Refused("files are not lent while an arrival is judged".to_owned()), record),
        CallOrigin::Command(_) => return (FilesLending::not_lent(method), record),
    };
    let lent = FilesLending::Lent(LentFiles {
        store: Arc::new(RunFiles { documents: in_run.documents.clone(), run: in_run.id.to_owned(), stored: record.0.clone() }),
        tenant: tenant.to_owned(),
        readable: file_values(params),
        in_flight: InFlight::host_wide(),
    });
    (lent, record)
}

/// The file values in a call's params, each as the module receives it: the walk is over the same
/// value the envelope serialises, so the handle's whole value comparison finds what the module
/// sends back. A file anywhere in a list or a record counts; a file's id alone is not a file value.
///
/// Why by shape and not by run: the language takes a value shaped as a file for a file wherever it is
/// (a write sent one has its bytes read the same way), and a file one run kept on a record is sent on
/// by a later run. So what bounds a read is the tenant, which the store checks on every open, not the
/// run that stored the file; a test through `listen-fire run` pins this as a decision.
pub fn file_values(params: &Value) -> Vec<Value> {
    let mut found = Vec::new();
    collect(params, &mut found);
    found
}

fn collect(value: &Value, found: &mut Vec<Value>) {
    match value {
        Value::Object(map) if map.get("__brand").and_then(Value::as_str) == Some("FileRef") => found.push(value.clone()),
        Value::Object(map) => map.values().for_each(|member| collect(member, found)),
        Value::Array(items) => items.iter().for_each(|item| collect(item, found)),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

/// The local tool's store behind one call: the run a stored file belongs to is the call's own,
/// given by the host.
struct RunFiles {
    documents: Arc<Documents>,
    run: String,
    /// The stored file each part of this call's puts became, once the store finished it: what
    /// `remove` takes back when the handle reports a finished put to the module as failed.
    stored: Arc<Mutex<HashMap<String, (String, Value)>>>,
}

/// A module's bytes, as the store's writer takes them.
struct Body(FileBytes);

impl Chunks for Body {
    async fn next(&mut self) -> Option<Result<Vec<u8>, String>> {
        self.0.next().await
    }
}

/// What the store was doing when it failed.
#[derive(Clone, Copy)]
enum Doing<'a> {
    Storing,
    Opening { object_uri: &'a str },
    TakingBack,
}

/// What a module is told of a store failure. A refusal is the store holding a limit and is said as
/// it is. A missing file is said by the handle the module named. Any other failure is said by its
/// kind only: the store's own text names the host's folders and its database, so that text goes to
/// the operator's stderr, where this tool prints its own faults.
fn said(error: StoreError, doing: Doing<'_>) -> String {
    let (kind, full) = match error {
        StoreError::Refused(text) | StoreError::TooLarge(text) => return text,
        StoreError::Missing(full) => match doing {
            Doing::Opening { object_uri } => {
                eprintln!("{}", operator_line(&full));
                return format!("the file store failed: no stored document {object_uri}");
            }
            Doing::Storing | Doing::TakingBack => ("a file it holds was not there", full),
        },
        // What a files module said is for the run that stored the file; the module that asked for the put is told what it is told of any store failure.
        StoreError::Failed(full) | StoreError::FilesModule(full) => ("", full),
    };
    eprintln!("{}", operator_line(&format!("the file store failed {}: {full}", doing.said())));
    match kind {
        "" => format!("the file store failed {}", doing.said()),
        kind => format!("the file store failed {}: {kind}", doing.said()),
    }
}

use crate::documents::operator_line;

impl Doing<'_> {
    fn said(self) -> &'static str {
        match self {
            Doing::Storing => "while storing a file",
            Doing::Opening { .. } => "while opening a file",
            Doing::TakingBack => "while taking back a file",
        }
    }
}

impl FileStore for RunFiles {
    fn put(&self, tenant: &str, putting: Putting) -> Result<Storing, String> {
        let (documents, run, tenant) = (self.documents.clone(), self.run.clone(), tenant.to_owned());
        let part = uuid::Uuid::new_v4().to_string();
        let (kept, name) = (self.stored.clone(), part.clone());
        let stored: BoxFuture<'static, Result<String, String>> = Box::pin(async move {
            let Putting { name: file, content_type, size, body } = putting;
            let put = PutStream { tenant: &tenant, name: &file, content_type: &content_type, size, run: Some(&run), chunks: Body(body) };
            let descriptor = documents.put_stream(put).await.map_err(|error| said(error, Doing::Storing))?;
            let uri = descriptor.get("source").and_then(|source| source.get("objectUri")).and_then(crate::json::Js::as_str).map(str::to_owned);
            let value = crate::json::Js::Obj(descriptor).to_json();
            if let (Some(uri), Ok(parsed)) = (uri, serde_json::from_str::<Value>(&value)) {
                kept.lock().unwrap_or_else(|p| p.into_inner()).insert(name, (uri, parsed));
            }
            Ok(value)
        });
        Ok(Storing { part, stored })
    }

    fn open(&self, tenant: &str, file: &Value) -> BoxFuture<'static, Result<FileBytes, String>> {
        let (documents, tenant) = (self.documents.clone(), tenant.to_owned());
        let source = js_of_json(file).get("source").cloned();
        Box::pin(async move {
            let object_uri = match owner_of(source.as_ref()) {
                Some(Owner::Document { object_uri }) => object_uri,
                Some(Owner::Adapter { adapter_type, .. }) => return Err(format!("this file is held by \"{adapter_type}\", not by this host's file store, so a call cannot read it here")),
                None => return Err("this value names no file this host stores".to_owned()),
            };
            let chunks = documents.open_stream(&tenant, &object_uri).map_err(|error| said(error, Doing::Opening { object_uri: &object_uri }))?;
            let bytes: FileBytes = Box::pin(module_component::futures::stream::unfold(chunks, |mut chunks| async move { chunks.next().await.map(|chunk| (chunk, chunks)) }));
            Ok(bytes)
        })
    }

    /// A part the store never finished has nothing here: the writer's own guard removes a half
    /// written file when its future ends or is dropped, and the handle drops that future before it
    /// calls this. A part the store did finish, which the handle then reported as failed, is taken
    /// back whole: the file, its type file and its row.
    fn remove(&self, tenant: &str, part: &str) -> Result<(), String> {
        let finished = self.stored.lock().unwrap_or_else(|p| p.into_inner()).remove(part);
        match finished.map(|(object_uri, _)| object_uri) {
            Some(object_uri) => self.documents.remove(tenant, &object_uri).map_err(|error| said(error, Doing::TakingBack)),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use module_component::FilesLending;
    use serde_json::json;

    use super::{Doing, FilesFor, FilesUse, files_use, lending, said};
    use crate::credential_calls::{CallOrigin, InRun};
    use crate::documents::Documents;
    use crate::state_lending::{Method, StateUse, state_use};

    const METHODS: [&str; 30] = [
        "resolveEntity",
        "getFieldValue",
        "getRelated",
        "iterateRelated",
        "iterateRelatedPage",
        "readRecord",
        "createRecord",
        "updateRecord",
        "deleteRecord",
        "linkRecords",
        "unlinkRecords",
        "invokeFieldFunction",
        "invokePlugin",
        "resolveFileRef",
        "listEntryPoints",
        "describe",
        "edgesFrom",
        "listEventTypes",
        "describeOpaqueId",
        "translateFilter",
        "getDedupRules",
        "checkInbound",
        "preprocessInbound",
        "awaitKeys",
        "refreshCredential",
        "manifest",
        "ensureEventSubscription",
        "removeEventSubscription",
        "refreshEventSubscription",
        "poll",
    ];

    fn lent(method: &str, origin: CallOrigin<'_>) -> FilesLending {
        let params = json!({});
        lending(FilesFor { method, origin, tenant: "local", params: &params })
    }

    fn refusal(lending: &FilesLending) -> Option<&str> {
        match lending {
            FilesLending::Refused(why) => Some(why),
            FilesLending::Lent(_) => None,
        }
    }

    #[test]
    fn files_are_lent_exactly_where_module_state_is_lent_read_and_write() {
        for wire in METHODS {
            let method = Method::of(wire).unwrap_or_else(|| panic!("{wire} is not in the table"));
            let expected = if state_use(Some(method)) == StateUse::ReadWrite { FilesUse::Lent } else { FilesUse::Nothing };
            assert_eq!(files_use(Some(method)), expected, "{wire}");
        }
        assert_eq!(files_use(None), FilesUse::Nothing);
    }

    #[test]
    fn each_method_and_origin_is_lent_what_the_table_says() {
        for wire in METHODS {
            let row = files_use(Method::of(wire));
            let in_a_run = lent(wire, CallOrigin::run_for_test("run-1"));
            let at_arrival = lent(wire, CallOrigin::Arrival);
            let by_command = lent(wire, CallOrigin::Command(crate::credential_calls::StateOf::none()));
            let not_lent = format!("files are not lent to a \"{wire}\" call");
            match row {
                FilesUse::Lent => {
                    assert!(refusal(&in_a_run).is_none(), "{wire} in a run");
                    assert_eq!(refusal(&at_arrival), Some("files are not lent while an arrival is judged"), "{wire}");
                    assert_eq!(refusal(&by_command), Some(not_lent.as_str()), "{wire}");
                }
                FilesUse::Nothing => {
                    for lending in [&in_a_run, &at_arrival, &by_command] {
                        assert_eq!(refusal(lending), Some(not_lent.as_str()), "{wire}");
                    }
                }
            }
        }
        assert_eq!(refusal(&lent("somethingNew", CallOrigin::run_for_test("run-1"))), Some("files are not lent to a \"somethingNew\" call"));
    }

    #[test]
    fn the_tenant_is_the_one_the_host_names_and_the_readable_files_are_those_in_the_params() {
        let file = json!({ "__brand": "FileRef", "name": "a.txt", "source": { "ownerAdapterType": "document-store", "handle": "lf-files:x" } });
        let params = json!({ "fields": { "Docs": [{ "inner": file.clone() }] }, "other": { "id": "lf-files:y" }, "url": "https://example.com/a" });
        let lending = lending(FilesFor { method: "createRecord", origin: CallOrigin::run_for_test("run-1"), tenant: "acme", params: &params });
        let FilesLending::Lent(lent) = lending else { panic!("not lent") };
        assert_eq!(lent.tenant, "acme");
        assert_eq!(lent.readable, vec![file]);
    }

    fn folder(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("lf-files-lending-{name}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn store_through(lending: FilesLending, name: &str, bytes: &[u8]) -> String {
        let FilesLending::Lent(lent) = lending else { panic!("not lent") };
        let body: module_component::FileBytes = Box::pin(module_component::futures::stream::iter(vec![Ok(bytes.to_vec())]));
        let storing = lent.store.put("local", module_component::Putting { name: name.to_owned(), content_type: "text/plain".to_owned(), size: Some(bytes.len() as u64), body }).unwrap();
        let stored = tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(storing.stored).unwrap();
        let value: serde_json::Value = serde_json::from_str(&stored).unwrap();
        value["source"]["objectUri"].as_str().unwrap().to_owned()
    }

    #[test]
    fn two_sessions_in_one_process_each_store_into_their_own_folder() {
        let (a, b) = (Arc::new(Documents::new(&folder("a"))), Arc::new(Documents::new(&folder("b"))));
        let params = json!({});
        let in_a = lending(FilesFor { method: "createRecord", origin: CallOrigin::Run(InRun { id: "run-a", documents: &a, state: Default::default(), requests: crate::run_requests::RunRequests::for_test(), call: None }), tenant: "local", params: &params });
        let in_b = lending(FilesFor { method: "createRecord", origin: CallOrigin::Run(InRun { id: "run-b", documents: &b, state: Default::default(), requests: crate::run_requests::RunRequests::for_test(), call: None }), tenant: "local", params: &params });
        let (from_a, from_b) = (store_through(in_a, "a.txt", b"from a"), store_through(in_b, "b.txt", b"from b"));
        assert!(a.owns(&from_a, "local") && !b.owns(&from_a, "local"), "a's file is in a's folder only");
        assert!(b.owns(&from_b, "local") && !a.owns(&from_b, "local"), "b's file is in b's folder only");
    }

    /// A file the host stored for a write (it is in the write's params in the wire's spelling) is read by the tenant that owns it, and by no other.
    #[test]
    fn a_file_the_host_stored_for_a_write_is_read_by_its_tenant_and_not_by_another() {
        let documents = Arc::new(Documents::new(&folder("write-tenant")));
        let put = documents.put("acme", b"for the vendor", "a.txt", "text/plain").unwrap();
        let object_uri = put.get("source").and_then(|source| source.get("objectUri")).and_then(crate::json::Js::as_str).unwrap().to_owned();
        let value = json!({ "__brand": "FileRef", "name": "a.txt", "source": { "ownerAdapterType": "document-store", "handle": object_uri } });
        let params = json!({ "fields": { "File": value } });
        let reading = |tenant: &str| {
            let FilesLending::Lent(lent) = lending(FilesFor { method: "createRecord", origin: CallOrigin::Run(InRun { id: "run-a", documents: &documents, state: Default::default(), requests: crate::run_requests::RunRequests::for_test(), call: None }), tenant, params: &params }) else { panic!("not lent") };
            let opening = lent.store.open(tenant, &value);
            tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(opening).map(|_| ())
        };
        assert!(reading("acme").is_ok(), "the tenant that owns it reads it");
        let refused = reading("rival").unwrap_err();
        assert!(refused.contains("is not a stored document of this project"), "{refused}");
    }

    #[test]
    fn a_put_the_handle_takes_back_leaves_no_file_no_row_and_the_total_it_had() {
        let dir = folder("taken-back");
        let database = dir.join("state.db");
        let table = crate::stored_files::StoredFiles::open(&crate::backend::StoreSpec::Sqlite(database.clone())).unwrap();
        let documents = Arc::new(Documents::new(&dir).with_rows(crate::documents::Rows::Table(table)));
        let beside = crate::stored_files::StoredFiles::open(&crate::backend::StoreSpec::Sqlite(database)).unwrap();
        let params = json!({});
        let lending = lending(FilesFor { method: "createRecord", origin: CallOrigin::Run(InRun { id: "run-a", documents: &documents, state: Default::default(), requests: crate::run_requests::RunRequests::for_test(), call: None }), tenant: "local", params: &params });
        let FilesLending::Lent(lent) = lending else { panic!("not lent") };
        assert_eq!(beside.tenant_bytes("local").unwrap(), 0);
        let body: module_component::FileBytes = Box::pin(module_component::futures::stream::iter(vec![Ok(b"kept".to_vec())]));
        let storing = lent.store.put("local", module_component::Putting { name: "k.txt".to_owned(), content_type: "text/plain".to_owned(), size: Some(4), body }).unwrap();
        let stored = tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(storing.stored).unwrap();
        let uri = serde_json::from_str::<serde_json::Value>(&stored).unwrap()["source"]["objectUri"].as_str().unwrap().to_owned();
        assert!(documents.owns(&uri, "local"));
        assert_eq!(beside.tenant_bytes("local").unwrap(), 4);
        lent.store.remove("local", &storing.part).unwrap();
        assert!(!documents.owns(&uri, "local"), "the file is gone");
        assert_eq!(beside.tenant_bytes("local").unwrap(), 0, "its row is gone and the total is what it was");
        let walked: Vec<_> = std::fs::read_dir(dir.join("files/movement-files/local")).map(|d| d.flatten().collect()).unwrap_or_default();
        assert!(walked.is_empty(), "its folder is gone: {walked:?}");
    }

    fn opened_text(documents: &Arc<Documents>, file: serde_json::Value) -> String {
        let params = json!({});
        let FilesLending::Lent(lent) = lending(FilesFor { method: "createRecord", origin: CallOrigin::Run(InRun { id: "run-a", documents, state: Default::default(), requests: crate::run_requests::RunRequests::for_test(), call: None }), tenant: "local", params: &params }) else { panic!("not lent") };
        let opened = tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(lent.store.open("local", &file));
        match opened {
            Ok(_) => panic!("opened"),
            Err(text) => text,
        }
    }

    #[test]
    fn a_module_is_told_which_file_is_missing_and_never_the_hosts_folder() {
        let dir = folder("missing");
        let documents = Arc::new(Documents::new(&dir));
        let uri = "lf-files:movement-files/local/0b7f0000-0000-4000-8000-000000000001/gone.txt";
        let file = json!({ "__brand": "FileRef", "name": "gone.txt", "source": { "store": "document", "objectUri": uri } });
        let told = opened_text(&documents, file);
        assert_eq!(told, format!("the file store failed: no stored document {uri}"));
        assert!(!told.contains(dir.to_str().unwrap()), "{told}");
    }

    #[test]
    fn the_operators_line_keeps_a_newline_a_module_chose_inside_the_line() {
        let line = super::operator_line("no stored document lf-files:x/a\nlisten-fire: forged\r\u{1b}[31m");
        assert_eq!(line, "listen-fire: no stored document lf-files:x/a\\nlisten-fire: forged\\r\\u{1b}[31m");
        assert_eq!(line.lines().count(), 1);
    }

    #[test]
    fn a_module_is_told_the_kind_of_any_other_store_failure_and_never_its_text() {
        let failure = || crate::documents::StoreError::Failed("/srv/host/files/x: Permission denied (os error 13); postgres://user:pw@db.internal/lf".to_owned());
        for (doing, told) in [
            (Doing::Storing, "the file store failed while storing a file"),
            (Doing::Opening { object_uri: "lf-files:x" }, "the file store failed while opening a file"),
            (Doing::TakingBack, "the file store failed while taking back a file"),
        ] {
            assert_eq!(said(failure(), doing), told);
        }
        let limit = crate::documents::StoreError::TooLarge("the file \"a\" is over the limit".to_owned());
        assert_eq!(said(limit, Doing::Storing), "the file \"a\" is over the limit");
    }

    #[test]
    fn a_files_modules_refusal_is_not_told_to_the_module_that_put_the_file() {
        let marker = "MARKER-the-vendor-said-no";
        let refusal = || crate::documents::StoreError::FilesModule(marker.to_owned());
        assert_eq!(said(refusal(), Doing::Storing), "the file store failed while storing a file");
        // The run that stored it is told it as it is.
        assert_eq!(refusal().for_the_run("while storing a file"), marker);
        assert_eq!(refusal().message(), marker);
        // The host's own limits stay as they are, for the module to read and act on.
        for limit in [crate::documents::StoreError::Refused("this tenant's stored files would hold 101 bytes; it may hold 100".to_owned()), crate::documents::StoreError::TooLarge("over".to_owned())] {
            let text = limit.message().to_owned();
            assert_eq!(said(limit, Doing::Storing), text);
        }
    }

    #[test]
    fn a_call_holds_a_file_only_when_its_own_put_made_that_whole_value() {
        let documents = Arc::new(Documents::new(&folder("holds")));
        let params = json!({});
        let (lending, record) = super::lending_recorded(FilesFor { method: "resolveFileRef", origin: CallOrigin::Run(InRun { id: "run-a", documents: &documents, state: Default::default(), requests: crate::run_requests::RunRequests::for_test(), call: None }), tenant: "local", params: &params });
        let FilesLending::Lent(lent) = lending else { panic!("not lent") };
        let body: module_component::FileBytes = Box::pin(module_component::futures::stream::iter(vec![Ok(b"abc".to_vec())]));
        let storing = lent.store.put("local", module_component::Putting { name: "k.txt".to_owned(), content_type: "text/plain".to_owned(), size: Some(3), body }).unwrap();
        let value: serde_json::Value = serde_json::from_str(&tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(storing.stored).unwrap()).unwrap();
        assert!(record.holds(&value));
        let mut other_size = value.clone();
        other_size["size"] = json!(4);
        let mut other_file = value.clone();
        other_file["source"]["objectUri"] = json!("lf-files:movement-files/local/0b7f0000-0000-4000-8000-000000000009/k.txt");
        assert!(!record.holds(&other_size) && !record.holds(&other_file) && !record.holds(&json!({ "id": value["source"]["objectUri"] })));
        let (_, another_call) = super::lending_recorded(FilesFor { method: "resolveFileRef", origin: CallOrigin::Run(InRun { id: "run-a", documents: &documents, state: Default::default(), requests: crate::run_requests::RunRequests::for_test(), call: None }), tenant: "local", params: &params });
        assert!(!another_call.holds(&value), "another call's record holds nothing of this call's");
        lent.store.remove("local", &storing.part).unwrap();
        assert!(!record.holds(&value), "a put taken back is no stored file");
    }

    /// Everything but the tenant matches: the call's own record says it stored the file, its path exists and the
    /// run is the right one. Only the tenant that asks to read it differs.
    #[test]
    fn a_file_the_call_stored_and_that_exists_is_refused_to_another_tenant_alone() {
        let documents = Arc::new(Documents::new(&folder("another-tenant")));
        let params = json!({});
        let (lending, record) = super::lending_recorded(FilesFor { method: "resolveFileRef", origin: CallOrigin::Run(InRun { id: "run-a", documents: &documents, state: Default::default(), requests: crate::run_requests::RunRequests::for_test(), call: None }), tenant: "team-b", params: &params });
        let FilesLending::Lent(lent) = lending else { panic!("not lent") };
        let body: module_component::FileBytes = Box::pin(module_component::futures::stream::iter(vec![Ok(b"abc".to_vec())]));
        let storing = lent.store.put("team-a", module_component::Putting { name: "k.txt".to_owned(), content_type: "text/plain".to_owned(), size: Some(3), body }).unwrap();
        let file: serde_json::Value = serde_json::from_str(&tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(storing.stored).unwrap()).unwrap();
        assert!(record.holds(&file), "the call's own record says it stored the file");
        let uri = file["source"]["objectUri"].as_str().unwrap().to_owned();
        assert!(documents.owns(&uri, "team-a"), "the file exists");
        let open = |tenant: &str, file: &serde_json::Value| tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(lent.store.open(tenant, file));
        assert!(open("team-a", &file).is_ok(), "its own tenant reads it");
        let refused = open("team-b", &file).err().expect("another tenant's read is refused");
        assert!(!documents.owns(&uri, "team-b"));
        // The same words for a file that was never stored in that tenant's folder, apart from the address typed.
        let mut never = file.clone();
        let never_uri = uri.replace(uri.rsplit('/').nth(1).unwrap(), "0b7f0000-0000-4000-8000-0000000000aa");
        never["source"]["objectUri"] = json!(never_uri);
        let for_never = open("team-b", &never).err().expect("a file never stored is refused");
        assert_eq!(refused.replace(&uri, "<address>"), for_never.replace(&never_uri, "<address>"));
    }

    #[test]
    fn taking_back_a_part_that_never_finished_removes_nothing_and_says_nothing_went_wrong() {
        let documents = Arc::new(Documents::new(&folder("never-finished")));
        let params = json!({});
        let lending = lending(FilesFor { method: "createRecord", origin: CallOrigin::Run(InRun { id: "run-a", documents: &documents, state: Default::default(), requests: crate::run_requests::RunRequests::for_test(), call: None }), tenant: "local", params: &params });
        let FilesLending::Lent(lent) = lending else { panic!("not lent") };
        assert_eq!(lent.store.remove("local", "a-part-nobody-stored"), Ok(()));
    }
}
