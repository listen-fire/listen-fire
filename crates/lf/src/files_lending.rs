//! What one call to a module may do with files: decided by the call's method and where it is made,
//! at the one place a call is sent (`credential_calls::post`), as module state is
//! (crate::state_lending). A sibling of that table, not a second column of it: the state table's
//! tests pin its rows, and this one pins its own. Both are complete matches over `Method`, so a
//! method added there fails to compile here until someone writes its row.

use std::sync::{Arc, RwLock};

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
/// reading limited to the files in its own params and the ones it stores. A call made while an
/// arrival is judged, by a command, or by a method the table does not name is lent nothing.
pub fn lending(files_for: FilesFor<'_>) -> FilesLending {
    lending_from(files_for, slot())
}

pub(crate) fn lending_from(files_for: FilesFor<'_>, installed: Option<Arc<Documents>>) -> FilesLending {
    let FilesFor { method, origin, tenant, params } = files_for;
    if files_use(Method::of(method)) == FilesUse::Nothing {
        return FilesLending::not_lent(method);
    }
    let run = match origin {
        CallOrigin::Run(run) => run,
        CallOrigin::Arrival => return FilesLending::Refused("files are not lent while an arrival is judged".to_owned()),
        CallOrigin::Command => return FilesLending::not_lent(method),
    };
    let Some(documents) = installed else { return FilesLending::Refused("this command keeps no file store".to_owned()) };
    FilesLending::Lent(LentFiles {
        store: Arc::new(RunFiles { documents, run: run.to_owned() }),
        tenant: tenant.to_owned(),
        readable: file_values(params),
        in_flight: InFlight::host_wide(),
    })
}

/// The file values in a call's params, each as the module receives it: the walk is over the same
/// value the envelope serialises, so the handle's whole value comparison finds what the module
/// sends back. A file anywhere in a list or a record counts; a file's id alone is not a file value.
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

static SLOT: RwLock<Option<Arc<Documents>>> = RwLock::new(None);

/// The store the session opened, for the calls that lend files; none until one is installed.
fn slot() -> Option<Arc<Documents>> {
    SLOT.read().unwrap_or_else(|p| p.into_inner()).clone()
}

pub fn install(documents: Arc<Documents>) {
    *SLOT.write().unwrap_or_else(|p| p.into_inner()) = Some(documents);
}

/// For a session that failed to open its store: the slot must not keep the one an earlier session
/// in this process installed.
pub fn uninstall() {
    *SLOT.write().unwrap_or_else(|p| p.into_inner()) = None;
}

/// The local tool's store behind one call: the run a stored file belongs to is the call's own,
/// given by the host.
struct RunFiles {
    documents: Arc<Documents>,
    run: String,
}

/// A module's bytes, as the store's writer takes them.
struct Body(FileBytes);

impl Chunks for Body {
    async fn next(&mut self) -> Option<Result<Vec<u8>, String>> {
        self.0.next().await
    }
}

/// A refusal is the store holding a limit and is said as it is; a failure is told as one.
fn said(error: StoreError) -> String {
    match error {
        StoreError::Refused(text) | StoreError::TooLarge(text) => text,
        StoreError::Failed(text) => format!("the file store failed: {text}"),
    }
}

impl FileStore for RunFiles {
    fn put(&self, tenant: &str, putting: Putting) -> Result<Storing, String> {
        let (documents, run, tenant) = (self.documents.clone(), self.run.clone(), tenant.to_owned());
        let stored: BoxFuture<'static, Result<String, String>> = Box::pin(async move {
            let Putting { name, content_type, size, body } = putting;
            let put = PutStream { tenant: &tenant, name: &name, content_type: &content_type, size, run: Some(&run), chunks: Body(body) };
            documents.put_stream(put).await.map(|descriptor| crate::json::Js::Obj(descriptor).to_json()).map_err(said)
        });
        Ok(Storing { part: uuid::Uuid::new_v4().to_string(), stored })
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
            let chunks = documents.open_stream(&tenant, &object_uri).map_err(said)?;
            let bytes: FileBytes = Box::pin(module_component::futures::stream::unfold(chunks, |mut chunks| async move { chunks.next().await.map(|chunk| (chunk, chunks)) }));
            Ok(bytes)
        })
    }

    /// The writer's own guard removes a half written file when its future ends or is dropped, and
    /// the handle drops that future before it calls this, so nothing is left to remove.
    fn remove(&self, _tenant: &str, _part: &str) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use module_component::FilesLending;
    use serde_json::json;

    use super::{FilesFor, FilesUse, files_use, lending_from};
    use crate::credential_calls::CallOrigin;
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

    fn documents() -> Option<Arc<Documents>> {
        Some(Arc::new(Documents::new(&std::env::temp_dir().join("lf-files-lending-table"))))
    }

    fn lent(method: &str, origin: CallOrigin<'_>) -> FilesLending {
        let params = json!({});
        lending_from(FilesFor { method, origin, tenant: "local", params: &params }, documents())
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
            let in_a_run = lent(wire, CallOrigin::Run("run-1"));
            let at_arrival = lent(wire, CallOrigin::Arrival);
            let by_command = lent(wire, CallOrigin::Command);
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
        assert_eq!(refusal(&lent("somethingNew", CallOrigin::Run("run-1"))), Some("files are not lent to a \"somethingNew\" call"));
    }

    #[test]
    fn a_call_is_lent_nothing_when_the_session_opened_no_store() {
        let params = json!({});
        let lending = lending_from(FilesFor { method: "createRecord", origin: CallOrigin::Run("run-1"), tenant: "local", params: &params }, None);
        assert_eq!(refusal(&lending), Some("this command keeps no file store"));
    }

    #[test]
    fn the_tenant_is_the_one_the_host_names_and_the_readable_files_are_those_in_the_params() {
        let file = json!({ "__brand": "FileRef", "name": "a.txt", "source": { "ownerAdapterType": "document-store", "handle": "lf-files:x" } });
        let params = json!({ "fields": { "Docs": [{ "inner": file.clone() }] }, "other": { "id": "lf-files:y" }, "url": "https://example.com/a" });
        let lending = lending_from(FilesFor { method: "createRecord", origin: CallOrigin::Run("run-1"), tenant: "acme", params: &params }, documents());
        let FilesLending::Lent(lent) = lending else { panic!("not lent") };
        assert_eq!(lent.tenant, "acme");
        assert_eq!(lent.readable, vec![file]);
    }
}
