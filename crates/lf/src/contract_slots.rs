//! `listen-fire --contract-judge`, `--contract-files`: listen-fire's
//! built-in judge and files modules served as modules
//! (crate::slot_server), each slot's methods as adapter protocol 2 calls
//! (docs/contracts/judge-slot.md, files-slot.md), so the
//! language-neutral conformance suites (engine-contracts `slots/`) hold them
//! to the meaning a third-party module filling the slot is held to.
//!
//! - judge (`judge=@builtin/none`): declines every question, saying why.
//! - files (`files=@builtin/local`): a fresh folder of its own.

use crate::documents::{Documents, StoreError};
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

pub async fn serve_files(listen: Listen) -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!("lf-files-{}", uuid::Uuid::new_v4()));
    let documents = std::rc::Rc::new(Documents::new(&dir));
    let manifest = crate::slot_server::manifest(crate::core::LOCAL_FILES, "files", FILES_METHODS);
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
                    documents.put(text("tenant")?, &bytes, text("name")?, text("contentType")?).map(Js::from).map_err(Refusal::failed)
                }
                "files.owns" => Ok(Js::Bool(documents.owns(text("objectUri")?, text("tenant")?))),
                "files.delete" => documents.remove(text("tenant")?, text("objectUri")?).map(|()| Js::Null).map_err(|error| match error {
                    StoreError::Refused(message) | StoreError::Missing(message) => Refusal::new("not_found", message),
                    StoreError::TooLarge(message) | StoreError::Failed(message) => Refusal::failed(message),
                }),
                "files.open" => {
                    // files.open names no tenant: the handle's own is the one the host already checked `owns` for.
                    let object_uri = text("objectUri")?;
                    let missing = |m: String| Refusal::new("not_found", m);
                    let tenant = crate::documents::tenant_of(object_uri).ok_or_else(|| missing(format!("no stored document {object_uri}")))?;
                    let answered = |error: StoreError| match error {
                        StoreError::TooLarge(message) => Refusal::new("file_too_large", message),
                        StoreError::Refused(message) | StoreError::Missing(message) | StoreError::Failed(message) => missing(message),
                    };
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
