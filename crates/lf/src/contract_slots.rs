//! `listen-fire --contract-judge`, `--contract-files`: listen-fire's
//! built-in judge and files modules served as modules
//! (crate::slot_server), each slot's methods as adapter protocol 2 calls
//! (docs/contracts/judge-slot.md, files-slot.md), so the
//! language-neutral conformance suites (engine-contracts `slots/`) hold them
//! to the meaning a third-party module filling the slot is held to.
//!
//! - judge (`judge=@builtin/none`): declines every question, saying why.
//! - files (`files=@builtin/local`): a fresh folder of its own.

use crate::documents::{Documents, StoreError, without_the_path};
use crate::json::Js;
use crate::obj;
use crate::slot_server::{Listen, Refusal};

pub const JUDGE_METHODS: &[&str] = &["judge.arbitrate"];
pub const FILES_METHODS: &[&str] = &["files.put", "files.owns", "files.open", "files.delete"];

pub async fn serve_judge(listen: Listen) -> Result<(), String> {
    let manifest = crate::slot_server::manifest(crate::core::JUDGE, "judge", JUDGE_METHODS);
    crate::slot_server::serve(listen, manifest, |method, params, _settings| match method {
        "judge.arbitrate" => {
            if !matches!(params.get("candidates"), Some(Js::Arr(_))) {
                return Err(Refusal::bad_request("judge.arbitrate: candidates: expected a list"));
            }
            Ok(Js::from(obj! {
                "index" => Js::Null,
                "judgeUnavailable" => Js::str("listen-fire's judge (judge=@builtin/none) declines every question yet: an ambiguous match creates a new record"),
                "cost" => Js::Arr(Vec::new()),
            }))
        }
        other => Err(Refusal::unknown(other)),
    })
    .await
}

fn delete_refusal(error: StoreError) -> Refusal {
    match error {
        StoreError::Refused(message) => Refusal::new("not_found", message),
        StoreError::Missing(full) => Refusal::new("not_found", without_the_path("while deleting a file", &full)),
        StoreError::TooLarge(full) | StoreError::Failed(full) | StoreError::FilesModule(full) => Refusal::failed(without_the_path("while deleting a file", &full)),
    }
}

/// A limit or a refusal of the caller's own request says what it was; any other failure of a put names the
/// host's folders, so its caller is told only that the store failed.
fn put_refusal(error: StoreError) -> Refusal {
    match error {
        StoreError::Refused(message) | StoreError::TooLarge(message) => Refusal::failed(message),
        StoreError::Missing(full) | StoreError::Failed(full) | StoreError::FilesModule(full) => Refusal::failed(without_the_path("while storing a file", &full)),
    }
}

/// An open that failed: a limit and a refusal of the caller's own request say what they were; a files module's text and any other
/// failure name the host's folders or the module, so the caller is told only that the store failed.
fn open_refusal(error: StoreError) -> Refusal {
    match error {
        StoreError::TooLarge(message) => Refusal::new("file_too_large", message),
        StoreError::Refused(message) => Refusal::new("not_found", message),
        StoreError::Missing(full) | StoreError::Failed(full) | StoreError::FilesModule(full) => Refusal::new("not_found", without_the_path("while opening a file", &full)),
    }
}

pub async fn serve_files(listen: Listen) -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!("lf-files-{}", uuid::Uuid::new_v4()));
    serve_documents(Documents::new(&dir), crate::core::LOCAL_FILES, listen).await
}

/// `--contract-files-slot`: the project's files module behind the host's file store, which keeps no table here;
/// the store's own checks stand between the caller and the module, as in a run. Each put writes what the module itself
/// answered to the error output, which the kit's files cases read.
pub async fn serve_files_slot(project: &crate::project::Project, credentials: &crate::secrets::Credentials, listen: Listen) -> Result<(), String> {
    let module = &project.core.files;
    let Some(files) = crate::remote_slots::files(project, credentials)? else {
        return Err(format!("{} is listen-fire's own folder, served by --contract-files", module.name));
    };
    let dir = std::env::temp_dir().join(format!("lf-files-{}", uuid::Uuid::new_v4()));
    serve_documents(Documents::with_files_module(&dir, Some(files)).telling_put_answers(), &module.name, listen).await
}

async fn serve_documents(documents: Documents, name: &str, listen: Listen) -> Result<(), String> {
    let documents = std::rc::Rc::new(documents);
    let manifest = crate::slot_server::manifest(name, "files", FILES_METHODS);
    crate::slot_server::serve_async(listen, manifest, move |method: String, params: Js, _settings: Js| {
        let documents = documents.clone();
        async move {
            let text = |key: &str| params.get(key).and_then(Js::as_str).ok_or_else(|| Refusal::bad_request(format!("{method}: {key}: expected a string")));
            match method.as_str() {
                "files.put" => {
                    use base64::Engine;
                    let bytes = base64::engine::general_purpose::STANDARD
                        .decode(text("bytes")?)
                        .map_err(|e| Refusal::bad_request(format!("files.put: bytes: not base64 ({e})")))?;
                    let put = crate::documents::PutBytes { tenant: text("tenant")?, name: text("name")?, content_type: text("contentType")?, run: None, bytes: &bytes };
                    documents.put_checked(put).map(Js::from).map_err(put_refusal)
                }
                "files.owns" => Ok(Js::Bool(documents.owns(text("objectUri")?, text("tenant")?))),
                "files.delete" => documents.delete_stored(text("tenant")?, text("objectUri")?).map(|()| Js::Null).map_err(delete_refusal),
                "files.open" => {
                    // files.open names no tenant: the handle's own is the one the host already checked `owns` for.
                    let object_uri = text("objectUri")?;
                    let missing = |m: String| Refusal::new("not_found", m);
                    let tenant = crate::documents::tenant_of(object_uri).ok_or_else(|| missing(format!("no stored document {object_uri}")))?;
                    let answered = open_refusal;
                    let chunks = documents.open_stream(tenant, object_uri).map_err(answered)?;
                    let bytes = crate::documents::collect(chunks, object_uri, crate::documents::MODULE_FILE_BYTES).await.map_err(answered)?;
                    Ok(Js::from(obj! { "bytes" => Js::str(crate::http_out::base64(&bytes)) }))
                }
                other => Err(Refusal::unknown(other)),
            }
        }
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_refused_delete_tells_the_caller_no_host_path() {
        let dir = std::env::temp_dir().join(format!("lf-slot-delete-{}", uuid::Uuid::new_v4()));
        let outside = dir.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        let documents = Documents::new(&dir.join("lf"));
        let tenant = "local";
        let folder = dir.join("lf/files/movement-files/local");
        std::fs::create_dir_all(&folder).unwrap();
        std::os::unix::fs::symlink(&outside, folder.join("linked")).unwrap();
        let error = documents.remove(tenant, "lf-files:movement-files/local/linked/file.txt").map(|()| ()).expect_err("a link where a folder belongs is refused");
        let refusal = delete_refusal(error);
        assert!(!refusal.message.contains(dir.to_str().unwrap()), "{}", refusal.message);
        assert!(!refusal.message.contains("lf/files"), "{}", refusal.message);
        assert!(outside.exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_failed_put_tells_the_caller_no_host_path_and_a_limit_still_says_what_it_was() {
        let dir = std::env::temp_dir().join(format!("lf-slot-put-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let documents = Documents::new(&dir.join("lf"));
        let folder = dir.join("lf/files/movement-files");
        std::fs::create_dir_all(&folder).unwrap();
        // A file where the tenant's folder belongs: the write fails inside the host's folders.
        std::fs::write(folder.join("local"), b"in the way").unwrap();
        let put = |bytes: &[u8]| documents.put_checked(crate::documents::PutBytes { tenant: "local", name: "a.txt", content_type: "text/plain", run: None, bytes });
        let refusal = put_refusal(put(b"abc").expect_err("a link where a folder belongs is refused"));
        assert!(!refusal.message.contains(dir.to_str().unwrap()), "{}", refusal.message);
        assert!(!refusal.message.contains("lf/files"), "{}", refusal.message);
        assert!(refusal.message.contains("the operator's log has the detail"), "{}", refusal.message);
        let limit = put_refusal(crate::documents::over_the_limit("big.bin"));
        assert_eq!(limit.message, format!("the file \"big.bin\" is over the limit of {} bytes", crate::documents::MAX_FILE_BYTES));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_delete_answers_not_found_for_a_file_that_is_not_there_and_failed_for_any_other_failure() {
        assert_eq!(delete_refusal(StoreError::Missing("no stored document x in /host/folder".into())).code, "not_found");
        assert_eq!(delete_refusal(StoreError::Refused("the file x was not stored here".into())).code, "not_found");
        assert_eq!(delete_refusal(StoreError::FilesModule("the files module \"@acme/vault\": files.delete answered 500".into())).code, Refusal::failed("").code);
        assert_eq!(delete_refusal(StoreError::Failed("disk".into())).code, Refusal::failed("").code);
    }

    #[test]
    fn a_files_modules_own_text_is_never_handed_to_the_module_calling_the_files_slot() {
        let said = "the files module \"@acme/vault\": files.put answered 500 at https://vault.internal/x";
        let told = |refusal: Refusal| refusal.message;
        for message in [told(put_refusal(StoreError::FilesModule(said.into()))), told(delete_refusal(StoreError::FilesModule(said.into()))), told(open_refusal(StoreError::FilesModule(said.into())))] {
            assert!(!message.contains("vault"), "{message}");
            assert!(message.contains("the operator's log has the detail"), "{message}");
        }
    }
}
