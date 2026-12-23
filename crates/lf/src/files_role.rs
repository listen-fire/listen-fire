//! What the host asks an installed module that fills the files role, and what it takes back from it
//! (docs/contracts/files-slot.md). The host builds every key: a stored file's key is the folder store's
//! own `movement-files/<tenant>/<uuid>/<name>` (crate::documents), the tenant the run's, the uuid the
//! host's, the name cleaned as the folder cleans it. The module is handed that key without its first
//! folder, `<tenant>/<uuid>/<name>`, and is never asked by a handle it chose. An answer is taken only
//! for the key asked, and an opened file only at the size its row records.

use crate::json::{Js, Obj};
use crate::obj;
use crate::slot_client::{SlotClient, SlotError};

/// The methods an installed files module answers; `check` and `connect` refuse one that lists fewer.
pub const METHODS: [&str; 4] = ["files.put", "files.owns", "files.open", "files.delete"];

/// The code of a put's failure the module answers when the store may hold the file all the same (the
/// request was sent and no answer came, or the store answered a fault of its own): the host keeps the
/// file's row pending, as for a put that ended with no answer, and the collector deletes the key.
pub const MAY_HAVE_STORED_CODE: &str = "may_have_stored";

/// Every error code the files contract (`docs/contracts/files-slot.md`) names for a module to answer a call with. A code
/// outside this list is the module's own: the kit counts its characters and never writes or reads its text.
pub const CONTRACT_CODES: [&str; 2] = [MAY_HAVE_STORED_CODE, "not_found"];

/// The key the module keeps a stored file under: the host's key, its first folder left off.
pub fn module_key(key: &str) -> &str {
    key.split_once('/').map_or(key, |(_, rest)| rest)
}

/// `files.put`: the file under the host's key.
pub fn put_params(key: &str, content_type: &str, bytes: &[u8]) -> Obj {
    obj! {
        "key" => Js::str(module_key(key)),
        "contentType" => Js::str(content_type),
        "bytes" => Js::str(crate::http_out::base64(bytes)),
    }
}

/// `files.owns`, `files.open`, `files.delete`: the host's key alone.
pub fn key_params(key: &str) -> Obj {
    obj! { "key" => Js::str(module_key(key)) }
}

/// An owns answer: `{ owns: true }`; anything else owns nothing. A role module answers an object.
pub fn owned(answer: &Js) -> bool {
    matches!(answer.get("owns"), Some(Js::Bool(true)))
}

/// A put's answer: `{ key }`, for the key asked. Anything else is the module's fault, after a call that
/// may have stored the file.
pub fn checked_put(client: &SlotClient, key: &str, answer: &Js) -> Result<(), String> {
    let asked = module_key(key);
    match answer.get("key").and_then(Js::as_str) {
        Some(answered) if answered == asked => Ok(()),
        Some(answered) => Err(format!("{}: files.put answered for the key {}, not the key it was asked to store, {}", client.label, crate::installed::shown(answered), crate::installed::shown(asked))),
        None => Err(format!("{}: files.put answered something other than {{ key }}", client.label)),
    }
}

/// What an opened file is checked against.
pub struct Opening<'a> {
    pub client: &'a SlotClient,
    pub key: &'a str,
    /// The most bytes a file of the role may be (`LF_ROLE_FILE_MAX_BYTES`).
    pub max: u64,
    /// The size its row records, when the store keeps rows.
    pub recorded: Option<u64>,
}

/// Why an opened file is refused.
#[derive(Debug, PartialEq)]
pub enum OpenRefused {
    /// The module answered for another key, or not as `{ key, bytes }`.
    Shape(String),
    /// Past the role's cap: `ROLE_FILE_TOO_LARGE`.
    TooLarge(String),
    /// Not the size the host recorded when it stored the file.
    NotTheStoredSize(String),
}

/// An open's answer: `{ key, bytes }` for the key asked, the bytes base64, within the cap and of the size
/// recorded. The size is read from the base64's length before it is decoded, so bytes past the cap are never
/// decoded.
pub fn checked_open(opening: &Opening<'_>, answer: &Js) -> Result<Vec<u8>, OpenRefused> {
    use base64::Engine;
    let Opening { client, key, max, recorded } = opening;
    let asked = module_key(key);
    let label = &client.label;
    let (Some(answered), Some(encoded)) = (answer.get("key").and_then(Js::as_str), answer.get("bytes").and_then(Js::as_str)) else {
        return Err(OpenRefused::Shape(format!("{label}: files.open answered something other than {{ key, bytes }}")));
    };
    if answered != asked {
        return Err(OpenRefused::Shape(format!("{label}: files.open answered for the key {}, not the key it was asked for, {}", crate::installed::shown(answered), crate::installed::shown(asked))));
    }
    let at_least = (encoded.len() as u64 / 4).saturating_mul(3).saturating_sub(2);
    if at_least > *max {
        return Err(OpenRefused::TooLarge(crate::role_contract::FileTooLarge { file: Some(asked), bytes: at_least, max: *max }.text()));
    }
    let bytes = base64::engine::general_purpose::STANDARD.decode(encoded).map_err(|e| OpenRefused::Shape(format!("{label}: files.open: its bytes are not base64: {e}")))?;
    let size = bytes.len() as u64;
    if size > *max {
        return Err(OpenRefused::TooLarge(crate::role_contract::FileTooLarge { file: Some(asked), bytes: size, max: *max }.text()));
    }
    if let Some(recorded) = recorded.filter(|recorded| *recorded != size) {
        return Err(OpenRefused::NotTheStoredSize(format!("{label}: files.open answered {size} bytes for {}, which was stored as {recorded}", crate::installed::shown(asked))));
    }
    Ok(bytes)
}

/// A delete's answer: done, or not there (`not_found`), which counts as done.
pub fn deleted(answer: Result<Js, SlotError>) -> Result<(), SlotError> {
    match answer {
        Ok(_) => Ok(()),
        Err(e) if e.code == "not_found" => Ok(()),
        Err(e) => Err(e),
    }
}

/// The module lists each method of `METHODS`: its manifest answer, read once.
pub fn answers_every_method(client: &SlotClient) -> Result<(), String> {
    let manifest = client.call_text("manifest", Obj::new())?;
    let listed = |method: &str| matches!(manifest.get("methods"), Some(Js::Arr(listed)) if listed.iter().any(|m| m.as_str() == Some(method)));
    match METHODS.iter().find(|method| !listed(method)) {
        None => Ok(()),
        Some(missing) => Err(format!("{} does not list {missing} among its methods; an installed files module answers {}", client.label, METHODS.join(", "))),
    }
}

#[cfg(all(test, feature = "serve"))]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::backend::StoreSpec;
    use crate::documents::{Documents, FilesModule, PutBytes, Rows, StoreError};
    use crate::stored_files::{FileKind, PENDING_PREFIX, StoredFile, StoredFiles};

    /// What the fake module answers a call: its result, its own error, or nothing at all.
    enum Answer {
        Result(Js),
        Error(&'static str),
        Never,
    }

    type Asked = Arc<Mutex<Vec<(String, Js)>>>;

    /// An installed files module's stand in, reached at its URL on loopback: it keeps files in memory under the
    /// key it is handed, unless `hostile` answers a call first. Every call it is asked is logged.
    fn fake(hostile: impl Fn(&str, &Js) -> Option<Answer> + Send + 'static) -> (String, Asked) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let asked: Asked = Arc::new(Mutex::new(Vec::new()));
        let log = asked.clone();
        std::thread::spawn(move || {
            let mut held: std::collections::HashMap<String, String> = Default::default();
            for mut stream in listener.incoming().flatten() {
                let mut received = Vec::new();
                let mut chunk = vec![0u8; 1 << 20];
                let body = loop {
                    let n = stream.read(&mut chunk).unwrap_or(0);
                    received.extend_from_slice(&chunk[..n]);
                    if let Some(at) = received.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&received[..at]).to_string();
                        let length = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap())).unwrap_or(0);
                        if received.len() >= at + 4 + length {
                            break received[at + 4..at + 4 + length].to_vec();
                        }
                    }
                    if n == 0 {
                        return;
                    }
                };
                let request = Js::parse(&body).unwrap();
                let method = request.get("method").and_then(Js::as_str).unwrap().to_string();
                let params = request.get("params").cloned().unwrap_or(Js::Null);
                if method != "manifest" {
                    log.lock().unwrap().push((method.clone(), params.clone()));
                }
                let key = params.get("key").and_then(Js::as_str).unwrap_or_default().to_string();
                let answer = hostile(&method, &params).unwrap_or_else(|| match method.as_str() {
                    "manifest" => Answer::Result(crate::slot_server::manifest("acme_keeping", "files", &METHODS)),
                    "files.put" => {
                        held.insert(key.clone(), params.get("bytes").and_then(Js::as_str).unwrap_or_default().to_string());
                        Answer::Result(Js::Obj(obj! { "key" => Js::str(&key) }))
                    }
                    "files.owns" => Answer::Result(Js::Obj(obj! { "owns" => Js::Bool(held.contains_key(&key)) })),
                    "files.open" => match held.get(&key) {
                        Some(bytes) => Answer::Result(Js::Obj(obj! { "key" => Js::str(&key), "bytes" => Js::str(bytes) })),
                        None => Answer::Error("not_found"),
                    },
                    "files.delete" => match held.remove(&key) {
                        Some(_) => Answer::Result(Js::Null),
                        None => Answer::Error("not_found"),
                    },
                    _ => Answer::Error("method_not_implemented"),
                });
                let envelope = match answer {
                    Answer::Result(result) => Js::Obj(obj! { "ok" => Js::Bool(true), "result" => result }),
                    Answer::Error(code) => Js::Obj(obj! { "ok" => Js::Bool(false), "error" => Js::Obj(obj! { "code" => Js::str(code), "message" => Js::str("the fake said so") }) }),
                    Answer::Never => continue,
                }
                .to_json();
                let _ = write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{envelope}", envelope.len());
            }
        });
        (url, asked)
    }

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("lf-files-role-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A store whose files the fake keeps as an installed module, with the table of stored files at `dir`.
    fn installed(dir: &Path, hostile: impl Fn(&str, &Js) -> Option<Answer> + Send + 'static) -> (Documents, Asked) {
        let (url, asked) = fake(hostile);
        let process = crate::core::ProcessModule { dir: PathBuf::from("."), command: Vec::new(), env: Default::default(), url: Some(url), auth_field: None, node: None, declares_models: false };
        let client = SlotClient::start("files", "acme_keeping", &process, &Default::default())
            .unwrap()
            .answering_within(std::time::Duration::from_secs(5))
            .answering_at_most(crate::role_contract::answer_max_bytes());
        let rows = Rows::Table(StoredFiles::open(&StoreSpec::Sqlite(dir.join("state.db"))).unwrap());
        (Documents::with_files_module(dir, Some(FilesModule::Installed(client))).with_rows(rows), asked)
    }

    fn honest(_: &str, _: &Js) -> Option<Answer> {
        None
    }

    fn put(documents: &Documents, tenant: &str, name: &str, bytes: &[u8]) -> Result<String, StoreError> {
        let file = documents.put_checked(PutBytes { tenant, name, content_type: "text/plain", run: None, bytes })?;
        Ok(file["source"].get("objectUri").and_then(Js::as_str).unwrap().to_string())
    }

    fn read(documents: &Documents, tenant: &str, uri: &str) -> Result<Vec<u8>, StoreError> {
        let chunks = documents.open_stream(tenant, uri)?;
        tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(crate::documents::collect(chunks, uri, u64::MAX))
    }

    fn methods(asked: &Asked) -> Vec<String> {
        asked.lock().unwrap().iter().map(|(method, _)| method.clone()).collect()
    }

    fn rows(dir: &Path, tenant: &str) -> Vec<StoredFile> {
        StoredFiles::open(&StoreSpec::Sqlite(dir.join("state.db"))).unwrap().candidates(tenant, i64::MAX).unwrap()
    }

    const NOT_STORED: &str = "is not a stored document of this project";

    #[test]
    fn a_file_is_stored_under_the_hosts_key_and_read_back_at_its_recorded_size() {
        let dir = temp_dir();
        let (documents, asked) = installed(&dir, honest);
        let uri = put(&documents, "local", "note.txt", b"hello").unwrap();
        let key = uri.strip_prefix("lf-files:movement-files/").unwrap().to_string();
        let parts: Vec<&str> = key.split('/').collect();
        assert!(matches!(parts.as_slice(), ["local", id, "note.txt"] if uuid::Uuid::parse_str(id).is_ok()), "{key}");
        assert_eq!(asked.lock().unwrap()[0].1.get("key").and_then(Js::as_str), Some(key.as_str()), "the module is handed the host's key");
        assert_eq!(rows(&dir, "local").iter().map(|row| row.file_id.clone()).collect::<Vec<_>>(), [format!("movement-files/{key}")]);
        assert_eq!(documents.size_of("local", &uri).unwrap(), 5, "the size is the row's");
        assert_eq!(read(&documents, "local", &uri).unwrap(), b"hello");
        assert_eq!(methods(&asked), ["files.put", "files.open"], "a read asks no owns: the host's own checks decide");
        assert!(documents.owns(&uri, "local"));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_name_that_climbs_out_is_cleaned_into_one_name_and_a_handle_that_climbs_out_is_refused_before_the_module_is_asked() {
        let dir = temp_dir();
        let (documents, asked) = installed(&dir, honest);
        for name in ["../../other/x.txt", "/etc/passwd", "a\\b\0c\u{1}d.txt", "..", ""] {
            put(&documents, "local", name, b"x").unwrap();
            let (_, params) = asked.lock().unwrap().pop().unwrap();
            let key = params.get("key").and_then(Js::as_str).unwrap().to_string();
            let parts: Vec<&str> = key.split('/').collect();
            assert!(
                matches!(parts.as_slice(), ["local", id, last] if uuid::Uuid::parse_str(id).is_ok() && !last.is_empty() && *last != ".." && !last.chars().any(|c| c.is_control() || c == '\\')),
                "{name:?} became {key:?}"
            );
        }
        // A tenant that is no plain name is refused before the module is asked, as the folder refuses it.
        assert!(matches!(put(&documents, "a/b", "x.txt", b"x"), Err(StoreError::Refused(_))));
        assert!(asked.lock().unwrap().is_empty());
        let stored = put(&documents, "local", "mine.txt", b"mine").unwrap();
        let id = stored.split('/').nth(2).unwrap().to_string();
        asked.lock().unwrap().clear();
        for handle in [
            format!("lf-files:movement-files/other/{id}/mine.txt"),
            format!("lf-files:movement-files/local/../other/{id}/mine.txt"),
            format!("lf-files:movement-files/local/{id}/../../other/x"),
            "lf-files:/etc/hosts".to_string(),
            format!("lf-files:/movement-files/local/{id}/mine.txt"),
            format!("lf-files:movement-files/local/{id}/mine.txt\0"),
            format!("lf-files:movement-files/local/{id}/mi\u{7}ne.txt"),
            format!("lf-files:movement-files/local/{id}/a\\mine.txt"),
            "lf-files:movement-files/local/not-a-uuid/mine.txt".to_string(),
            format!("file:///movement-files/local/{id}/mine.txt"),
        ] {
            let refused = read(&documents, "local", &handle).unwrap_err();
            assert!(matches!(&refused, StoreError::Refused(text) if text.contains(NOT_STORED)), "{handle:?}: {refused:?}");
            assert!(!documents.owns(&handle, "local"), "{handle:?}");
        }
        assert!(asked.lock().unwrap().is_empty(), "the module was asked nothing: {:?}", methods(&asked));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn an_object_of_tenant_a_is_never_opened_for_tenant_b_whatever_the_module_answers() {
        let dir = temp_dir();
        // A module that owns everything for everyone, and opens whatever key is asked as tenant A's file.
        let (documents, asked) = installed(&dir, |method, params| match method {
            "files.owns" => Some(Answer::Result(Js::Obj(obj! { "owns" => Js::Bool(true) }))),
            "files.open" => Some(Answer::Result(Js::Obj(obj! { "key" => params.get("key").cloned().unwrap(), "bytes" => Js::str("QSdzIGJ5dGVz") }))),
            _ => None,
        });
        let a = put(&documents, "tenant-a", "secret.txt", b"A's bytes").unwrap();
        let id = a.split('/').nth(2).unwrap().to_string();
        asked.lock().unwrap().clear();
        let forged = format!("lf-files:movement-files/tenant-b/{id}/secret.txt");
        for (handle, tenant) in [(a.as_str(), "tenant-b"), (forged.as_str(), "tenant-b")] {
            assert!(matches!(read(&documents, tenant, handle), Err(StoreError::Refused(text)) if text.contains(NOT_STORED)), "{handle}");
            assert!(!documents.owns(handle, tenant), "{handle}");
            assert!(matches!(documents.size_of(tenant, handle), Err(StoreError::Refused(_))), "{handle}");
        }
        assert!(asked.lock().unwrap().is_empty(), "the module was asked nothing for tenant B: {:?}", methods(&asked));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_module_answering_for_another_key_is_refused_on_a_read_and_on_a_put() {
        let dir = temp_dir();
        let (documents, _) = installed(&dir, |method, params| {
            let other = Js::str("local/0b7f0000-0000-4000-8000-000000000000/other.txt");
            match method {
                "files.open" => Some(Answer::Result(Js::Obj(obj! { "key" => other, "bytes" => Js::str("aGVsbG8=") }))),
                "files.put" if params.get("contentType").and_then(Js::as_str) == Some("text/other") => Some(Answer::Result(Js::Obj(obj! { "key" => other }))),
                _ => None,
            }
        });
        let uri = put(&documents, "local", "note.txt", b"hello").unwrap();
        let refused = read(&documents, "local", &uri).unwrap_err();
        assert!(matches!(&refused, StoreError::FilesModule(text) if text.contains("files.open answered for the key local/0b7f0000-0000-4000-8000-000000000000/other.txt, not the key it was asked for")), "{refused:?}");
        let refused = documents.put_checked(PutBytes { tenant: "local", name: "b.txt", content_type: "text/other", run: None, bytes: b"bytes" }).unwrap_err();
        assert!(matches!(&refused, StoreError::FilesModule(text) if text.contains("files.put answered for the key") && text.ends_with(crate::documents::MAY_HAVE_STORED)), "{refused:?}");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_file_past_the_cap_is_refused_before_the_module_is_sent_it_and_an_answer_past_it_or_off_its_size_is_refused() {
        let dir = temp_dir();
        let cap = crate::role_contract::file_max_bytes();
        let past = Js::str(crate::http_out::base64(&vec![b'x'; cap as usize + 1]));
        let (documents, asked) = installed(&dir, move |method, params| match (method, params.get("key").and_then(Js::as_str)) {
            ("files.open", Some(key)) if key.ends_with("/big.txt") => Some(Answer::Result(Js::Obj(obj! { "key" => Js::str(key), "bytes" => past.clone() }))),
            ("files.open", Some(key)) if key.ends_with("/short.txt") => Some(Answer::Result(Js::Obj(obj! { "key" => Js::str(key), "bytes" => Js::str("aGk=") }))),
            _ => None,
        });
        let refused = documents.put_checked(PutBytes { tenant: "local", name: "huge.bin", content_type: "text/plain", run: None, bytes: &vec![0; cap as usize + 1] }).unwrap_err();
        assert_eq!(refused, StoreError::TooLarge(format!("huge.bin is {} bytes; a role module is sent at most {cap} (LF_ROLE_FILE_MAX_BYTES)", cap + 1)));
        assert!(asked.lock().unwrap().is_empty(), "the module was not sent it");
        assert!(rows(&dir, "local").is_empty(), "and no row was written");

        let big = put(&documents, "local", "big.txt", b"small").unwrap();
        let refused = read(&documents, "local", &big).unwrap_err();
        assert!(matches!(&refused, StoreError::TooLarge(text) if text.ends_with(&format!("a role module is sent at most {cap} (LF_ROLE_FILE_MAX_BYTES)"))), "{refused:?}");
        let short = put(&documents, "local", "short.txt", b"hello").unwrap();
        let refused = read(&documents, "local", &short).unwrap_err();
        assert!(matches!(&refused, StoreError::FilesModule(text) if text.contains("files.open answered 2 bytes for") && text.ends_with("which was stored as 5")), "{refused:?}");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_put_whose_answer_is_lost_may_have_stored_the_file_and_the_collector_deletes_its_key() {
        let dir = temp_dir();
        let (documents, asked) = installed(&dir, |method, params| {
            let name = params.get("key").and_then(Js::as_str).unwrap_or_default();
            match method {
                "files.put" if name.ends_with("/lost.txt") => Some(Answer::Never),
                "files.put" if name.ends_with("/refused.txt") => Some(Answer::Error("store_failed")),
                _ => None,
            }
        });
        let refused = put(&documents, "local", "refused.txt", b"nope").unwrap_err();
        assert!(matches!(&refused, StoreError::FilesModule(text) if !text.contains("may have been stored")), "{refused:?}");
        assert!(rows(&dir, "local").is_empty(), "the module's own refusal forgets the row");

        let lost = put(&documents, "local", "lost.txt", b"maybe").unwrap_err();
        assert!(matches!(&lost, StoreError::FilesModule(text) if text.ends_with(crate::documents::MAY_HAVE_STORED)), "{lost:?}");
        let [row] = rows(&dir, "local").try_into().unwrap();
        let key = row.file_id.strip_prefix(&format!("{PENDING_PREFIX}movement-files/")).expect("the pending row carries the host's key").to_string();
        assert!(key.starts_with("local/") && key.ends_with("/lost.txt"), "{key}");
        assert_eq!(row.size, 5, "it counts toward the tenant's total");
        asked.lock().unwrap().clear();
        documents.delete_object("local", &row).unwrap();
        assert_eq!(*asked.lock().unwrap(), [("files.delete".to_string(), Js::Obj(obj! { "key" => Js::str(&key) }))], "the key the put may have stored is deleted; not there counts as done");
        // A pending row of another tenant's key, or one with no key, names nothing to delete.
        asked.lock().unwrap().clear();
        let foreign = StoredFile { file_id: format!("{PENDING_PREFIX}movement-files/other/0b7f0000-0000-4000-8000-000000000000/x.txt"), stored_at: 1, run: None, size: 1, from: None, kind: FileKind::Stored };
        documents.delete_object("local", &foreign).unwrap();
        let bare = StoredFile { file_id: format!("{PENDING_PREFIX}{}", uuid::Uuid::new_v4()), ..foreign };
        documents.delete_object("local", &bare).unwrap();
        assert!(asked.lock().unwrap().is_empty());
        std::fs::remove_dir_all(dir).ok();
    }

    /// A put that failed before the module was asked (refused as busy, out of time waiting for its turn, waiting when its
    /// copy stopped) stored nothing, so its row goes and the text does not say the file may have been stored.
    #[cfg(feature = "wasm")]
    #[test]
    fn a_put_that_was_never_sent_to_the_module_forgets_its_row_and_says_nothing_was_stored() {
        use module_component::ComponentError;
        let dir = temp_dir();
        let (documents, asked) = installed(&dir, honest);
        for (name, failed) in [
            ("busy.txt", ComponentError::Busy { running: 8, waiting: 32 }),
            ("waited.txt", ComponentError::WaitedOut(std::time::Duration::from_secs(3))),
            ("stopped.txt", ComponentError::NotSent("listen-fire stopped this copy of the module".into())),
        ] {
            let put = PutBytes { tenant: "local", name, content_type: "text/plain", run: None, bytes: b"hello" };
            let refused = documents.put_ended_with(put, || Err(crate::slot_client::component_failure("the files module acme_keeping", failed.clone()))).unwrap_err();
            assert!(matches!(&refused, StoreError::FilesModule(text) if text.contains("not sent") && !text.contains("may have been stored") && text.ends_with("nothing was stored")), "{failed:?}: {refused:?}");
            assert!(rows(&dir, "local").is_empty(), "{failed:?}: the row was forgotten");
        }
        assert!(asked.lock().unwrap().is_empty());
        std::fs::remove_dir_all(dir).ok();
    }

    /// A put never sent whose pending row cannot then be removed says both: nothing was stored, and the row stays.
    #[cfg(feature = "wasm")]
    #[test]
    fn a_put_never_sent_whose_row_cannot_be_removed_says_so_beside_nothing_was_stored() {
        use module_component::ComponentError;
        let dir = temp_dir();
        let (documents, _) = installed(&dir, honest);
        let put = PutBytes { tenant: "local", name: "busy.txt", content_type: "text/plain", run: None, bytes: b"hello" };
        let refused = documents
            .put_ended_with(put, || {
                rusqlite::Connection::open(dir.join("state.db")).unwrap().execute_batch("drop table stored_file").unwrap();
                Err(crate::slot_client::component_failure("the files module acme_keeping", ComponentError::Busy { running: 8, waiting: 32 }))
            })
            .unwrap_err();
        assert!(
            matches!(&refused, StoreError::FilesModule(text) if text.contains("not sent") && text.contains("; nothing was stored; its row could not be removed: ") && text.contains("no such table")),
            "{refused:?}"
        );
        std::fs::remove_dir_all(dir).ok();
    }

    /// A get or a delete that failed before the module was asked is a plain failure that says it was not sent: the
    /// get is not taken for a missing file, and the delete is not taken as done, so its row stays for the next collect.
    #[cfg(feature = "wasm")]
    #[test]
    fn a_get_or_a_delete_never_sent_to_the_module_fails_saying_it_was_not_sent() {
        use module_component::ComponentError;
        let (url, asked) = fake(honest);
        let process = crate::core::ProcessModule { dir: PathBuf::from("."), command: Vec::new(), env: Default::default(), url: Some(url), auth_field: None, node: None, declares_models: false };
        let client = SlotClient::start("files", "acme_keeping", &process, &Default::default()).unwrap();
        for failed in [ComponentError::Busy { running: 8, waiting: 32 }, ComponentError::WaitedOut(std::time::Duration::from_secs(3)), ComponentError::NotSent("listen-fire stopped this copy of the module".into())] {
            let never = || Err(crate::slot_client::component_failure("the files module acme_keeping", failed.clone()));
            let read = crate::documents::open_answered(&client, never()).unwrap_err();
            assert!(matches!(&read, StoreError::Failed(text) if text.contains("not sent")), "{failed:?}: {read:?}");
            let deleted = crate::documents::delete_answered(&client, never()).unwrap_err();
            assert!(matches!(&deleted, StoreError::Failed(text) if text.contains("not sent")), "{failed:?}: {deleted:?}");
        }
        assert!(asked.lock().unwrap().is_empty());
    }

    /// A put that was sent and then lost still keeps its row, as before.
    #[cfg(feature = "wasm")]
    #[test]
    fn a_put_that_was_sent_and_then_lost_keeps_its_row() {
        use module_component::ComponentError;
        let dir = temp_dir();
        let (documents, _) = installed(&dir, honest);
        let put = PutBytes { tenant: "local", name: "lost.txt", content_type: "text/plain", run: None, bytes: b"hello" };
        let lost = documents.put_ended_with(put, || Err(crate::slot_client::component_failure("the files module acme_keeping", ComponentError::TimedOut(std::time::Duration::from_secs(3))))).unwrap_err();
        assert!(matches!(&lost, StoreError::FilesModule(text) if text.ends_with(crate::documents::MAY_HAVE_STORED)), "{lost:?}");
        assert_eq!(rows(&dir, "local").len(), 1);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_put_the_module_answers_may_have_stored_keeps_its_row_and_says_so_and_any_other_code_forgets_it() {
        let dir = temp_dir();
        let (documents, _) = installed(&dir, |method, params| {
            let name = params.get("key").and_then(Js::as_str).unwrap_or_default();
            match method {
                "files.put" if name.ends_with("/maybe.txt") => Some(Answer::Error(MAY_HAVE_STORED_CODE)),
                "files.put" if name.ends_with("/other.txt") => Some(Answer::Error("store_unreachable")),
                _ => None,
            }
        });
        let maybe = put(&documents, "local", "maybe.txt", b"maybe").unwrap_err();
        assert!(matches!(&maybe, StoreError::FilesModule(text) if text.contains("the fake said so") && text.ends_with(crate::documents::MAY_HAVE_STORED)), "{maybe:?}");
        let [row] = rows(&dir, "local").try_into().unwrap();
        assert!(row.file_id.starts_with(PENDING_PREFIX) && row.file_id.ends_with("/maybe.txt"), "{}", row.file_id);
        assert_eq!(row.size, 5, "it counts toward the tenant's total");

        let other = put(&documents, "local", "other.txt", b"nope").unwrap_err();
        assert!(matches!(&other, StoreError::FilesModule(text) if !text.contains("may have been stored")), "{other:?}");
        assert_eq!(rows(&dir, "local").len(), 1, "only the row of the put that may have stored is kept");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_put_the_module_stored_whose_row_cannot_then_be_completed_says_the_file_may_have_been_stored_and_keeps_the_row() {
        let dir = temp_dir();
        let db = dir.join("state.db");
        let (documents, _) = installed(&dir, move |method, _| {
            if method == "files.put" {
                let conn = rusqlite::Connection::open(&db).unwrap();
                conn.execute_batch("create trigger if not exists refuse_completion before update on stored_file begin select raise(abort, 'refused by the test'); end;").unwrap();
            }
            None
        });
        let refused = put(&documents, "local", "kept.txt", b"kept").unwrap_err();
        assert!(matches!(&refused, StoreError::Failed(text) if text.ends_with(crate::documents::MAY_HAVE_STORED)), "{refused:?}");
        let [row] = rows(&dir, "local").try_into().unwrap();
        assert!(row.file_id.starts_with(PENDING_PREFIX) && row.file_id.ends_with("/kept.txt"), "{}", row.file_id);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_stored_file_is_deleted_by_its_rows_key_and_a_row_of_another_shape_is_refused() {
        let dir = temp_dir();
        let (documents, asked) = installed(&dir, honest);
        let uri = put(&documents, "local", "note.txt", b"hello").unwrap();
        let [row] = rows(&dir, "local").try_into().unwrap();
        documents.delete_object("local", &row).unwrap();
        assert_eq!(asked.lock().unwrap().last().map(|(m, p)| (m.clone(), p.clone())), Some(("files.delete".to_string(), Js::Obj(obj! { "key" => Js::str(uri.strip_prefix("lf-files:movement-files/").unwrap()) }))));
        documents.delete_object("local", &row).unwrap();
        asked.lock().unwrap().clear();
        assert!(documents.delete_object("other", &row).is_err(), "a row is deleted under its own tenant only");
        assert!(asked.lock().unwrap().is_empty());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn the_files_bridge_s_delete_asks_an_installed_module_to_delete_under_the_host_s_key_and_another_tenant_s_handle_is_refused_first() {
        let dir = temp_dir();
        let (documents, asked) = installed(&dir, honest);
        let uri = put(&documents, "local", "note.txt", b"hello").unwrap();
        asked.lock().unwrap().clear();
        assert!(documents.delete_stored("other", &uri).is_err(), "another tenant's handle");
        assert!(asked.lock().unwrap().is_empty(), "is refused before the module is asked");
        documents.delete_stored("local", &uri).unwrap();
        assert_eq!(asked.lock().unwrap().last().map(|(m, p)| (m.clone(), p.clone())), Some(("files.delete".to_string(), Js::Obj(obj! { "key" => Js::str(uri.strip_prefix("lf-files:movement-files/").unwrap()) }))));
        assert!(rows(&dir, "local").is_empty(), "its row is gone");
        assert!(read(&documents, "local", &uri).is_err(), "and the file no longer opens");
        std::fs::remove_dir_all(dir).ok();
    }
}
